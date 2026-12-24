//! The engine loop: one command in, one parsed suggestion out.

use crate::acp::{self, Provider};
use crate::catalog;
use crate::store::ThreadStore;
use crate::{ContextChip, Thread, ThreadId};
use compass_platform::HostPrograms;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc as async_mpsc;

/// What the person asked the agent to do, as a clickable action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestionKind {
    /// Install a curated reader for the selected file, then open it.
    InstallAndOpen {
        /// Flatpak id from the curated catalogue.
        app_id: String,
        /// File the reader is for.
        path: PathBuf,
    },
    /// Use the selected image as the wallpaper.
    SetWallpaper {
        /// Image to set.
        path: PathBuf,
    },
    /// Save a calendar file for a clipboard itinerary.
    CreateCalendarEntry {
        /// File name offered in the confirmation.
        file_name: String,
        /// RFC 5545 content.
        ics: String,
    },
    /// Launch an app that is already installed; never install it.
    OpenApp {
        /// App id from `AppIndex`.
        app_id: String,
    },
    /// Open Search Files with the agent's query already typed.
    FindFile {
        /// Query to pre-fill.
        query: String,
    },
    /// Open Settings, optionally on a named settings page.
    OpenSettings {
        /// Page id understood by the settings view.
        page: Option<String>,
    },
}

/// One result card shown after an agent answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// Card heading.
    pub title: String,
    /// Body text.
    pub detail: String,
    /// Lines such as "Suggested by AI".
    pub provenance: Vec<String>,
    /// Action the card offers.
    pub kind: SuggestionKind,
}

/// Requests sent from the UI to the engine.
#[derive(Debug)]
pub enum Command {
    /// Send one prompt and append the answer to the thread.
    Prompt {
        /// Thread to continue; a new one is saved on first turn.
        thread: Thread,
        /// What the person typed.
        text: String,
        /// The only extra data the agent receives.
        context: Option<ContextChip>,
    },
    /// Stop a running turn for this thread.
    Cancel(ThreadId),
    /// Stop the engine thread.
    Shutdown,
}

/// Events delivered back to the UI.
#[derive(Debug)]
pub enum AiEvent {
    /// The agent's answer, streamed as one block.
    Answer {
        /// Thread the answer belongs to.
        thread: ThreadId,
        /// Raw agent text.
        text: String,
    },
    /// A parsed action card.
    Suggestion {
        /// Thread the suggestion belongs to.
        thread: ThreadId,
        /// Parsed card.
        suggestion: Suggestion,
    },
    /// The person cancelled this turn.
    Cancelled(ThreadId),
    /// The turn ended.
    Done(ThreadId),
    /// The turn failed; the text is safe to show.
    Error(String),
}

/// Why the engine could not be created.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The thread store could not be opened.
    #[error(transparent)]
    Store(#[from] crate::store::StoreError),
    /// The worker thread could not be started.
    #[error("engine thread: {0}")]
    Thread(String),
}

/// Owner of the worker thread and its channel to the UI.
#[derive(Debug)]
pub struct AiEngine {
    commands: async_mpsc::UnboundedSender<Command>,
    events: async_mpsc::UnboundedReceiver<AiEvent>,
    provider: Provider,
    host: Arc<dyn HostPrograms>,
}

