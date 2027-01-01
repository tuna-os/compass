//! A second socket for the launcher app built on Switchblade.
//!
//! That app is written in Blood, so it cannot speak the engine's postcard
//! protocol. Here one connection carries one request and one answer, each a
//! line of JSON. It runs the same handlers as the engine socket; what it adds
//! is turning an extension's view into the few fields the app draws.

use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use compass_extension_api::View;
use compass_ipc::{ErrorKind, Request, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::RwLock;

use super::app_screens::{self, Entered};
use super::{EngineState, extensions, handle};

/// The socket's file name, beside the engine socket.
pub(super) const FILE_NAME: &str = "app.sock";

/// The longest request read: a form's values are the largest thing sent.
const MAX_REQUEST: u64 = 1024 * 1024;

/// The most history entries looked through, and the most text sent, at once.
const CLIP_LIMIT: u32 = 200;
const CLIP_BYTES: usize = 1024 * 1024;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Ask {
    /// The command pack the app lists the engine's commands from.
    Pack,
    /// Run a command by its id, with the arguments entered if it asked for them.
    Run {
        id: String,
        #[serde(default)]
        values: Option<Vec<Entered>>,
    },
    /// Keep the preferences entered for a command, then run it.
    Preferences { id: String, values: Vec<Entered> },
    /// Run a form's handler with what is in its fields.
    Submit {
        session: u64,
        handler: String,
        #[serde(default)]
        values: Vec<Entered>,
    },
    /// The view now, if it is newer than `after`. Answered at once.
    View {
        session: u64,
        #[serde(default)]
        after: u64,
    },
    /// The search text changed, for an extension that filters its own list.
    Search {
        session: u64,
        handler: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        count: u64,
    },
    /// Run one of the view's callbacks.
    Event {
        session: u64,
        handler: String,
        #[serde(default)]
        args: Vec<Value>,
    },
    /// Answer the confirmation the extension is waiting on.
    Alert { session: u64, confirmed: bool },
    /// Go back one view.
    Pop { session: u64 },
    /// End the command.
    Close { session: u64 },
    /// The open windows, for the app's switcher.
    Windows,
    /// Switch to a window, or close it.
    Switch {
        window: u32,
        #[serde(default)]
        close: bool,
    },
    /// The text copied since `after` (Unix milliseconds), for the app's history.
    Clips {
        #[serde(default)]
        after: i64,
    },
    /// Drop the kept copies of `text`, which the app's history deleted.
    ClipForget { text: String },
    /// Drop the kept history, which the app cleared.
    ClipsClear,
    /// Paste `text` into the window that takes focus when the app hides.
    Paste { text: String },
}

/// Serves `path` until the engine stops. A failure costs the app its
/// extension screens, never the engine socket.
pub(super) async fn run(state: Arc<RwLock<EngineState>>, path: PathBuf) {
    if let Err(err) = serve(&state, &path).await {
        tracing::warn!(error = %err, path = %path.display(), "the app socket is unavailable");
    }
}

async fn serve(state: &Arc<RwLock<EngineState>>, path: &Path) -> std::io::Result<()> {
    // The engine socket beside it is bound, so no other engine owns this one:
    // what is left at the path is from a run that ended.
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    let owner = std::fs::metadata(path)?.uid();
    loop {
        let (stream, _) = listener.accept().await?;
        if stream.peer_cred()?.uid() != owner {
            continue;
        }
        let state = Arc::clone(state);
        tokio::spawn(async move {
            if let Err(err) = answer(&state, stream).await {
                tracing::debug!(error = %err, "an app request was not answered");
            }
        });
    }
}

async fn answer(state: &Arc<RwLock<EngineState>>, stream: UnixStream) -> std::io::Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut line = String::new();
    BufReader::new(reader.take(MAX_REQUEST))
        .read_line(&mut line)
        .await?;
    let reply = match serde_json::from_str::<Ask>(&line) {
        Ok(ask) => reply_to(state, ask).await,
        Err(err) => json!({ "error": format!("not a request: {err}") }),
    };
    let mut bytes = reply.to_string().into_bytes();
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.shutdown().await
}

