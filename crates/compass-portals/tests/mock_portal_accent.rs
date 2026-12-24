//! The mock-portal bus suite, part two: the desktop's accent and text scaling.
//!
//! Split from `mock_portal.rs` to keep that file under the module-size limit
//! (#330). Same rules: a real `dbus-daemon --session` per test, an explicit
//! address, no `sleep` for synchronisation.

mod support;

use std::time::Duration;

use futures_util::StreamExt;

use compass_portals::{DesktopAccent, PortalConfig, Portals};
use support::bus::{TestBus, start_or_skip};
use support::mock::{MockOptions, MockPortal};

const DEADLINE: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_millis(300);

async fn deadline<F: std::future::Future>(what: &str, fut: F) -> F::Output {
    match tokio::time::timeout(DEADLINE, fut).await {
        Ok(v) => v,
        Err(_) => panic!("timed out waiting for {what}"),
    }
}

async fn portals(bus: &TestBus) -> Portals {
    let config = PortalConfig::default()
        .with_address(bus.address())
        .with_call_timeout(SHORT)
        .with_dialog_timeout(SHORT);
    Portals::connect(config).await.expect("connect")
}

// ---------------------------------------------------------------------------
// Settings — the desktop's accent and text scaling (libadwaita look)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_cross_desktop_accent_wins_over_gnomes_named_one() {
    let Some(bus) = start_or_skip("the_cross_desktop_accent_wins_over_gnomes_named_one") else {
        return;
    };
    let mock = MockPortal::start(bus.address(), MockOptions::default())
        .await
        .expect("mock");
    mock.set_interface(Some((0.2, 0.6, 0.3)), Some("purple"), None);

    let portals = deadline("connect", portals(&bus)).await;
    deadline("probe", portals.probe()).await;
    #[expect(clippy::disallowed_methods, reason = "tests SettingsPortal itself")]
    let settings = portals.settings().expect("settings available");

    let accent = deadline("read", settings.accent()).await.expect("read");
    assert_eq!(accent, Some(DesktopAccent::Rgb([0.2, 0.6, 0.3])));
}

#[tokio::test]
async fn gnomes_named_accent_is_the_fallback() {
    let Some(bus) = start_or_skip("gnomes_named_accent_is_the_fallback") else {
        return;
    };
    let mock = MockPortal::start(bus.address(), MockOptions::default())
        .await
        .expect("mock");
    // Out of range is the specification's "no accent", like an absent key.
    mock.set_interface(Some((-1.0, -1.0, -1.0)), Some("teal"), Some(1.25));

    let portals = deadline("connect", portals(&bus)).await;
    deadline("probe", portals.probe()).await;
    #[expect(clippy::disallowed_methods, reason = "tests SettingsPortal itself")]
    let settings = portals.settings().expect("settings available");

    let accent = deadline("read", settings.accent()).await.expect("read");
    assert_eq!(accent, Some(DesktopAccent::Named("teal".to_owned())));
    let scale = deadline("read", settings.text_scaling_factor())
        .await
        .expect("read");
    assert_eq!(scale, Some(1.25));
}

#[tokio::test]
async fn an_accent_change_arrives_from_either_key() {
    let Some(bus) = start_or_skip("an_accent_change_arrives_from_either_key") else {
        return;
    };
    let mock = MockPortal::start(bus.address(), MockOptions::default())
        .await
        .expect("mock");
    let portals = deadline("connect", portals(&bus)).await;
    deadline("probe", portals.probe()).await;
    #[expect(clippy::disallowed_methods, reason = "tests SettingsPortal itself")]
    let settings = portals.settings().expect("settings available");

    let mut accents = Box::pin(
        deadline("subscribe", settings.watch_accent())
            .await
            .expect("watch"),
    );
    let mut scales = Box::pin(
        deadline("subscribe", settings.watch_text_scaling_factor())
            .await
            .expect("watch"),
    );

    deadline(
        "emit",
        mock.emit_setting(
            "org.gnome.desktop.interface",
            "accent-color",
            zbus::zvariant::Value::from("orange"),
        ),
    )
    .await
    .expect("emit");
    assert_eq!(
        deadline("change", accents.next()).await,
        Some(DesktopAccent::Named("orange".to_owned()))
    );

    deadline(
        "emit",
        mock.emit_setting(
            "org.freedesktop.appearance",
            "accent-color",
            zbus::zvariant::Value::from((0.5, 0.25, 0.75)),
        ),
    )
    .await
    .expect("emit");
    assert_eq!(
        deadline("change", accents.next()).await,
        Some(DesktopAccent::Rgb([0.5, 0.25, 0.75]))
    );

    deadline(
        "emit",
        mock.emit_setting(
            "org.gnome.desktop.interface",
            "text-scaling-factor",
            zbus::zvariant::Value::from(1.5_f64),
        ),
    )
    .await
    .expect("emit");
    assert_eq!(deadline("change", scales.next()).await, Some(1.5));
}
