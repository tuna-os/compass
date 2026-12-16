//! Tuna Desktop: detecting it, and choosing a backend for each capability.
//!
//! Compass is a general-purpose launcher. Tuna support is an optional layer
//! that turns on only where Tuna is found, and everything that names Tuna
//! lives here, in a Linux-bound crate, so `compass-core` and `compass-ui`
//! never do.
//!
//! Two rules:
//!
//! * The desktop name is for hints only ([`desktop_is_tuna`]): `compass
//!   doctor` and the hotkey guide say that no extension is needed and that
//!   access is granted in Tuna's prompt.
//! * A backend is chosen by probing for it, never by the desktop name
//!   ([`choose`]). A Tuna session whose clipboard service has no owner uses
//!   Compass's own backend, and so does a session where Tuna answered
//!   `Disabled` or `NotAllowed` once ([`Selection`]).

use std::sync::atomic::{AtomicBool, Ordering};

/// The bus name Tuna's shell owns.
pub const SHELL_BUS_NAME: &str = "org.tuna.Shell";

/// Tuna's clipboard history interface, served on [`SHELL_BUS_NAME`].
pub const CLIPBOARD_HISTORY_INTERFACE: &str = "org.tuna.Shell.ClipboardHistory1";

/// Whether `$XDG_CURRENT_DESKTOP` (a `:`-separated list) names Tuna, as in
/// `Tuna:GNOME`. Case-insensitive.
#[must_use]
pub fn desktop_is_tuna(current_desktop: Option<&str>) -> bool {
    current_desktop.is_some_and(|desktops| {
        desktops
            .split(':')
            .any(|desktop| desktop.eq_ignore_ascii_case("tuna"))
    })
}

/// Whether this is a Tuna session: the desktop name says so, or somebody owns
/// [`SHELL_BUS_NAME`]. Check it before GNOME, since Tuna sets `Tuna:GNOME`.
#[must_use]
pub fn is_tuna(current_desktop: Option<&str>, shell_has_owner: bool) -> bool {
    shell_has_owner || desktop_is_tuna(current_desktop)
}

/// What asking Tuna for a capability turned up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Probe {
    /// The service has an owner and answered.
    Answered,
    /// Nobody owns the service's bus name.
    NoOwner,
    /// The service answered that the capability is turned off.
    Disabled,
    /// The service answered that Compass has not been granted access.
    NotAllowed,
}

/// Who serves a capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The Tuna service.
    Tuna,
    /// Compass's own backend.
    Compass,
}

/// The backend for one probe result: Tuna only when it answered.
#[must_use]
pub const fn choose(probe: Probe) -> Backend {
    match probe {
        Probe::Answered => Backend::Tuna,
        Probe::NoOwner | Probe::Disabled | Probe::NotAllowed => Backend::Compass,
    }
}

/// One capability's choice for the session.
///
/// Once Tuna has refused, Compass's own backend serves the rest of the
/// session, so a prompt the person declined does not come back on every
/// request.
#[derive(Debug, Default)]
pub struct Selection {
    fell_back: AtomicBool,
}

impl Selection {
    /// A selection that has not fallen back yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            fell_back: AtomicBool::new(false),
        }
    }

    /// Records a probe or an answer and returns the backend to use now.
    pub fn report(&self, probe: Probe) -> Backend {
        let backend = choose(probe);
        if matches!(probe, Probe::Disabled | Probe::NotAllowed) {
            self.fell_back.store(true, Ordering::Relaxed);
        }
        if self.fell_back.load(Ordering::Relaxed) {
            Backend::Compass
        } else {
            backend
        }
    }

    /// The backend to use for a request made before any probe result.
    #[must_use]
    pub fn current(&self) -> Option<Backend> {
        self.fell_back
            .load(Ordering::Relaxed)
            .then_some(Backend::Compass)
    }
}

/// The GSettings schema Tuna's shell keeps its settings in.
pub const SHELL_SETTINGS_SCHEMA: &str = "org.tuna.shell";

/// The key in [`SHELL_SETTINGS_SCHEMA`] that holds the default coding agent's
/// id, shared with Compass's `agent.default` (tuna-desktop#1912).
pub const DEFAULT_AGENT_KEY: &str = "default-agent";

/// Tuna's default coding agent, read where Tuna is found
/// ([`compass_platform::DesktopAgentSetting`]).
///
/// The probe is the setting itself: on a session that is Tuna's (its bus
/// name has an owner, or the desktop name says so), the key is read through
/// the Settings portal's `ReadOne`, which works inside the Flatpak, and then
/// with `gsettings` on the host. A session where neither answers, Tuna or
/// not, leaves the choice to Compass's own setting.
#[derive(Debug, Clone, Copy, Default)]
pub struct TunaDefaultAgent;

