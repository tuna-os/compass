//! The host across a *process* boundary, over the stdin and stdout a browser
//! uses, with a fake engine on `$COMPASS_SOCKET`.
//!
//! A unit test calling `serve` in-process would prove the protocol but not the
//! thing ADR-0022 chose: that a separately spawned host can be reached by the
//! browser. This spawns the real binary and speaks native messaging to it.

mod support;

use std::collections::BTreeMap;

use serde_json::json;
use support::{CHROMIUM_ARGS, FIREFOX_ARGS, FakeEngine, Host, command};

#[test]
fn a_browser_connects_reports_its_tabs_and_is_asked_to_focus_one() {
    let engine = FakeEngine::start();
    let mut host = Host::spawn(&engine, FIREFOX_ARGS);
    let id = host.connect();

    assert_eq!(host.report(None, &[7, 8])["type"], "ok");
    assert_eq!(
        engine.browsers(),
        BTreeMap::from([(id.clone(), vec![7, 8])])
    );
    // Echoing the handshake's id is the same as leaving it out.
    assert_eq!(host.report(Some(&id), &[7])["type"], "ok");
    assert_eq!(engine.browsers(), BTreeMap::from([(id.clone(), vec![7])]));

    engine.request_focus(&id, 7);
    assert_eq!(host.next_frame(), json!({"type": "focus", "tabId": 7}));

    host.close();
    assert_eq!(engine.browsers(), BTreeMap::new());
}

#[test]
fn a_report_naming_another_browser_is_refused_and_not_stored() {
    let engine = FakeEngine::start();
    let mut host = Host::spawn(&engine, CHROMIUM_ARGS);
    let id = host.connect();
    host.report(None, &[1]);

    for other in ["org.mozilla.firefox", "org.tunaos.compass", ""] {
        assert_eq!(host.report(Some(other), &[2])["type"], "error", "{other:?}");
        assert_eq!(host.report(Some(other), &[])["type"], "error", "{other:?}");
    }
    assert_eq!(engine.browsers(), BTreeMap::from([(id, vec![1])]));
    host.close();
}

#[test]
fn two_browsers_keep_their_own_tabs_and_one_disconnecting_leaves_the_other() {
    let engine = FakeEngine::start();
    // Chrome and Chromium run the same extension, so nothing the browser says
    // at spawn tells the two hosts apart.
    let mut chrome = Host::spawn(&engine, CHROMIUM_ARGS);
    let mut chromium = Host::spawn(&engine, CHROMIUM_ARGS);
    let chrome_id = chrome.connect();
    let chromium_id = chromium.connect();
    assert_ne!(chrome_id, chromium_id);

    chrome.report(Some(&chrome_id), &[1, 2]);
    chromium.report(Some(&chromium_id), &[1]);
    assert_eq!(
        engine.browsers(),
        BTreeMap::from([(chrome_id, vec![1, 2]), (chromium_id.clone(), vec![1])])
    );

    // Both have a tab 1; only the browser that was asked for hears about it.
    engine.request_focus(&chromium_id, 1);
    assert_eq!(chromium.next_frame(), json!({"type": "focus", "tabId": 1}));

    chrome.close();
    assert_eq!(engine.browsers(), BTreeMap::from([(chromium_id, vec![1])]));
    chromium.close();
}

#[test]
fn an_unsupported_version_or_request_does_not_kill_the_host() {
    let engine = FakeEngine::start();
    let mut host = Host::spawn(&engine, FIREFOX_ARGS);
    for refused in [
        json!({"type": "connect", "version": 1}),
        json!({"type": "connect", "version": 99}),
        json!({"type": "getTabs"}),
        json!({"type": "focusTab", "browserId": "firefox", "tabId": 7}),
    ] {
        assert_eq!(host.ask(&refused)["type"], "error", "{refused}");
    }
    host.connect();
    host.close();
}

#[test]
fn a_host_no_browser_spawned_refuses_to_start() {
    let output = command("/nonexistent/ipc.sock".as_ref(), &[])
        .stderr(std::process::Stdio::piped())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
