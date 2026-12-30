//! Single owner for following the desktop's Settings portal.
//!
//! `compass-ui` takes channels and nothing else (ADR-0013), and
//! `compass-portals` knows nothing about windows; this module is the one join
//! between `compass_portals::Portals::settings` and the launcher's
//! [`AppearanceLink`], [`TypographyLink`], and [`InterfaceLink`].
//!
//! # One watcher, one budget, one retry
//!
//! All Settings-portal keys — light/dark `color-scheme`, `font-name`,
//! `accent-color`, and `text-scaling-factor` — share one background thread, one
//! current-thread Tokio runtime, one `Portals::connect`, one 250 ms first-read
//! budget, and the autostart retry loop. When the launcher starts at login
//! before the session bus or portal backend is ready, the window opens after at
//! most one budget (or sooner when the bus fails immediately) and all followed
//! links catch up together once the portal comes up.
//!
//! That budget is only spent without a cache. Every portal answer is kept in
//! `$XDG_CACHE_HOME/compass/`, and the next window is drawn from it at once; the
//! watcher then corrects whatever changed in between over the same links.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use compass_portals::{PortalConfig, SettingsPortal};
use compass_ui::accent::AccentColor;
use compass_ui::appearance::{AppearanceLink, AppearanceSender};
use compass_ui::design::Appearance;
use compass_ui::interface::{InterfaceChange, InterfaceLink, InterfaceSender};
use compass_ui::typography::{TypographyLink, TypographySender};
use futures_util::future::{FutureExt, LocalBoxFuture};
use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};

use crate::appearance::ColorMode;

/// How long the window waits for the first portal read before drawing anyway.
const FIRST_READ_BUDGET: Duration = Duration::from_millis(250);

/// Where the last portal answer is kept, under `$XDG_CACHE_HOME`.
const CACHE_FILE: &str = "compass/desktop-settings.json";

/// Far above any real cache; a larger file is not one of ours.
const MAX_CACHE_BYTES: u64 = 64 * 1024;

/// Waits between attempts to reach the Settings portal.
///
/// At login the launcher can start before the session bus or the portal
/// backend is ready, so the first read fails and nothing would ever correct
/// the fallback. A manual launch happens long after, which is why only
/// autostart showed it.
const RETRY_DELAYS: [Duration; 6] = [
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
];

/// Initial desktop settings and live-update links for the launcher window.
#[derive(Debug)]
pub(crate) struct DesktopSettings {
    /// Initial light/dark palette.
    pub appearance: Appearance,
    /// Live light/dark updates when `ColorMode::System` is active.
    pub appearance_link: Option<AppearanceLink>,
    /// Initial interface font family (configured font or discovered from desktop).
    pub font_family: Option<String>,
    /// Initial interface font size in points, if discovered and not overridden.
    pub font_size: Option<f32>,
    /// Live interface font-family updates when no configured font overrides it.
    pub typography_link: Option<TypographyLink>,
    /// Initial accent colour.
    pub accent: AccentColor,
    /// Initial text scaling factor.
    pub text_scale: Option<f32>,
    /// Live accent and text-scaling updates.
    pub interface_link: Option<InterfaceLink>,
}

/// What the portal last said, so the next window can start from it.
///
/// Only what was followed is recorded: a fixed color mode or a configured font
/// must not replace what is remembered of the desktop.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Cached {
    dark: Option<bool>,
    font: Option<CachedFont>,
    accent: Option<String>,
    text_scale: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CachedFont {
    family: Option<String>,
    size: Option<f32>,
}

impl Cached {
    fn load(path: &Path) -> Option<Self> {
        let bytes = compass_core::file_read::read(path, MAX_CACHE_BYTES).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Written beside the target and renamed over it, so a reader never sees half.
    fn store(&self, path: &Path) -> std::io::Result<()> {
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }

    /// The first frame, if everything this window follows is remembered.
    fn snapshot(
        &self,
        fixed_appearance: Option<Appearance>,
        configured_font: Option<&str>,
    ) -> Option<InitialSnapshot> {
        let appearance = match fixed_appearance {
            Some(fixed) => fixed,
            None if self.dark? => Appearance::Dark,
            None => Appearance::Light,
        };
        let (font_family, font_size) = match configured_font {
            Some(family) => (Some(family.to_owned()), None),
            None => {
                let font = self.font.clone()?;
                (font.family, font.size)
            }
        };
        Some(InitialSnapshot {
            appearance,
            font_family,
            font_size,
            accent: AccentColor::from_name(self.accent.as_deref()?),
            text_scale: self.text_scale,
        })
    }
}

fn accent_name(accent: AccentColor) -> String {
    format!("{accent:?}").to_ascii_lowercase()
}

#[derive(Debug, Clone)]
struct InitialSnapshot {
    appearance: Appearance,
    font_family: Option<String>,
    font_size: Option<f32>,
    accent: AccentColor,
    text_scale: Option<f32>,
}

enum WatchEvent {
    Appearance(Appearance),
    Font(String),
    Interface(InterfaceChange),
}

type WatchStream = stream::LocalBoxStream<'static, WatchEvent>;

struct PumpContext {
    config: PortalConfig,
    fixed_appearance: Option<Appearance>,
    configured_font: Option<String>,
    first: Option<mpsc::SyncSender<Option<InitialSnapshot>>>,
    appearance_sender: Option<AppearanceSender>,
    typography_sender: Option<TypographySender>,
    interface_sender: Option<InterfaceSender>,
    cache_path: Option<PathBuf>,
    cached: Cached,
    /// The window started from [`Cached`], so the answer must also undo values
    /// that have since gone back to their defaults.
    from_cache: bool,
    answered: bool,
}

impl PumpContext {
    fn remember(&mut self, change: impl FnOnce(&mut Cached)) {
        let mut next = self.cached.clone();
        change(&mut next);
        if next == self.cached {
            return;
        }
        if let Some(path) = &self.cache_path
            && let Err(error) = next.store(path)
        {
            tracing::debug!(%error, "could not cache the desktop settings");
        }
        self.cached = next;
    }

