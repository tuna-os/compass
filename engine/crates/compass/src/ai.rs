//! The engine's side of local AI (#531): the person's `ai` settings, read
//! from `compass.json`, in the shape `compass-ai` takes, with the default
//! agent from Tuna Desktop's `org.tuna.shell default-agent`, or the Agents
//! app's own setting, where that schema is installed.
//!
//! `compass-core` owns the file and its schema and `compass-ai` the client
//! and the locality guard; neither depends on the other, so the two meet
//! here.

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

/// The desktop's default agent: `org.tuna.shell default-agent`, else the
/// Agents app's own setting; `None` when neither is installed, which leaves
/// the choice to `ai.default_agent`. Blocking.
fn tuna_default_agent() -> Option<String> {
    compass_platform_linux::tuna::desktop_default_agent_blocking()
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

/// The folders `ai.search_folders` names, `~` expanded against `home`.
#[must_use]
pub fn search_folders(ai: &AiConfig, home: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    ai.search_folders()
        .into_iter()
        .filter_map(|folder| match (folder.strip_prefix('~'), home) {
            (Some(""), Some(home)) => Some(home.to_path_buf()),
            (Some(rest), Some(home)) => rest.strip_prefix('/').map(|rest| home.join(rest)),
            (Some(_), None) => None,
            (None, _) => Some(std::path::PathBuf::from(folder)),
        })
        .collect()
}

/// Compass's data directory: where the AI Search index lives, and what it
/// never reads, even inside a picked folder.
fn data_dir() -> Option<std::path::PathBuf> {
    compass_core::xdg_dirs::data_home().map(|home| home.join("compass"))
}

/// The AI Search index file.
fn search_index() -> Option<std::path::PathBuf> {
    data_dir().map(|dir| dir.join(compass_ai::search::INDEX_FILE))
}

/// The question being answered now; a new one cancels it.
static SEARCH_CANCEL: std::sync::Mutex<Option<compass_ai::CancelFlag>> =
    std::sync::Mutex::new(None);
/// One search at a time: two would build the index twice.
static SEARCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Answers an AI Search question (#483) on a thread of its own: the
/// passages that match in the picked folders and, when the local model can
/// be asked, its answer. `rebuild` reads the folders again first. An error
/// is the sentence to show.
///
/// # Errors
///
/// The sentence when AI is off, no folders are picked, or the index cannot
/// be used.
pub async fn search_for_ui(
    question: String,
    rebuild: bool,
) -> Result<compass_ui::backend::AiSearchAnswer, String> {
    let cancel = compass_ai::CancelFlag::default();
    if let Ok(mut current) = SEARCH_CANCEL.lock()
        && let Some(previous) = current.replace(cancel.clone())
    {
        previous.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("ai search".to_owned())
        .spawn(move || {
            let _one = SEARCH_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = tx.send(search_blocking(&question, rebuild, &cancel));
        })
        .map_err(|err| format!("Could not start AI Search: {err}"))?;
    rx.await
        .map_err(|_| "The AI Search request was lost".to_owned())?
}

fn search_blocking(
    question: &str,
    rebuild: bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<compass_ui::backend::AiSearchAnswer, String> {
    let config = compass_core::Config::load().map_err(|err| {
        tracing::warn!(%err, "could not read compass.json; AI stays off");
        compass_ai::AiError::Disabled.to_string()
    })?;
    let settings = from_config(config.ai(), None);
    let folders = search_folders(config.ai(), compass_core::xdg_dirs::home_dir().as_deref());
    let exclude: Vec<_> = data_dir().into_iter().collect();
    let index = search_index().ok_or("Compass has no data folder for the AI Search index")?;
    let answer = compass_ai::search::ask(
        &settings,
        &compass_ai::search::Request {
            question,
            folders: &folders,
            exclude: &exclude,
            index: &index,
            rebuild,
        },
        cancel,
    )
    .map_err(|err| err.to_string())?;
    Ok(compass_ui::backend::AiSearchAnswer {
        answer: answer.answer,
        model: answer.model,
        notice: answer.notice,
        sources: answer
            .sources
            .into_iter()
            .map(|source| compass_ui::backend::AiSearchSource {
                path: source.path.to_string_lossy().into_owned(),
                title: source.title,
                passage: source.passage,
            })
            .collect(),
    })
}

/// Deletes the AI Search index. It is built again at the next search, so
/// a person who wants it gone for good also clears `ai.search_folders`.
///
/// # Errors
///
/// The sentence when the file cannot be removed.
pub async fn delete_search_index_for_ui() -> Result<(), String> {
    let Some(index) = search_index() else {
        return Ok(());
    };
    tokio::task::spawn_blocking(move || {
        let _one = SEARCH_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        compass_ai::search::delete_index(&index)
    })
    .await
    .map_err(|err| err.to_string())?
    .map_err(|err| format!("Could not delete the AI Search index: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(text: &str) -> compass_core::Config {
        compass_core::Config::parse(text, std::path::Path::new("compass.json")).expect("valid")
    }

    #[test]
    fn search_folders_expand_the_home_folder_and_only_it() {
        let ai =
            config(r#"{"ai": {"search_folders": ["~/Notes", "~", "/srv/docs", "~bob/x", " "]}}"#);
        let home = std::path::Path::new("/home/me");
        assert_eq!(
            search_folders(ai.ai(), Some(home)),
            [
                std::path::PathBuf::from("/home/me/Notes"),
                std::path::PathBuf::from("/home/me"),
                std::path::PathBuf::from("/srv/docs"),
            ]
        );
        assert_eq!(
            search_folders(ai.ai(), None),
            [std::path::PathBuf::from("/srv/docs")]
        );
        assert!(search_folders(config("{}").ai(), Some(home)).is_empty());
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
