//! The proof that matters: the real host binary, the real IPC client and the
//! native-messaging framing a browser uses — all across process boundaries.
//!
//! A unit test calling `serve` in-process proves the protocol but not the thing
//! ADR-0022 chose: a separately spawned host that the browser can reach. Here
//! a stub engine owns an IPC socket and the test drives the binary over stdin
//! and stdout. The handshake's browser id must be the one the engine sees on
//! the very first tab report; nothing else may supply it.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use compass_browser_host::{
    HostRequest, HostResponse, PROTOCOL_VERSION, Tab, read_frame, write_frame,
};
use compass_ipc::{Listener, Request, Response};

const BROWSER_ID: &str = "org.chromium.Chromium.abc";
const HOST_NAME: &str = "org.tunaos.compass.browser";

/// A stub Compass that records every request it receives.
fn stub_engine(socket: &Path) -> std::sync::mpsc::Receiver<Request> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let socket = socket.to_owned();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime for the stub engine");
        runtime.block_on(async move {
            let listener = Listener::bind(&socket)
                .await
                .expect("bind the stub engine socket");
            listener
                .serve(move |request: Request| {
                    let sender = sender.clone();
                    async move {
                        let _ = sender.send(request);
                        Response::Ack
                    }
                })
                .await
                .expect("serve the stub engine");
        });
    });
    receiver
}

fn start_host(socket: &Path) -> std::process::Child {
    Command::new(env!("CARGO_BIN_EXE_compass-browser-host"))
        .env("COMPASS_SOCKET", socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the native host")
}

fn ask(child: &mut std::process::Child, request: &HostRequest) -> HostResponse {
    let mut stdin = child.stdin.take().expect("stdin");
    write_frame(&mut stdin, &serde_json::to_vec(request).unwrap()).unwrap();
    stdin.flush().unwrap();
    child.stdin = Some(stdin);

    let mut stdout = child.stdout.take().expect("stdout");
    let bytes = read_frame(&mut stdout).expect("the host answered in a frame");
    child.stdout = Some(stdout);
    serde_json::from_slice(&bytes).expect("a valid reply")
}

fn connect() -> HostRequest {
    HostRequest::Connect {
        version: PROTOCOL_VERSION,
        browser_id: BROWSER_ID.into(),
        native_host_name: HOST_NAME.into(),
    }
}

#[test]
fn a_handshake_id_reaches_the_engine_with_the_first_tab_report() {
    let dir = tempfile::tempdir().expect("a socket directory");
    let socket = dir.path().join("ipc.sock");
    let requests = stub_engine(&socket);
    let mut child = start_host(&socket);

    assert_eq!(
        ask(&mut child, &connect()),
        HostResponse::Connected {
            version: PROTOCOL_VERSION,
            browser_id: BROWSER_ID.into(),
            native_host_name: HOST_NAME.into(),
        }
    );

    assert_eq!(
        ask(
            &mut child,
            &HostRequest::TabsChanged {
                browser_id: BROWSER_ID.into(),
                tabs: vec![Tab {
                    id: 7,
                    title: Some("Example".into()),
                    url: "https://example.com".into(),
                    active: true,
                }],
            }
        ),
        HostResponse::Ok
    );

    let request = loop {
        let request = requests
            .recv_timeout(Duration::from_secs(5))
            .expect("the engine received a request");
        if matches!(request, Request::BrowserTabs { .. }) {
            break request;
        }
    };
    match request {
        Request::BrowserTabs { browser_id, tabs } => {
            assert_eq!(browser_id, BROWSER_ID);
            assert_eq!(tabs.len(), 1);
            assert_eq!(tabs[0].id, 7);
            assert_eq!(tabs[0].url, "https://example.com");
        }
        other => unreachable!("the loop stops at tab reports: {other:?}"),
    }

    // The browser closes the pipe; the host exits cleanly rather than hanging.
    drop(child.stdin.take());
    let status = child.wait_with_output().expect("wait for the host");
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
}

#[test]
fn a_tab_report_naming_another_browser_is_refused() {
    let dir = tempfile::tempdir().expect("a socket directory");
    let socket = dir.path().join("ipc.sock");
    let _requests = stub_engine(&socket);
    let mut child = start_host(&socket);

    assert_eq!(
        ask(&mut child, &connect()),
        HostResponse::Connected {
            version: PROTOCOL_VERSION,
            browser_id: BROWSER_ID.into(),
            native_host_name: HOST_NAME.into(),
        }
    );
    assert!(matches!(
        ask(
            &mut child,
            &HostRequest::TabsChanged {
                browser_id: "org.mozilla.firefox".into(),
                tabs: Vec::new(),
            }
        ),
        HostResponse::Error { .. }
    ));

    drop(child.stdin.take());
    let status = child.wait_with_output().expect("wait for the host");
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
}

#[test]
fn a_bad_version_does_not_kill_the_host() {
    let dir = tempfile::tempdir().expect("a socket directory");
    let socket = dir.path().join("ipc.sock");
    let _requests = stub_engine(&socket);
    let mut child = start_host(&socket);

    let bad = ask(
        &mut child,
        &HostRequest::Connect {
            version: 99,
            browser_id: BROWSER_ID.into(),
            native_host_name: HOST_NAME.into(),
        },
    );
    assert!(matches!(bad, HostResponse::Error { .. }));
    assert!(matches!(
        ask(&mut child, &connect()),
        HostResponse::Connected { .. }
    ));

    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
}