impl AiEngine {
    /// Start the engine with an explicit provider and host boundary.
    pub fn new(
        provider: Provider,
        host: Arc<dyn HostPrograms>,
        store: ThreadStore,
    ) -> Result<Self, EngineError> {
        let (command_tx, mut command_rx) = async_mpsc::unbounded_channel();
        let (event_tx, event_rx) = async_mpsc::unbounded_channel();
        let thread_provider = provider.clone();
        let thread_host = Arc::clone(&host);

        std::thread::Builder::new()
            .name("compass-ai".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = event_tx.send(AiEvent::Error(error.to_string()));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let mut tasks = tokio::task::JoinSet::new();
                    let mut running: std::collections::HashMap<ThreadId, tokio::task::AbortHandle> =
                        std::collections::HashMap::new();
                    loop {
                        tokio::select! {
                            command = command_rx.recv() => match command {
                                None | Some(Command::Shutdown) => {
                                    tasks.abort_all();
                                    break;
                                }
                                Some(Command::Cancel(id)) => {
                                    if let Some(handle) = running.remove(&id) {
                                        handle.abort();
                                        let _ = event_tx.send(AiEvent::Cancelled(id));
                                    }
                                }
                                Some(Command::Prompt { thread, text, context }) => {
                                    let id = thread.id.clone();
                                    let provider = thread_provider.clone();
                                    let host = Arc::clone(&thread_host);
                                    let store = store.clone();
                                    let events = event_tx.clone();
                                    let handle = tasks.spawn(async move {
                                        run_prompt(provider, host, store, events, thread, text, context)
                                            .await
                                    });
                                    running.insert(id, handle);
                                }
                            },
                            Some(result) = tasks.join_next(), if !tasks.is_empty() => {
                                if let Ok(id) = result {
                                    running.remove(&id);
                                }
                            }
                        }
                    }
                });
            })
            .map_err(|error| EngineError::Thread(error.to_string()))?;

        Ok(Self {
            commands: command_tx,
            events: event_rx,
            provider,
            host,
        })
    }

    /// The provider this engine drives.
    #[must_use]
    pub fn provider(&self) -> &Provider {
        &self.provider
    }

    /// The host boundary this engine uses.
    #[must_use]
    pub fn host(&self) -> &dyn HostPrograms {
        &*self.host
    }

    /// Queue a turn.
    pub fn prompt(&self, thread: Thread, text: String, context: Option<ContextChip>) {
        let _ = self.commands.send(Command::Prompt {
            thread,
            text,
            context,
        });
    }

    /// Take the next event without blocking the UI.
    pub fn try_event(&mut self) -> Option<AiEvent> {
        self.events.try_recv().ok()
    }

    /// Stop one turn. The thread stays saved; the answer is discarded.
    pub fn cancel(&self, thread: ThreadId) {
        let _ = self.commands.send(Command::Cancel(thread));
    }

    /// Ask the worker to stop.
    pub fn shutdown(&self) {
        let _ = self.commands.send(Command::Shutdown);
    }
}

/// Private working directory for an agent turn.
///
/// Agent CLIs load project configuration from their cwd and its ancestors, so
/// this directory must never be under a shared temporary directory. The final
/// component is created 0700 with `create` rather than `create_dir_all`, so a
/// directory prepared by another user is never adopted.
fn agent_cwd(state_home: &Path) -> Result<PathBuf, String> {
    let parent = state_home.join("compass").join("ai");
    std::fs::create_dir_all(&parent)
        .map_err(|error| format!("The agent workspace could not be created: {error}"))?;
    let parent_meta = std::fs::metadata(&parent)
        .map_err(|error| format!("The agent workspace could not be read: {error}"))?;
    if !is_safe_parent(&parent_meta) {
        return Err("The agent workspace is not private to this user.".to_owned());
    }
    let dir = parent.join("session");
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    match builder.create(&dir) {
        Ok(()) => Ok(dir),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let meta = std::fs::metadata(&dir)
                .map_err(|error| format!("The agent workspace could not be read: {error}"))?;
            if !meta.is_dir() || !is_private_owned(&meta) {
                return Err("The agent workspace is not private to this user.".to_owned());
            }
            Ok(dir)
        }
        Err(error) => Err(format!("The agent workspace could not be created: {error}")),
    }
}

fn default_agent_cwd() -> Result<PathBuf, String> {
    let home = compass_xdg::brand::state_home()
        .ok_or_else(|| "The agent workspace has no XDG state directory.".to_owned())?;
    agent_cwd(&home)
}

#[cfg(unix)]
fn self_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").ok().map(|meta| meta.uid())
}

#[cfg(unix)]
fn is_owned(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    self_uid() == Some(meta.uid())
}

