//! Tuna Desktop's clipboard history as the backend (#480).
//!
//! On Tuna the shell keeps the history and serves it as
//! `org.tuna.Shell.ClipboardHistory1` ([`compass_shell::history`]). Which
//! history the view shows is decided by probing for the service, never by the
//! desktop's name, through `compass_platform_linux::tuna`'s [`Selection`]
//! (#481): a refusal (`NotAllowed`, `Disabled`) holds for the session, so a
//! prompt the person declined does not come back by itself.
//!
//! [`supervise`] probes at startup and again when the service changes owner,
//! when its `Enabled` property changes, when the `clipboard.backend` setting
//! changes, and when the person asks again ([`Request::ClipboardAskAgain`]).
//! While Tuna's history is the backend, Compass stops its own clipboard watcher
//! and records nothing, so there is one history, and the requests the view
//! sends are answered from Tuna's ([`list`], [`detail`], [`content`],
//! [`paste`], [`remove`], [`remove_all`]).
//!
//! What the view is told ([`ClipboardNotice`]) follows the service's answer:
//! `NotAllowed` explains and offers to ask again, `Disabled` points to
//! Settings, `Locked` says the history is hidden while the screen is locked.
//! Nothing here logs clipboard content: only backend switches and error kinds.
//!
//! [`Request::ClipboardAskAgain`]: compass_ipc::Request::ClipboardAskAgain

use std::sync::{Arc, Mutex};
use std::time::Duration;

use compass_ipc::{
    ClipboardDetail, ClipboardEntry, ClipboardKind, ClipboardNotice, ErrorKind, ProtocolError,
    Response,
};
use compass_platform_linux::tuna::{Backend as Detected, Probe, Selection};
use compass_shell::history::{
    self, Backend as HistoryBackend, BackendFacts, HistoryConfig, HistoryError, HistoryItem,
    ItemKind, TunaHistory, UserChoice,
};

use super::Control;

/// What an entry served from Tuna's history has its id prefixed with, so an
/// id from either history finds its way back to the right one.
pub const ID_PREFIX: &str = "tuna:";

/// The most entries the service lists in one call (its `MAX_CLIP_ITEMS`), so
/// one `List` is the whole history.
const LIST_ALL: u32 = 100;

/// How long a whole probe may take before the service counts as absent.
const PROBE_DEADLINE: Duration = Duration::from_secs(6);

/// How long after a probe that said nothing (busy, a bus error) it is tried
/// again, and how many times in a row.
const TRANSIENT_RETRY: Duration = Duration::from_secs(5);
const TRANSIENT_RETRIES: u8 = 3;

/// How long a `List` that found the service busy waits before it is tried
/// again, doubling each time, and how many times.
const BUSY_BACKOFF: Duration = Duration::from_millis(100);
const BUSY_RETRIES: u32 = 3;

/// How long [`ask_again`] waits for the probe it asked for.
const ASK_AGAIN_DEADLINE: Duration = Duration::from_secs(8);

/// The Tuna backend's state, shared between [`supervise`] and the requests.
#[derive(Debug)]
pub struct Desktop {
    /// The client, once the supervisor has connected.
    client: Mutex<Option<TunaHistory>>,
    /// What the view is told; `None` where Tuna's history is not involved.
    notice: Mutex<Option<ClipboardNotice>>,
    /// #481's per-capability choice for the session.
    selection: Selection,
    /// Woken when the person asks again.
    ask_again: tokio::sync::Notify,
    /// Bumped after each probe has been applied, so [`ask_again`] can wait
    /// for the one it asked for.
    probed: tokio::sync::watch::Sender<u64>,
    /// The last listing, so the detail pane and its content need no second
    /// call for an entry the view has just listed.
    listing: Mutex<Arc<Vec<HistoryItem>>>,
    /// Bumped on every `Changed`, so a `List` that began before it cannot
    /// store its older answer over the clear.
    generation: std::sync::atomic::AtomicU64,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            client: Mutex::new(None),
            notice: Mutex::new(None),
            selection: Selection::new(),
            ask_again: tokio::sync::Notify::new(),
            probed: tokio::sync::watch::channel(0).0,
            listing: Mutex::new(Arc::new(Vec::new())),
            generation: std::sync::atomic::AtomicU64::new(0),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    // Plain assignments under the lock cannot leave it half-written.
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Desktop {
    /// What the view is told about Tuna's history.
    #[must_use]
    pub fn notice(&self) -> Option<ClipboardNotice> {
        *lock(&self.notice)
    }

    fn set_notice(&self, notice: Option<ClipboardNotice>) {
        *lock(&self.notice) = notice;
    }

    fn client(&self) -> Option<TunaHistory> {
        lock(&self.client).clone()
    }

    /// Drops the last listing, so the next request lists again. Bumping the
    /// generation keeps a `List` that began earlier from storing its older
    /// answer over the clear.
    fn forget_listing(&self) {
        let mut listing = lock(&self.listing);
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *listing = Arc::default();
    }

    fn cached(&self, id: u64) -> Option<HistoryItem> {
        lock(&self.listing)
            .iter()
            .find(|item| item.id == id)
            .cloned()
    }
}

/// What one probe of the service found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    /// Nobody owns the name, or it did not answer in time.
    NoOwner,
    /// The history is turned off.
    Disabled,
    /// Compass has not been granted access, or was denied it.
    NotAllowed,
    /// Access is granted and the history is on.
    Granted,
    /// Access is granted, but the screen is locked. The service checks the
    /// grant before the lock, so this is as good as [`Outcome::Granted`] for
    /// choosing.
    Locked,
    /// Busy, or a bus error: says nothing about the backend.
    Transient,
}

