//! The launcher's window: a Rune overlay, and the search field on it.
//!
//! Rune has no placement in the middle of an output. The overlay therefore
//! covers the output, transparent except for the card in its centre, and only
//! the card takes the pointer ([`OverlayInput::Regions`]), so everything around
//! it stays clickable.
//!
//! All state lives on Rune's event thread. The engine's commands reach it from
//! a thread of their own, through [`OverlayHandle::update`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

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
    surface: Option<Box<dyn Surface>>,
    /// Why the surface went, if that ends the process. [`run`] reads it once
    /// the event loop, which owns the launcher, has returned.
    fatal: Arc<Mutex<Option<String>>>,
}

/// What a surface calls once it has news of a show: whether a frame of it
/// reached the screen.
pub type OnPresented = Box<dyn FnOnce(&mut Launcher, bool) + Send>;
/// What a surface calls once it has gone.
pub type OnHidden = Box<dyn FnOnce(&mut Launcher) + Send>;

/// What the launcher asks of the surface it is drawn on: the part of Rune's
/// overlay it uses, so a test can stand in for the compositor.
pub trait Surface: Send {
    /// Puts the surface on screen and asks for the keyboard.
    fn show(&self);
    /// Takes the surface off the screen.
    fn hide(&self);
    /// Calls `then` when the next frame is presented, or with `false` if the
    /// surface goes before one is.
    fn after_presented(&self, then: OnPresented);
    /// Calls `then` once the surface has gone, whoever took it away.
    fn after_hidden(&self, then: OnHidden);
    /// Why the surface cannot be shown, when Rune knows.
    fn failure(&self) -> Option<String>;
    /// Ends the process.
    fn quit(&self);
}

/// Rune's end of the window.
struct Window {
    overlay: OverlayHandle<Launcher>,
    app: AppHandle<()>,
}

impl Surface for Window {
    fn show(&self) {
        self.overlay.show();
        self.overlay.request_keys();
    }

    fn hide(&self) {
        self.overlay.hide();
    }

    fn after_presented(&self, then: OnPresented) {
        self.overlay
            .after_presented(move |launcher, outcome, _| then(launcher, outcome.is_presented()));
    }

    fn after_hidden(&self, then: OnHidden) {
        self.overlay.after_hidden(move |launcher, _| then(launcher));
    }

    fn failure(&self) -> Option<String> {
        self.overlay.failure()
    }

    fn quit(&self) {
        self.app.quit();
    }
}

impl std::fmt::Debug for dyn Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Surface")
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
            surface: None,
            fatal: Arc::default(),
        }
    }

    /// Draws the launcher on `surface`. Without one it only decides.
    pub fn attach(&mut self, surface: Box<dyn Surface>) {
        self.surface = Some(surface);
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
        if let Event::Lost(reason) = &event
            && self.link.is_none()
        {
            self.fatal
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(|| reason.clone());
        }
        let was_visible = self.presence.is_visible();
        let actions = self.presence.on(event);
        // However it went, asked for or not.
        if was_visible && !self.presence.is_visible() && self.clear_on_hide {
            self.query.clear();
        }
        self.carry_out(actions);
    }

    fn carry_out(&mut self, actions: Vec<Action>) {
        for action in actions {
            match action {
                Action::Show(show) => self.show(show),
                Action::Hide(show) => self.hide(show),
                Action::Report(outcome) => {
                    if let Some(link) = &self.link {
                        link.report(outcome);
                    }
                }
                Action::Quit => {
                    if let Some(surface) = &self.surface {
                        surface.quit();
                    }
                }
            }
        }
    }

    fn show(&self, show: u64) {
        let Some(surface) = &self.surface else {
            return;
        };
        surface.show();
        surface.after_presented(Box::new(move |launcher, presented| {
            if presented {
                launcher.handle(Event::Presented(show));
                launcher.watch(show);
            } else if launcher.presence.is_visible_since(show) {
                launcher.surface_lost();
            }
        }));
    }

    /// Rune hides a surface by itself too, and does not always say so: one
    /// whose output is removed only goes. So a surface that goes while it is
    /// still wanted counts as lost.
    fn watch(&self, show: u64) {
        let Some(surface) = &self.surface else {
            return;
        };
        surface.after_hidden(Box::new(move |launcher| {
            if launcher.presence.is_visible_since(show) {
                launcher.surface_lost();
            }
        }));
    }

    fn hide(&self, show: u64) {
        if let Some(surface) = &self.surface {
            surface.hide();
            surface.after_hidden(Box::new(move |launcher| {
                launcher.handle(Event::Hidden(show));
            }));
        }
    }

    /// The surface failed, or was taken away. Rune might put it back by
    /// itself; hiding it keeps the window what the engine is told it is.
    pub fn surface_lost(&mut self) {
        let mut reason = None;
        if let Some(surface) = &self.surface {
            reason = surface.failure();
            surface.hide();
        }
        let reason = reason.unwrap_or_else(|| "the launcher's surface was taken away".to_owned());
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
/// connection to the compositor is lost, or when a launcher without an engine
/// loses its surface.
pub fn run(flags: AppFlags) -> Result<(), RunError> {
    let launcher = Launcher::new(&flags);
    let fatal = Arc::clone(&launcher.fatal);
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
                launcher.surface_lost();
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
        launcher.attach(Box::new(window));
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
    })?;
    match fatal.lock().unwrap_or_else(PoisonError::into_inner).take() {
        Some(reason) => Err(RunError::Stopped(reason)),
        None => Ok(()),
    }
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