#[cfg(not(unix))]
fn is_owned(_meta: &std::fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
fn is_safe_parent(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    is_owned(meta) && meta.mode() & 0o022 == 0
}

#[cfg(not(unix))]
fn is_safe_parent(_meta: &std::fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
fn is_private_owned(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    is_owned(meta) && meta.mode() & 0o077 == 0
}

#[cfg(not(unix))]
fn is_private_owned(_meta: &std::fs::Metadata) -> bool {
    false
}

async fn run_prompt(
    provider: Provider,
    host: Arc<dyn HostPrograms>,
    store: ThreadStore,
    events: async_mpsc::UnboundedSender<AiEvent>,
    mut thread: Thread,
    text: String,
    context: Option<ContextChip>,
) -> ThreadId {
    let id = thread.id.clone();
    let prompt = build_prompt(&text, context.as_ref());
    let result = match default_agent_cwd() {
        Ok(cwd) => {
            acp::run_turn(
                &provider,
                &*host,
                &cwd,
                instructions(),
                &prompt,
                thread.session_id.as_deref(),
            )
            .await
        }
        Err(error) => Err(acp::AcpError::Command(error)),
    };

    match result {
        Ok((answer, session_id)) => {
            if let Some(session) = session_id {
                thread.session_id = Some(session);
            }
            let path = match context.as_ref() {
                Some(ContextChip::File { path, .. }) => Some(path.clone()),
                _ => None,
            };
            thread
                .turns
                .push(crate::Turn::with_path(crate::Role::User, &text, path));
            thread
                .turns
                .push(crate::Turn::new(crate::Role::Assistant, &answer));
            if let Err(error) = store.save(&thread) {
                let _ = events.send(AiEvent::Error(error.to_string()));
            }
            let _ = events.send(AiEvent::Answer {
                thread: id.clone(),
                text: answer.clone(),
            });
            match parse_answer(&answer, &thread) {
                Ok(suggestion) => {
                    let _ = events.send(AiEvent::Suggestion {
                        thread: id.clone(),
                        suggestion,
                    });
                }
                Err(error) => {
                    let _ = events.send(AiEvent::Error(error));
                }
            }
            let _ = events.send(AiEvent::Done(id.clone()));
        }
        Err(error) => {
            let _ = events.send(AiEvent::Error(error.to_string()));
            let _ = events.send(AiEvent::Done(id.clone()));
        }
    }
    id
}

fn instructions() -> &'static str {
    "You help with desktop tasks in the Compass launcher. Reply with one JSON object and no other text. Reader suggestions must pick an id from the available reader apps. Shapes: reader: {\"kind\":\"reader\",\"title\":\"Readers for FILE\",\"detail\":\"why\",\"app_id\":\"...\"}; wallpaper: {\"kind\":\"wallpaper\",\"title\":\"Set wallpaper\",\"detail\":\"why\"}; calendar: {\"kind\":\"calendar\",\"title\":\"Trip plan\",\"detail\":\"summary\",\"summary\":\"title\",\"when\":\"2026-12-05T09:00:00\",\"events\":[{\"title\":\"stop\",\"start\":\"2026-12-05T09:00:00\"}]}; open_app: {\"kind\":\"open_app\",\"title\":\"Open Mail\",\"detail\":\"why\",\"app_id\":\"org.example.Mail\"}; find_file: {\"kind\":\"find_file\",\"title\":\"Find invoices\",\"detail\":\"why\",\"query\":\"invoice\"}; open_settings: {\"kind\":\"open_settings\",\"title\":\"Open settings\",\"detail\":\"why\",\"page\":\"appearance\"}. open_app must name an installed app id; Compass never installs apps for it. The page on open_settings is optional."
}

fn build_prompt(text: &str, context: Option<&ContextChip>) -> String {
    let context = match context {
        Some(ContextChip::File {
            name,
            path,
            metadata,
        }) => format!(
            "Selected file: {name}\nPath: {}\nMetadata: {metadata}",
            path.display()
        ),
        Some(ContextChip::Clipboard { excerpt, truncated }) => format!(
            "Clipboard text{}: {excerpt}",
            if *truncated { " (truncated)" } else { "" }
        ),
        None => "No selected context.".to_owned(),
    };
    format!("{context}\n\n{}{}", catalog::prompt_block(), "\n")
        .lines()
        .chain(std::iter::once(text))
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Debug, Deserialize)]
struct CalendarEvent {
    title: String,
    start: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum AgentReply {
    Reader {
        title: String,
        detail: String,
        app_id: String,
    },
    Wallpaper {
        title: String,
        detail: String,
    },
    Calendar {
        title: String,
        detail: String,
        summary: String,
        when: String,
        #[serde(default)]
        events: Vec<CalendarEvent>,
    },
    OpenApp {
        title: String,
        detail: String,
        app_id: String,
    },
    FindFile {
        title: String,
        detail: String,
        query: String,
    },
    OpenSettings {
        title: String,
        detail: String,
        #[serde(default)]
        page: Option<String>,
    },
}

const SUPPORTED_KINDS: [&str; 6] = [
    "reader",
    "wallpaper",
    "calendar",
    "open_app",
    "find_file",
    "open_settings",
];

/// Parse an agent's reply into the one action it proposes.
///
/// Returns the parsed suggestion or a sentence safe to show in the UI. The
/// thread supplies the selected file path for reader and wallpaper actions.
pub fn parse_answer(answer: &str, thread: &Thread) -> Result<Suggestion, String> {
    let start = answer
        .find('{')
        .ok_or("The agent did not return a suggestion.")?;
    let end = answer
        .rfind('}')
        .ok_or("The agent did not return a suggestion.")?;
    let json = &answer[start..=end];
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| format!("Could not read the answer: {error}"))?;
    if let Some(kind) = value.get("kind").and_then(serde_json::Value::as_str)
        && !SUPPORTED_KINDS.contains(&kind)
    {
        return Err("The agent suggested an action Compass does not support.".to_owned());
    }
    let reply: AgentReply = serde_json::from_value(value)
        .map_err(|error| format!("Could not read the answer: {error}"))?;

