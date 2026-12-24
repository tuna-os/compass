//! The launcher's window: a Rune overlay, and the search field on it.
//!
//! Rune has no placement in the middle of an output. The overlay therefore
//! covers the output, transparent except for the card in its centre, and only
//! the card takes the pointer ([`OverlayInput::Regions`]), so everything around
//! it stays clickable.
//!
//! All state lives on Rune's event thread. The engine's commands reach it from
//! a thread of their own, through [`OverlayHandle::update`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use compass_ui::design::{Geometry, Palette, Rgb};
use compass_ui::{AppFlags, EngineLink, RunError};
use rune::tok::TextStyle;
use rune::{
    App, AppHandle, AppSpec, Availability, Color, Cx, El, ExclusiveZone, Key, KeyEvent, KeyPolicy,
    OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, TextEdit, Tx,
    WaylandLayer, el, row, text_input,
};

use crate::presence::{Action, Event, Presence};

/// The layer-shell namespace, the one the Iced launcher's surface has, so a
/// compositor rule written for it still matches.
const NAMESPACE: &str = "compass";

/// Key of the card, the only part of the overlay that takes the pointer.
pub const CARD: &str = "card";
/// Key of the search field.
pub const SEARCH_FIELD: &str = "search-field";

/// What the window draws and decides with.
#[derive(Debug)]
pub struct Launcher {
    query: TextEdit,
    presence: Presence,
    clear_on_hide: bool,
    palette: Palette,
    geometry: Geometry,
    link: Option<EngineLink>,
    window: Option<Window>,
    /// Counts the shows, so that news of an earlier surface is told apart.
    shows: u64,
}

/// Rune's end of the window. A test drives [`Launcher`] without one.
struct Window {
    overlay: OverlayHandle<Launcher>,
    app: AppHandle<()>,
}

impl std::fmt::Debug for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Window").finish_non_exhaustive()
    }
}

impl Launcher {
    /// The launcher `flags` describe, hidden and with an empty field.
    #[must_use]
    pub fn new(flags: &AppFlags) -> Self {
        let mut query = TextEdit::new("");
        query.focused = true;
        Self {
            query,
            presence: Presence::new(flags.link.is_some(), flags.exit_on_engine_disconnect),
            clear_on_hide: flags.pop_to_root_on_close,
            palette: flags.theme.palette(flags.appearance),
            geometry: flags
                .appearance_preset
                .geometry
                .scaled_text(flags.text_scale.unwrap_or(1.0)),
            link: flags.link.clone(),
            window: None,
            shows: 0,
        }
    }

    /// What is typed in the search field.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query.text
    }

    /// Whether the launcher is on screen or on its way there.
    #[must_use]
    pub const fn is_visible(&self) -> bool {
        self.presence.is_visible()
    }

    /// Puts the launcher on screen at start, before any command.
    pub fn open(&mut self) {
        let actions = self.presence.open();
        self.carry_out(actions);
    }

    /// Decides about `event` and does what that calls for.
    pub fn handle(&mut self, event: Event) {
        let actions = self.presence.on(event);
        self.carry_out(actions);
    }

    fn carry_out(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Show => self.show(),
                Action::Hide => self.hide(),
                Action::Report(outcome) => {
                    if let Some(link) = &self.link {
                        link.report(outcome);
                    }
                }
                Action::Quit => {
                    if let Some(window) = &self.window {
                        window.app.quit();
                    }
                }
            }
        }
    }

    fn show(&mut self) {
        self.shows += 1;
        let show = self.shows;
        let Some(Window { overlay, .. }) = &self.window else {
            return;
        };
        overlay.show();
        overlay.request_keys();
        overlay.after_presented(move |launcher, outcome, _| {
            if launcher.shows != show {
                return;
            }
            if outcome.is_presented() {
                launcher.handle(Event::Presented);
            } else if launcher.is_visible() {
                launcher.lost();
            }
        });
    }

    fn hide(&mut self) {
        if self.clear_on_hide {
            self.query.clear();
        }
        let show = self.shows;
        if let Some(Window { overlay, .. }) = &self.window {
            overlay.hide();
            overlay.after_hidden(move |launcher, _| {
                if launcher.shows == show {
                    launcher.handle(Event::Hidden);
                }
            });
        }
    }

    /// The surface failed or the compositor closed it. Rune would put it back
    /// by itself; hiding it keeps the window what the engine is told it is.
    fn lost(&mut self) {
        let mut reason = None;
        if let Some(Window { overlay, .. }) = &self.window {
            reason = overlay.failure();
            overlay.hide();
        }
        let reason = reason.unwrap_or_else(|| "the compositor closed the launcher".to_owned());
        tracing::warn!(%reason, "the launcher's surface is gone");
        self.handle(Event::Lost(reason));
    }
}

