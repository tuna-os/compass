//! The default coding agent (compass#532): which one is chosen, and opening
//! it on the host.
//!
//! The choice is read fresh on every [`Request::DefaultAgent`]: the desktop's
//! setting ([`compass_platform::DesktopAgentSetting`], Tuna's on Tuna) when it
//! answers, else `ai.default_agent` ([`compass_core::agents::resolve`]). An agent
//! that is not installed (an app with no desktop entry, a CLI not on the
//! host's `PATH`) is no agent, so the commands stay hidden.
//!
//! A CLI opens in the terminal Run Program uses. An app is launched from its
//! desktop entry, or with `flatpak run` when it takes the prompt; an app that
//! cannot take one is opened and the prompt copied, with a HUD that says so.
//!
//! Running it goes through the host-program permission flow the extensions'
//! host commands use ([`crate::host_commands`]): Allow Once, Always Allow
//! (kept under [`agents::GRANT_ID`], listed and revocable in Script
//! Permissions), or Deny. The terminal is the one Run Program uses, started
//! on the host through the Flatpak session helper inside the Flatpak.

use std::path::PathBuf;
use std::sync::Arc;

use compass_core::agents::{self, Agent, Launch};
use compass_ipc::{AgentConsent, AgentInfo, ErrorKind, ProtocolError, Request, Response};
use tokio::sync::RwLock;

use super::{EngineState, engine_apps};

/// The default agent's requests.
pub(super) async fn handle(state: &Arc<RwLock<EngineState>>, request: Request) -> Response {
    match request {
        Request::DefaultAgent => Response::DefaultAgent {
            agent: refresh(state).await.map(|(agent, _)| AgentInfo {
                id: agent.id.to_owned(),
                name: agent.name.to_owned(),
            }),
        },
        Request::RunAgent { prompt, consent } => run(state, prompt.as_deref(), consent).await,
        _ => Response::Error(ProtocolError::new(
            ErrorKind::BadRequest,
            "not an agent request",
        )),
    }
}

/// Where the desktop's own choice is read from on this platform.
fn desktop_setting() -> Arc<dyn compass_platform::DesktopAgentSetting> {
    Arc::new(compass_platform_linux::tuna::DesktopDefaultAgent)
}

/// Where an installed agent is.
#[derive(Debug)]
enum Installed {
    /// The app's desktop entry, by launch key.
    App(String),
    /// The CLI's absolute path on the host.
    Cli(PathBuf),
}

/// The default agent and where it is installed, read now, and root search
/// told whether to offer the agent commands.
async fn refresh(state: &Arc<RwLock<EngineState>>) -> Option<(&'static Agent, Installed)> {
    let found = current(state).await;
    state
        .write()
        .await
        .search
        .index
        .set_agent(found.as_ref().map(|(agent, _)| *agent));
    found
}

async fn current(state: &Arc<RwLock<EngineState>>) -> Option<(&'static Agent, Installed)> {
    let desktop = desktop_setting().default_agent().await;
    let own = tokio::task::spawn_blocking(|| {
        compass_core::Config::load()
            .ok()
            .and_then(|config| config.ai().default_agent().map(str::to_owned))
    })
    .await
    .ok()
    .flatten();
    let agent = agents::resolve(desktop.as_deref(), own.as_deref())?;
    let installed = match agent.launch {
        Launch::App { app_id, .. } => {
            let key = format!("{app_id}.desktop");
            let found = state.read().await.search.index.get(&key).is_some();
            found.then_some(Installed::App(key))
        }
        Launch::Cli { program, .. } => {
            tokio::task::spawn_blocking(move || crate::host_commands::find_on_host(program))
                .await
                .ok()
                .flatten()
                .map(Installed::Cli)
        }
    };
    if installed.is_none() {
        tracing::info!(
            agent = agent.id,
            "the default agent is not installed; not offering it"
        );
    }
    Some((agent, installed?))
}

/// Whether `consent` lets `program` run, recording an Always Allow.
/// Blocking: reads and writes the grants file.
fn allowed(program: &str, consent: AgentConsent) -> bool {
    let grants = crate::host_commands::Grants::from_environment();
    match consent {
        AgentConsent::Remembered => grants.allows(agents::GRANT_ID, program),
        AgentConsent::Once => true,
        AgentConsent::Always => {
            if let Err(err) = grants.allow(agents::GRANT_ID, program) {
                tracing::warn!(%err, "could not remember the agent grant; allowed once");
            }
            true
        }
    }
}

