//! The engine's side of local AI (#531): the person's `ai` settings, read
//! from `compass.json`, in the shape `compass-ai` takes, with the default
//! agent from Tuna Desktop's `org.tuna.shell default-agent` where that schema
//! is installed.
//!
//! `compass-core` owns the file and its schema and `compass-ai` the client
//! and the locality guard; neither depends on the other, so the two meet
//! here.

use std::process::Command;

use compass_ai::agent::{TUNA_KEY, TUNA_SCHEMA};
use compass_core::config::AiConfig;

/// The settings `ai` holds. `tuna_agent` is `org.tuna.shell default-agent`,
/// `None` where that schema is not installed.
#[must_use]
pub fn from_config(ai: &AiConfig, tuna_agent: Option<&str>) -> compass_ai::Settings {
    compass_ai::Settings {
        enabled: ai.enabled(),
        endpoint: ai.endpoint().map(ToOwned::to_owned),
        allow_remote: ai.allow_remote(),
        default_model: ai.default_model().map(ToOwned::to_owned),
        default_agent: compass_ai::agent::default_agent(tuna_agent, ai.default_agent()),
    }
}

/// `org.tuna.shell default-agent`, `None` when the schema is not installed
/// (not Tuna Desktop) or `gsettings` is missing. Blocking.
fn tuna_default_agent() -> Option<String> {
    let output = Command::new("gsettings")
        .args(["get", TUNA_SCHEMA, TUNA_KEY])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    compass_ai::agent::parse_gsettings_string(&String::from_utf8_lossy(&output.stdout))
}

/// The settings as the file and the desktop have them now; AI off when the
/// file cannot be read. Blocking: it reads `compass.json` and runs
/// `gsettings`.
#[must_use]
pub fn settings() -> compass_ai::Settings {
    match compass_core::Config::load() {
        Ok(config) => from_config(config.ai(), tuna_default_agent().as_deref()),
        Err(err) => {
            tracing::warn!(%err, "could not read compass.json; AI stays off");
            compass_ai::Settings::default()
        }
    }
}

/// What AI Models shows, asked on a thread of its own: the settings as the
/// file has them, and the configured server's models. An error is the
/// sentence to show (AI off, not local, unreachable).
///
/// # Errors
///
/// The sentence when there are no models to show.
pub async fn models_for_ui() -> Result<compass_ui::backend::AiModels, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("ai models".to_owned())
        .spawn(move || {
            let settings = settings();
            let _ = tx.send((
                compass_ai::probe(&settings),
                settings.default_model,
                settings.default_agent,
            ));
        })
        .map_err(|err| format!("Could not ask the AI endpoint: {err}"))?;
    let (status, default_model, default_agent) = rx
        .await
        .map_err(|_| "The AI endpoint request was lost".to_owned())?;
    match status {
        compass_ai::Status::Ready { endpoint, models } => Ok(compass_ui::backend::AiModels {
            endpoint,
            default_model,
            default_agent: default_agent.map(|agent| agent.name().to_owned()),
            models: models.into_iter().map(|model| model.id).collect(),
        }),
        compass_ai::Status::Unavailable(err) => Err(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(text: &str) -> compass_core::Config {
        compass_core::Config::parse(text, std::path::Path::new("compass.json")).expect("valid")
    }

    #[test]
    fn an_empty_config_leaves_ai_off_and_local() {
        let settings = from_config(config("{}").ai(), None);
        assert_eq!(settings, compass_ai::Settings::default());
        assert!(!settings.available());
        assert_eq!(settings.reach(), compass_ai::Reach::LocalOnly);
    }

    #[test]
    fn the_settings_page_wording_is_the_crates() {
        let setting = compass_core::settings_catalog::find("ai.allow_remote").expect("a setting");
        assert_eq!(setting.description, compass_ai::REMOTE_WARNING);
    }

    #[test]
    fn ai_models_while_ai_is_off_says_so() {
        let settings = compass_ai::Settings::default();
        let compass_ai::Status::Unavailable(err) = compass_ai::probe(&settings) else {
            panic!("AI is off");
        };
        assert!(err.to_string().contains("turned off"));
    }

    #[test]
    fn the_ai_section_reaches_the_client_settings() {
        let settings = from_config(
            config(
                r#"{"ai": {"enabled": true, "endpoint": "http://localhost:11434", "default_model": "qwen3:8b"}}"#,
            )
            .ai(),
            None,
        );
        assert!(settings.available());
        assert_eq!(settings.default_model(), Some("qwen3:8b"));
        assert!(!settings.allow_remote);
        assert_eq!(settings.default_agent, None, "no agent until one is chosen");
    }

    #[test]
    fn tuna_desktops_default_agent_wins_over_compasss_own() {
        let own = config(r#"{"ai": {"default_agent": "claude"}}"#);
        assert_eq!(
            from_config(own.ai(), None).default_agent,
            Some(compass_ai::Agent::Claude)
        );
        assert_eq!(
            from_config(own.ai(), Some("omp")).default_agent,
            Some(compass_ai::Agent::Omp)
        );
        assert_eq!(
            from_config(own.ai(), Some("")).default_agent,
            None,
            "agents turned off on Tuna stay off here"
        );
    }

    #[test]
    fn the_agent_setting_offers_the_shared_registry() {
        let offered: Vec<_> = compass_core::settings_catalog::AGENT_CHOICES
            .iter()
            .filter(|(id, _)| !id.is_empty())
            .map(|(id, name)| (*id, *name))
            .collect();
        let registry: Vec<_> = compass_ai::Agent::ALL
            .iter()
            .map(|agent| (agent.id(), agent.name()))
            .collect();
        assert_eq!(offered, registry);
    }
}
