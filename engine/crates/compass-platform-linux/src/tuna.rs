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

/// Tuna's clipboard history interface, served on its own bus name,
/// `org.tuna.Shell.ClipboardHistory` (`compass_shell::history`).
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

    /// Forgets an earlier refusal, so the next probe decides afresh: the
    /// person asked to be asked again, or turned the capability back on.
    pub fn reset(&self) {
        self.fell_back.store(false, Ordering::Relaxed);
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
/// id, shared with Compass's `ai.default_agent` (tuna-desktop#1912).
pub const DEFAULT_AGENT_KEY: &str = "default-agent";

/// The GSettings schema of Agents (`org.tunaos.Agents`, tuna-os/agents),
/// which keeps the same choice where Tuna's key is not installed.
pub const AGENTS_SETTINGS_SCHEMA: &str = "org.tunaos.Agents";

/// The keyfile group [`AGENTS_SETTINGS_SCHEMA`] is stored under by GLib's
/// keyfile backend, which the Agents Flatpak uses (it has no dconf access).
pub const AGENTS_KEYFILE_GROUP: &str = "org/tunaos/Agents";

/// The desktop's default coding agent
/// ([`compass_platform::DesktopAgentSetting`]), first answer wins:
///
/// 1. Tuna's `org.tuna.shell default-agent`: on a session that is Tuna's
///    (its bus name has an owner, or the desktop name says so) through the
///    Settings portal's `ReadOne`, which works inside the Flatpak; otherwise
///    with `gsettings` on the host, where the schema is installed.
/// 2. Agents' own `org.tunaos.Agents default-agent`, where its schema is
///    installed on the host, or else from the Agents Flatpak's settings
///    keyfile.
///
/// Neither answering leaves the choice to Compass's own setting.
#[derive(Debug, Clone, Copy, Default)]
pub struct DesktopDefaultAgent;

impl compass_platform::DesktopAgentSetting for DesktopDefaultAgent {
    fn default_agent(&self) -> compass_platform::DesktopAgentFuture<'_> {
        Box::pin(read_default_agent())
    }
}

async fn read_default_agent() -> Option<String> {
    if let Some(value) = read_tuna_through_portal().await {
        return Some(value);
    }
    tokio::task::spawn_blocking(desktop_default_agent_blocking)
        .await
        .ok()
        .flatten()
}

async fn read_tuna_through_portal() -> Option<String> {
    let connection = zbus::Connection::session().await.ok()?;
    let has_owner = match zbus::fdo::DBusProxy::new(&connection).await {
        Ok(proxy) => match zbus::names::BusName::try_from(SHELL_BUS_NAME) {
            Ok(name) => proxy.name_has_owner(name).await.unwrap_or(false),
            Err(_) => false,
        },
        Err(_) => false,
    };
    let desktop = compass_xdg::xdg_dirs::current_desktops().join(":");
    if !is_tuna(Some(&desktop), has_owner) {
        return None;
    }
    read_through_portal(&connection).await
}

/// [`DesktopDefaultAgent`] without the portal, for a caller off the async
/// runtime: Tuna's key with `gsettings` on the host, then Agents' setting.
/// Blocking: it runs `gsettings` and reads a file.
#[must_use]
pub fn desktop_default_agent_blocking() -> Option<String> {
    read_through_gsettings(SHELL_SETTINGS_SCHEMA).or_else(read_agents_default_agent)
}

/// Agents' setting: the host's schema, else the Flatpak's keyfile. Blocking.
fn read_agents_default_agent() -> Option<String> {
    if let Some(value) = read_through_gsettings(AGENTS_SETTINGS_SCHEMA) {
        return Some(value);
    }
    let path = compass_xdg::xdg_dirs::home_dir()?
        .join(".var/app")
        .join(AGENTS_SETTINGS_SCHEMA)
        .join("config/glib-2.0/settings/keyfile");
    let bytes = compass_core::file_read::read(path, KEYFILE_LIMIT).ok()?;
    agents_keyfile_value(&String::from_utf8_lossy(&bytes))
}

/// The most of the Agents Flatpak's settings keyfile that is read.
const KEYFILE_LIMIT: u64 = 64 * 1024;

/// `default-agent` in a GLib settings keyfile, `None` when it is not set
/// there (the app's default, no agent, is then not written down).
#[must_use]
pub fn agents_keyfile_value(text: &str) -> Option<String> {
    let reader = compass_xdg::Reader::parse(text, compass_xdg::Locale::default());
    let raw = reader
        .group(AGENTS_KEYFILE_GROUP)?
        .raw_unlocalized(DEFAULT_AGENT_KEY)?;
    parse_gvariant_string(raw)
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

/// `schema`'s `default-agent` with `gsettings` on the host, `None` when the
/// schema is not installed there. Blocking.
fn read_through_gsettings(schema: &str) -> Option<String> {
    let output = crate::host_command("gsettings")
        .args(["get", schema, DEFAULT_AGENT_KEY])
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
    fn the_agents_keyfile_is_read_from_its_own_group_only() {
        let text = "[org/gnome/desktop/interface]\ndefault-agent='codex'\n\n[org/tunaos/Agents]\ndefault-agent='claude'\n";
        assert_eq!(agents_keyfile_value(text).as_deref(), Some("claude"));
        assert_eq!(
            agents_keyfile_value("[org/tunaos/Agents]\ndefault-agent=''\n").as_deref(),
            Some("")
        );
        assert_eq!(agents_keyfile_value("[org/tunaos/Agents]\nother=1\n"), None);
        assert_eq!(
            agents_keyfile_value("[org/gnome/desktop/interface]\ndefault-agent='codex'\n"),
            None
        );
    }

    #[test]
    fn a_reset_lets_the_next_answer_decide() {
        let selection = Selection::new();
        assert_eq!(selection.report(Probe::NotAllowed), Backend::Compass);
        assert_eq!(selection.report(Probe::Answered), Backend::Compass);
        selection.reset();
        assert_eq!(selection.current(), None);
        assert_eq!(selection.report(Probe::Answered), Backend::Tuna);
    }

    #[test]
    fn a_missing_service_does_not_latch() {
        let selection = Selection::new();
        assert_eq!(selection.report(Probe::NoOwner), Backend::Compass);
        assert_eq!(selection.report(Probe::Answered), Backend::Tuna);
    }
}