    fn dismiss_first(&mut self) {
        if let Some(first) = self.first.take() {
            let _ = first.try_send(None);
        }
    }

    fn all_senders_closed(&self) -> bool {
        self.appearance_sender.is_none()
            && self.typography_sender.is_none()
            && self.interface_sender.is_none()
    }

    fn send_initial(&mut self, snapshot: InitialSnapshot) {
        if let Some(first) = self.first.take() {
            let _ = first.try_send(Some(snapshot.clone()));
        }
        self.answered = true;
        let follows_appearance = self.fixed_appearance.is_none();
        let follows_font = self.configured_font.is_none();
        self.remember(|cached| {
            if follows_appearance {
                cached.dark = Some(snapshot.appearance == Appearance::Dark);
            }
            if follows_font {
                cached.font = Some(CachedFont {
                    family: snapshot.font_family.clone(),
                    size: snapshot.font_size,
                });
            }
            cached.accent = Some(accent_name(snapshot.accent));
            cached.text_scale = snapshot.text_scale;
        });
        // Always forward on the live senders too: if the main thread timed out
        // and dropped `first_rx` just as `try_send` ran, the window drew the
        // fallback and these sends are what correct it.
        if let Some(sender) = &self.appearance_sender
            && sender.send(snapshot.appearance).is_err()
        {
            self.appearance_sender = None;
        }
        // An empty family is the window's spelling of "the default".
        if let Some(family) = snapshot
            .font_family
            .or_else(|| self.from_cache.then(String::new))
            && let Some(sender) = &self.typography_sender
            && sender.send(family).is_err()
        {
            self.typography_sender = None;
        }
        let text_scale = snapshot.text_scale.or(self.from_cache.then_some(1.0));
        let changes = [
            Some(InterfaceChange::Accent(snapshot.accent)),
            text_scale.map(InterfaceChange::TextScale),
            (self.from_cache && follows_font)
                .then_some(InterfaceChange::FontPoints(snapshot.font_size)),
        ];
        for change in changes.into_iter().flatten() {
            self.send_interface(change);
        }
    }

    fn send_interface(&mut self, change: InterfaceChange) {
        if let Some(sender) = &self.interface_sender
            && sender.send(change).is_err()
        {
            self.interface_sender = None;
        }
    }

