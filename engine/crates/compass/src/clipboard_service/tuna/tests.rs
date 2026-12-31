//! The Tuna backend against a fake `org.tuna.Shell.ClipboardHistory1` on a
//! private bus, one per test, plus the pure rules it is built from.
//!
//! The fake speaks the interface tuna-desktop#1806 serves: the same bus name,
//! path, properties, methods, `Changed` signal and
//! `org.tuna.Shell.ClipboardHistory.Error.*` names. Every refusal it can give
//! is driven through the real client, the probe, the supervisor and the
//! request handlers, so each one is checked for the backend it chooses and for
//! what the view is told.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};

use compass_shell::history::HISTORY_INTERFACE;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Value};

use super::*;
use crate::clipboard_service::{Ingest, Settings};

// ---------------------------------------------------------------------------
// The private bus
// ---------------------------------------------------------------------------

struct TestBus {
    child: Child,
    address: String,
}

impl Drop for TestBus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A private session bus, or `None` (loudly) where there is no
/// `dbus-daemon`. `COMPASS_REQUIRE_DBUS` turns the skip into a failure, as
/// CI sets it.
fn bus_or_skip(test: &str) -> Option<TestBus> {
    let child = Command::new("dbus-daemon")
        .args(["--session", "--print-address", "--nofork"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let required = std::env::var("COMPASS_REQUIRE_DBUS").is_ok_and(|v| v != "0");
            assert!(
                !required,
                "{test}: COMPASS_REQUIRE_DBUS is set but there is no dbus-daemon"
            );
            eprintln!("SKIPPED {test}: no dbus-daemon on this machine");
            return None;
        }
        Err(err) => panic!("failed to spawn dbus-daemon: {err}"),
    };
    let mut line = String::new();
    BufReader::new(child.stdout.take().expect("piped stdout"))
        .read_line(&mut line)
        .expect("dbus-daemon prints its address");
    Some(TestBus {
        child,
        address: line.trim().to_owned(),
    })
}

// ---------------------------------------------------------------------------
// The fake service
// ---------------------------------------------------------------------------

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.tuna.Shell.ClipboardHistory.Error")]
enum FakeError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotAllowed(String),
    Disabled(String),
    Locked(String),
    NotFound(String),
    TooBusy(String),
}

/// Which refusal every call gets, as the real service decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refuse {
    NotAllowed,
    Disabled,
    Locked,
    TooBusy,
}

#[derive(Default)]
struct FakeState {
    enabled: bool,
    refuse: Option<Refuse>,
    lists: usize,
    pasted: Vec<(u64, Vec<String>)>,
    deleted: Vec<u64>,
    cleared: bool,
}

type WireItem = (u64, String, i64, String, HashMap<String, OwnedValue>);

fn wire(id: u64, kind: &str, text: &str, size: u64) -> WireItem {
    let mut extras = HashMap::new();
    extras.insert(
        "mime-type".to_owned(),
        OwnedValue::try_from(Value::from("text/plain;charset=utf-8")).expect("owned"),
    );
    extras.insert(
        "size".to_owned(),
        OwnedValue::try_from(Value::from(size)).expect("owned"),
    );
    (id, kind.to_owned(), 1_700_000_000, text.to_owned(), extras)
}

/// What the fake history holds: newest first, one of them an image a later
/// service might send, which version 1 does not and Compass leaves out.
fn history() -> Vec<WireItem> {
    vec![
        wire(3, "text", "hello from tuna", 15),
        wire(2, "url", "https://tunaos.org/docs", 23),
        wire(1, "image", "", 4096),
        wire(4, "text", "a long copy, cut at the preview", 5000),
    ]
}

struct Fake {
    state: Arc<Mutex<FakeState>>,
}

impl Fake {
    fn check(&self) -> Result<(), FakeError> {
        let state = lock(&self.state);
        match state.refuse {
            Some(Refuse::NotAllowed) => Err(FakeError::NotAllowed("grant required".into())),
            Some(Refuse::Disabled) => Err(FakeError::Disabled("history is off".into())),
            Some(Refuse::Locked) => Err(FakeError::Locked("session is locked".into())),
            Some(Refuse::TooBusy) => Err(FakeError::TooBusy("rate limit".into())),
            None => Ok(()),
        }
    }
}

