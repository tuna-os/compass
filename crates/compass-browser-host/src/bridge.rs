//! The production relay: native messages on stdio, Compass IPC on the socket.
//!
//! A native host is not an extension worker, so it may read the session's
//! socket path directly. `$COMPASS_SOCKET` overrides the usual
//! `$XDG_RUNTIME_DIR/compass/ipc.sock`, which is how tests and nested sessions
//! address a non-default engine.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;

use compass_ipc::{BrowserTab, Client, Request, Response, SocketPath};

use crate::protocol::Tab;

/// A host's connections to the engine, driven by a small current-thread runtime.
///
/// The clients are created on first use and replaced after a transport error,
/// so a browser started before Compass — or an engine restart — does not need
/// the browser to be restarted too. Tab reports and the long focus poll use
/// separate connections; the poll holds its connection for up to its budget,
/// and a `std::sync::Mutex` does not hand over fairly.
pub struct IpcBridge {
    runtime: tokio::runtime::Runtime,
    clients: Mutex<Option<(Client, Client)>>,
    path: PathBuf,
    browser_id: String,
    /// Browsers that have reported tabs through this host.
    reported: Mutex<HashSet<String>>,
}

impl IpcBridge {
    /// Builds a bridge without requiring the engine to be up yet.
    ///
    /// # Errors
    ///
    /// A sentence when no async runtime can be made.
    pub fn new(browser_id: String) -> Result<Self, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| format!("could not start the host's runtime: {error}"))?;
        let path = std::env::var_os("COMPASS_SOCKET")
            .map(PathBuf::from)
            .unwrap_or_else(|| SocketPath::from_env().into_path_buf());
        Ok(Self {
            runtime,
            clients: Mutex::new(None),
            path,
            browser_id,
            reported: Mutex::new(HashSet::new()),
        })
    }

    fn connect_pair(&self) -> Result<(Client, Client), String> {
        let tabs = self
            .runtime
            .block_on(Client::connect(&self.path))
            .map_err(|error| {
                format!(
                    "could not reach Compass at {}: {error}",
                    self.path.display()
                )
            })?;
        let focus = self
            .runtime
            .block_on(Client::connect(&self.path))
            .map_err(|error| {
                format!(
                    "could not reach Compass at {}: {error}",
                    self.path.display()
                )
            })?;
        Ok((tabs, focus))
    }

    /// Returns the current pair, connecting if this is the first use.
    fn ensure(&self) -> Result<(), String> {
        let mut clients = self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if clients.is_none() {
            *clients = Some(self.connect_pair()?);
        }
        Ok(())
    }

    /// Drops dead connections so the next use reconnects.
    fn reset(&self) {
        *self
            .clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Reports the browser's tab list to the engine. An empty list means the
    /// browser disconnected; other extensions then see no tabs and no access.
    ///
    /// # Errors
    ///
    /// A sentence from the engine or the transport after one reconnect retry.
    pub fn push_tabs(&self, browser_id: &str, tabs: Vec<Tab>) -> Result<(), String> {
        let empty = tabs.is_empty();
        let payload: Vec<BrowserTab> = tabs
            .into_iter()
            .map(|tab| BrowserTab {
                id: tab.id,
                title: tab.title,
                url: tab.url,
                active: tab.active,
            })
            .collect();
        let id = if browser_id.trim().is_empty() {
            self.browser_id.clone()
        } else {
            browser_id.to_owned()
        };
        if !empty {
            self.reported
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(id.clone());
        }
        let request = Request::BrowserTabs {
            browser_id: id,
            tabs: payload,
        };
        for attempt in 0..2 {
            self.ensure()?;
            let outcome = {
                let mut clients = self
                    .clients
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match clients.as_mut() {
                    Some((tabs_client, _)) => {
                        self.runtime.block_on(tabs_client.request(request.clone()))
                    }
                    None => return Err("Compass connection closed".to_owned()),
                }
            };
            match outcome {
                Ok(Response::Ack) => return Ok(()),
                Ok(Response::Error(error)) => return Err(error.message),
                Ok(other) => return Err(format!("unexpected answer from Compass: {other:?}")),
                Err(_) if attempt == 0 => self.reset(),
                Err(error) => return Err(format!("Compass did not answer: {error}")),
            }
        }
        unreachable!("the loop returns on the second attempt")
    }

    /// Reports a disconnect for every browser that used this host, without
    /// clearing another browser's tabs.
    pub fn disconnect_all(&self) {
        let ids = self.reported_ids();
        for id in ids {
            let _ = self.push_tabs(&id, Vec::new());
        }
    }

    /// The browser ids that have reported tabs, for polling focus requests.
    #[must_use]
    pub fn reported_ids(&self) -> Vec<String> {
        self.reported
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .cloned()
            .collect()
    }

    /// Waits briefly for one focus request aimed at `browser_id`.
    ///
    /// A transport error is returned rather than reported as "nothing yet":
    /// the caller must back off or stop, or it will spin at full CPU when
    /// Compass has gone away. One reconnect is attempted before giving up.
    ///
    /// # Errors
    ///
    /// A sentence when the engine does not answer or answers unexpectedly.
    pub fn focus_wait(&self, browser_id: &str) -> Result<Option<i64>, String> {
        let request = Request::BrowserFocusWait {
            browser_id: browser_id.to_owned(),
        };
        for attempt in 0..2 {
            self.ensure()?;
            let outcome = {
                let mut clients = self
                    .clients
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                // The engine answers an empty poll after its own FOCUS_WAIT;
                // cancelling here would leave an unmatched reply on this
                // connection, so wait for it rather than imposing a shorter one.
                match clients.as_mut() {
                    Some((_, focus_client)) => {
                        self.runtime.block_on(focus_client.request(request.clone()))
                    }
                    None => return Err("Compass connection closed".to_owned()),
                }
            };
            match outcome {
                Ok(Response::BrowserFocus { tab_id }) => return Ok(tab_id),
                Ok(Response::Error(error)) => return Err(error.message),
                Ok(other) => return Err(format!("unexpected answer from Compass: {other:?}")),
                Err(_) if attempt == 0 => self.reset(),
                Err(error) => return Err(format!("Compass did not answer: {error}")),
            }
        }
        unreachable!("the loop returns on the second attempt")
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use compass_ipc::{ErrorKind, Listener, ProtocolError};

    use super::*;

    type Seen = Arc<Mutex<Vec<Request>>>;

    const DEFAULT_ID: &str = "org.example.default";

    /// A stand-in engine on its own thread and runtime, so the bridge's own
    /// `block_on` never shares a reactor with it. Stopping it drops every
    /// connection, which is what an engine restart looks like to the host.
    struct FakeEngine {
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeEngine {
        fn start(path: &Path, seen: &Seen, answer: fn(&Request) -> Response) -> Self {
            let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let path = path.to_path_buf();
            let seen = Arc::clone(seen);
            let thread = std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async move {
                    let listener = Listener::bind(&path).await.unwrap();
                    ready_tx.send(()).unwrap();
                    let _ = listener
                        .serve_with_shutdown(
                            move |request| {
                                let seen = Arc::clone(&seen);
                                async move {
                                    let response = answer(&request);
                                    seen.lock().unwrap().push(request);
                                    response
                                }
                            },
                            async {
                                let _ = stopped.await;
                            },
                        )
                        .await;
                });
            });
            ready_rx.recv().unwrap();
            Self {
                stop: Some(stop),
                thread: Some(thread),
            }
        }
    }

    impl Drop for FakeEngine {
        fn drop(&mut self) {
            if let Some(stop) = self.stop.take() {
                let _ = stop.send(());
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn acknowledge(request: &Request) -> Response {
        match request {
            Request::BrowserFocusWait { browser_id } if browser_id == "firefox" => {
                Response::BrowserFocus { tab_id: Some(7) }
            }
            Request::BrowserFocusWait { .. } => Response::BrowserFocus { tab_id: None },
            _ => Response::Ack,
        }
    }

    fn refuse(_: &Request) -> Response {
        Response::Error(ProtocolError::new(ErrorKind::Internal, "engine said no"))
    }

    fn mismatched(request: &Request) -> Response {
        match request {
            Request::BrowserTabs { .. } => Response::BrowserFocus { tab_id: None },
            _ => Response::Ack,
        }
    }

    fn bridge_to(path: &Path) -> IpcBridge {
        let mut bridge = IpcBridge::new(DEFAULT_ID.to_owned()).unwrap();
        bridge.path = path.to_path_buf();
        bridge
    }

    fn tab(id: i64) -> Tab {
        Tab {
            id,
            title: Some(format!("tab {id}")),
            url: format!("https://example.test/{id}"),
            active: id == 1,
        }
    }

    fn seen() -> Seen {
        Arc::new(Mutex::new(Vec::new()))
    }

    #[test]
    fn push_tabs_relays_the_browsers_tabs_to_the_engine() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let log = seen();
        let _engine = FakeEngine::start(&socket, &log, acknowledge);
        let bridge = bridge_to(&socket);

        bridge.push_tabs("firefox", vec![tab(1), tab(2)]).unwrap();

        assert_eq!(
            *log.lock().unwrap(),
            vec![Request::BrowserTabs {
                browser_id: "firefox".to_owned(),
                tabs: vec![
                    BrowserTab {
                        id: 1,
                        title: Some("tab 1".to_owned()),
                        url: "https://example.test/1".to_owned(),
                        active: true,
                    },
                    BrowserTab {
                        id: 2,
                        title: Some("tab 2".to_owned()),
                        url: "https://example.test/2".to_owned(),
                        active: false,
                    },
                ],
            }]
        );
        assert_eq!(bridge.reported_ids(), vec!["firefox".to_owned()]);
    }

    #[test]
    fn a_blank_browser_id_falls_back_to_the_hosts_own() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let log = seen();
        let _engine = FakeEngine::start(&socket, &log, acknowledge);
        let bridge = bridge_to(&socket);

        bridge.push_tabs("  ", vec![tab(1)]).unwrap();

        assert!(matches!(
            log.lock().unwrap().as_slice(),
            [Request::BrowserTabs { browser_id, .. }] if browser_id == DEFAULT_ID
        ));
        assert_eq!(bridge.reported_ids(), vec![DEFAULT_ID.to_owned()]);
    }

    #[test]
    fn an_empty_report_does_not_mark_a_browser_as_reported() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let log = seen();
        let _engine = FakeEngine::start(&socket, &log, acknowledge);
        let bridge = bridge_to(&socket);

        bridge.push_tabs("firefox", Vec::new()).unwrap();

        assert!(bridge.reported_ids().is_empty());
        assert_eq!(
            log.lock().unwrap().len(),
            1,
            "the empty list still goes out"
        );
    }

    #[test]
    fn disconnect_all_clears_only_the_browsers_that_reported() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let log = seen();
        let _engine = FakeEngine::start(&socket, &log, acknowledge);
        let bridge = bridge_to(&socket);
        bridge.push_tabs("firefox", vec![tab(1)]).unwrap();
        // A browser that only ever reported an empty list is not this host's to clear.
        bridge.push_tabs("chromium", Vec::new()).unwrap();

        bridge.disconnect_all();

        let log = log.lock().unwrap();
        assert_eq!(log.len(), 3, "{log:?}");
        assert_eq!(
            log[2],
            Request::BrowserTabs {
                browser_id: "firefox".to_owned(),
                tabs: Vec::new(),
            }
        );
    }

    #[test]
    fn push_tabs_reconnects_once_after_the_engine_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let first = FakeEngine::start(&socket, &seen(), acknowledge);
        let bridge = bridge_to(&socket);
        bridge.push_tabs("firefox", vec![tab(1)]).unwrap();

        drop(first);
        let log = seen();
        let _second = FakeEngine::start(&socket, &log, acknowledge);

        bridge.push_tabs("firefox", vec![tab(2)]).unwrap();
        assert_eq!(
            log.lock().unwrap().len(),
            1,
            "the retry reached the new engine"
        );
    }

    #[test]
    fn focus_wait_reconnects_once_after_the_engine_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let first = FakeEngine::start(&socket, &seen(), acknowledge);
        let bridge = bridge_to(&socket);
        assert_eq!(bridge.focus_wait("firefox").unwrap(), Some(7));

        drop(first);
        let _second = FakeEngine::start(&socket, &seen(), acknowledge);

        assert_eq!(bridge.focus_wait("firefox").unwrap(), Some(7));
    }

    #[test]
    fn push_tabs_says_so_when_the_engine_is_not_running() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("missing.sock");
        let bridge = bridge_to(&socket);

        let error = bridge.push_tabs("firefox", vec![tab(1)]).unwrap_err();

        assert!(error.starts_with("could not reach Compass at "), "{error}");
        assert!(error.contains("missing.sock"), "{error}");
    }

    #[test]
    fn focus_wait_returns_the_tab_or_nothing_yet() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let _engine = FakeEngine::start(&socket, &seen(), acknowledge);
        let bridge = bridge_to(&socket);

        assert_eq!(bridge.focus_wait("firefox").unwrap(), Some(7));
        assert_eq!(bridge.focus_wait("chromium").unwrap(), None);
    }

    #[test]
    fn focus_wait_reports_a_transport_error_instead_of_nothing_yet() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("missing.sock");
        let bridge = bridge_to(&socket);

        // `Ok(None)` here would make the caller's poll loop spin at full CPU.
        assert!(bridge.focus_wait("firefox").is_err());
    }

    #[test]
    fn an_engine_error_is_passed_on_without_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let log = seen();
        let _engine = FakeEngine::start(&socket, &log, refuse);
        let bridge = bridge_to(&socket);

        assert_eq!(
            bridge.push_tabs("firefox", vec![tab(1)]).unwrap_err(),
            "engine said no"
        );
        assert_eq!(bridge.focus_wait("firefox").unwrap_err(), "engine said no");
        assert_eq!(log.lock().unwrap().len(), 2, "an answer is not retried");
    }

    #[test]
    fn an_answer_of_the_wrong_kind_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("e.sock");
        let _engine = FakeEngine::start(&socket, &seen(), mismatched);
        let bridge = bridge_to(&socket);

        let pushed = bridge.push_tabs("firefox", vec![tab(1)]).unwrap_err();
        let focused = bridge.focus_wait("firefox").unwrap_err();

        assert!(
            pushed.starts_with("unexpected answer from Compass"),
            "{pushed}"
        );
        assert!(
            focused.starts_with("unexpected answer from Compass"),
            "{focused}"
        );
    }
}