    match reply {
        AgentReply::Reader {
            title,
            detail,
            app_id,
        } => {
            let app = catalog::find(&app_id)
                .ok_or_else(|| "The agent suggested an app Compass does not know.".to_owned())?;
            let path = file_context(thread).ok_or_else(|| "No file was selected.".to_owned())?;
            Ok(Suggestion {
                title,
                detail: format!("{} — {}", app.summary, detail),
                provenance: vec![app.provenance.to_owned(), format!("Id: {}", app.id)],
                kind: SuggestionKind::InstallAndOpen {
                    app_id: app.id.to_owned(),
                    path,
                },
            })
        }
        AgentReply::Wallpaper { title, detail } => {
            let path = file_context(thread).ok_or_else(|| "No image was selected.".to_owned())?;
            Ok(Suggestion {
                title,
                detail,
                provenance: vec!["Suggested by AI".to_owned()],
                kind: SuggestionKind::SetWallpaper { path },
            })
        }
        AgentReply::Calendar {
            title,
            detail,
            summary,
            when,
            events,
        } => {
            if !valid_ics_datetime(&when)
                || events.iter().any(|event| !valid_ics_datetime(&event.start))
            {
                return Err("The agent suggested an invalid date.".to_owned());
            }
            let file_name = "compass-itinerary.ics".to_owned();
            let ics = make_ics(&summary, &when, &events);
            Ok(Suggestion {
                title,
                detail,
                provenance: vec!["Suggested by AI".to_owned(), "From clipboard".to_owned()],
                kind: SuggestionKind::CreateCalendarEntry { file_name, ics },
            })
        }
        AgentReply::OpenApp {
            title,
            detail,
            app_id,
        } => Ok(Suggestion {
            title,
            detail,
            provenance: vec!["Suggested by AI".to_owned(), format!("Id: {}", app_id)],
            kind: SuggestionKind::OpenApp { app_id },
        }),
        AgentReply::FindFile {
            title,
            detail,
            query,
        } => Ok(Suggestion {
            title,
            detail,
            provenance: vec!["Suggested by AI".to_owned()],
            kind: SuggestionKind::FindFile { query },
        }),
        AgentReply::OpenSettings {
            title,
            detail,
            page,
        } => Ok(Suggestion {
            title,
            detail,
            provenance: vec!["Suggested by AI".to_owned()],
            kind: SuggestionKind::OpenSettings { page },
        }),
    }
}

fn file_context(thread: &Thread) -> Option<PathBuf> {
    thread
        .turns
        .iter()
        .rev()
        .find(|turn| turn.role == crate::Role::User)
        .and_then(|turn| turn.path.clone())
}

fn ics_escape(text: &str) -> String {
    text.replace('\r', "")
        .replace('\\', "\\\\")
        .replace(',', "\\,")
        .replace(';', "\\;")
        .replace('\n', "\\n")
}

/// An RFC 5545 DATE-TIME in UTC or floating form, nothing else.
fn valid_ics_datetime(value: &str) -> bool {
    let core = value.strip_suffix('Z').unwrap_or(value);
    core.len() == 15
        && core.as_bytes()[8] == b'T'
        && core
            .bytes()
            .enumerate()
            .all(|(index, byte)| index == 8 || byte.is_ascii_digit())
}