#[zbus::interface(name = "org.tuna.Shell.ClipboardHistory1")]
impl Fake {
    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }

    #[zbus(property)]
    fn enabled(&self) -> bool {
        lock(&self.state).enabled
    }

    #[zbus(property)]
    fn max_items(&self) -> u32 {
        100
    }

    #[zbus(property)]
    fn max_age(&self) -> u32 {
        60
    }

    #[zbus(property)]
    fn max_item_size(&self) -> u32 {
        1_048_576
    }

    fn list(&self, offset: u32, limit: u32) -> Result<Vec<WireItem>, FakeError> {
        lock(&self.state).lists += 1;
        self.check()?;
        Ok(history()
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect())
    }

    fn get(&self, id: u64, mime_type: String) -> Result<Vec<u8>, FakeError> {
        self.check()?;
        if id != 4 || mime_type != compass_shell::history::TEXT_MIME {
            return Err(FakeError::NotFound("no such entry or type".into()));
        }
        Ok("a long copy, cut at the preview, and the rest of it"
            .as_bytes()
            .to_vec())
    }

    fn select(&self, id: u64) -> Result<(), FakeError> {
        self.check()?;
        let _ = id;
        Ok(())
    }

    fn paste(&self, id: u64, shift_app_ids: Vec<String>) -> Result<(), FakeError> {
        self.check()?;
        if id == 99 {
            return Err(FakeError::NotFound("no such entry".into()));
        }
        lock(&self.state).pasted.push((id, shift_app_ids));
        Ok(())
    }

    fn delete(&self, id: u64) -> Result<(), FakeError> {
        self.check()?;
        if id == 99 {
            return Err(FakeError::NotFound("no such entry".into()));
        }
        lock(&self.state).deleted.push(id);
        Ok(())
    }

    fn clear(&self) -> Result<(), FakeError> {
        self.check()?;
        lock(&self.state).cleared = true;
        Ok(())
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, generation: u64) -> zbus::Result<()>;
}

/// The fake, served on its own connection under Tuna's name.
struct Served {
    state: Arc<Mutex<FakeState>>,
    connection: zbus::Connection,
}

impl Served {
    async fn start(bus: &TestBus, enabled: bool, refuse: Option<Refuse>) -> Self {
        let state = Arc::new(Mutex::new(FakeState {
            enabled,
            refuse,
            ..FakeState::default()
        }));
        let connection = zbus::connection::Builder::address(bus.address.as_str())
            .expect("address")
            .name(history::HISTORY_SERVICE)
            .expect("name")
            .serve_at(
                history::HISTORY_PATH,
                Fake {
                    state: Arc::clone(&state),
                },
            )
            .expect("serve")
            .build()
            .await
            .expect("fake service");
        Self { state, connection }
    }

    /// Turns the history on or off and says so, as Tuna does when
    /// `org.tuna.shell.clipboard enabled` changes.
    async fn set_enabled(&self, enabled: bool) {
        lock(&self.state).enabled = enabled;
        let iface = self
            .connection
            .object_server()
            .interface::<_, Fake>(history::HISTORY_PATH)
            .await
            .expect("interface");
        iface
            .get()
            .await
            .enabled_changed(iface.signal_emitter())
            .await
            .expect("PropertiesChanged");
    }

    /// Says the history changed, as Tuna does on every copy.
    async fn changed(&self, generation: u64) {
        let iface = self
            .connection
            .object_server()
            .interface::<_, Fake>(history::HISTORY_PATH)
            .await
            .expect("interface");
        Fake::changed(iface.signal_emitter(), generation)
            .await
            .expect("Changed");
    }

    fn refuse(&self, refuse: Option<Refuse>) {
        lock(&self.state).refuse = refuse;
    }

    fn lists(&self) -> usize {
        lock(&self.state).lists
    }
}