/// The overlay's view: the card in the middle of the output.
pub fn view(launcher: &Launcher, _: &mut Cx<Launcher>) -> El {
    let (palette, geometry) = (&launcher.palette, &launcher.geometry);
    let query_size = f32::from(geometry.query_size);
    let input = text_input(
        &launcher.query,
        TextStyle::new(query_size, 400.0).lh(query_size * 1.3),
    )
    .key(SEARCH_FIELD)
    .label("Search")
    .single_line()
    .grow(1.0)
    .color(color(palette.text))
    .placeholder("Search…", color(palette.muted))
    .on_edit(|launcher: &mut Launcher| &mut launcher.query)
    .on_input_key(on_key);
    let field = row()
        .w_full()
        .h(f32::from(geometry.field_height))
        .px(14.0)
        .center_y()
        .radius(f32::from(geometry.field_radius))
        .fill(color(palette.field))
        .border(1.0, color(palette.border))
        .child(input);
    let card = el()
        .key(CARD)
        .hit()
        .w(f32::from(geometry.card_width))
        .padding(f32::from(geometry.card_padding))
        .radius(f32::from(geometry.card_radius))
        .fill(color(palette.card()))
        .border(1.0, color(palette.border))
        .child(field);
    el().w_full().h_full().center().child(card)
}

/// Escape dismisses the launcher; every other key is the field's.
fn on_key(launcher: &mut Launcher, event: &KeyEvent, _: &mut Tx) -> bool {
    if event.key != Key::Escape {
        return false;
    }
    launcher.handle(Event::Escape);
    true
}

fn color(rgb: Rgb) -> Color {
    let channel = |value: u8| f32::from(value) / 255.0;
    Color {
        r: channel(rgb.r),
        g: channel(rgb.g),
        b: channel(rgb.b),
        a: 1.0,
    }
}

/// Runs the resident launcher on a layer surface until it is told to end.
///
/// # Errors
///
/// [`RunError::Start`] when Rune's event loop cannot start, and
/// [`RunError::Stopped`] when it fails under a running launcher, as when the
/// connection to the compositor is lost.
pub fn run(flags: AppFlags) -> Result<(), RunError> {
    let launcher = Launcher::new(&flags);
    let overlay_spec = OverlaySpec::new(NAMESPACE, (0.0, 0.0), view)
        .options(OverlayOptions {
            placement: Some(OverlayPlacement::FullScreen),
            keys: KeyPolicy::Exclusive,
            input: OverlayInput::Regions,
            ..OverlayOptions::default()
        })
        .wayland_layer(WaylandLayer::Top)
        .exclusive_zone(ExclusiveZone::None)
        .on_key(on_key)
        .on_availability(|launcher, availability, _| {
            if availability == Availability::Unavailable {
                launcher.lost();
            }
        });

    // The process's arguments are `compass`'s, not Rune's.
    let mut app = App::new(AppSpec::new("Compass", (1.0, 1.0), || (), |(), _| el()))
        .args([])
        .windowless();
    let overlay = app.overlay(overlay_spec, launcher);
    let window = Window {
        overlay: overlay.clone(),
        app: app.handle(),
    };
    // Without an engine nothing could show a launcher that starts hidden.
    let hidden = flags.start_hidden && flags.link.is_some();
    let started = Arc::new(AtomicBool::new(false));
    let running = Arc::clone(&started);
    overlay.update(move |launcher, _| {
        running.store(true, Ordering::Relaxed);
        launcher.window = Some(window);
        if !hidden {
            launcher.open();
        }
    });
    if let Some(link) = &flags.link {
        follow_engine(link, overlay).map_err(|error| RunError::Start(error.to_string()))?;
    }

    app.try_run().map_err(|error| {
        if started.load(Ordering::Relaxed) {
            RunError::Stopped(error)
        } else {
            RunError::Start(error)
        }
    })
}

/// Passes the engine's commands to the window, and its hanging up.
fn follow_engine(link: &EngineLink, overlay: OverlayHandle<Launcher>) -> std::io::Result<()> {
    let Some(mut commands) = link.take_commands() else {
        return Ok(());
    };
    std::thread::Builder::new()
        .name("compass-commands".to_owned())
        .spawn(move || {
            while let Some(command) = commands.blocking_recv() {
                overlay.update(move |launcher, _| launcher.handle(Event::Command(command)));
            }
            overlay.update(|launcher, _| launcher.handle(Event::EngineDisconnected));
        })?;
    Ok(())
}