    fn forward_event(&mut self, event: WatchEvent) {
        self.remember(|cached| match &event {
            WatchEvent::Appearance(appearance) => {
                cached.dark = Some(*appearance == Appearance::Dark);
            }
            WatchEvent::Font(description) => {
                let (family, size) = parse_font_parts(description);
                cached.font = Some(CachedFont { family, size });
            }
            WatchEvent::Interface(InterfaceChange::Accent(accent)) => {
                cached.accent = Some(accent_name(*accent));
            }
            WatchEvent::Interface(InterfaceChange::TextScale(factor)) => {
                cached.text_scale = Some(*factor);
            }
            WatchEvent::Interface(InterfaceChange::FontPoints(_)) => {}
        });
        match event {
            WatchEvent::Appearance(appearance) => {
                if let Some(sender) = &self.appearance_sender
                    && sender.send(appearance).is_err()
                {
                    self.appearance_sender = None;
                }
            }
            WatchEvent::Font(description) => {
                if let Some(family) = crate::typography::family_from_description(&description)
                    && let Some(sender) = &self.typography_sender
                    && sender.send(family).is_err()
                {
                    self.typography_sender = None;
                }
            }
            WatchEvent::Interface(change) => self.send_interface(change),
        }
    }
}

/// Start following the desktop's Settings portal for appearance, typography,
/// accent colour, and text scaling.
///
/// Returns the first-frame values and the links later changes arrive on. The
/// values are the cached last answer, without waiting; failing that, the
/// portal's within [`FIRST_READ_BUDGET`], then `gsettings` and documented
/// defaults.
pub(crate) fn follow(color_mode: ColorMode, configured_font: Option<String>) -> DesktopSettings {
    follow_with_config(
        color_mode,
        configured_font,
        PortalConfig::default(),
        FIRST_READ_BUDGET,
        compass_core::xdg_dirs::cache_home().map(|dir| dir.join(CACHE_FILE)),
    )
}

fn follow_with_config(
    color_mode: ColorMode,
    configured_font: Option<String>,
    config: PortalConfig,
    budget: Duration,
    cache_path: Option<PathBuf>,
) -> DesktopSettings {
    follow_with_pump(
        color_mode,
        configured_font,
        config,
        budget,
        &RETRY_DELAYS,
        cache_path,
        |context| pump_once(context).boxed_local(),
    )
}

fn follow_with_pump<F>(
    color_mode: ColorMode,
    configured_font: Option<String>,
    config: PortalConfig,
    budget: Duration,
    delays: &'static [Duration],
    cache_path: Option<PathBuf>,
    mut attempt: F,
) -> DesktopSettings
where
    F: for<'a> FnMut(&'a mut PumpContext) -> LocalBoxFuture<'a, bool> + Send + 'static,
{
    let fixed_appearance = color_mode.fixed_appearance();
    let (appearance_link, appearance_sender) = if fixed_appearance.is_some() {
        (None, None)
    } else {
        let (link, sender) = AppearanceLink::new();
        (Some(link), Some(sender))
    };

    let (typography_link, typography_sender) = if configured_font.is_some() {
        (None, None)
    } else {
        let (link, sender) = TypographyLink::new();
        (Some(link), Some(sender))
    };

    let (interface_link, interface_sender) = InterfaceLink::new();
    let (first_tx, first_rx) = mpsc::sync_channel::<Option<InitialSnapshot>>(1);
    let thread_configured_font = configured_font.clone();
    let stored = cache_path
        .as_deref()
        .and_then(Cached::load)
        .unwrap_or_default();
    let cached = stored.snapshot(fixed_appearance, configured_font.as_deref());
    let from_cache = cached.is_some();

    // Its own thread and its own runtime: `compass ui` runs Iced on the main
    // thread before any runtime exists (ADR-0011), so there is nothing here to
    // spawn onto.
    let spawned = std::thread::Builder::new()
        .name("desktop-settings".to_owned())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::warn!(%error, "no runtime for the desktop-settings watcher");
                    let _ = first_tx.try_send(None);
                    return;
                }
            };
            let mut context = PumpContext {
                config,
                fixed_appearance,
                configured_font: thread_configured_font,
                first: (!from_cache).then_some(first_tx),
                appearance_sender,
                typography_sender,
                interface_sender: Some(interface_sender),
                cache_path,
                cached: stored,
                from_cache,
                answered: false,
            };
            runtime.block_on(retry_until(delays, &mut context, &mut attempt));
            // No portal stands behind the cache any more (another session,
            // say): drop it rather than draw it forever.
            if !context.answered
                && !context.all_senders_closed()
                && let Some(path) = &context.cache_path
            {
                let _ = std::fs::remove_file(path);
            }
        });

    if let Err(error) = spawned {
        tracing::warn!(%error, "could not start the desktop-settings watcher");
        let fallback = cached
            .unwrap_or_else(|| fallback_snapshot(fixed_appearance, configured_font.as_deref()));
        return DesktopSettings {
            appearance: fallback.appearance,
            appearance_link: None,
            font_family: fallback.font_family,
            font_size: fallback.font_size,
            typography_link: None,
            accent: fallback.accent,
            text_scale: fallback.text_scale,
            interface_link: None,
        };
    }

    let initial = cached.unwrap_or_else(|| match first_rx.recv_timeout(budget) {
        Ok(Some(snapshot)) => snapshot,
        Ok(None) | Err(_) => fallback_snapshot(fixed_appearance, configured_font.as_deref()),
    });

    DesktopSettings {
        appearance: initial.appearance,
        appearance_link,
        font_family: initial.font_family,
        font_size: initial.font_size,
        typography_link,
        accent: initial.accent,
        text_scale: initial.text_scale,
        interface_link: Some(interface_link),
    }
}

fn parse_font_parts(description: &str) -> (Option<String>, Option<f32>) {
    let parsed = compass_ui::typography::FontDescription::parse(description);
    let family = parsed.family.trim();
    let family = (!family.is_empty()).then(|| family.to_owned());
    (family, parsed.size)
}

fn gsettings_font_parts() -> (Option<String>, Option<f32>) {
    crate::typography::gsettings_font()
        .map(|desc| parse_font_parts(&desc))
        .unwrap_or((None, None))
}

fn fallback_snapshot(
    fixed_appearance: Option<Appearance>,
    configured_font: Option<&str>,
) -> InitialSnapshot {
    let (font_family, font_size) = match configured_font {
        Some(family) => (Some(family.to_owned()), None),
        None => gsettings_font_parts(),
    };
    let interface = crate::interface::from_gsettings();
    InitialSnapshot {
        appearance: fixed_appearance.unwrap_or(crate::appearance::FALLBACK),
        font_family,
        font_size,
        accent: interface.accent,
        text_scale: interface.text_scale,
    }
}