async fn client(bus: &TestBus) -> TunaHistory {
    TunaHistory::connect(HistoryConfig {
        address: Some(bus.address.clone()),
        call_timeout: Duration::from_secs(2),
        ..HistoryConfig::default()
    })
    .await
    .expect("client")
}

const DEADLINE: Duration = Duration::from_secs(10);

/// Runs the supervisor and waits for its first decision.
async fn supervised(
    bus: &TestBus,
    choice: UserChoice,
) -> (Arc<Control>, tokio::task::JoinHandle<()>) {
    let control = Arc::new(Control::new(&Settings::default()));
    control.set_choice(choice);
    let mut probed = control.desktop().probed.subscribe();
    let task = tokio::spawn(supervise_with(Arc::clone(&control), client(bus).await));
    tokio::time::timeout(DEADLINE, probed.changed())
        .await
        .expect("a first probe")
        .expect("probed");
    (control, task)
}

/// Follows the supervisor's probes; take it before changing what it
/// watches, so the probe that change causes cannot be missed.
fn probes(control: &Control) -> tokio::sync::watch::Receiver<u64> {
    let mut probed = control.desktop().probed.subscribe();
    probed.borrow_and_update();
    probed
}

/// Waits for the next probe.
async fn next_probe(probed: &mut tokio::sync::watch::Receiver<u64>) {
    tokio::time::timeout(DEADLINE, probed.changed())
        .await
        .expect("another probe")
        .expect("probed");
}

