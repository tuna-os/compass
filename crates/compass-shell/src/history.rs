//! Client for Tuna Desktop's shell-owned clipboard history,
//! `org.tuna.Shell.ClipboardHistory1`.
//!
//! This is an optional backend. Compass's own store (`compass-clipboard`)
//! stays the default everywhere; [`choose_backend`] says when the Tuna one
//! takes over. While it does, Compass records no copies itself, so there is
//! one history, and Tuna's privacy rules (no concealed or sensitive items,
//! nothing while locked) apply to it.
//!
//! [`TunaHistory`] speaks to the service directly and does not go through
//! [`ShellClient`](crate::ShellClient): it lives on its own bus name, not
//! behind `org.gnome.Shell`.

use std::collections::HashMap;
use std::time::Duration;

use zbus::proxy::CacheProperties;

use crate::proxy::ClipboardHistoryProxy;
use zbus::Connection;
use zbus::zvariant::OwnedValue;

/// Well-known bus name of the history service.
pub const HISTORY_SERVICE: &str = "org.tuna.Shell.ClipboardHistory";
/// Object path of the history service.
pub const HISTORY_PATH: &str = "/org/tuna/Shell/ClipboardHistory";
/// Interface name of the history service.
pub const HISTORY_INTERFACE: &str = "org.tuna.Shell.ClipboardHistory1";
/// Longest preview the service returns, in bytes.
pub const MAX_PREVIEW_BYTES: usize = 1024;

/// One row of the wire reply of `List`: id, kind, copy time, preview, extras.
pub(crate) type WireItem = (u64, String, i64, String, HashMap<String, OwnedValue>);

/// One history entry, as `List` returns it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct HistoryItem {
    /// The service's id; the key for every other call, and for Compass's
    /// pin and keyword table.
    pub id: u64,
    /// What the entry is. Version 1 of the service sends `text` or `url`
    /// only; anything else is from a newer service and is for the caller to
    /// leave out ([`HistoryItem::kind`]).
    pub kind: String,
    /// When it was copied, in seconds since the Unix epoch.
    pub copied_at: i64,
    /// At most [`MAX_PREVIEW_BYTES`] of it.
    pub preview: String,
    /// Further per-item data the service chose to add.
    pub extras: HashMap<String, OwnedValue>,
}

/// What an entry is, of the kinds this client understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// Text.
    Text,
    /// Text that is a URL.
    Url,
}

impl HistoryItem {
    /// An entry as `List` would return it, for fakes and tests.
    #[must_use]
    pub fn new(
        id: u64,
        kind: impl Into<String>,
        copied_at: i64,
        preview: impl Into<String>,
        extras: HashMap<String, OwnedValue>,
    ) -> Self {
        Self {
            id,
            kind: kind.into(),
            copied_at,
            preview: preview.into(),
            extras,
        }
    }

    /// The entry's kind, or `None` for one this client does not know (the
    /// service sends `text` and `url`; images and files are not served).
    #[must_use]
    pub fn kind(&self) -> Option<ItemKind> {
        match self.kind.as_str() {
            "text" => Some(ItemKind::Text),
            "url" => Some(ItemKind::Url),
            _ => None,
        }
    }

    /// The `mime-type` extra: the type the entry was copied as.
    #[must_use]
    pub fn mime_type(&self) -> Option<&str> {
        self.extras
            .get("mime-type")
            .and_then(|value| <&str>::try_from(value).ok())
    }

    /// The `size` extra: the whole entry's length in bytes.
    #[must_use]
    pub fn size(&self) -> Option<u64> {
        self.extras
            .get("size")
            .and_then(|value| u64::try_from(value).ok())
    }

    /// The whole entry, when the preview already is all of it, so it need
    /// not be fetched with [`TunaHistory::get`].
    #[must_use]
    pub fn complete_preview(&self) -> Option<&str> {
        let size = usize::try_from(self.size()?).ok()?;
        (size == self.preview.len()).then_some(self.preview.as_str())
    }
}

