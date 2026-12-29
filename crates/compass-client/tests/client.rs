//! The client against a stand-in engine, and its hand-over to `compass`.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::{Arc, Mutex};

use compass_ipc::{Listener, Request, Response};

const CLIENT: &str = env!("CARGO_BIN_EXE_compass-client");

#[tokio::test(flavor = "multi_thread")]
async fn each_window_command_sends_exactly_its_one_request() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("ipc.sock");
    let listener = Listener::bind(&socket).await.expect("bind");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    tokio::spawn(listener.serve(move |request| {
        log.lock().expect("lock").push(request.clone());
        std::future::ready(match request {
            Request::Ping => Response::Pong {
                protocol_version: 1,
                pid: 7,
            },
            _ => Response::Ack,
        })
    }));

    for verb in ["toggle", "show", "hide", "ping"] {
        let output = Command::new(CLIENT)
            .arg("--socket")
            .arg(&socket)
            .arg(verb)
            .output()
            .expect("run the client");
        assert!(output.status.success(), "{verb}: {output:?}");
    }
    assert_eq!(
        *seen.lock().expect("lock"),
        [Request::Toggle, Request::Show, Request::Hide, Request::Ping]
    );
}

#[test]
fn what_the_client_cannot_answer_reaches_the_sibling_compass_unchanged() {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("tempdir");
    let client = dir.path().join("compass-client");
    std::fs::hard_link(CLIENT, &client).expect("link the client");
    let compass = dir.path().join("compass");
    std::fs::write(&compass, "#!/bin/sh\necho \"$@\"\n").expect("write");
    std::fs::set_permissions(&compass, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let absent = dir.path().join("absent.sock");
    let absent = absent.to_str().expect("utf-8");

    // No engine (a cold start), and a command that is not the client's own.
    for args in [
        ["--socket", absent, "toggle"],
        ["--socket", absent, "query"],
    ] {
        let output = Command::new(&client).args(args).output().expect("run");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim_end(),
            args.join(" ")
        );
    }
}