fn message(response: &Response) -> &str {
    match response {
        Response::Error(error) => &error.message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Each answer the service gives
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_granted_history_is_the_one_shown_and_compass_stops_recording() {
    let Some(bus) = bus_or_skip("a_granted_history_is_the_one_shown") else {
        return;
    };
    let served = Served::start(&bus, true, None).await;
    let (control, task) = supervised(&bus, UserChoice::Unset).await;

    assert!(control.is_tuna());
    assert_eq!(
        *control.ingest().borrow(),
        Ingest::Skip,
        "no second history"
    );
    assert_eq!(
        control.desktop().notice(),
        Some(ClipboardNotice::DesktopHistory)
    );
    assert_eq!(
        control.monitoring_answer(),
        (true, true, Some(ClipboardNotice::DesktopHistory))
    );

    let client = serving(&control).expect("Tuna's history serves the view");
    let Response::ClipboardHistory { entries } = list(&control, &client, "", 10, None).await else {
        panic!("a listing");
    };
    let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["tuna:3", "tuna:2", "tuna:4"], "the image is left out");
    assert_eq!(entries[1].kind, ClipboardKind::Link);
    assert_eq!(entries[1].url_host.as_deref(), Some("tunaos.org"));
    assert_eq!(entries[0].updated_at, 1_700_000_000_000);

    // Content comes from the preview when it is the whole entry, and from
    // `Get` when it is not.
    let short = content(&control, Some(client.clone()), 3).await;
    assert_eq!(
        short,
        Response::ClipboardContent {
            mime_type: compass_shell::history::TEXT_MIME.to_owned(),
            data: b"hello from tuna".to_vec(),
        }
    );
    let Response::ClipboardContent { data, .. } = content(&control, Some(client.clone()), 4).await
    else {
        panic!("the whole entry");
    };
    assert!(data.ends_with(b"the rest of it"));

    let Response::ClipboardDetail { detail } = detail(&control, Some(client.clone()), 4).await
    else {
        panic!("a detail");
    };
    assert_eq!(detail.size, 5000);
    assert_eq!(detail.mime_type, "text/plain;charset=utf-8");

    assert_eq!(
        paste(&control, Some(client.clone()), 3, &["org.gnome.ptyxis"]).await,
        Response::Ack
    );
    assert_eq!(
        remove(&control, Some(client.clone()), 2).await,
        Response::Ack
    );
    assert_eq!(remove_all(&control, &client).await, Response::Ack);
    {
        let state = lock(&served.state);
        assert_eq!(state.pasted, [(3, vec!["org.gnome.ptyxis".to_owned()])]);
        assert_eq!(state.deleted, [2]);
        assert!(state.cleared);
    }
    task.abort();
}

#[tokio::test]
async fn not_allowed_explains_falls_back_and_asking_again_takes_the_grant() {
    let Some(bus) = bus_or_skip("not_allowed_explains_falls_back") else {
        return;
    };
    let served = Served::start(&bus, true, Some(Refuse::NotAllowed)).await;
    let (control, task) = supervised(&bus, UserChoice::Unset).await;

    assert!(!control.is_tuna());
    assert_eq!(*control.ingest().borrow(), Ingest::Record);
    assert_eq!(
        control.desktop().notice(),
        Some(ClipboardNotice::NotAllowed)
    );
    assert!(serving(&control).is_none());

    let error = client(&bus).await.list(0, 1).await.expect_err("refused");
    assert!(matches!(error, HistoryError::NotAllowed));
    assert!(refusal_message(&error).contains("Ask again"));

    // Allowed in Tuna's prompt, then asked again.
    served.refuse(None);
    ask_again(&control).await;
    assert!(control.is_tuna());
    assert_eq!(
        control.desktop().notice(),
        Some(ClipboardNotice::DesktopHistory)
    );
    assert!(served.lists() >= 1);
    task.abort();
}

#[tokio::test]
async fn disabled_points_to_settings_and_turning_it_on_brings_it_back() {
    let Some(bus) = bus_or_skip("disabled_points_to_settings") else {
        return;
    };
    let served = Served::start(&bus, false, None).await;
    let (control, task) = supervised(&bus, UserChoice::Unset).await;

    assert!(!control.is_tuna());
    assert_eq!(control.desktop().notice(), Some(ClipboardNotice::Disabled));
    assert_eq!(served.lists(), 0, "an off history is not asked for entries");

    let mut probed = probes(&control);
    served.set_enabled(true).await;
    next_probe(&mut probed).await;
    assert!(control.is_tuna(), "Enabled turning on is a new start");
    assert_eq!(
        control.desktop().notice(),
        Some(ClipboardNotice::DesktopHistory)
    );

    // Turned off while in use: the next request is refused with `Disabled`,
    // told kindly, and the view falls back at once.
    served.refuse(Some(Refuse::Disabled));
    let client = serving(&control).expect("in use");
    let refused = list(&control, &client, "", 10, None).await;
    assert!(message(&refused).contains("Settings"));
    assert!(!control.is_tuna());
    assert_eq!(control.desktop().notice(), Some(ClipboardNotice::Disabled));
    let error = client.list(0, 1).await.expect_err("refused");
    assert!(matches!(error, HistoryError::Disabled));

    let mut probed = probes(&control);
    served.set_enabled(false).await;
    next_probe(&mut probed).await;
    assert!(!control.is_tuna());
    assert_eq!(control.desktop().notice(), Some(ClipboardNotice::Disabled));
    task.abort();
}

#[tokio::test]
async fn locked_keeps_tuna_and_says_so() {
    let Some(bus) = bus_or_skip("locked_keeps_tuna_and_says_so") else {
        return;
    };
    let served = Served::start(&bus, true, Some(Refuse::Locked)).await;
    let (control, task) = supervised(&bus, UserChoice::Unset).await;

    // A granted app gets `Locked`: still Tuna's history, and Compass does
    // not start recording while the screen is locked.
    assert!(control.is_tuna());
    assert_eq!(*control.ingest().borrow(), Ingest::Skip);
    assert_eq!(control.desktop().notice(), Some(ClipboardNotice::Locked));

    let client = serving(&control).expect("in use");
    let refused = list(&control, &client, "", 10, None).await;
    assert_eq!(
        message(&refused),
        "Clipboard history is hidden while the screen is locked."
    );
    assert!(control.is_tuna());
    let error = client.list(0, 1).await.expect_err("refused");
    assert!(matches!(error, HistoryError::Locked));

    // Unlocked: the next answer clears the line.
    served.refuse(None);
    assert!(matches!(
        list(&control, &client, "", 10, None).await,
        Response::ClipboardHistory { .. }
    ));
    assert_eq!(
        control.desktop().notice(),
        Some(ClipboardNotice::DesktopHistory)
    );
    task.abort();
}

#[tokio::test]
async fn not_found_and_too_busy_change_nothing_but_are_said_plainly() {
    let Some(bus) = bus_or_skip("not_found_and_too_busy") else {
        return;
    };
    let served = Served::start(&bus, true, None).await;
    let (control, task) = supervised(&bus, UserChoice::Unset).await;
    let client = serving(&control).expect("in use");

    let error = client.get(1, "image/png").await.expect_err("refused");
    assert!(matches!(error, HistoryError::NotFound));
    let gone = remove(&control, Some(client.clone()), 99).await;
    assert_eq!(
        message(&gone),
        "That clipboard entry is no longer in the history."
    );
    let gone = paste(&control, Some(client.clone()), 99, &[]).await;
    assert!(message(&gone).contains("no longer"));
    assert!(
        control.is_tuna(),
        "a missing entry is not a reason to fall back"
    );

    served.refuse(Some(Refuse::TooBusy));
    let error = client.list(0, 1).await.expect_err("refused");
    assert!(matches!(error, HistoryError::TooBusy));
    let busy = list(&control, &client, "", 10, None).await;
    assert!(message(&busy).contains("busy"));
    assert!(control.is_tuna(), "busy says nothing about the backend");
    assert_eq!(
        control.desktop().notice(),
        Some(ClipboardNotice::DesktopHistory)
    );
    task.abort();
}

#[tokio::test]
async fn busy_at_startup_starts_compass_and_tries_again() {
    let Some(bus) = bus_or_skip("busy_at_startup") else {
        return;
    };
    let served = Served::start(&bus, true, Some(Refuse::TooBusy)).await;
    let (control, task) = supervised(&bus, UserChoice::Unset).await;
    assert!(control.decided());
    assert!(!control.is_tuna());
    assert_eq!(control.desktop().notice(), None);
    let mut probed = probes(&control);
    served.refuse(None);
    tokio::time::timeout(TRANSIENT_RETRY * 3, async {
        while !control.is_tuna() {
            next_probe(&mut probed).await;
        }
    })
    .await
    .expect("the retry finds the history");
    task.abort();
}

#[tokio::test]
async fn without_the_service_compass_keeps_its_own_history() {
    let Some(bus) = bus_or_skip("without_the_service") else {
        return;
    };
    let (control, task) = supervised(&bus, UserChoice::Unset).await;
    assert!(control.decided());
    assert!(!control.is_tuna());
    assert_eq!(*control.ingest().borrow(), Ingest::Record);
    assert_eq!(control.desktop().notice(), None);
    let error = client(&bus).await.list(0, 1).await.expect_err("no owner");
    assert!(matches!(error, HistoryError::Unavailable));

    // Tuna's shell starting later is found by its name appearing.
    let mut probed = probes(&control);
    let _served = Served::start(&bus, true, None).await;
    next_probe(&mut probed).await;
    assert!(control.is_tuna());
    task.abort();
}

#[tokio::test]
async fn choosing_compass_never_asks_the_desktop() {
    let Some(bus) = bus_or_skip("choosing_compass_never_asks") else {
        return;
    };
    let served = Served::start(&bus, true, None).await;
    let (control, task) = supervised(&bus, UserChoice::PickedCompass).await;
    assert!(!control.is_tuna());
    assert_eq!(control.desktop().notice(), None);
    assert_eq!(served.lists(), 0, "no List, so no prompt");

    let mut probed = probes(&control);
    control.set_choice(UserChoice::Unset);
    next_probe(&mut probed).await;
    assert!(control.is_tuna());
    task.abort();
}

// ---------------------------------------------------------------------------
// The rules, without a bus
// ---------------------------------------------------------------------------

#[test]
fn each_outcome_chooses_a_backend_and_a_notice() {
    use ClipboardNotice as N;
    let cases = [
        (
            Outcome::Granted,
            Some(HistoryBackend::Tuna),
            Some(N::DesktopHistory),
        ),
        (Outcome::Locked, Some(HistoryBackend::Tuna), Some(N::Locked)),
        (
            Outcome::NotAllowed,
            Some(HistoryBackend::Compass),
            Some(N::NotAllowed),
        ),
        (
            Outcome::Disabled,
            Some(HistoryBackend::Compass),
            Some(N::Disabled),
        ),
        (Outcome::NoOwner, Some(HistoryBackend::Compass), None),
        (Outcome::Transient, None, None),
    ];
    for (outcome, backend, notice) in cases {
        let decision = decide(outcome, UserChoice::Unset, &Selection::new(), None);
        assert_eq!(decision.backend, backend, "{outcome:?}");
        assert_eq!(decision.notice, notice, "{outcome:?}");
        assert_eq!(decision.retry, outcome == Outcome::Transient, "{outcome:?}");
    }
}

#[test]
fn a_refusal_holds_for_the_session_with_its_notice() {
    let selection = Selection::new();
    let refused = decide(Outcome::NotAllowed, UserChoice::Unset, &selection, None);
    let later = decide(
        Outcome::Granted,
        UserChoice::Unset,
        &selection,
        refused.notice,
    );
    assert_eq!(later.backend, Some(HistoryBackend::Compass));
    assert_eq!(later.notice, Some(ClipboardNotice::NotAllowed));
    selection.reset();
    let asked = decide(
        Outcome::Granted,
        UserChoice::Unset,
        &selection,
        later.notice,
    );
    assert_eq!(asked.backend, Some(HistoryBackend::Tuna));
}

#[test]
fn the_setting_overrides_detection() {
    let compass = decide(
        Outcome::Granted,
        UserChoice::PickedCompass,
        &Selection::new(),
        None,
    );
    assert_eq!(compass.backend, Some(HistoryBackend::Compass));
    assert_eq!(compass.notice, None);
    let tuna = decide(
        Outcome::Granted,
        UserChoice::PickedTuna,
        &Selection::new(),
        None,
    );
    assert_eq!(tuna.backend, Some(HistoryBackend::Tuna));
    let refused = decide(
        Outcome::NotAllowed,
        UserChoice::PickedTuna,
        &Selection::new(),
        None,
    );
    assert_eq!(
        refused.backend,
        Some(HistoryBackend::Compass),
        "a refusal wins over a preference"
    );
}

#[test]
fn every_error_has_an_outcome() {
    assert_eq!(
        Outcome::of_error(&HistoryError::NotAllowed),
        Outcome::NotAllowed
    );
    assert_eq!(
        Outcome::of_error(&HistoryError::Disabled),
        Outcome::Disabled
    );
    assert_eq!(Outcome::of_error(&HistoryError::Locked), Outcome::Locked);
    assert_eq!(
        Outcome::of_error(&HistoryError::NotFound),
        Outcome::Transient
    );
    assert_eq!(
        Outcome::of_error(&HistoryError::TooBusy),
        Outcome::Transient
    );
    assert_eq!(
        Outcome::of_error(&HistoryError::Unavailable),
        Outcome::NoOwner
    );
    assert_eq!(
        Outcome::of_error(&HistoryError::Timeout {
            method: "List",
            timeout: Duration::from_secs(1),
        }),
        Outcome::NoOwner
    );
}

fn item(id: u64, kind: &str, text: &str) -> HistoryItem {
    let (id, kind, copied_at, preview, extras) = wire(id, kind, text, text.len() as u64);
    HistoryItem::new(id, kind, copied_at, preview, extras)
}

#[test]
fn rows_are_fuzzy_newest_first_and_only_of_known_kinds() {
    let items = [
        item(5, "text", "meeting notes for tuesday"),
        item(4, "files", "/home/me/a.txt"),
        item(3, "url", "https://example.org/meeting"),
        item(2, "text", "unrelated"),
        item(1, "image", ""),
    ];
    let ids = |rows: Vec<ClipboardEntry>| rows.into_iter().map(|r| r.id).collect::<Vec<_>>();
    assert_eq!(
        ids(rows(&items, "", 10, None)),
        ["tuna:5", "tuna:3", "tuna:2"]
    );
    assert_eq!(ids(rows(&items, "mtng", 10, None)), ["tuna:5", "tuna:3"]);
    assert_eq!(
        ids(rows(&items, "", 10, Some(ClipboardKind::Link))),
        ["tuna:3"]
    );
    assert!(rows(&items, "", 10, Some(ClipboardKind::Image)).is_empty());
    assert!(rows(&items, "", 10, Some(ClipboardKind::File)).is_empty());
    assert_eq!(ids(rows(&items, "", 1, None)), ["tuna:5"]);
}

#[test]
fn every_refusal_reads_as_a_sentence_without_content() {
    let errors = [
        HistoryError::NotAllowed,
        HistoryError::Disabled,
        HistoryError::Locked,
        HistoryError::NotFound,
        HistoryError::TooBusy,
        HistoryError::Unavailable,
    ];
    for error in &errors {
        let message = refusal_message(error);
        assert!(message.ends_with('.'), "{message}");
        assert!(message.starts_with(char::is_uppercase), "{message}");
    }
    assert!(refusal_message(&HistoryError::Disabled).contains("Settings"));
}

#[test]
fn the_interface_name_is_tunas() {
    assert_eq!(HISTORY_INTERFACE, "org.tuna.Shell.ClipboardHistory1");
    assert_eq!(history::HISTORY_SERVICE, "org.tuna.Shell.ClipboardHistory");
    assert_eq!(history::HISTORY_PATH, "/org/tuna/Shell/ClipboardHistory");
}

#[tokio::test]
async fn a_changed_signal_drops_the_cached_listing() {
    let Some(bus) = bus_or_skip("a_changed_signal_drops") else {
        return;
    };
    let served = Served::start(&bus, true, None).await;
    let (control, task) = supervised(&bus, UserChoice::Unset).await;
    let client = serving(&control).expect("in use");

    list(&control, &client, "", 10, None).await;
    assert!(control.desktop().cached(3).is_some());
    // Let the follower subscribe before the signal is sent.
    tokio::time::sleep(Duration::from_millis(300)).await;
    served.changed(7).await;
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while control.desktop().cached(3).is_some() {
        assert!(tokio::time::Instant::now() < deadline, "listing kept");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    task.abort();
}

#[tokio::test]
async fn a_busy_list_is_tried_again_and_gets_through() {
    let Some(bus) = bus_or_skip("a_busy_list_is_tried_again") else {
        return;
    };
    let served = Served::start(&bus, true, None).await;
    let (control, task) = supervised(&bus, UserChoice::Unset).await;
    let client = serving(&control).expect("in use");

    served.refuse(Some(Refuse::TooBusy));
    let lifted = {
        let state = Arc::clone(&served.state);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            lock(&state).refuse = None;
        })
    };
    let Response::ClipboardHistory { entries } = list(&control, &client, "", 10, None).await else {
        panic!("busy is waited out");
    };
    assert_eq!(entries.len(), 3);
    lifted.await.expect("lifted");
    task.abort();
}

#[test]
fn a_missing_entry_drops_the_cached_listing_so_the_view_lists_again() {
    let control = Control::new(&Settings::default());
    let desktop = control.desktop();
    *lock(&desktop.listing) = Arc::new(vec![item(3, "text", "gone soon")]);
    assert!(desktop.cached(3).is_some());

    let response = refused(&control, &HistoryError::NotFound);

    assert!(message(&response).contains("no longer"));
    assert!(
        desktop.cached(3).is_none(),
        "the entry the service no longer has must not be served from the cache"
    );
}

#[test]
fn a_busy_service_keeps_the_cached_listing() {
    let control = Control::new(&Settings::default());
    let desktop = control.desktop();
    *lock(&desktop.listing) = Arc::new(vec![item(3, "text", "still there")]);

    refused(&control, &HistoryError::TooBusy);

    assert!(desktop.cached(3).is_some());
}