impl Outcome {
    /// What a failed call says about the backend.
    pub(super) fn of_error(error: &HistoryError) -> Self {
        match error {
            HistoryError::NotAllowed => Self::NotAllowed,
            HistoryError::Disabled => Self::Disabled,
            HistoryError::Locked => Self::Locked,
            HistoryError::Unavailable | HistoryError::Timeout { .. } => Self::NoOwner,
            _ => Self::Transient,
        }
    }
}

/// What [`decide`] makes of one outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Decision {
    /// The backend to use, or `None` to keep the one in use.
    pub backend: Option<HistoryBackend>,
    /// What the view is told.
    pub notice: Option<ClipboardNotice>,
    /// Whether to probe again shortly.
    pub retry: bool,
}

/// The backend and the view's notice for one outcome, given the setting and
/// what the session's [`Selection`] already holds.
///
/// Tuna's history is used only when #481's [`Selection`] says the service
/// answered and #485's [`history::choose_backend`] agrees with the setting. A
/// refusal that holds for the session keeps the notice it was given.
pub(super) fn decide(
    outcome: Outcome,
    choice: UserChoice,
    selection: &Selection,
    previous: Option<ClipboardNotice>,
) -> Decision {
    if choice == UserChoice::PickedCompass {
        return Decision {
            backend: Some(HistoryBackend::Compass),
            notice: None,
            retry: false,
        };
    }
    let (probe, notice) = match outcome {
        Outcome::NoOwner => (Probe::NoOwner, None),
        Outcome::Disabled => (Probe::Disabled, Some(ClipboardNotice::Disabled)),
        Outcome::NotAllowed => (Probe::NotAllowed, Some(ClipboardNotice::NotAllowed)),
        Outcome::Granted => (Probe::Answered, Some(ClipboardNotice::DesktopHistory)),
        Outcome::Locked => (Probe::Answered, Some(ClipboardNotice::Locked)),
        Outcome::Transient => {
            return Decision {
                backend: None,
                notice: previous,
                retry: true,
            };
        }
    };
    let detected = selection.report(probe);
    let wanted = history::choose_backend(BackendFacts {
        service_present: outcome != Outcome::NoOwner,
        enabled: outcome != Outcome::Disabled,
        granted: probe == Probe::Answered,
        choice,
    });
    if detected == Detected::Tuna && wanted == HistoryBackend::Tuna {
        return Decision {
            backend: Some(HistoryBackend::Tuna),
            notice,
            retry: false,
        };
    }
    let refusal = |notice: &ClipboardNotice| {
        matches!(
            notice,
            ClipboardNotice::NotAllowed | ClipboardNotice::Disabled
        )
    };
    // An earlier refusal that still holds for the session keeps being said,
    // so asking again stays on offer.
    let notice = match notice {
        Some(notice) if refusal(&notice) => Some(notice),
        _ if selection.current().is_some() => previous.filter(refusal),
        _ => None,
    };
    Decision {
        backend: Some(HistoryBackend::Compass),
        notice,
        retry: false,
    }
}

