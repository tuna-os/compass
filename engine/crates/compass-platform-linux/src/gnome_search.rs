//! GNOME's switches for other applications' search providers,
//! `org.gnome.desktop.search-providers`, read the way the default agent is
//! (`crate::tuna`): through the Settings portal, which works from inside the
//! Flatpak, and else with `gsettings` on the host.

use compass_core::search_providers::{GNOME_SCHEMA, GnomeSearchSettings};
use zbus::zvariant::OwnedValue;

/// The schema's keys, `None` where it is not installed (a desktop other than
/// GNOME), in which case each provider keeps its own default. `connection`
/// is the session bus the portal is asked on.
pub async fn read_search_settings(connection: &zbus::Connection) -> Option<GnomeSearchSettings> {
    if let Some(settings) = read_through_portal(connection).await {
        return Some(settings);
    }
    tokio::task::spawn_blocking(read_through_gsettings)
        .await
        .ok()
        .flatten()
}

async fn read_through_portal(connection: &zbus::Connection) -> Option<GnomeSearchSettings> {
    // `disabled` is the key every version of the schema has; when the portal
    // cannot give it, it does not expose the schema at all.
    let disabled = read_one(connection, "disabled").await?;
    let strings = |value: Option<OwnedValue>| {
        value
            .and_then(|value| Vec::<String>::try_from(value).ok())
            .unwrap_or_default()
    };
    Some(GnomeSearchSettings {
        disable_external: read_one(connection, "disable-external")
            .await
            .and_then(|value| bool::try_from(value).ok())
            .unwrap_or(false),
        disabled: strings(Some(disabled)),
        enabled: strings(read_one(connection, "enabled").await),
        sort_order: strings(read_one(connection, "sort-order").await),
    })
}

async fn read_one(connection: &zbus::Connection, key: &str) -> Option<OwnedValue> {
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "ReadOne",
            &(GNOME_SCHEMA, key),
        )
        .await
        .map_err(|err| tracing::debug!(%err, key, "the Settings portal did not give a search key"))
        .ok()?;
    reply.body().deserialize().ok()
}

/// Blocking: runs `gsettings` on the host.
fn read_through_gsettings() -> Option<GnomeSearchSettings> {
    let output = crate::host_command("gsettings")
        .args(["list-recursively", GNOME_SCHEMA])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    GnomeSearchSettings::from_gsettings_listing(&String::from_utf8_lossy(&output.stdout))
}