/// The type [`TunaHistory::get`] asks for an entry's text in; the service
/// offers every entry as UTF-8 text.
pub const TEXT_MIME: &str = "text/plain;charset=utf-8";

/// Why a call failed, in the terms the fallback logic needs.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HistoryError {
    /// The user has not granted access yet (the service prompts once), or
    /// denied it. Fall back to Compass's own store if it was denied.
    #[error("clipboard history access is not allowed")]
    NotAllowed,
    /// The history is switched off. Fall back, optionally with a hint.
    #[error("clipboard history is disabled")]
    Disabled,
    /// The screen is locked.
    #[error("the session is locked")]
    Locked,
    /// The entry is gone.
    #[error("no such clipboard history entry")]
    NotFound,
    /// More than the service's 20 calls per second.
    #[error("clipboard history is busy")]
    TooBusy,
    /// Nobody owns the service name.
    #[error("clipboard history service is not running")]
    Unavailable,
    /// The service did not answer in time.
    #[error("clipboard history did not answer `{method}` within {timeout:?}")]
    Timeout {
        /// Method that hung.
        method: &'static str,
        /// Deadline that elapsed.
        timeout: Duration,
    },
    /// Any other failure.
    #[error("D-Bus call to clipboard history failed")]
    Call(#[source] zbus::Error),
}

impl HistoryError {
    /// A short, stable name for the error kind, for logs.
    ///
    /// Deliberately carries no detail: a log line must never contain
    /// clipboard content.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::NotAllowed => "not-allowed",
            Self::Disabled => "disabled",
            Self::Locked => "locked",
            Self::NotFound => "not-found",
            Self::TooBusy => "too-busy",
            Self::Unavailable => "unavailable",
            Self::Timeout { .. } => "timeout",
            Self::Call(_) => "call",
        }
    }

    /// Whether Compass should use its own store instead.
    pub fn should_fall_back(&self) -> bool {
        matches!(
            self,
            Self::NotAllowed | Self::Disabled | Self::Unavailable | Self::Timeout { .. }
        )
    }

    fn classify(err: zbus::Error) -> Self {
        let name = match &err {
            zbus::Error::MethodError(name, ..) => name.as_str().to_owned(),
            zbus::Error::FDO(fdo)
                if matches!(
                    **fdo,
                    zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_)
                ) =>
            {
                return Self::Unavailable;
            }
            _ => return Self::Call(err),
        };
        match name.rsplit('.').next().unwrap_or_default() {
            "NotAllowed" => Self::NotAllowed,
            "Disabled" => Self::Disabled,
            "Locked" => Self::Locked,
            "NotFound" => Self::NotFound,
            "TooBusy" => Self::TooBusy,
            "ServiceUnknown" | "NameHasNoOwner" => Self::Unavailable,
            _ => Self::Call(err),
        }
    }
}

/// What the user has said about the Tuna backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UserChoice {
    /// Nothing yet: the service's own grant decides.
    #[default]
    Unset,
    /// Picked in Compass's settings.
    PickedTuna,
    /// Access was denied, or Compass's own store was picked.
    PickedCompass,
}

/// Which store feeds the clipboard view.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// `compass-clipboard`, with the monitor and the GNOME helper extension.
    #[default]
    Compass,
    /// The Tuna shell's history.
    Tuna,
}

/// The facts [`choose_backend`] needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendFacts {
    /// `org.tuna.Shell.ClipboardHistory` has an owner.
    pub service_present: bool,
    /// Its `Enabled` property.
    pub enabled: bool,
    /// Compass has been granted access (a `List` call has not been refused).
    pub granted: bool,
    /// The user's setting.
    pub choice: UserChoice,
}

/// Use Tuna only if the service has an owner, is enabled, and the user has
/// granted access or picked it in settings. A user who picked Compass's own
/// store always gets it.
pub fn choose_backend(facts: BackendFacts) -> Backend {
    let usable = facts.service_present && facts.enabled;
    let wanted = match facts.choice {
        UserChoice::PickedCompass => false,
        UserChoice::PickedTuna => true,
        UserChoice::Unset => facts.granted,
    };
    if usable && wanted {
        Backend::Tuna
    } else {
        Backend::Compass
    }
}