/// Applies a decision to the service's state.
fn apply(control: &Control, decision: Decision) {
    let backend = match decision.backend {
        Some(backend) => backend,
        // Nothing decided yet and nothing learned: Compass's own, which is
        // what every other desktop has.
        None if !control.decided() => HistoryBackend::Compass,
        None => {
            control.desktop().set_notice(decision.notice);
            return;
        }
    };
    control.set_backend(backend, None);
    control.desktop().set_notice(decision.notice);
}

/// Takes in a refusal from a request made to Tuna's history, so the view
/// falls back at once rather than at the next probe.
pub(super) fn note_error(control: &Control, error: &HistoryError) {
    let desktop = control.desktop();
    let decision = decide(
        Outcome::of_error(error),
        control.choice(),
        &desktop.selection,
        desktop.notice(),
    );
    if decision.backend.is_some() || decision.notice != desktop.notice() {
        tracing::info!(
            error = error.kind(),
            "Tuna clipboard history refused a request"
        );
    }
    apply(control, decision);
}

/// What can be asked of the service while choosing, so [`decide`]'s inputs are
/// testable without a bus.
pub(super) trait Service {
    /// Whether the name has an owner.
    fn present(&self) -> impl Future<Output = bool> + Send;
    /// The `Enabled` property; any failure reads as off.
    fn enabled(&self) -> impl Future<Output = bool> + Send;
    /// `List(0, 1)`: whether Compass may read the history.
    fn access(&self) -> impl Future<Output = Result<(), HistoryError>> + Send;
}

impl Service for TunaHistory {
    fn present(&self) -> impl Future<Output = bool> + Send {
        self.service_present()
    }

    fn enabled(&self) -> impl Future<Output = bool> + Send {
        self.is_enabled()
    }

    async fn access(&self) -> Result<(), HistoryError> {
        self.list(0, 1).await.map(drop)
    }
}

/// Asks the service, in order, whether it is there, on, and open to Compass.
/// Without a grant the `List` call is what makes Tuna ask the person.
pub(super) async fn probe<S: Service>(service: &S) -> Outcome {
    let asked = async {
        if !service.present().await {
            return Outcome::NoOwner;
        }
        if !service.enabled().await {
            return Outcome::Disabled;
        }
        match service.access().await {
            Ok(()) => Outcome::Granted,
            Err(error) => Outcome::of_error(&error),
        }
    };
    tokio::time::timeout(PROBE_DEADLINE, asked)
        .await
        .unwrap_or(Outcome::NoOwner)
}

/// Keeps the backend choice current for the life of the engine.
pub(super) async fn supervise(control: Arc<Control>) {
    match TunaHistory::connect(HistoryConfig::default()).await {
        Ok(history) => supervise_with(control, history).await,
        Err(error) => {
            tracing::info!(
                error = error.kind(),
                "no session bus for Tuna clipboard history; Compass keeps the history"
            );
            apply(
                &control,
                Decision {
                    backend: Some(HistoryBackend::Compass),
                    notice: None,
                    retry: false,
                },
            );
        }
    }
}

/// [`supervise`] against a connected client.
pub(super) async fn supervise_with(control: Arc<Control>, history: TunaHistory) {
    let desktop = control.desktop();
    *lock(&desktop.client) = Some(history.clone());
    let _follow = AbortOnDrop(tokio::spawn(forget_on_change(
        Arc::clone(&control),
        history.clone(),
    )));
    let mut watcher = match Watcher::connect(&history).await {
        Ok(watcher) => Some(watcher),
        Err(error) => {
            tracing::info!(
                error = error.kind(),
                "cannot follow Tuna clipboard history; it is probed only when asked"
            );
            None
        }
    };
    let mut choices = control.choice_changes();
    let mut retries = 0u8;
    loop {
        let choice = *choices.borrow_and_update();
        let outcome = if choice == UserChoice::PickedCompass {
            Outcome::NoOwner
        } else {
            probe(&history).await
        };
        let decision = decide(outcome, choice, &desktop.selection, desktop.notice());
        apply(&control, decision);
        desktop.probed.send_modify(|n| *n = n.wrapping_add(1));
        retries = if decision.retry { retries + 1 } else { 0 };
        let retry = decision.retry && retries <= TRANSIENT_RETRIES;
        tokio::select! {
            change = next_change(&mut watcher) => match change {
                Some(Change::Owner) => {}
                Some(Change::Enabled) => desktop.selection.reset(),
                None => watcher = None,
            },
            changed = choices.changed() => {
                if changed.is_err() {
                    return;
                }
                desktop.selection.reset();
            }
            () = desktop.ask_again.notified() => desktop.selection.reset(),
            () = tokio::time::sleep(TRANSIENT_RETRY), if retry => {}
        }
    }
}

