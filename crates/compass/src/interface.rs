//! Feeding the launcher window the desktop's accent and text scaling.
//!
//! The Settings portal first, as libadwaita does: inside the Flatpak it is
//! the only way to see the host's values, because `gsettings` there reads the
//! sandbox's own defaults. `gsettings` is the fallback for a desktop without
//! the portal. Changes arrive live through [`InterfaceLink`]; the first values
//! get the same 250 ms budget as `appearance::follow`, so a wedged portal
//! costs a frame in Adwaita blue rather than a slow start.

use std::sync::mpsc;
use std::time::Duration;

use compass_portals::DesktopAccent;
use compass_ui::accent::AccentColor;
use compass_ui::interface::{InterfaceChange, InterfaceLink, InterfaceSender};
use futures_util::StreamExt;

/// How long the window waits for the first read before drawing anyway.
const FIRST_READ_BUDGET: Duration = Duration::from_millis(250);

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

/// The values `gsettings` reports, for a desktop without the portal.
fn from_gsettings() -> Initial {
    Initial {
        accent: crate::typography::interface_accent()
            .map(|name| AccentColor::from_name(&name))
            .unwrap_or_default(),
        text_scale: crate::typography::interface_text_scale(),
    }
}

/// Start with the desktop's accent and text scaling, and follow them.
pub(crate) fn follow() -> (Initial, Option<InterfaceLink>) {
    let (link, sender) = InterfaceLink::new();
    let (first_tx, first_rx) = mpsc::sync_channel::<Initial>(1);

    let spawned = std::thread::Builder::new()
        .name("interface".to_owned())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::warn!(%error, "no runtime for the interface watcher");
                    return;
                }
            };
            runtime.block_on(pump(&first_tx, &sender));
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start the interface watcher");
        return (from_gsettings(), None);
    }

    let first = first_rx
        .recv_timeout(FIRST_READ_BUDGET)
        .unwrap_or_else(|_| from_gsettings());
    (first, Some(link))
}

/// Read once, then follow both settings until the window goes away.
async fn pump(first: &mpsc::SyncSender<Initial>, sender: &InterfaceSender) {
    let portals =
        match compass_portals::Portals::connect(compass_portals::PortalConfig::default()).await {
            Ok(portals) => portals,
            Err(error) => {
                tracing::debug!(%error, "no session bus for the interface settings");
                return;
            }
        };
    portals.probe().await;
    let settings = match portals.settings() {
        Ok(settings) => settings,
        Err(error) => {
            tracing::debug!(%error, "no Settings portal for the interface settings");
            return;
        }
    };

    // Subscribed before the reads, so a change between the two is not lost.
    let accents = settings.watch_accent().await.ok();
    let scales = settings.watch_text_scaling_factor().await.ok();

    let fallback = from_gsettings();
    let accent = match settings.accent().await {
        Ok(Some(accent)) => accent_of(&accent),
        Ok(None) | Err(_) => fallback.accent,
    };
    let text_scale = match settings.text_scaling_factor().await {
        Ok(Some(factor)) => Some(factor as f32),
        Ok(None) | Err(_) => fallback.text_scale,
    };
    let initial = Initial { accent, text_scale };
    // If the window already gave up waiting it drew the fallback, and these
    // sends are what correct it.
    if first.try_send(initial).is_err() {
        let _ = sender.send(InterfaceChange::Accent(accent));
        if let Some(factor) = text_scale {
            let _ = sender.send(InterfaceChange::TextScale(factor));
        }
    }

    let accents = accents.map(|stream| {
        stream
            .map(|accent| InterfaceChange::Accent(accent_of(&accent)))
            .boxed()
    });
    let scales = scales.map(|stream| {
        stream
            .map(|factor| InterfaceChange::TextScale(factor as f32))
            .boxed()
    });
    let mut changes = match (accents, scales) {
        (Some(a), Some(s)) => futures_util::stream::select(a, s).boxed(),
        (Some(a), None) => a,
        (None, Some(s)) => s,
        (None, None) => return,
    };
    while let Some(change) = changes.next().await {
        if sender.send(change).is_err() {
            return;
        }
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