async fn reply_to(state: &Arc<RwLock<EngineState>>, ask: Ask) -> Value {
    let request = match ask {
        Ask::Pack => return pack_reply(handle(state, Request::ListCommands).await),
        Ask::Run { id, values } => return run_reply(run_command(state, id, values).await),
        Ask::Preferences { id, values } => {
            return run_reply(save_preferences(state, id, &values).await);
        }
        Ask::Submit {
            session,
            handler,
            values,
        } => match current_form(state, session).await {
            Some(form) => Request::ExtensionEvent {
                session,
                handler,
                args_json: json!([app_screens::form_values(&form, &values)]).to_string(),
            },
            None => return json!({ "error": "That form is no longer on screen" }),
        },
        Ask::View { session, after } => {
            let held = Duration::ZERO;
            let response = extensions::extension_view_within(state, session, after, held).await;
            return view_reply(response, after);
        }
        Ask::Event {
            session,
            handler,
            args,
        } => Request::ExtensionEvent {
            session,
            handler,
            args_json: Value::Array(args).to_string(),
        },
        Ask::Search {
            session,
            handler,
            text,
            count,
        } => Request::ExtensionEvent {
            session,
            handler,
            // The text and how many times it has changed, as the window sends.
            args_json: json!([text, count]).to_string(),
        },
        Ask::Alert { session, confirmed } => Request::ExtensionAlertAnswer { session, confirmed },
        Ask::Pop { session } => Request::ExtensionPop { session },
        Ask::Close { session } => Request::CloseExtension { session },
        Ask::Windows => return windows_reply(handle(state, Request::ListWindows).await),
        Ask::Switch {
            window: id,
            close: false,
        } => Request::ActivateWindow { id },
        Ask::Switch {
            window: id,
            close: true,
        } => Request::CloseWindow { id },
        Ask::Clips { after } => return clips(state, after).await,
        Ask::ClipForget { text } => return forget_clip(state, &text).await,
        Ask::ClipsClear => Request::ClipboardRemoveAll,
        // GNOME lets no app press keys in another's window; the Shell extension does it.
        Ask::Paste { text } => {
            let content = compass_shell::ClipboardContent::text(text);
            return plain_reply(crate::paste::paste(state, content, "Pasting").await);
        }
    };
    plain_reply(handle(state, request).await)
}

/// The windows the switcher offers: every one but the app's own.
fn windows_reply(response: Response) -> Value {
    let Response::Windows { windows } = response else {
        return plain_reply(response);
    };
    let rows: Vec<Value> = windows
        .iter()
        .filter(|window| !window.wm_class.eq_ignore_ascii_case(compass_ui::APP_ID))
        .map(|window| {
            json!({
                "window": window.id,
                "title": window.title,
                "app": window.app_name.as_deref().unwrap_or(&window.wm_class),
                "bundle": window.wm_class,
                "pid": window.pid.unwrap_or(0),
                "focused": window.focused,
            })
        })
        .collect();
    json!({ "windows": rows })
}

/// The newest history entries, as the engine lists them.
async fn history(state: &Arc<RwLock<EngineState>>) -> Response {
    let request = Request::ClipboardHistory {
        query: String::new(),
        limit: CLIP_LIMIT,
    };
    handle(state, request).await
}

/// The text of one history entry, or `None` for anything that is not plain text.
async fn clip_text(state: &Arc<RwLock<EngineState>>, id: String) -> Option<String> {
    let response = handle(state, Request::ClipboardContent { id }).await;
    let Response::ClipboardContent { mime_type, data } = response else {
        return None;
    };
    if mime_type.starts_with("text/html") {
        return None;
    }
    String::from_utf8(data).ok()
}

fn holds_text(kind: compass_ipc::ClipboardKind) -> bool {
    matches!(
        kind,
        compass_ipc::ClipboardKind::Text | compass_ipc::ClipboardKind::Link
    )
}