fn make_ics(summary: &str, when: &str, events: &[CalendarEvent]) -> String {
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "VERSION:2.0".to_owned(),
        "PRODID:-//Compass//AI//EN".to_owned(),
        "BEGIN:VEVENT".to_owned(),
        format!("UID:{}@compass", ThreadId::new().0),
        format!("DTSTAMP:{}", stamp()),
        format!("DTSTART:{}", ics_escape(when)),
        format!("SUMMARY:{}", ics_escape(summary)),
        "END:VEVENT".to_owned(),
    ];
    for event in events {
        lines.extend([
            "BEGIN:VEVENT".to_owned(),
            format!("UID:{}@compass", ThreadId::new().0),
            format!("DTSTAMP:{}", stamp()),
            format!("DTSTART:{}", ics_escape(&event.start)),
            format!("SUMMARY:{}", ics_escape(&event.title)),
            "END:VEVENT".to_owned(),
        ]);
    }
    lines.push("END:VCALENDAR".to_owned());
    lines.join("\r\n")
}

fn stamp() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        time / 3600,
        time % 3600 / 60,
        time % 60
    )
}

/// Days since the Unix epoch to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (year + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::{AgentReply, CalendarEvent, Thread, ThreadId, make_ics, parse_answer};
    use crate::{Role, Turn};

    fn thread_with_file() -> Thread {
        let mut thread = Thread::new("Reader");
        thread.turns.push(Turn::with_path(
            Role::User,
            "I need a reader",
            Some("/home/me/book.epub".into()),
        ));
        thread
    }

    #[test]
    fn reader_works_with_only_typed_text_in_the_turn() {
        let mut thread = Thread::new("Reader");
        thread.turns.push(Turn::with_path(
            Role::User,
            "I need a reader",
            Some("/tmp/book.epub".into()),
        ));
        let answer = "{\"kind\":\"reader\",\"title\":\"Readers for book.epub\",\"detail\":\"good fit\",\"app_id\":\"com.github.johnfactotum.Foliate\"}";
        let suggestion = parse_answer(answer, &thread).unwrap();
        let super::SuggestionKind::InstallAndOpen { path, .. } = suggestion.kind else {
            panic!("expected reader suggestion")
        };
        assert_eq!(path, std::path::PathBuf::from("/tmp/book.epub"));
    }

    #[test]
    fn parses_a_reader_suggestion() {
        let answer = "{\"kind\":\"reader\",\"title\":\"Readers for book.epub\",\"detail\":\"good fit\",\"app_id\":\"com.github.johnfactotum.Foliate\"}";
        let suggestion = parse_answer(answer, &thread_with_file()).unwrap();
        assert!(suggestion.title.contains("book.epub"));
        assert!(matches!(
            suggestion.kind,
            super::SuggestionKind::InstallAndOpen { .. }
        ));
    }

    #[test]
    fn refuses_an_unlisted_reader() {
        let answer =
            "{\"kind\":\"reader\",\"title\":\"x\",\"detail\":\"y\",\"app_id\":\"evil.app\"}";
        assert!(parse_answer(answer, &thread_with_file()).is_err());
    }

    #[test]
    fn parses_a_calendar_suggestion() {
        let answer = "{\"kind\":\"calendar\",\"title\":\"Trip plan\",\"detail\":\"3 stops\",\"summary\":\"Trip\",\"when\":\"20261205T090000Z\",\"events\":[{\"title\":\"Museum\",\"start\":\"20261205T110000Z\"}]}";
        let suggestion = parse_answer(answer, &thread_with_file()).unwrap();
        let super::SuggestionKind::CreateCalendarEntry { ics, .. } = suggestion.kind else {
            panic!("expected calendar entry")
        };
        assert!(ics.contains("SUMMARY:Trip"));
        assert!(ics.contains("SUMMARY:Museum"));
    }

    #[test]
    fn an_invalid_calendar_date_is_refused() {
        let answer = "{\"kind\":\"calendar\",\"title\":\"Trip\",\"detail\":\"x\",\"summary\":\"Trip\",\"when\":\"20261205T090000Z\\rSUMMARY:injected\",\"events\":[]}";
        assert!(parse_answer(answer, &thread_with_file()).is_err());
        let answer = "{\"kind\":\"calendar\",\"title\":\"Trip\",\"detail\":\"x\",\"summary\":\"Trip\",\"when\":\"20261205T090000Z\",\"events\":[{\"title\":\"x\",\"start\":\"tomorrow\"}]}";
        assert!(parse_answer(answer, &thread_with_file()).is_err());
    }

    #[test]
    fn ics_escapes_text() {
        let ics = make_ics(
            "A, B",
            "20261205T090000Z",
            &[CalendarEvent {
                title: "Shop; buy milk".to_owned(),
                start: "20261205T100000Z".to_owned(),
            }],
        );
        assert!(ics.contains("SUMMARY:A\\, B"));
        assert!(ics.contains("SUMMARY:Shop\\; buy milk"));
    }

    #[test]
    fn strips_carriage_returns_from_calendar_text() {
        let ics = make_ics("Trip\rSUMMARY:injected", "20261205T090000Z", &[]);
        assert!(
            ics.lines()
                .all(|line| !line.starts_with("SUMMARY:injected"))
        );
        assert!(ics.contains("SUMMARY:TripSUMMARY:injected"));
    }

    #[test]
    fn stamp_has_the_current_utc_shape() {
        let stamp = super::stamp();
        assert_eq!(stamp.len(), 16);
        assert!(stamp.ends_with('Z'));
        assert!(stamp.contains('T'));
    }

    #[test]
    fn reply_tag_is_snake_case() {
        let reply: AgentReply = serde_json::from_str(
            "{\"kind\":\"wallpaper\",\"title\":\"Set wallpaper\",\"detail\":\"fits\"}",
        )
        .unwrap();
        assert!(matches!(reply, AgentReply::Wallpaper { .. }));
    }

    #[test]
    fn the_three_general_tasks_parse_from_their_named_kinds() {
        let thread = Thread::new("AI conversation");
        let answer = "{\"kind\":\"open_app\",\"title\":\"Open Mail\",\"detail\":\"installed\",\"app_id\":\"org.example.Mail\"}";
        let suggestion = parse_answer(answer, &thread).unwrap();
        assert_eq!(
            suggestion.kind,
            super::SuggestionKind::OpenApp {
                app_id: "org.example.Mail".to_owned(),
            }
        );

        let answer = "{\"kind\":\"find_file\",\"title\":\"Find invoices\",\"detail\":\"ready\",\"query\":\"invoice 2026\"}";
        let suggestion = parse_answer(answer, &thread).unwrap();
        assert_eq!(
            suggestion.kind,
            super::SuggestionKind::FindFile {
                query: "invoice 2026".to_owned(),
            }
        );

        let answer = "{\"kind\":\"open_settings\",\"title\":\"Open settings\",\"detail\":\"ready\",\"page\":\"appearance\"}";
        let suggestion = parse_answer(answer, &thread).unwrap();
        assert_eq!(
            suggestion.kind,
            super::SuggestionKind::OpenSettings {
                page: Some("appearance".to_owned()),
            }
        );

        let answer =
            "{\"kind\":\"open_settings\",\"title\":\"Open settings\",\"detail\":\"ready\"}";
        let suggestion = parse_answer(answer, &thread).unwrap();
        assert_eq!(
            suggestion.kind,
            super::SuggestionKind::OpenSettings { page: None }
        );
    }

    #[test]
    fn an_unknown_kind_is_refused() {
        let thread = Thread::new("AI conversation");
        let answer = "{\"kind\":\"delete_everything\",\"title\":\"No\",\"detail\":\"no\"}";
        assert!(parse_answer(answer, &thread).is_err());
    }

    #[test]
    fn the_agent_cwd_is_private_and_not_in_temp_dir() {
        let cwd = super::default_agent_cwd().expect("private agent cwd");
        assert!(
            !cwd.starts_with(std::env::temp_dir()),
            "an agent must not load project config from a shared temp directory"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(std::fs::metadata(&cwd).unwrap().mode() & 0o077, 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_agent_cwd_refuses_a_directory_other_users_can_write_to() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = std::env::temp_dir().join(format!("compass-ai-cwd-{}", ThreadId::new().0));
        let ai = root.join("compass").join("ai");
        std::fs::create_dir_all(&ai).unwrap();
        std::fs::set_permissions(&ai, std::fs::Permissions::from_mode(0o777)).unwrap();
        let result = super::agent_cwd(&root);
        std::fs::remove_dir_all(root).unwrap();
        assert!(result.is_err(), "a writable ancestor must not be accepted");
    }
}