/// Run `attempt` on `state` until it reports done, pausing for each of `delays` between tries.
async fn retry_until<S, F>(delays: &[Duration], state: &mut S, mut attempt: F)
where
    F: for<'a> FnMut(&'a mut S) -> LocalBoxFuture<'a, bool>,
{
    if attempt(state).await {
        return;
    }
    for delay in delays {
        tokio::time::sleep(*delay).await;
        if attempt(state).await {
            return;
        }
    }
}

/// Subscribe to all active portal watches before reading initial values so no
/// change between the two is lost.
async fn subscribe_watches(
    settings: &SettingsPortal,
    follow_appearance: bool,
    follow_typography: bool,
) -> (Option<WatchStream>, Vec<WatchStream>) {
    let (appearance_watch, font_watch, accent_watch, scale_watch) = tokio::join!(
        async {
            if follow_appearance {
                match settings.watch().await {
                    Ok(stream) => Some(
                        stream
                            .map(|scheme| {
                                WatchEvent::Appearance(crate::appearance::to_appearance(scheme))
                            })
                            .boxed_local(),
                    ),
                    Err(error) => {
                        tracing::warn!(%error, "could not watch the desktop appearance");
                        None
                    }
                }
            } else {
                None
            }
        },
        async {
            if follow_typography {
                match settings.watch_interface_font().await {
                    Ok(stream) => Some(stream.map(WatchEvent::Font).boxed_local()),
                    Err(error) => {
                        tracing::warn!(%error, "could not watch the desktop font");
                        None
                    }
                }
            } else {
                None
            }
        },
        async {
            settings.watch_accent().await.ok().map(|stream| {
                stream
                    .map(|accent| {
                        WatchEvent::Interface(InterfaceChange::Accent(crate::interface::accent_of(
                            &accent,
                        )))
                    })
                    .boxed_local()
            })
        },
        async {
            settings
                .watch_text_scaling_factor()
                .await
                .ok()
                .map(|stream| {
                    stream
                        .map(|factor| {
                            WatchEvent::Interface(InterfaceChange::TextScale(factor as f32))
                        })
                        .boxed_local()
                })
        },
    );

    let mut extra_streams = Vec::new();
    if let Some(stream) = font_watch {
        extra_streams.push(stream);
    }
    if let Some(stream) = accent_watch {
        extra_streams.push(stream);
    }
    if let Some(stream) = scale_watch {
        extra_streams.push(stream);
    }
    (appearance_watch, extra_streams)
}

fn should_retry_snapshot(
    scheme_res: Option<&compass_portals::Result<compass_portals::ColorScheme>>,
    font_res: Option<&compass_portals::Result<Option<String>>>,
    accent_res: &compass_portals::Result<Option<compass_portals::DesktopAccent>>,
    scale_res: &compass_portals::Result<Option<f64>>,
) -> bool {
    // Each key stands alone: a backend that lacks `color-scheme` must not cost
    // the font, accent or text scale. Only when nothing answered (including when
    // appearance and font are fixed, since accent and text scale are still asked)
    // is the portal treated as not up yet, so that the caller retries.
    let any_answered = matches!(scheme_res, Some(Ok(_)))
        || matches!(font_res, Some(Ok(_)))
        || accent_res.is_ok()
        || scale_res.is_ok();
    !any_answered
}

async fn read_initial_snapshot(
    settings: &SettingsPortal,
    fixed_appearance: Option<Appearance>,
    configured_font: Option<&str>,
) -> Option<InitialSnapshot> {
    let follow_appearance = fixed_appearance.is_none();
    let follow_typography = configured_font.is_none();

    let (scheme_res, font_res, accent_res, scale_res) = tokio::join!(
        async {
            if follow_appearance {
                Some(settings.color_scheme().await)
            } else {
                None
            }
        },
        async {
            if follow_typography {
                Some(settings.interface_font().await)
            } else {
                None
            }
        },
        settings.accent(),
        settings.text_scaling_factor(),
    );

    if should_retry_snapshot(
        scheme_res.as_ref(),
        font_res.as_ref(),
        &accent_res,
        &scale_res,
    ) {
        tracing::info!("the Settings portal answered none of the desktop settings");
        return None;
    }

    let appearance = match (fixed_appearance, scheme_res) {
        (Some(fixed), _) => fixed,
        (None, Some(Ok(scheme))) => crate::appearance::to_appearance(scheme),
        (None, Some(Err(error))) => {
            tracing::info!(%error, "could not read the desktop appearance");
            crate::appearance::FALLBACK
        }
        (None, None) => crate::appearance::FALLBACK,
    };

    let (font_family, font_size) = match (configured_font, font_res) {
        (Some(configured), _) => (Some(configured.to_owned()), None),
        (None, Some(Ok(Some(desc)))) => parse_font_parts(&desc),
        (None, Some(Ok(None))) => {
            tracing::debug!("portal returned no interface font; trying gsettings");
            gsettings_font_parts()
        }
        (None, Some(Err(error))) => {
            tracing::debug!(%error, "could not read the desktop font via portal");
            gsettings_font_parts()
        }
        (None, None) => (None, None),
    };

    let accent = match accent_res {
        Ok(Some(accent)) => crate::interface::accent_of(&accent),
        Ok(None) | Err(_) => crate::interface::gsettings_accent(),
    };

    let text_scale = match scale_res {
        Ok(Some(factor)) => Some(factor as f32),
        Ok(None) | Err(_) => crate::typography::interface_text_scale(),
    };

    Some(InitialSnapshot {
        appearance,
        font_family,
        font_size,
        accent,
        text_scale,
    })
}