/// Forgets the session's refusal and asks the service again, waiting for
/// the answer. Without a grant, Tuna shows its access prompt; answering it
/// takes effect at the next ask.
pub(crate) async fn ask_again(control: &Control) {
    let desktop = control.desktop();
    if desktop.client().is_none() {
        // No supervisor is following the service: nothing to ask.
        return;
    }
    let mut probed = desktop.probed.subscribe();
    probed.borrow_and_update();
    desktop.ask_again.notify_one();
    let _ = tokio::time::timeout(ASK_AGAIN_DEADLINE, probed.changed()).await;
}

/// Aborts its task when dropped, so following the service ends with the
/// supervisor.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Drops the last listing whenever the service says the history changed. The
/// signal carries only a generation, so the next request lists again.
async fn forget_on_change(control: Arc<Control>, history: TunaHistory) {
    let mut changes = match history.changes().await {
        Ok(changes) => changes,
        Err(error) => {
            tracing::info!(
                error = error.kind(),
                "cannot follow Tuna history changes; listings are not cached across changes"
            );
            return;
        }
    };
    while changes.next().await.is_some() {
        control.desktop().forget_listing();
    }
    tracing::info!("Tuna history change stream ended; cached listings may go stale");
}

/// What made the backend worth probing again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Owner,
    Enabled,
}

async fn next_change(watcher: &mut Option<Watcher>) -> Option<Change> {
    match watcher {
        Some(watcher) => watcher.changed().await,
        None => std::future::pending().await,
    }
}

/// The service's owner and its `Enabled` property, as one stream of changes.
struct Watcher {
    owner: zbus::fdo::NameOwnerChangedStream,
    properties: zbus::fdo::PropertiesChangedStream,
}

impl Watcher {
    async fn connect(history: &TunaHistory) -> Result<Self, HistoryError> {
        let connection = history.connection();
        let dbus = zbus::fdo::DBusProxy::new(connection)
            .await
            .map_err(HistoryError::Call)?;
        let owner = dbus
            .receive_name_owner_changed_with_args(&[(0, history::HISTORY_SERVICE)])
            .await
            .map_err(HistoryError::Call)?;
        let properties = zbus::fdo::PropertiesProxy::builder(connection)
            .destination(history::HISTORY_SERVICE)
            .map_err(HistoryError::Call)?
            .path(history::HISTORY_PATH)
            .map_err(HistoryError::Call)?
            .build()
            .await
            .map_err(HistoryError::Call)?
            .receive_properties_changed()
            .await
            .map_err(HistoryError::Call)?;
        Ok(Self { owner, properties })
    }

    async fn changed(&mut self) -> Option<Change> {
        use futures_util::StreamExt as _;
        loop {
            tokio::select! {
                owner = self.owner.next() => {
                    owner?;
                    return Some(Change::Owner);
                }
                changed = self.properties.next() => {
                    let changed = changed?;
                    let Ok(args) = changed.args() else {
                        continue;
                    };
                    if args.interface_name.as_str() == history::HISTORY_INTERFACE
                        && (args.changed_properties.contains_key("Enabled")
                            || args.invalidated_properties.contains(&"Enabled"))
                    {
                        return Some(Change::Enabled);
                    }
                }
            }
        }
    }
}

/// The client to answer the view from: Tuna's history is the backend.
pub(crate) fn serving(control: &Control) -> Option<TunaHistory> {
    if control.is_tuna() {
        control.desktop().client()
    } else {
        None
    }
}

/// The client for an entry listed from Tuna's history, and its id there.
/// `None` for one of Compass's own entries.
pub(crate) fn entry_of(control: &Control, id: &str) -> Option<(Option<TunaHistory>, u64)> {
    let id = id.strip_prefix(ID_PREFIX)?.parse().ok()?;
    Some((control.desktop().client(), id))
}

/// One of Tuna's entries as a row. `None` for a kind version 1 of the
/// service does not send (it serves text and URLs, not images or files).
#[must_use]
pub(crate) fn entry(item: &HistoryItem) -> Option<ClipboardEntry> {
    let kind = match item.kind()? {
        ItemKind::Text => ClipboardKind::Text,
        ItemKind::Url => ClipboardKind::Link,
    };
    Some(ClipboardEntry {
        id: format!("{ID_PREFIX}{}", item.id),
        preview: compass_clipboard::ingest::preview(
            compass_clipboard::kind::OfferKind::Text,
            item.preview.as_bytes(),
        ),
        mime_type: item.mime_type().unwrap_or(history::TEXT_MIME).to_owned(),
        kind,
        pinned: false,
        updated_at: item.copied_at.saturating_mul(1000),
        url_host: if kind == ClipboardKind::Link {
            compass_clipboard::ingest::url_host(item.preview.as_bytes())
        } else {
            None
        },
    })
}

