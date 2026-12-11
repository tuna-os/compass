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
    fn a_missing_service_does_not_latch() {
        let selection = Selection::new();
        assert_eq!(selection.report(Probe::NoOwner), Backend::Compass);
        assert_eq!(selection.report(Probe::Answered), Backend::Tuna);
    }
}