/// Where to find the service.
#[derive(Debug, Clone)]
pub struct HistoryConfig {
    /// Explicit bus address; `None` is the ambient session bus.
    pub address: Option<String>,
    /// Well-known name.
    pub service: String,
    /// Object path.
    pub path: String,
    /// Deadline for any one call. `Paste` waits up to 2 s for focus inside
    /// the service, so the default leaves room for that.
    pub call_timeout: Duration,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            address: None,
            service: HISTORY_SERVICE.to_owned(),
            path: HISTORY_PATH.to_owned(),
            call_timeout: Duration::from_secs(5),
        }
    }
}

/// Async client for the history service. Cheap to clone.
#[derive(Clone)]
pub struct TunaHistory {
    conn: Connection,
    config: HistoryConfig,
}

impl std::fmt::Debug for TunaHistory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TunaHistory")
            .field("service", &self.config.service)
            .finish_non_exhaustive()
    }
}

impl TunaHistory {
    /// Connect to the bus. Succeeds whether or not the service is running.
    pub async fn connect(config: HistoryConfig) -> Result<Self, HistoryError> {
        let conn = match &config.address {
            Some(addr) => {
                zbus::connection::Builder::address(addr.as_str())
                    .map_err(HistoryError::Call)?
                    .build()
                    .await
            }
            None => Connection::session().await,
        }
        .map_err(HistoryError::Call)?;
        Ok(Self { conn, config })
    }

    /// The bus connection, for watching the service's owner and properties.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// Whether the history service's bus name currently has an owner.
    ///
    /// Never fails: any error means "not present", which is the fallback case.
    pub async fn service_present(&self) -> bool {
        let Ok(dbus) = zbus::fdo::DBusProxy::new(&self.conn).await else {
            return false;
        };
        let Ok(name) = zbus::names::BusName::try_from(self.config.service.as_str()) else {
            return false;
        };
        dbus.name_has_owner(name).await.unwrap_or(false)
    }

    async fn proxy(&self) -> Result<ClipboardHistoryProxy<'static>, HistoryError> {
        ClipboardHistoryProxy::builder(&self.conn)
            .destination(self.config.service.clone())
            .and_then(|b| b.path(self.config.path.clone()))
            .map_err(HistoryError::Call)?
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .map_err(HistoryError::Call)
    }

    async fn bounded<T>(
        &self,
        method: &'static str,
        fut: impl std::future::Future<Output = zbus::Result<T>>,
    ) -> Result<T, HistoryError> {
        let timeout = self.config.call_timeout;
        match tokio::time::timeout(timeout, fut).await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(err)) => Err(HistoryError::classify(err)),
            Err(_) => Err(HistoryError::Timeout { method, timeout }),
        }
    }

    /// Whether the service has an owner and is switched on.
    ///
    /// Never fails: any error means "not usable", which is the fallback case.
    pub async fn is_enabled(&self) -> bool {
        let Ok(proxy) = self.proxy().await else {
            return false;
        };
        self.bounded("Enabled", proxy.enabled())
            .await
            .unwrap_or(false)
    }

    /// Entries, newest first.
    pub async fn list(&self, offset: u32, limit: u32) -> Result<Vec<HistoryItem>, HistoryError> {
        let proxy = self.proxy().await?;
        let rows = self.bounded("List", proxy.list(offset, limit)).await?;
        Ok(rows
            .into_iter()
            .map(|(id, kind, copied_at, preview, extras)| HistoryItem {
                id,
                kind,
                copied_at,
                preview: truncate_preview(preview),
                extras,
            })
            .collect())
    }

    /// The full content of an entry in `mime`, for search.
    pub async fn get(&self, id: u64, mime: &str) -> Result<Vec<u8>, HistoryError> {
        let proxy = self.proxy().await?;
        self.bounded("Get", proxy.get(id, mime)).await
    }

    /// Make an entry the current clipboard.
    pub async fn select(&self, id: u64) -> Result<(), HistoryError> {
        let proxy = self.proxy().await?;
        self.bounded("Select", proxy.select(id)).await
    }

    /// Make an entry the clipboard and paste it into the window focus lands
    /// on, with Ctrl+Shift+V for the listed app ids.
    pub async fn paste(&self, id: u64, shift_app_ids: &[&str]) -> Result<(), HistoryError> {
        let proxy = self.proxy().await?;
        self.bounded("Paste", proxy.paste(id, shift_app_ids)).await
    }

    /// Remove one entry.
    pub async fn delete(&self, id: u64) -> Result<(), HistoryError> {
        let proxy = self.proxy().await?;
        self.bounded("Delete", proxy.delete(id)).await
    }

    /// Remove every entry.
    pub async fn clear(&self) -> Result<(), HistoryError> {
        let proxy = self.proxy().await?;
        self.bounded("Clear", proxy.clear()).await
    }

    /// Subscribe to `Changed`. The signal carries only a generation counter:
    /// re-run [`list`](Self::list) when it fires.
    pub async fn changes(&self) -> Result<ChangedStream, HistoryError> {
        let proxy = self.proxy().await?;
        let inner = proxy
            .receive_changed()
            .await
            .map_err(HistoryError::classify)?;
        Ok(ChangedStream(inner))
    }
}

