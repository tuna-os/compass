//! Mapping desktop accent and text-scaling settings into launcher UI values.
//!
//! Live portal watching lives in [`crate::desktop_settings`], which reads the
//! Settings portal first and uses [`from_gsettings`] as the fallback for a
//! desktop without the portal.

use compass_portals::DesktopAccent;
use compass_ui::accent::AccentColor;

/// What the window starts with.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Initial {
    /// The desktop's accent; blue when none was reported.
    pub accent: AccentColor,
    /// `text-scaling-factor`, when reported.
    pub text_scale: Option<f32>,
}

/// The libadwaita accent for what the portal reported.
#[must_use]
pub(crate) fn accent_of(accent: &DesktopAccent) -> AccentColor {
    match accent {
        DesktopAccent::Rgb([red, green, blue]) => AccentColor::nearest(*red, *green, *blue),
        DesktopAccent::Named(name) => AccentColor::from_name(name),
    }
}

/// The accent `gsettings` reports, for a desktop without the portal.
pub(crate) fn gsettings_accent() -> AccentColor {
    crate::typography::interface_accent()
        .map(|name| AccentColor::from_name(&name))
        .unwrap_or_default()
}

/// The values `gsettings` reports, for a desktop without the portal.
pub(crate) fn from_gsettings() -> Initial {
    Initial {
        accent: gsettings_accent(),
        text_scale: crate::typography::interface_text_scale(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_portal_accent_becomes_libadwaitas() {
        assert_eq!(
            accent_of(&DesktopAccent::Named("green".to_owned())),
            AccentColor::Green
        );
        assert_eq!(
            accent_of(&DesktopAccent::Rgb([
                0x91 as f64 / 255.0,
                0x41 as f64 / 255.0,
                0xac as f64 / 255.0
            ])),
            AccentColor::Purple
        );
    }
}
