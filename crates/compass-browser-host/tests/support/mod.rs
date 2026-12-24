//! A fake engine and a spawned host, shared by the integration tests.
//!
//! Messages are raw JSON rather than the crate's own types, so these tests hold
//! the wire contract a published WebExtension will depend on.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use compass_browser_host::{read_frame, write_frame};
use compass_ipc::{BrowserTab, Listener, Request, Response};
use serde_json::{Value, json};

/// How Chromium and Chrome both spawn the host: the caller's origin first.
pub const CHROMIUM_ARGS: &[&str] = &["chrome-extension://abcdefghijklmnop/"];

/// How Firefox spawns it: the manifest's path, then the add-on's id.
pub const FIREFOX_ARGS: &[&str] = &[
    "/home/u/.mozilla/native-messaging-hosts/org.tunaos.compass.browser.json",
    "tabs@tunaos.org",
];

const REPLY_DEADLINE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct State {
    browsers: BTreeMap<String, Vec<i64>>,
    focus: VecDeque<(String, i64)>,
}

/// An engine socket with the registry semantics of the real engine: a report
/// replaces that id's tabs, and an empty one removes the id.
pub struct FakeEngine {
    state: Arc<Mutex<State>>,
    socket: PathBuf,
    _runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
}

impl FakeEngine {
    pub fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("ipc.sock");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        let listener = runtime.block_on(Listener::bind(&socket)).unwrap();
        let served = Arc::clone(&state);
        runtime.spawn(listener.serve(move |request| answer(Arc::clone(&served), request)));
        Self {
            state,
            socket,
            _runtime: runtime,
            _dir: dir,
        }
    }

    /// The tab ids held for each browser id.
    pub fn browsers(&self) -> BTreeMap<String, Vec<i64>> {
        self.state.lock().unwrap().browsers.clone()
    }

    pub fn request_focus(&self, browser_id: &str, tab_id: i64) {
        let mut state = self.state.lock().unwrap();
        state.focus.push_back((browser_id.to_owned(), tab_id));
    }
}

async fn answer(state: Arc<Mutex<State>>, request: Request) -> Response {
    match request {
        Request::BrowserTabs { browser_id, tabs } => {
            let ids = tabs.iter().map(|tab: &BrowserTab| tab.id).collect();
            let browsers = &mut state.lock().unwrap().browsers;
            if tabs.is_empty() {
                browsers.remove(&browser_id);
            } else {
                browsers.insert(browser_id, ids);
            }
            Response::Ack
        }
        Request::BrowserFocusWait { browser_id } => {
            let tab_id = {
                let focus = &mut state.lock().unwrap().focus;
                let index = focus.iter().position(|(id, _)| *id == browser_id);
                index
                    .and_then(|index| focus.remove(index))
                    .map(|(_, tab)| tab)
            };
            if tab_id.is_none() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Response::BrowserFocus { tab_id }
        }
        other => panic!("a browser host has no business sending {other:?}"),
    }
}

/// The real binary, spawned as a browser spawns it.
pub struct Host {
    child: Child,
    stdin: ChildStdin,
    frames: Receiver<Value>,
}

impl Host {
    pub fn spawn(engine: &FakeEngine, args: &[&str]) -> Self {
        let mut child = command(engine.socket.as_os_str(), args)
            .spawn()
            .expect("spawn the native host");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (sender, frames) = channel();
        // Reading on a thread lets a missing frame fail a test, not hang it.
        std::thread::spawn(move || {
            while let Ok(bytes) = read_frame(&mut stdout) {
                let frame = serde_json::from_slice(&bytes).expect("a frame is JSON");
                if sender.send(frame).is_err() {
                    return;
                }
            }
        });
        Self {
            child,
            stdin,
            frames,
        }
    }

    pub fn next_frame(&self) -> Value {
        self.frames
            .recv_timeout(REPLY_DEADLINE)
            .expect("the host sent a frame")
    }

    pub fn ask(&mut self, request: &Value) -> Value {
        write_frame(&mut self.stdin, &serde_json::to_vec(request).unwrap()).unwrap();
        self.next_frame()
    }

    /// Completes the handshake and returns the id the host gave this browser.
    pub fn connect(&mut self) -> String {
        let reply = self.ask(&json!({"type": "connect", "version": 2}));
        assert_eq!(reply["type"], "connected", "{reply}");
        assert_eq!(reply["version"], 2);
        reply["browserId"].as_str().expect("an id").to_owned()
    }

    /// Reports `tabs`, naming `browser_id` in the message when there is one.
    pub fn report(&mut self, browser_id: Option<&str>, tabs: &[i64]) -> Value {
        let tabs: Vec<Value> = tabs
            .iter()
            .map(|id| json!({"id": id, "title": null, "url": "https://example.com", "active": false}))
            .collect();
        let mut request = json!({"type": "tabsChanged", "tabs": tabs});
        if let Some(browser_id) = browser_id {
            request["browserId"] = browser_id.into();
        }
        self.ask(&request)
    }

    /// Closes the pipe, as a browser that is quitting does, and waits for the
    /// host to exit cleanly.
    pub fn close(self) {
        let Self {
            mut child, stdin, ..
        } = self;
        drop(stdin);
        assert!(child.wait().unwrap().success());
    }
}

/// The host's command line with its pipes attached.
pub fn command(socket: &OsStr, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_compass-browser-host"));
    command
        .args(args)
        .env("COMPASS_SOCKET", socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    command
}