/// One attempt. Returns `false` when the portal could not be read and a retry may help.
async fn pump_once(context: &mut PumpContext) -> bool {
    if context.all_senders_closed() {
        return true;
    }

    let portals = match compass_portals::Portals::connect(context.config.clone()).await {
        Ok(portals) => portals,
        Err(error) => {
            tracing::debug!(%error, "no session bus; the launcher will not follow the desktop");
            context.dismiss_first();
            return false;
        }
    };

    #[expect(
        clippy::disallowed_methods,
        reason = "desktop_settings is the single owner of the Settings portal follower"
    )]
    let settings = match portals.settings() {
        Ok(settings) => settings,
        Err(error) => {
            tracing::info!(%error, "no Settings portal; the launcher will not follow the desktop");
            context.dismiss_first();
            return false;
        }
    };

    let follow_appearance = context.appearance_sender.is_some();
    let follow_typography = context.typography_sender.is_some();
    let (appearance_watch, mut streams) =
        subscribe_watches(&settings, follow_appearance, follow_typography).await;

    let Some(snapshot) = read_initial_snapshot(
        &settings,
        context.fixed_appearance,
        context.configured_font.as_deref(),
    )
    .await
    else {
        context.dismiss_first();
        return false;
    };

    context.send_initial(snapshot);

    if let Some(stream) = appearance_watch {
        streams.push(stream);
    }
    if streams.is_empty() {
        return false;
    }

    let mut events = stream::select_all(streams);
    while let Some(event) = events.next().await {
        context.forward_event(event);
        if context.all_senders_closed() {
            return true;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_portal_that_is_not_up_yet_is_retried_until_it_answers() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let calls = std::cell::Cell::new(0);
        runtime.block_on(retry_until(&[Duration::ZERO; 5], &mut (), |_| {
            calls.set(calls.get() + 1);
            let done = calls.get() == 3;
            async move { done }.boxed_local()
        }));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn retrying_gives_up_after_the_last_delay() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let calls = std::cell::Cell::new(0);
        runtime.block_on(retry_until(&[Duration::ZERO; 2], &mut (), |_| {
            calls.set(calls.get() + 1);
            async { false }.boxed_local()
        }));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn fixed_modes_do_not_create_an_appearance_link() {
        let unreachable = PortalConfig::default()
            .with_address("unix:path=/nonexistent-compass-test-bus")
            .with_call_timeout(Duration::from_millis(10));

        let light = follow_with_config(
            ColorMode::Light,
            Some("Inter".to_owned()),
            unreachable.clone(),
            Duration::from_millis(20),
            None,
        );
        assert_eq!(light.appearance, Appearance::Light);
        assert!(light.appearance_link.is_none());
        assert_eq!(light.font_family.as_deref(), Some("Inter"));
        assert_eq!(light.font_size, None);
        assert!(light.typography_link.is_none());
        assert!(light.interface_link.is_some());

        let dark = follow_with_config(
            ColorMode::Dark,
            Some("Inter".to_owned()),
            unreachable,
            Duration::from_millis(20),
            None,
        );
        assert_eq!(dark.appearance, Appearance::Dark);
        assert!(dark.appearance_link.is_none());
    }

    #[test]
    fn parse_font_parts_extracts_family_and_size() {
        assert_eq!(
            parse_font_parts("'Adwaita Sans 13'"),
            (Some("Adwaita Sans".to_owned()), Some(13.0))
        );
        assert_eq!(
            parse_font_parts("Cantarell"),
            (Some("Cantarell".to_owned()), None)
        );
        assert_eq!(parse_font_parts("   "), (None, None));
    }

    #[test]
    fn retry_delivers_snapshot_to_all_links_after_first_attempt_dismissal() {
        let (app_link, app_tx) = AppearanceLink::new();
        let (typo_link, typo_tx) = TypographyLink::new();
        let (iface_link, iface_tx) = InterfaceLink::new();
        let (first_tx, first_rx) = mpsc::sync_channel::<Option<InitialSnapshot>>(1);

        let mut context = PumpContext {
            config: PortalConfig::default(),
            fixed_appearance: None,
            configured_font: None,
            first: Some(first_tx),
            appearance_sender: Some(app_tx),
            typography_sender: Some(typo_tx),
            interface_sender: Some(iface_tx),
            cache_path: None,
            cached: Cached::default(),
            from_cache: false,
            answered: false,
        };

        // First attempt failed at autostart and dismissed `first_rx`.
        context.dismiss_first();
        assert!(matches!(first_rx.recv(), Ok(None)));
        drop(first_rx);

        // A later retry succeeds while the window's links are alive.
        context.send_initial(InitialSnapshot {
            appearance: Appearance::Dark,
            font_family: Some("Adwaita Sans".to_owned()),
            font_size: Some(12.0),
            accent: AccentColor::Teal,
            text_scale: Some(1.25),
        });
        assert!(!context.all_senders_closed());

        // Dropping the window's links closes all three channels on the next event.
        drop(app_link);
        drop(typo_link);
        drop(iface_link);
        context.forward_event(WatchEvent::Appearance(Appearance::Light));
        context.forward_event(WatchEvent::Font("Cantarell 11".to_owned()));
        context.forward_event(WatchEvent::Interface(InterfaceChange::Accent(
            AccentColor::Blue,
        )));
        assert!(context.all_senders_closed());
    }

    /// Property (#439): a portal that comes up after the launcher still reaches
    /// every link, whatever the first attempt found. Drives `follow_with_config`
    /// against a bus that does not exist yet.
    #[test]
    fn a_portal_that_appears_late_reaches_the_appearance_font_accent_and_scale_links() {
        use zbus::interface;

        struct Settings;
        #[interface(name = "org.freedesktop.portal.Settings")]
        impl Settings {
            #[zbus(property, name = "version")]
            fn version(&self) -> u32 {
                2
            }
            fn read(
                &self,
                namespace: String,
                key: String,
            ) -> zbus::fdo::Result<zbus::zvariant::OwnedValue> {
                use zbus::zvariant::{OwnedValue, Value};
                let v = match (namespace.as_str(), key.as_str()) {
                    ("org.freedesktop.appearance", "color-scheme") => Value::from(1u32),
                    ("org.gnome.desktop.interface", "font-name") => Value::from("Test Sans 11"),
                    ("org.gnome.desktop.interface", "accent-color") => Value::from("purple"),
                    ("org.gnome.desktop.interface", "text-scaling-factor") => Value::from(1.5f64),
                    _ => return Err(zbus::fdo::Error::UnknownProperty(key)),
                };
                OwnedValue::try_from(Value::Value(Box::new(v)))
                    .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
            }
            #[zbus(signal)]
            async fn setting_changed(
                emitter: &zbus::object_server::SignalEmitter<'_>,
                namespace: &str,
                key: &str,
                value: zbus::zvariant::Value<'_>,
            ) -> zbus::Result<()>;
        }

        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("bus");
        let address = format!("unix:path={}", socket.display());
        let config = PortalConfig::default()
            .with_address(&address)
            .with_call_timeout(Duration::from_millis(500));

        // No bus yet: the first attempt fails and the window draws the fallback.
        let mut settings = follow_with_config(
            ColorMode::System,
            None,
            config,
            Duration::from_millis(50),
            None,
        );
        let mut app = settings
            .appearance_link
            .take()
            .unwrap()
            .take_updates()
            .unwrap();
        let mut typo = settings
            .typography_link
            .take()
            .unwrap()
            .take_updates()
            .unwrap();
        let mut iface = settings
            .interface_link
            .take()
            .unwrap()
            .take_updates()
            .unwrap();

        struct DaemonGuard(std::process::Child);
        impl Drop for DaemonGuard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let Ok(daemon) = std::process::Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--address", &address])
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            let required = std::env::var("COMPASS_REQUIRE_DBUS").is_ok_and(|v| v != "0");
            assert!(
                !required,
                "COMPASS_REQUIRE_DBUS is set but there is no dbus-daemon"
            );
            eprintln!("SKIPPED: no dbus-daemon on PATH");
            return;
        };
        let _daemon = DaemonGuard(daemon);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let outcome = runtime.block_on(async {
            let mut conn = None;
            for _ in 0..100 {
                if socket.exists()
                    && let Ok(built) = zbus::connection::Builder::address(address.as_str())?
                        .name("org.freedesktop.portal.Desktop")?
                        .serve_at("/org/freedesktop/portal/desktop", Settings)?
                        .build()
                        .await
                {
                    conn = Some(built);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let conn = conn.expect("mock Settings portal connected to private dbus-daemon");
            let got = tokio::time::timeout(Duration::from_secs(10), async {
                (
                    app.recv().await,
                    typo.recv().await,
                    iface.recv().await,
                    iface.recv().await,
                )
            })
            .await;
            drop(conn);
            Ok::<_, zbus::Error>(got)
        });
        let (a, t, i1, i2) = outcome.unwrap().expect("links delivered within 10 s");
        assert_eq!(a, Some(Appearance::Dark));
        assert_eq!(t.as_deref(), Some("Test Sans"));
        assert!(matches!(i1, Some(InterfaceChange::Accent(_))));
        assert!(matches!(i2, Some(InterfaceChange::TextScale(f)) if (f - 1.5).abs() < 1e-6));
    }

    #[test]
    fn a_late_portal_attempt_after_initial_failure_reaches_all_links() {
        const DELAYS: [Duration; 2] = [Duration::from_millis(10), Duration::from_millis(10)];
        let attempts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let attempts_in_thread = std::sync::Arc::clone(&attempts);

        let mut settings = follow_with_pump(
            ColorMode::System,
            None,
            PortalConfig::default(),
            Duration::from_millis(200),
            &DELAYS,
            None,
            move |context| {
                let attempts = std::sync::Arc::clone(&attempts_in_thread);
                async move {
                    let n = attempts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if n == 0 {
                        context.dismiss_first();
                        return false;
                    }
                    context.send_initial(InitialSnapshot {
                        appearance: Appearance::Dark,
                        font_family: Some("Test Sans".to_owned()),
                        font_size: Some(11.0),
                        accent: AccentColor::Purple,
                        text_scale: Some(1.5),
                    });
                    context.forward_event(WatchEvent::Font("Cantarell 12".to_owned()));
                    true
                }
                .boxed_local()
            },
        );

        let mut app = settings
            .appearance_link
            .take()
            .unwrap()
            .take_updates()
            .unwrap();
        let mut typo = settings
            .typography_link
            .take()
            .unwrap()
            .take_updates()
            .unwrap();
        let mut iface = settings
            .interface_link
            .take()
            .unwrap()
            .take_updates()
            .unwrap();

        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (a, t1, t2, i1, i2) = runtime
            .block_on(async {
                tokio::time::timeout(Duration::from_secs(2), async {
                    (
                        app.recv().await,
                        typo.recv().await,
                        typo.recv().await,
                        iface.recv().await,
                        iface.recv().await,
                    )
                })
                .await
            })
            .expect("late attempt delivered to all links");

        assert_eq!(a, Some(Appearance::Dark));
        assert_eq!(t1.as_deref(), Some("Test Sans"));
        assert_eq!(t2.as_deref(), Some("Cantarell"));
        assert_eq!(i1, Some(InterfaceChange::Accent(AccentColor::Purple)));
        assert!(matches!(i2, Some(InterfaceChange::TextScale(f)) if (f - 1.5).abs() < 1e-6));
    }

    fn stale_cache(dir: &std::path::Path) -> PathBuf {
        let path = dir.join(CACHE_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"dark":true,"font":{"family":"Old Sans","size":14.0},"accent":"teal","text_scale":1.5}"#,
        )
        .unwrap();
        path
    }

    /// The portal's answer in these tests: every key back at its default.
    fn defaults() -> InitialSnapshot {
        InitialSnapshot {
            appearance: Appearance::Light,
            font_family: None,
            font_size: None,
            accent: AccentColor::Blue,
            text_scale: None,
        }
    }

    /// How long the window may wait for the portal in these tests.
    const PORTAL_BUDGET: Duration = Duration::from_secs(5);

    fn follow_delayed_portal(
        color_mode: ColorMode,
        configured_font: Option<String>,
        cache: PathBuf,
        delay: Duration,
    ) -> DesktopSettings {
        follow_with_pump(
            color_mode,
            configured_font,
            PortalConfig::default(),
            PORTAL_BUDGET,
            &[],
            Some(cache),
            move |context| {
                async move {
                    tokio::time::sleep(delay).await;
                    let mut answer = defaults();
                    answer.appearance = context.fixed_appearance.unwrap_or(answer.appearance);
                    answer.font_family = context.configured_font.clone();
                    context.send_initial(answer);
                    true
                }
                .boxed_local()
            },
        )
    }

    fn drain<T>(mut updates: tokio::sync::mpsc::UnboundedReceiver<T>) -> Vec<T> {
        let mut got = Vec::new();
        while let Some(value) = updates.blocking_recv() {
            got.push(value);
        }
        got
    }

    #[test]
    fn every_accent_survives_the_cache() {
        for accent in [
            AccentColor::Blue,
            AccentColor::Teal,
            AccentColor::Green,
            AccentColor::Yellow,
            AccentColor::Orange,
            AccentColor::Red,
            AccentColor::Pink,
            AccentColor::Purple,
            AccentColor::Slate,
        ] {
            assert_eq!(AccentColor::from_name(&accent_name(accent)), accent);
        }
    }

    /// Property (#658): a warm cache is drawn without waiting for the portal.
    #[test]
    fn a_warm_cache_is_drawn_without_waiting_for_a_delayed_portal() {
        let dir = tempfile::tempdir().unwrap();
        let cache = stale_cache(dir.path());
        // The portal answers long after the budget, so a window that waited for
        // it at all took the whole budget. A tighter limit times the scheduler.
        let started = std::time::Instant::now();
        let settings = follow_delayed_portal(ColorMode::System, None, cache, PORTAL_BUDGET * 12);
        assert!(started.elapsed() < PORTAL_BUDGET);
        assert_eq!(settings.appearance, Appearance::Dark);
        assert_eq!(settings.font_family.as_deref(), Some("Old Sans"));
        assert_eq!(settings.font_size, Some(14.0));
        assert_eq!(settings.accent, AccentColor::Teal);
        assert_eq!(settings.text_scale, Some(1.5));
    }

    /// Property: whatever the cache held, the portal's answer replaces it on
    /// the window and on disk, including values that returned to the default.
    #[test]
    fn a_late_portal_answer_corrects_a_stale_cache_on_the_links_and_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let cache = stale_cache(dir.path());
        let delay = Duration::from_millis(100);
        let settings = follow_delayed_portal(ColorMode::System, None, cache.clone(), delay);

        let app = settings.appearance_link.unwrap().take_updates().unwrap();
        let typo = settings.typography_link.unwrap().take_updates().unwrap();
        let iface = settings.interface_link.unwrap().take_updates().unwrap();
        assert_eq!(drain(app), [Appearance::Light]);
        assert_eq!(drain(typo), [String::new()]);
        assert_eq!(
            drain(iface),
            [
                InterfaceChange::Accent(AccentColor::Blue),
                InterfaceChange::TextScale(1.0),
                InterfaceChange::FontPoints(None),
            ]
        );

        let next = follow_delayed_portal(ColorMode::System, None, cache, delay);
        assert_eq!(next.appearance, Appearance::Light);
        assert_eq!(next.font_family, None);
        assert_eq!(next.font_size, None);
        assert_eq!(next.accent, AccentColor::Blue);
        assert_eq!(next.text_scale, None);
    }

    /// Property: a fixed color mode and a configured font beat the cache, and
    /// do not overwrite what it remembers of the desktop.
    #[test]
    fn configured_choices_win_over_the_cache_and_leave_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let cache = stale_cache(dir.path());
        let settings = follow_delayed_portal(
            ColorMode::Light,
            Some("Inter".to_owned()),
            cache.clone(),
            Duration::ZERO,
        );
        assert_eq!(settings.appearance, Appearance::Light);
        assert_eq!(settings.font_family.as_deref(), Some("Inter"));
        assert_eq!(settings.font_size, None);
        drain(settings.interface_link.unwrap().take_updates().unwrap());

        let next = follow_delayed_portal(ColorMode::System, None, cache, Duration::ZERO);
        assert_eq!(next.appearance, Appearance::Dark);
        assert_eq!(next.font_family.as_deref(), Some("Old Sans"));
    }

    /// Property: the cache is read with a cap, so an oversized file is not one.
    #[test]
    fn an_oversized_cache_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let cache = stale_cache(dir.path());
        let mut contents = std::fs::read(&cache).unwrap();
        contents.resize(1024 * 1024, b' ');
        std::fs::write(&cache, contents).unwrap();
        assert_eq!(Cached::load(&cache), None);
    }

    /// Property: without a usable cache the window still waits for the portal.
    #[test]
    fn a_missing_or_corrupt_cache_still_follows_the_portal() {
        for contents in [None, Some("{not json"), Some("{}")] {
            let dir = tempfile::tempdir().unwrap();
            let cache = dir.path().join(CACHE_FILE);
            if let Some(contents) = contents {
                std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
                std::fs::write(&cache, contents).unwrap();
            }
            let settings = follow_delayed_portal(
                ColorMode::System,
                None,
                cache.clone(),
                Duration::from_millis(20),
            );
            assert_eq!(settings.accent, AccentColor::Blue);
            assert_eq!(settings.appearance, Appearance::Light);
            drain(settings.interface_link.unwrap().take_updates().unwrap());
            assert!(Cached::load(&cache).is_some());
        }
    }

    /// Property: a cache no portal stands behind does not outlive the retries.
    #[test]
    fn a_cache_is_dropped_once_the_portal_never_answers() {
        let dir = tempfile::tempdir().unwrap();
        let cache = stale_cache(dir.path());
        let settings = follow_with_pump(
            ColorMode::System,
            None,
            PortalConfig::default(),
            Duration::from_secs(5),
            &[Duration::ZERO],
            Some(cache.clone()),
            |_| async { false }.boxed_local(),
        );
        drain(settings.interface_link.unwrap().take_updates().unwrap());
        assert!(!cache.exists());
    }

    #[test]
    fn snapshot_retries_when_no_key_answers_even_with_fixed_mode_and_font() {
        fn missing<T>() -> compass_portals::Result<T> {
            Err(compass_portals::PortalError::Bus(zbus::Error::Failure(
                "portal not up yet".to_owned(),
            )))
        }
        assert!(should_retry_snapshot(None, None, &missing(), &missing()));
        assert!(!should_retry_snapshot(None, None, &Ok(None), &missing()));
        assert!(!should_retry_snapshot(None, None, &missing(), &Ok(None)));
    }
}
