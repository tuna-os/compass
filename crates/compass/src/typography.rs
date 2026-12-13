//! `gsettings` fallbacks and Pango description parsing for desktop typography
//! and interface keys.
//!
//! Live portal watching lives in [`crate::desktop_settings`], which reads
//! `org.gnome.desktop.interface font-name` from the Settings portal first and
//! falls back here when the portal is absent or has not answered yet.

use std::process::Command;

/// Try to read the interface font via `gsettings`.
///
/// Returns the raw Pango description (e.g. `Cantarell 11`) or `None` when
/// `gsettings` is not available or the key is unset. The output of
/// `gsettings get` is a quoted string like `'Cantarell 11'`.
pub(crate) fn gsettings_font() -> Option<String> {
    gsettings_string("org.gnome.desktop.interface", "font-name")
}

fn gsettings_string(schema: &str, key: &str) -> Option<String> {
    let output = Command::new("gsettings")
        .args(["get", schema, key])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8(output.stdout).ok()?;
    let trimmed = raw.trim().trim_matches('\'').trim_matches('"').trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// The GNOME accent colour name (`blue`, `green`, …), when one is set.
#[must_use]
pub(crate) fn interface_accent() -> Option<String> {
    gsettings_string("org.gnome.desktop.interface", "accent-color")
}

/// `org.gnome.desktop.interface text-scaling-factor`, when it reads as a
/// positive number.
#[must_use]
pub(crate) fn interface_text_scale() -> Option<f32> {
    gsettings_string("org.gnome.desktop.interface", "text-scaling-factor")
        .and_then(|raw| raw.parse::<f32>().ok())
        .filter(|factor| factor.is_finite() && *factor > 0.0)
}

/// The family extracted from a Pango description, if non-empty.
pub(crate) fn family_from_description(description: &str) -> Option<String> {
    let family = compass_ui::typography::family_from_description(description);
    let family = family.trim().to_owned();
    if family.is_empty() {
        None
    } else {
        Some(family)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn family_extraction_strips_size_and_quotes() {
        assert_eq!(
            family_from_description("'Cantarell 11'"),
            Some("Cantarell".to_owned())
        );
        assert_eq!(
            family_from_description("Adwaita Sans 11"),
            Some("Adwaita Sans".to_owned())
        );
        assert_eq!(family_from_description(""), None);
        assert_eq!(family_from_description("   "), None);
    }
}
