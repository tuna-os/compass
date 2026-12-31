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
use compass_extension_api::action::{ActionItem, ActionPanel, ActionStyle, KeyModifier, Shortcut};
use compass_extension_api::view::{ListItem, ListView};
use compass_ipc::{ErrorKind, Request, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::RwLock;

use super::{EngineState, extensions, handle};

/// The socket's file name, beside the engine socket.
pub(super) const FILE_NAME: &str = "app.sock";

/// The longest request read: a form's values are the largest thing sent.
const MAX_REQUEST: u64 = 1024 * 1024;

#[derive(Debug, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Ask {
    /// Run a command by its id.
    Run { id: String },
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
        Ask::Run { id } => Request::RunExtensionCommand {
            id,
            arguments_json: None,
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
    };
    plain_reply(handle(state, request).await)
}

/// The answer to everything but a view.
fn plain_reply(response: Response) -> Value {
    match response {
        Response::ExtensionStarted { session } => json!({ "session": session }),
        Response::Ack => json!({ "done": true }),
        // Not an extension command: the app launches it the ordinary way.
        Response::Error(err) if err.kind == ErrorKind::BadRequest => {
            json!({ "fallback": true, "error": err.message })
        }
        Response::Error(err) => json!({ "error": err.message }),
        Response::ExtensionNeedsArguments { .. } => json!({
            "error": "This command asks for arguments, which this app cannot show yet"
        }),
        Response::ExtensionNeedsPreferences { .. } => json!({
            "error": "This command needs settings first, which this app cannot show yet"
        }),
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
            "view": view_json.filter(|_| version > after).map(|view| screen(&view)),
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

/// An extension's view, as the fields the app draws.
fn screen(view_json: &str) -> Value {
    let kind = match serde_json::from_str::<View>(view_json) {
        Ok(View::List(list)) => return list_screen(&list),
        Ok(View::Grid(_)) => "grid",
        Ok(View::Detail(_)) => "detail",
        Ok(View::Form(_)) => "form",
        Err(err) => {
            tracing::warn!(error = %err, "an extension view could not be read");
            "unreadable"
        }
    };
    json!({ "kind": "unsupported", "name": kind })
}

fn list_screen(list: &ListView) -> Value {
    let sections: Vec<Value> = list
        .sections
        .iter()
        .enumerate()
        .map(|(number, section)| {
            let items: Vec<Value> = section
                .items
                .iter()
                .enumerate()
                .map(|(row, item)| list_item(item, number, row))
                .collect();
            json!({
                "title": section.title.as_deref().unwrap_or_default(),
                "items": items,
            })
        })
        .collect();
    // With no change handler there is nobody to ask, so the app filters.
    let on_search = list
        .search
        .on_change
        .as_ref()
        .filter(|_| !list.search.host_filtering);
    json!({
        "kind": "list",
        "title": list.navigation_title.as_deref().unwrap_or_default(),
        "placeholder": list.search.placeholder.as_deref().unwrap_or_default(),
        "loading": list.is_loading,
        "on_search": on_search.map(|handler| handler.as_str()),
        "show_detail": list.show_detail,
        "empty": list.empty_state.as_ref().map(|empty| json!({
            "title": empty.title,
            "message": empty.description.as_deref().unwrap_or_default(),
        })),
        "sections": sections,
        "actions": actions(list.actions.as_ref()),
    })
}

fn list_item(item: &ListItem, section: usize, row: usize) -> Value {
    let accessory: Vec<&str> = item
        .accessories
        .iter()
        .filter_map(|accessory| accessory.text.as_deref().or(accessory.tag.as_deref()))
        .collect();
    let detail = item
        .detail
        .as_ref()
        .and_then(|detail| detail.markdown.as_deref());
    json!({
        // The extension's own key keeps the selection across renders.
        "id": item.key.clone().unwrap_or_else(|| format!("{section}:{row}")),
        "title": item.title,
        "subtitle": item.subtitle.as_deref().unwrap_or_default(),
        "accessory": accessory.join("  "),
        "keywords": item.keywords,
        "detail": detail.unwrap_or_default(),
        "actions": actions(item.actions.as_ref()),
    })
}

/// A panel as one flat list; a submenu's entries carry its title.
fn actions(panel: Option<&ActionPanel>) -> Vec<Value> {
    let mut found = Vec::new();
    for section in panel.iter().flat_map(|panel| &panel.sections) {
        push_actions(&section.items, "", &mut found);
    }
    found
}

fn push_actions(items: &[ActionItem], prefix: &str, found: &mut Vec<Value>) {
    for item in items {
        match item {
            ActionItem::Action(action) => found.push(json!({
                // The handler is what running the action sends back.
                "id": action.handler.as_str(),
                "title": format!("{prefix}{}", action.title),
                "shortcut": action.shortcut.as_ref().map(shortcut).unwrap_or_default(),
                "destructive": action.style == ActionStyle::Destructive,
            })),
            ActionItem::Submenu(menu) => {
                let prefix = format!("{prefix}{} › ", menu.title);
                push_actions(&menu.items, &prefix, found);
            }
        }
    }
}

/// A shortcut as the app writes one, such as `primary+shift+c`.
fn shortcut(shortcut: &Shortcut) -> String {
    let mut parts: Vec<&str> = shortcut
        .modifiers
        .iter()
        .map(|modifier| match modifier {
            KeyModifier::Cmd => "primary",
            KeyModifier::Ctrl => "ctrl",
            KeyModifier::Alt => "alt",
            KeyModifier::Shift => "shift",
            KeyModifier::Meta => "super",
        })
        .collect();
    parts.push(shortcut.key.as_str());
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use compass_extension_api::action::{Action, ActionSection};
    use compass_extension_api::view::{ListItem, ListSection};

    use super::*;

    fn list_with(item: ListItem) -> View {
        View::List(ListView {
            sections: vec![ListSection {
                items: vec![item],
                ..ListSection::default()
            }],
            ..ListView::default()
        })
    }

    #[test]
    fn a_list_keeps_its_rows_and_actions() {
        let panel = ActionPanel {
            sections: vec![ActionSection {
                items: vec![ActionItem::Action(
                    Action::new("Act", "h1")
                        .with_shortcut(Shortcut::new([KeyModifier::Cmd], "return")),
                )],
                ..ActionSection::default()
            }],
            ..ActionPanel::default()
        };
        let item = ListItem::new("hello").with_key("h").with_actions(panel);
        let json = serde_json::to_string(&list_with(item)).unwrap();

        let screen = screen(&json);

        assert_eq!(screen["kind"], "list");
        let row = &screen["sections"][0]["items"][0];
        assert_eq!(row["id"], "h");
        assert_eq!(row["title"], "hello");
        assert_eq!(row["actions"][0]["id"], "h1");
        assert_eq!(row["actions"][0]["title"], "Act");
        assert_eq!(row["actions"][0]["shortcut"], "primary+return");
    }

    #[test]
    fn a_row_without_a_key_is_named_by_its_place() {
        let json = serde_json::to_string(&list_with(ListItem::new("hello"))).unwrap();
        assert_eq!(screen(&json)["sections"][0]["items"][0]["id"], "0:0");
    }

    #[test]
    fn what_cannot_be_read_is_said_to_be_unsupported() {
        assert_eq!(screen("{}")["kind"], "unsupported");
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