async fn run(
    state: &Arc<RwLock<EngineState>>,
    prompt: Option<&str>,
    consent: AgentConsent,
) -> Response {
    let Some((agent, installed)) = refresh(state).await else {
        return Response::Error(ProtocolError::new(
            ErrorKind::Unsupported,
            "No coding agent is chosen, or it is not installed",
        ));
    };
    let program = agent.program();
    if !tokio::task::spawn_blocking(move || allowed(program, consent))
        .await
        .unwrap_or(false)
    {
        return Response::AgentConsentNeeded {
            program: program.to_owned(),
            name: agent.name.to_owned(),
        };
    }
    let prompt = prompt.and_then(agents::normalise_prompt);
    tracing::info!(
        agent = agent.id,
        prompt = prompt.is_some(),
        "opening the agent"
    );
    match installed {
        Installed::Cli(path) => run_cli(state, agent, &path, prompt.as_deref()).await,
        Installed::App(key) => open_app(state, agent, &key, prompt).await,
    }
}

async fn run_cli(
    state: &Arc<RwLock<EngineState>>,
    agent: &'static Agent,
    path: &std::path::Path,
    prompt: Option<&str>,
) -> Response {
    use compass_worker_host::application_service::{Apps, TerminalOptions};
    let Some(mut argv) = agents::argv(agent, prompt) else {
        return Response::Error(ProtocolError::new(
            ErrorKind::Internal,
            "a CLI agent always has a command line",
        ));
    };
    argv[0] = path.to_string_lossy().into_owned();
    let options = TerminalOptions {
        hold: matches!(agent.launch, Launch::Cli { one_shot: true, .. }),
        title: Some(agent.name.to_owned()),
        working_directory: std::env::var("HOME").ok(),
        ..TerminalOptions::default()
    };
    if engine_apps(state).await.run_in_terminal(&argv, &options) {
        Response::Ack
    } else {
        Response::Error(ProtocolError::new(
            ErrorKind::Unsupported,
            "No terminal emulator is installed",
        ))
    }
}

async fn open_app(
    state: &Arc<RwLock<EngineState>>,
    agent: &'static Agent,
    key: &str,
    prompt: Option<String>,
) -> Response {
    if let Some(argv) = agents::argv(agent, prompt.as_deref()) {
        return match compass_platform_linux::run_command(&argv).await {
            Ok(_) => Response::Ack,
            Err(error) => {
                Response::Error(ProtocolError::new(ErrorKind::Internal, error.to_string()))
            }
        };
    }
    let launched = super::launch::launch_app(state, key, &[], false).await;
    if let Response::Error(error) = launched {
        return Response::Error(error);
    }
    if let Some(prompt) = prompt {
        if let Response::Error(error) = super::clipboard::copy_text(state, prompt).await {
            tracing::warn!(message = %error.message, "could not copy the prompt for the agent");
            return Response::Error(error);
        }
        let slot = state.read().await.window_slot();
        super::media::show_hud(slot, agents::paste_hint(agent), None).await;
    }
    Response::Ack
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_answer_or_a_kept_grant_runs_the_agent() {
        let dir = tempfile::tempdir().unwrap();
        let grants =
            crate::host_commands::Grants::new(Some(dir.path().join("host-command-grants.json")));
        assert!(!grants.allows(agents::GRANT_ID, "claude"));
        grants.allow(agents::GRANT_ID, "claude").unwrap();
        assert!(grants.allows(agents::GRANT_ID, "claude"));
        assert!(!grants.allows(agents::GRANT_ID, "codex"));
        let listed = grants.entries(|_| Some(agents::GRANT_TITLE.to_owned()));
        assert_eq!(listed[0].id, agents::GRANT_ID);
        assert_eq!(listed[0].capabilities, ["host.run:claude"]);
        assert!(grants.revoke(agents::GRANT_ID).unwrap());
        assert!(!grants.allows(agents::GRANT_ID, "claude"));
    }
}
