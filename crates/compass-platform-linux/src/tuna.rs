//! Tuna Desktop detection.
//!
//! Compass is a general-purpose launcher. Tuna support is an optional layer
//! that turns on only where Tuna is found, and everything that names Tuna
//! lives outside `compass-core` and `compass-ui`.
//!
//! The desktop name is for hints only ([`desktop_is_tuna`]): `compass doctor`
//! and the hotkey guide say that no extension is needed and that access is
//! granted in Tuna's prompt. Optional Tuna backends (such as clipboard history
//! in `compass-shell`) probe their own service bus names directly rather than
//! inferring availability from [`SHELL_BUS_NAME`] or the desktop name.

/// The bus name Tuna's shell owns.
pub const SHELL_BUS_NAME: &str = "org.tuna.Shell";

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
}