impl compass_platform::DesktopAgentSetting for TunaDefaultAgent {
    fn default_agent(&self) -> compass_platform::DesktopAgentFuture<'_> {
        Box::pin(read_default_agent())
    }
}

async fn read_default_agent() -> Option<String> {
    let connection = zbus::Connection::session().await.ok()?;
    let has_owner = match zbus::fdo::DBusProxy::new(&connection).await {
        Ok(proxy) => match zbus::names::BusName::try_from(SHELL_BUS_NAME) {
            Ok(name) => proxy.name_has_owner(name).await.unwrap_or(false),
            Err(_) => false,
        },
        Err(_) => false,
    };
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
    if !is_tuna(desktop.as_deref(), has_owner) {
        return None;
    }
    if let Some(value) = read_through_portal(&connection).await {
        return Some(value);
    }
    tokio::task::spawn_blocking(read_through_gsettings)
        .await
        .ok()
        .flatten()
}

async fn read_through_portal(connection: &zbus::Connection) -> Option<String> {
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "ReadOne",
            &(SHELL_SETTINGS_SCHEMA, DEFAULT_AGENT_KEY),
        )
        .await
        .map_err(
            |err| tracing::debug!(%err, "the Settings portal did not give Tuna's default agent"),
        )
        .ok()?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    String::try_from(value).ok()
}

fn read_through_gsettings() -> Option<String> {
    let output = crate::host_command("gsettings")
        .args(["get", SHELL_SETTINGS_SCHEMA, DEFAULT_AGENT_KEY])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_gvariant_string(&String::from_utf8_lossy(&output.stdout))
}

/// A string as `gsettings get` prints it, in GVariant text form: `'claude'`,
/// or `"it's"` when it holds a single quote, with backslash escapes. `None`
/// for anything that is not a quoted string.
#[must_use]
pub fn parse_gvariant_string(text: &str) -> Option<String> {
    let text = text.trim();
    let quote = text.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let inner = text.strip_prefix(quote)?.strip_suffix(quote)?;
    let mut value = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => value.push(chars.next()?),
            c if c == quote => return None,
            c => value.push(c),
        }
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_tuna_from_the_desktop_list() {
        assert!(desktop_is_tuna(Some("Tuna:GNOME")));
        assert!(desktop_is_tuna(Some("tuna")));
        assert!(!desktop_is_tuna(Some("GNOME")));
        assert!(!desktop_is_tuna(Some("KDE")));
        assert!(!desktop_is_tuna(Some("TunaLike")));
        assert!(!desktop_is_tuna(None));
    }

    #[test]
    fn an_owned_bus_name_makes_it_tuna_whatever_the_desktop_says() {
        assert!(is_tuna(Some("GNOME"), true));
        assert!(is_tuna(Some("Tuna:GNOME"), false));
        assert!(!is_tuna(Some("KDE"), false));
    }

    #[test]
    fn only_an_answering_service_is_used() {
        assert_eq!(choose(Probe::Answered), Backend::Tuna);
        for probe in [Probe::NoOwner, Probe::Disabled, Probe::NotAllowed] {
            assert_eq!(choose(probe), Backend::Compass, "{probe:?}");
        }
    }

    #[test]
    fn a_refusal_holds_for_the_session() {
        let selection = Selection::new();
        assert_eq!(selection.current(), None);
        assert_eq!(selection.report(Probe::Answered), Backend::Tuna);
        assert_eq!(selection.report(Probe::NotAllowed), Backend::Compass);
        assert_eq!(selection.report(Probe::Answered), Backend::Compass);
        assert_eq!(selection.current(), Some(Backend::Compass));
    }

    #[test]
    fn gsettings_strings_are_read_and_anything_else_is_not() {
        assert_eq!(
            parse_gvariant_string("'claude'\n").as_deref(),
            Some("claude")
        );
        assert_eq!(parse_gvariant_string("''").as_deref(), Some(""));
        assert_eq!(parse_gvariant_string("\"it's\"").as_deref(), Some("it's"));
        assert_eq!(parse_gvariant_string(r"'a\'b'").as_deref(), Some("a'b"));
        for bad in ["", "claude", "'open", "@ms nothing", "'a'b'", "'\\'"] {
            assert_eq!(parse_gvariant_string(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_missing_service_does_not_latch() {
        let selection = Selection::new();
        assert_eq!(selection.report(Probe::NoOwner), Backend::Compass);
        assert_eq!(selection.report(Probe::Answered), Backend::Tuna);
    }
}
