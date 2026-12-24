//! One-turn ACP conversations.
//!
//! We open a connection per turn and answer every ACP permission request with
//! `Cancelled`. For known providers we also pass a deny-all tool configuration
//! in the child's environment: a permission answer alone does not stop an agent
//! whose own default policy allows tools without asking. A custom command keeps
//! its own permissions, which the UI's consent notice states plainly.

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    ContentBlock, InitializeRequest, LoadSessionRequest, NewSessionRequest, PromptRequest,
    RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    SessionNotification, SessionUpdate, TextContent,
};
use agent_client_protocol::{AcpAgent, AcpAgentConfig, Agent};
use compass_platform::HostPrograms;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The commands with a stable ACP mode that Compass knows how to restrict.
const KNOWN_COMMANDS: [&str; 3] = ["opencode acp", "claude-agent-acp", "codex-acp"];

/// OpenCode's deny-all permission rule, passed as inline config.
const OPENCODE_DENY_ALL: &str =
    r#"{"permissions":[{"action":"*","resource":"*","effect":"deny"}]}"#;

/// An agent command that speaks ACP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// Command line used to start the ACP server.
    pub command: String,
}

impl Provider {
    /// The first provider: the user's own OpenCode login.
    #[must_use]
    pub fn opencode() -> Self {
        Self {
            command: "opencode acp".to_owned(),
        }
    }

    /// Build a provider from a command line.
    #[must_use]
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
        }
    }

    /// Known ACP agents installed on this machine.
    ///
    /// The list is deliberately small: these are the commands with a stable
    /// ACP mode. A custom command can still be entered in settings.
    #[must_use]
    pub fn detect_all(host: &dyn HostPrograms) -> Vec<Self> {
        KNOWN_COMMANDS
            .into_iter()
            .map(Self::new)
            .filter(|provider| provider.is_available(host))
            .collect()
    }

    /// Name shown for this provider in the UI.
    #[must_use]
    pub fn name(&self) -> String {
        self.parsed_command()
            .ok()
            .map(|config| {
                let name = config.command().to_string_lossy();
                name.rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("agent")
                    .to_owned()
            })
            .unwrap_or_else(|| {
                self.command
                    .split_whitespace()
                    .next()
                    .unwrap_or("agent")
                    .to_owned()
            })
    }

    /// Whether the program is installed on the host.
    #[must_use]
    pub fn is_available(&self, host: &dyn HostPrograms) -> bool {
        let Ok(config) = self.parsed_command() else {
            return false;
        };
        let program = config.command().to_string_lossy();
        let bare = program.rsplit(['/', '\\']).next().unwrap_or("");
        host.has_program(bare)
    }

    fn parsed_command(&self) -> Result<AcpAgentConfig, AcpError> {
        AcpAgent::from_str(&self.command)
            .map(AcpAgent::into_config)
            .map_err(|error| AcpError::Command(error.to_string()))
    }
}

/// Environment that restricts a known provider's own tools.
fn provider_env(provider: &Provider) -> BTreeMap<String, String> {
    let Ok(config) = provider.parsed_command() else {
        return BTreeMap::new();
    };
    let program = config.command().to_string_lossy();
    let program = program.rsplit(['/', '\\']).next().unwrap_or("");
    if program == "opencode" {
        BTreeMap::from([(
            "OPENCODE_CONFIG_CONTENT".to_owned(),
            OPENCODE_DENY_ALL.to_owned(),
        )])
    } else {
        BTreeMap::new()
    }
}

/// Why a turn failed.
#[derive(Debug, thiserror::Error)]
pub enum AcpError {
    /// The provider command is not usable.
    #[error("agent command: {0}")]
    Command(String),
    /// ACP negotiation or request failed.
    #[error("agent protocol: {0}")]
    Protocol(String),
    /// A turn took too long; the agent was abandoned.
    #[error("the agent did not answer in time")]
    Timeout,
}

/// A turn never takes longer than this before the UI shows an error.
pub const TURN_TIMEOUT: Duration = Duration::from_secs(60);

fn protocol_error(error: impl std::fmt::Display) -> agent_client_protocol::Error {
    agent_client_protocol::Error::new(
        agent_client_protocol::ErrorCode::INTERNAL_ERROR,
        error.to_string(),
    )
}

fn text_of(block: &ContentBlock) -> Option<&str> {
    match block {
        ContentBlock::Text(text) => Some(&text.text),
        _ => None,
    }
}

