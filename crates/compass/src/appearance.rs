//! Colour-mode config and portal-to-palette mapping for the launcher window.
//!
//! Live portal watching lives in [`crate::desktop_settings`], which feeds the
//! [`compass_ui::appearance::AppearanceLink`] created when `ColorMode::System`
//! is active.

use compass_ui::design::{Appearance, ColorScheme};

/// A persisted colour choice for the launcher.
///
/// `System` is the default and is the only mode that subscribes to portal
/// changes. Fixed modes intentionally do not keep a portal watcher alive: an
/// explicit choice must remain explicit when the desktop changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorMode {
    /// Follow the desktop's native light/dark preference.
    System,
    /// Always use the light palette.
    Light,
    /// Always use the dark palette.
    Dark,
}

impl ColorMode {
    /// Parse the durable config spelling, treating unknown values as System.
    pub(crate) fn from_config(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "light" => Self::Light,
            "dark" => Self::Dark,
            _ => Self::System,
        }
    }

    /// Whether the durable spelling is one this build understands.
    pub(crate) fn is_known(value: &str) -> bool {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "system" | "light" | "dark"
        )
    }

    /// The fixed appearance, if this mode does not follow the system.
    pub(crate) fn fixed_appearance(self) -> Option<Appearance> {
        match self {
            Self::System => None,
            Self::Light => Some(Appearance::Light),
            Self::Dark => Some(Appearance::Dark),
        }
    }
}

/// The appearance to draw with when nothing has said otherwise.
///
/// Light because that is Adwaita's no-preference default. A machine without a
/// Settings portal still gets a readable, documented native fallback.
pub(crate) const FALLBACK: Appearance = Appearance::Light;

/// The portal's preference, as something to draw with.
///
/// Goes through `design::ColorScheme` rather than matching here, so the
/// mapping from the specification's numbers to a palette lives in one place
/// and is tested where the palettes are.
pub(crate) fn to_appearance(scheme: compass_portals::ColorScheme) -> Appearance {
    ColorScheme::from_portal(scheme.value()).appearance()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_modes_are_case_insensitive_and_unknown_values_follow_system() {
        assert_eq!(ColorMode::from_config("LIGHT"), ColorMode::Light);
        assert_eq!(ColorMode::from_config(" dark "), ColorMode::Dark);
        assert_eq!(ColorMode::from_config("solarized"), ColorMode::System);
        assert!(ColorMode::is_known("system"));
        assert!(!ColorMode::is_known("solarized"));
    }

    #[test]
    fn fixed_modes_resolve_without_following() {
        assert_eq!(ColorMode::Light.fixed_appearance(), Some(Appearance::Light));
        assert_eq!(ColorMode::Dark.fixed_appearance(), Some(Appearance::Dark));
        assert_eq!(ColorMode::System.fixed_appearance(), None);
    }

    #[test]
    fn the_portals_preference_becomes_the_matching_palette() {
        assert_eq!(
            to_appearance(compass_portals::ColorScheme::PreferDark),
            Appearance::Dark
        );
        assert_eq!(
            to_appearance(compass_portals::ColorScheme::PreferLight),
            Appearance::Light
        );
    }

    #[test]
    fn no_preference_is_not_dark_by_accident() {
        // `design::ColorScheme` decides what "no preference" looks like, and
        // this is the test that fails if the two crates ever disagree about
        // which number means what.
        assert_eq!(
            to_appearance(compass_portals::ColorScheme::NoPreference),
            ColorScheme::NoPreference.appearance()
        );
    }
}