/// The rows for `query` and `kind`, newest first, at most `limit`. The query
/// is fuzzy, over the previews the service sends.
#[must_use]
pub(crate) fn rows(
    items: &[HistoryItem],
    query: &str,
    limit: u32,
    kind: Option<ClipboardKind>,
) -> Vec<ClipboardEntry> {
    let query = query.trim();
    items
        .iter()
        .filter(|item| {
            query.is_empty()
                || compass_search::Matcher::with_thread_local(|matcher| {
                    matcher.score(&item.preview, query).is_some()
                })
        })
        .filter_map(entry)
        .filter(|entry| kind.is_none_or(|kind| entry.kind == kind))
        .take(usize::try_from(limit).unwrap_or(usize::MAX))
        .collect()
}

/// The detail pane for one of Tuna's entries.
#[must_use]
pub(crate) fn detail_of(item: &HistoryItem) -> Option<ClipboardDetail> {
    let row = entry(item)?;
    Some(ClipboardDetail {
        id: row.id,
        mime_type: row.mime_type,
        kind: row.kind,
        size: item
            .size()
            .and_then(|size| i64::try_from(size).ok())
            .unwrap_or_else(|| i64::try_from(item.preview.len()).unwrap_or(i64::MAX)),
        // The service sends no digest, and fetching every entry to make one
        // would spend its rate limit.
        md5: String::new(),
        updated_at: row.updated_at,
        encrypted: false,
        keywords: String::new(),
        pinned: false,
    })
}

/// What the view is told when Tuna's history refused, in the person's terms.
#[must_use]
pub(crate) fn refusal_message(error: &HistoryError) -> &'static str {
    match error {
        HistoryError::NotAllowed => {
            "Tuna Desktop has not shared its clipboard history with Compass. Choose Ask again \
             in the actions, then allow Compass when Tuna Desktop asks."
        }
        HistoryError::Disabled => {
            "Clipboard history is turned off in Tuna Desktop. Turn it on in Settings to see it \
             here."
        }
        HistoryError::Locked => "Clipboard history is hidden while the screen is locked.",
        HistoryError::NotFound => "That clipboard entry is no longer in the history.",
        HistoryError::TooBusy => "Clipboard history is busy. Try again in a moment.",
        HistoryError::Unavailable | HistoryError::Timeout { .. } => {
            "Tuna Desktop's clipboard history is not answering."
        }
        _ => "Tuna Desktop's clipboard history could not be read.",
    }
}

/// A refusal as the view's error, after the backend has taken it in.
fn refused(control: &Control, error: &HistoryError) -> Response {
    note_error(control, error);
    if matches!(error, HistoryError::NotFound) {
        // The view still shows an entry the service has dropped: list again
        // rather than serve it from the last listing.
        control.desktop().forget_listing();
    }
    let kind = match error {
        HistoryError::NotFound => ErrorKind::BadRequest,
        HistoryError::NotAllowed | HistoryError::Disabled | HistoryError::Locked => {
            ErrorKind::Unsupported
        }
        _ => ErrorKind::Internal,
    };
    Response::Error(ProtocolError::new(kind, refusal_message(error)))
}

fn gone() -> Response {
    Response::Error(ProtocolError::new(
        ErrorKind::BadRequest,
        "That clipboard entry is no longer in the history.",
    ))
}

/// Notes that a call went through: a lock that has lifted no longer needs
/// saying.
fn answered(control: &Control) {
    let desktop = control.desktop();
    if desktop.notice() == Some(ClipboardNotice::Locked) {
        desktop.set_notice(Some(ClipboardNotice::DesktopHistory));
    }
}