/// The text and links copied after `after`, oldest first, and the time to ask
/// after next.
async fn clips(state: &Arc<RwLock<EngineState>>, after: i64) -> Value {
    let mut entries = match history(state).await {
        Response::ClipboardHistory { entries } => entries,
        other => return plain_reply(other),
    };
    let latest = entries
        .iter()
        .fold(after, |latest, entry| latest.max(entry.updated_at));
    entries.retain(|entry| entry.updated_at > after && holds_text(entry.kind));
    // Newest first, so the size limit drops the oldest.
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.updated_at));
    let mut clips = Vec::new();
    let mut size = 0;
    for entry in entries {
        let Some(text) = clip_text(state, entry.id).await else {
            continue;
        };
        if size + text.len() > CLIP_BYTES {
            break;
        }
        size += text.len();
        clips.push(json!({ "text": text, "at": entry.updated_at }));
    }
    clips.reverse();
    json!({ "clips": clips, "latest": latest })
}

async fn forget_clip(state: &Arc<RwLock<EngineState>>, text: &str) -> Value {
    let entries = match history(state).await {
        Response::ClipboardHistory { entries } => entries,
        other => return plain_reply(other),
    };
    for entry in entries.into_iter().filter(|entry| holds_text(entry.kind)) {
        if clip_text(state, entry.id.clone()).await.as_deref() == Some(text) {
            let response = handle(state, Request::ClipboardRemove { id: entry.id }).await;
            if !matches!(response, Response::Ack) {
                return plain_reply(response);
            }
        }
    }
    json!({ "done": true })
}

async fn run_command(
    state: &Arc<RwLock<EngineState>>,
    id: String,
    values: Option<Vec<Entered>>,
) -> Response {
    let first = Request::RunExtensionCommand {
        id: id.clone(),
        arguments_json: None,
    };
    let response = handle(state, first).await;
    match (response, values) {
        (Response::ExtensionNeedsArguments { fields, .. }, Some(values)) => {
            let arguments = Value::Object(app_screens::prompt_values(&fields, &values));
            let again = Request::RunExtensionCommand {
                id,
                arguments_json: Some(arguments.to_string()),
            };
            handle(state, again).await
        }
        (response, _) => response,
    }
}

async fn save_preferences(
    state: &Arc<RwLock<EngineState>>,
    id: String,
    values: &[Entered],
) -> Response {
    // Asked again for the fields: what each is decides how its value is kept.
    let response = run_command(state, id.clone(), None).await;
    let Response::ExtensionNeedsPreferences { fields, .. } = response else {
        return response;
    };
    let kept = Value::Object(app_screens::prompt_values(&fields, values));
    let save = Request::SetExtensionPreferences {
        id: id.clone(),
        values_json: kept.to_string(),
    };
    match handle(state, save).await {
        Response::Ack => run_command(state, id, None).await,
        refused => refused,
    }
}

async fn current_form(
    state: &Arc<RwLock<EngineState>>,
    session: u64,
) -> Option<compass_extension_api::view::FormView> {
    let now = extensions::extension_view_within(state, session, 0, Duration::ZERO).await;
    let Response::ExtensionView {
        view_json: Some(view),
        ..
    } = now
    else {
        return None;
    };
    match serde_json::from_str::<View>(&view) {
        Ok(View::Form(form)) => Some(form),
        _ => None,
    }
}

fn pack_reply(response: Response) -> Value {
    let Response::Commands { commands } = response else {
        return plain_reply(response);
    };
    match std::env::current_exe() {
        // Each entry runs this program, so the app needs no `PATH` for them.
        Ok(program) => {
            let program = program.to_string_lossy();
            json!({ "pack": crate::switchblade_pack::render(&commands, &program) })
        }
        Err(err) => json!({ "error": format!("the engine cannot name itself: {err}") }),
    }
}