/// Stream of `Changed` generations.
pub struct ChangedStream(crate::proxy::ChangedStream);

impl ChangedStream {
    /// Next generation, or `None` when the connection closes.
    pub async fn next(&mut self) -> Option<u64> {
        use zbus::export::futures_core::Stream;
        let stream = &mut self.0;
        let msg = std::future::poll_fn(|cx| std::pin::Pin::new(&mut *stream).poll_next(cx)).await?;
        msg.args().ok().map(|a| *a.generation())
    }
}

fn truncate_preview(mut preview: String) -> String {
    if preview.len() > MAX_PREVIEW_BYTES {
        let mut end = MAX_PREVIEW_BYTES;
        while !preview.is_char_boundary(end) {
            end -= 1;
        }
        preview.truncate(end);
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(present: bool, enabled: bool, granted: bool, choice: UserChoice) -> BackendFacts {
        BackendFacts {
            service_present: present,
            enabled,
            granted,
            choice,
        }
    }

    #[test]
    fn tuna_needs_owner_enabled_and_consent() {
        use UserChoice::*;
        assert_eq!(
            choose_backend(facts(true, true, true, Unset)),
            Backend::Tuna
        );
        assert_eq!(
            choose_backend(facts(true, true, false, PickedTuna)),
            Backend::Tuna
        );
        assert_eq!(
            choose_backend(facts(false, true, true, PickedTuna)),
            Backend::Compass
        );
        assert_eq!(
            choose_backend(facts(true, false, true, PickedTuna)),
            Backend::Compass
        );
        assert_eq!(
            choose_backend(facts(true, true, false, Unset)),
            Backend::Compass
        );
        assert_eq!(
            choose_backend(facts(true, true, true, PickedCompass)),
            Backend::Compass
        );
    }

    #[test]
    fn previews_are_cut_on_a_char_boundary() {
        let long = "é".repeat(MAX_PREVIEW_BYTES);
        let cut = truncate_preview(long);
        assert!(cut.len() <= MAX_PREVIEW_BYTES);
        assert!(cut.chars().all(|c| c == 'é'));
        assert_eq!(truncate_preview("short".into()), "short");
    }

    #[test]
    fn fallback_errors() {
        assert!(HistoryError::NotAllowed.should_fall_back());
        assert!(HistoryError::Disabled.should_fall_back());
        assert!(!HistoryError::NotFound.should_fall_back());
        assert!(!HistoryError::TooBusy.should_fall_back());
        assert_eq!(HistoryError::NotAllowed.kind(), "not-allowed");
        assert_eq!(
            HistoryError::Timeout {
                method: "List",
                timeout: Duration::from_secs(1),
            }
            .kind(),
            "timeout"
        );
    }
}