/// `List`, tried again with a growing wait while the service is too busy.
async fn list_patiently(client: &TunaHistory) -> Result<Vec<HistoryItem>, HistoryError> {
    let mut wait = BUSY_BACKOFF;
    for _ in 0..BUSY_RETRIES {
        match client.list(0, LIST_ALL).await {
            Err(HistoryError::TooBusy) => {
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
            other => return other,
        }
    }
    client.list(0, LIST_ALL).await
}

async fn listing(
    control: &Control,
    client: &TunaHistory,
) -> Result<Arc<Vec<HistoryItem>>, Response> {
    let desktop = control.desktop();
    let started = desktop.generation.load(std::sync::atomic::Ordering::SeqCst);
    match list_patiently(client).await {
        Ok(items) => {
            answered(control);
            let items = Arc::new(items);
            let mut listing = lock(&desktop.listing);
            if desktop.generation.load(std::sync::atomic::Ordering::SeqCst) == started {
                *listing = Arc::clone(&items);
            }
            Ok(items)
        }
        Err(error) => Err(refused(control, &error)),
    }
}

/// `ClipboardHistory` from Tuna's history.
pub(crate) async fn list(
    control: &Control,
    client: &TunaHistory,
    query: &str,
    limit: u32,
    kind: Option<ClipboardKind>,
) -> Response {
    match listing(control, client).await {
        Ok(items) => Response::ClipboardHistory {
            entries: rows(&items, query, limit, kind),
        },
        Err(refusal) => refusal,
    }
}

async fn item(control: &Control, client: &TunaHistory, id: u64) -> Result<HistoryItem, Response> {
    if let Some(item) = control.desktop().cached(id) {
        return Ok(item);
    }
    let items = listing(control, client).await?;
    items
        .iter()
        .find(|item| item.id == id)
        .cloned()
        .ok_or_else(gone)
}

/// `ClipboardDetail` for one of Tuna's entries.
pub(crate) async fn detail(control: &Control, client: Option<TunaHistory>, id: u64) -> Response {
    let Some(client) = client else {
        return gone();
    };
    match item(control, &client, id).await {
        Ok(item) => {
            detail_of(&item).map_or_else(gone, |detail| Response::ClipboardDetail { detail })
        }
        Err(refusal) => refusal,
    }
}

/// One of Tuna's entries in full, as `(mime type, bytes)`.
async fn bytes(
    control: &Control,
    client: &TunaHistory,
    id: u64,
) -> Result<(String, Vec<u8>), Response> {
    let item = item(control, client, id).await?;
    if let Some(whole) = item.complete_preview() {
        return Ok((history::TEXT_MIME.to_owned(), whole.as_bytes().to_vec()));
    }
    match client.get(id, history::TEXT_MIME).await {
        Ok(data) => Ok((history::TEXT_MIME.to_owned(), data)),
        Err(error) => Err(refused(control, &error)),
    }
}

/// `ClipboardContent` for one of Tuna's entries.
pub(crate) async fn content(control: &Control, client: Option<TunaHistory>, id: u64) -> Response {
    let Some(client) = client else {
        return gone();
    };
    match bytes(control, &client, id).await {
        Ok((mime_type, data)) => Response::ClipboardContent { mime_type, data },
        Err(refusal) => refusal,
    }
}

/// `ClipboardPaste` for one of Tuna's entries: Tuna makes it the clipboard
/// and pastes it into the window focus lands on once the launcher hides,
/// with Ctrl+Shift+V for `terminals`.
pub(crate) async fn paste(
    control: &Control,
    client: Option<TunaHistory>,
    id: u64,
    terminals: &[&str],
) -> Response {
    let Some(client) = client else {
        return gone();
    };
    match client.paste(id, terminals).await {
        Ok(()) => Response::Ack,
        Err(error) => refused(control, &error),
    }
}

/// `ClipboardRemove` for one of Tuna's entries.
pub(crate) async fn remove(control: &Control, client: Option<TunaHistory>, id: u64) -> Response {
    let Some(client) = client else {
        return gone();
    };
    match client.delete(id).await {
        Ok(()) => Response::Ack,
        Err(error) => refused(control, &error),
    }
}

/// `ClipboardRemoveAll` while Tuna's history is the backend.
pub(crate) async fn remove_all(control: &Control, client: &TunaHistory) -> Response {
    match client.clear().await {
        Ok(()) => Response::Ack,
        Err(error) => refused(control, &error),
    }
}

/// Pins and keywords are kept by Compass's own history; Tuna's has neither
/// yet (a Compass-side table is #480's follow-up).
#[must_use]
pub(crate) fn not_kept() -> Response {
    Response::Error(ProtocolError::new(
        ErrorKind::Unsupported,
        "Tuna Desktop's clipboard history does not keep pins or keywords yet.",
    ))
}

#[cfg(test)]
mod tests;