/// The answer to running a command.
fn run_reply(response: Response) -> Value {
    match response {
        Response::ExtensionNeedsPreferences { title, fields } => json!({
            "needs": "preferences",
            "view": app_screens::prompt_screen(&title, &fields),
        }),
        Response::ExtensionNeedsArguments { title, fields } => json!({
            "needs": "arguments",
            "view": app_screens::prompt_screen(&title, &fields),
        }),
        // Not an extension command: the app launches it the ordinary way.
        Response::Error(err) if err.kind == ErrorKind::BadRequest => {
            json!({ "fallback": true, "error": err.message })
        }
        other => plain_reply(other),
    }
}

/// The answer to everything but a run or a view.
fn plain_reply(response: Response) -> Value {
    match response {
        Response::ExtensionStarted { session } => json!({ "session": session }),
        Response::Ack => json!({ "done": true }),
        Response::Error(err) => json!({ "error": err.message }),
        _ => json!({ "error": "The engine gave an answer this app does not know" }),
    }
}

fn view_reply(response: Response, after: u64) -> Value {
    match response {
        Response::ExtensionView {
            version,
            view_json,
            problem,
            ended,
            depth,
            alert,
            toast,
        } => json!({
            "version": version,
            "view": view_json.filter(|_| version > after).map(|view| app_screens::screen(&view)),
            "problem": problem,
            "ended": ended,
            "depth": depth,
            "alert": alert.map(|alert| json!({
                "title": alert.title,
                "message": alert.message,
                "confirm": alert.confirm_text,
                "cancel": alert.cancel_text,
            })),
            "toast": toast.map(|toast| json!({
                "title": toast.title,
                "message": toast.message,
            })),
        }),
        Response::Error(err) => json!({ "error": err.message, "ended": true }),
        _ => json!({ "error": "The engine gave an answer this app does not know" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switcher_and_history_requests_are_read() {
        let ask = |line: &str| serde_json::from_str::<Ask>(line).expect("a request");
        assert_eq!(ask(r#"{"op":"windows","id":""}"#), Ask::Windows);
        assert_eq!(
            ask(r#"{"op":"switch","window":7,"close":true}"#),
            Ask::Switch {
                window: 7,
                close: true
            }
        );
        assert_eq!(ask(r#"{"op":"clips","after":5}"#), Ask::Clips { after: 5 });
        assert_eq!(
            ask(r#"{"op":"clip_forget","text":"x"}"#),
            Ask::ClipForget { text: "x".into() }
        );
        assert_eq!(ask(r#"{"op":"clips_clear"}"#), Ask::ClipsClear);
        assert_eq!(
            ask(r#"{"op":"paste","text":"x"}"#),
            Ask::Paste { text: "x".into() }
        );
    }

    #[test]
    fn the_switcher_leaves_out_the_app_itself() {
        let window = |id, wm_class: &str| compass_ipc::WindowInfo {
            id,
            title: "t".into(),
            wm_class: wm_class.into(),
            app_name: None,
            app_icon: None,
            pid: None,
            workspace: None,
            focused: false,
            can_close: true,
        };
        let reply = windows_reply(Response::Windows {
            windows: vec![window(1, compass_ui::APP_ID), window(2, "firefox")],
        });
        assert_eq!(reply["windows"].as_array().map(Vec::len), Some(1));
        assert_eq!(reply["windows"][0]["window"], 2);
        assert_eq!(reply["windows"][0]["app"], "firefox");
    }

    #[test]
    fn a_view_no_newer_than_the_app_has_is_not_sent_again() {
        let response = Response::ExtensionView {
            version: 3,
            view_json: Some("{}".into()),
            problem: None,
            ended: false,
            depth: 1,
            alert: None,
            toast: None,
        };
        let reply = view_reply(response, 3);
        assert_eq!(reply["version"], 3);
        assert_eq!(reply["view"], Value::Null);
    }

    #[test]
    fn requests_are_read_from_json() {
        let ask: Ask = serde_json::from_str(r#"{"op":"view","session":4}"#).unwrap();
        assert_eq!(
            ask,
            Ask::View {
                session: 4,
                after: 0
            }
        );
    }
}