/// Build the process configuration the ACP SDK spawns, through the host
/// boundary and with the provider's tool restrictions applied.
fn agent_config(
    provider: &Provider,
    host: &dyn HostPrograms,
    cwd: &Path,
) -> Result<AcpAgentConfig, AcpError> {
    let config = provider.parsed_command()?;
    let mut env = config.environment().clone();
    for (key, value) in provider_env(provider) {
        env.insert(key, value);
    }
    let arguments = config.arguments().to_vec();
    let spec = host.command(&config.command().to_string_lossy(), &arguments, &env, cwd);
    let mut launch = AcpAgentConfig::new(spec.program);
    for arg in &spec.args {
        let arg = arg.to_str().ok_or_else(|| {
            AcpError::Command("the agent command has a non-UTF-8 argument".to_owned())
        })?;
        launch = launch.arg(arg.to_owned());
    }
    for (key, value) in &spec.env {
        launch = launch.env(key.clone(), value.clone());
    }
    Ok(launch)
}

async fn new_session_on(
    connection: &agent_client_protocol::v1::ConnectionTo<Agent>,
    cwd: PathBuf,
) -> Result<String, agent_client_protocol::Error> {
    connection
        .send_request(NewSessionRequest::new(cwd))
        .block_task()
        .await
        .map(|response| response.session_id.to_string())
        .map_err(protocol_error)
}

/// Send `text` to the provider and collect the agent's answer.
///
/// Returns the answer and the ACP session id, if the agent gave one.
pub async fn run_turn(
    provider: &Provider,
    host: &dyn HostPrograms,
    cwd: &Path,
    instructions: &str,
    text: &str,
    session_id: Option<&str>,
) -> Result<(String, Option<String>), AcpError> {
    let agent = AcpAgent::new(agent_config(provider, host, cwd)?);

    let answer = Arc::new(Mutex::new(String::new()));
    let chunks = Arc::clone(&answer);

    let session = tokio::time::timeout(
        TURN_TIMEOUT,
        agent_client_protocol::Client
            .v1()
            .on_receive_notification(
                async move |notification: SessionNotification, _cx| {
                    if let SessionUpdate::AgentMessageChunk(chunk) = notification.update
                        && let (Some(text), Ok(mut answer)) =
                            (text_of(&chunk.content), chunks.lock())
                    {
                        answer.push_str(text);
                    }
                    Ok::<(), agent_client_protocol::Error>(())
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .on_receive_request(
                async move |_request: RequestPermissionRequest, responder, _connection| {
                    responder.respond(RequestPermissionResponse::new(
                        RequestPermissionOutcome::Cancelled,
                    ))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_with(
                agent,
                |connection: agent_client_protocol::v1::ConnectionTo<Agent>| async move {
                    connection
                        .send_request(InitializeRequest::new(ProtocolVersion::V1))
                        .block_task()
                        .await
                        .map_err(protocol_error)?;

                    let prompt = format!("{instructions}\n\nUser request: {text}");
                    let cwd = cwd.to_path_buf();
                    let session_id = match session_id {
                        Some(id) if !id.is_empty() => {
                            match connection
                                .send_request(LoadSessionRequest::new(id.to_owned(), cwd.clone()))
                                .block_task()
                                .await
                            {
                                Ok(_) => id.to_owned(),
                                Err(_) => new_session_on(&connection, cwd).await?,
                            }
                        }
                        _ => new_session_on(&connection, cwd).await?,
                    };

                    connection
                        .send_request(PromptRequest::new(
                            agent_client_protocol::v1::schema::SessionId::from(session_id.clone()),
                            vec![ContentBlock::Text(TextContent::new(prompt))],
                        ))
                        .block_task()
                        .await
                        .map_err(protocol_error)?;
                    Ok(session_id)
                },
            ),
    )
    .await
    .map_err(|_| AcpError::Timeout)?
    .map_err(|error| AcpError::Protocol(error.to_string()))?;

    let answer = answer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    Ok((answer, Some(session)))
}

#[cfg(test)]
mod tests {
    use super::{OPENCODE_DENY_ALL, Provider, agent_config, provider_env};
    use compass_platform::NullHostPrograms;
    use std::path::Path;

    #[test]
    fn opencode_gets_a_deny_all_tool_configuration() {
        let provider = Provider::opencode();
        assert_eq!(
            provider_env(&provider).get("OPENCODE_CONFIG_CONTENT"),
            Some(&OPENCODE_DENY_ALL.to_owned())
        );
        let config =
            agent_config(&provider, &NullHostPrograms, Path::new("/state/session")).unwrap();
        assert_eq!(config.command(), Path::new("opencode"));
        assert_eq!(config.arguments(), ["acp"]);
        assert_eq!(
            config.environment().get("OPENCODE_CONFIG_CONTENT"),
            Some(&OPENCODE_DENY_ALL.to_owned())
        );
    }

    #[test]
    fn a_custom_command_gets_no_tool_configuration() {
        let provider = Provider::new("my-agent --acp");
        assert!(provider_env(&provider).is_empty());
        let config =
            agent_config(&provider, &NullHostPrograms, Path::new("/state/session")).unwrap();
        assert_eq!(config.command(), Path::new("my-agent"));
        assert_eq!(config.arguments(), ["--acp"]);
        assert!(config.environment().is_empty());
    }
}
