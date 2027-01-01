//! The launcher's window: a Rune overlay with the card on it, and what
//! connects it to [`LauncherApp`].
//!
//! Rune has no placement in the middle of an output. The overlay therefore
//! ([`Backing::Layer`]) covers the output, transparent except for the card in its centre. Only what
//! is marked takes the pointer ([`OverlayInput::Regions`]): the card, and,
//! where the launcher closes on a click elsewhere, everything around it too.
//!
//! Without layer-shell the overlay is an ordinary window
//! ([`Backing::Toplevel`]). It is sized to the card, follows it when a dmenu
//! list asks for another size, is shrunk to fit a small monitor, and has no
//! HUD, as the Iced launcher's toplevel has none. The window manager may close
//! it, which dismisses the launcher.
//!
//! All state lives on Rune's event thread. The engine's commands and finished
//! futures reach it from other threads, through [`OverlayHandle::update`].
//!
//! `LauncherApp` asks for a window and waits to hear that it is there, and
//! asks for it to go and waits to hear that it went. On Wayland both take the
//! compositor a while (ADR-0015), so `Opened` and `Closed` are sent when Rune
//! says the frame was presented and the surface is gone.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use compass_core::AppIndex;
use compass_ui::design::{GEOMETRY, Geometry, Palette, Rgb, SHADOW_PADDING, panel_metric};
use compass_ui::fonts_page::SpecimenLine;
use compass_ui::highlight::{self, Run};
use compass_ui::keys::{Key, KeyEvent as LauncherKey, Named};
use compass_ui::semantics::{
    Block, BlockKind, ColumnAlign, Document, DocumentImage, ElementKind, Field, FieldKind, Form,
    Item, ListPlace, Metadata, Quote, Span, Table,
};
use compass_ui::task::{Effect, Size};
use compass_ui::window::Id;
use compass_ui::{
    AppFlags, DocumentArt, EngineLink, LauncherApp, Message, PanelLine, PanelModel, Question,
    RootBody, RootFooter, RootListRow, RowArt, RowPicture, RunError, Tile, TileSection, UiCommand,
    ViewBody, ViewFilter, ViewModel,
};
use futures_util::StreamExt as _;
use rune::tok::{Family, TextStyle};
use rune::{
    Align, App, AppHandle, AppSpec, Availability, Color, Cx, El, ExclusiveZone, KeyEvent,
    KeyPolicy, Link, OverlayHandle, OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec,
    PointerPress, ScrollSpec, Side, Span as TextSpan, SystemMaterial, TextEdit, Tx, WaylandLayer,
    WaylandSurface, col, el, row, text, text_input,
};
use rune::{SecretInput, secret_input};

use crate::highlights::Highlights;
use crate::keys;
use crate::pictures::Pictures;
use crate::tasks::{self, Post, Step};

/// The layer-shell namespace, the one the Iced launcher's surface has, so a
/// compositor rule written for it still matches.
const NAMESPACE: &str = "compass";

/// Key of the card, the only part of the overlay that takes the pointer.
pub const CARD: &str = "card";
/// Key of the search field.
pub const SEARCH_FIELD: &str = "search-field";
/// Key of the list.
pub const SIDEBAR: &str = "settings-sidebar";
const LIST: &str = "results";
/// The names the state scrolls by. Iced gives them to the root list or a
/// page's text, and to the settings' form; here both are [`LIST`].
const SCROLLED_AS_LIST: [&str; 2] = ["root-results", "settings-body"];
/// Key of the selected row.
pub const SELECTED: &str = "selected-row";

/// Key of a question the card is asking.
pub const QUESTION: &str = "question";
/// Key of a form's text field, before its position.
pub const FIELD: &str = "field-";
/// Key of the pane beside a view's rows.
pub const DETAIL: &str = "detail";
/// The detail pane's quoted text.
pub const PREVIEW_TEXT: &str = "preview-text";
/// The side of the HUD's builtin icon, in points.
const HUD_ICON: f32 = 16.0;
/// The height of a view's status line.
const STATUS_LINE: f32 = 24.0;
/// Key of the status bar, which the action panel sits above.
pub const STATUS_BAR: &str = "status-bar";
/// Key of the action panel.
pub const PANEL: &str = "action-panel";
/// Key of the action panel's filter.
pub const PANEL_FIELD: &str = "action-filter";
/// Key of the selected action.
pub const PANEL_SELECTED: &str = "selected-action";

/// The room the list leaves under it and above the card's foot.
const LIST_MARGIN: f32 = 12.0;

/// The status bar's height, the Iced launcher's.
const FOOTER_HEIGHT: f32 = 30.0;

/// What a surface calls once it has news of a show: whether a frame of it
/// reached the screen.
pub type OnPresented = Box<dyn FnOnce(&mut Launcher, bool) + Send>;
/// What a surface calls once it has gone.
pub type OnHidden = Box<dyn FnOnce(&mut Launcher) + Send>;

/// How the next frame moves [`LIST`].
#[derive(Debug, Clone, Copy)]
enum Scroll {
    /// Down by this many points, up when negative.
    By(f32),
    ToStart,
    ToEnd,
}

/// What the HUD's pill says, and in what colours.
#[derive(Debug, Clone, PartialEq)]
pub struct Pill {
    /// The line of text.
    pub text: String,
    /// An emoji before it, drawn as text.
    pub icon: Option<String>,
    /// The file of a builtin icon before it, drawn 16 points square in the
    /// text colour. Never set together with `icon`.
    pub icon_file: Option<PathBuf>,
    family: Family,
    palette: Palette,
}

/// What the HUD's overlay holds: the pill, and the images it has decoded.
/// The HUD has its own surface, so it keeps its own set.
struct HudState {
    pill: Option<Pill>,
    pictures: Pictures,
}

/// The HUD: the pill in the middle of its own see-through surface.
fn pill_view(shown: &HudState, _: &mut Cx<HudState>) -> El {
    let Some(pill) = &shown.pill else {
        return el();
    };
    FAMILY.set(pill.family);
    let line = |contents: String| {
        text(contents)
            .font(type_at(13.0))
            .color(color(pill.palette.text))
            .max_lines(1)
    };
    let drawn = row()
        .gap(5.0)
        .px(15.0)
        .py(10.0)
        .max_w(300.0)
        .center_y()
        .radius(999.0)
        .fill(Color {
            a: 0.9,
            ..color(pill.palette.surface)
        })
        .border(1.0, color(pill.palette.border))
        .children(pill.icon.clone().map(line))
        .children(pill.icon_file.as_deref().map(|file| {
            shown
                .pictures
                .tinted(file, HUD_ICON, color(pill.palette.text))
        }))
        .child(col().min_w(0.0).child(line(pill.text.clone())));
    col().w_full().h_full().center().child(drawn)
}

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
    /// Asks for a window of `size` points. Only a toplevel is asked: the
    /// layer surface covers its output.
    fn resize(&self, size: (f32, f32));
    /// The size in points of the monitor to fit a toplevel to, when Rune
    /// knows one.
    fn monitor(&self) -> Option<(f32, f32)>;
    /// Ends the process.
    fn quit(&self);
    /// Puts `pill` up over the desktop, or changes what it says. It takes
    /// neither the keyboard nor the pointer.
    fn show_hud(&self, pill: Pill);
    /// Takes the pill down.
    fn hide_hud(&self);
    /// Asks for the compositor's shortcuts to reach the launcher, or gives
    /// them back. Asked only when the answer changes.
    fn inhibit_shortcuts(&self, inhibit: bool);
}

/// Rune's end of the window.
struct Window {
    overlay: OverlayHandle<Launcher>,
    app: AppHandle<()>,
    hud: OverlayHandle<HudState>,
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

    fn resize(&self, size: (f32, f32)) {
        self.overlay.resize(size);
    }

    fn monitor(&self) -> Option<(f32, f32)> {
        // Rune does not say which display an overlay is on, so take the
        // smallest: a window that fits it fits them all.
        #[allow(clippy::cast_possible_truncation)]
        rune::displays()
            .into_iter()
            .filter(|display| display.scale > 0.0)
            .map(|display| {
                let (width, height) = display.size;
                (
                    (f64::from(width) / display.scale) as f32,
                    (f64::from(height) / display.scale) as f32,
                )
            })
            .min_by(|a, b| (a.0 * a.1).total_cmp(&(b.0 * b.1)))
    }

    fn quit(&self) {
        self.app.quit();
    }

    fn show_hud(&self, pill: Pill) {
        self.hud.update(move |shown, _| shown.pill = Some(pill));
        self.hud.show();
    }

    fn hide_hud(&self) {
        self.hud.hide();
    }

    fn inhibit_shortcuts(&self, inhibit: bool) {
        self.overlay.set_inhibit_shortcuts(inhibit);
    }
}

impl std::fmt::Debug for dyn Surface {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Surface")
    }
}

/// A form's text field. A password's is one Rune never shows, copies or
/// keeps an undo history of.
enum Entry {
    Plain(TextEdit),
    Secret(SecretInput),
}

/// The text a form field holds, and whether it is hidden.
fn text_of((position, field): (usize, &Field)) -> Option<(usize, &str, bool)> {
    match &field.kind {
        FieldKind::Text { value, secret, .. } => Some((position, value, *secret)),
        FieldKind::Date { value, .. } => Some((position, value, false)),
        _ => None,
    }
}

/// The window the launcher's state has asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    id: Id,
    presented: bool,
}

/// What the window draws and decides with.
pub struct Launcher {
    app: LauncherApp,
    query: TextEdit,
    /// The query the field and the state last agreed on: whichever differs
    /// from it is the one that changed.
    agreed: String,
    /// The action panel's filter, and what was agreed about it, while the
    /// panel is open.
    filter: Option<(TextEdit, String)>,
    /// The text fields of the form on screen, by position, and what was
    /// agreed about each.
    fields: BTreeMap<usize, (Entry, String)>,
    /// The form field the state last had the keyboard on.
    on_field: Option<usize>,
    /// Whether a field has been touched since the fields were last read.
    query_touched: bool,
    window: Option<Shown>,
    surface: Option<Box<dyn Surface>>,
    link: Option<EngineLink>,
    runtime: tokio::runtime::Handle,
    post: Post,
    pictures: Pictures,
    highlights: Highlights,
    /// Sends the second's tick while the clock shows.
    clock: Option<tokio::task::AbortHandle>,
    /// The HUD's surface as the state knows it, and what is on it.
    hud: Option<(Id, Option<Pill>)>,
    hud_ticker: Option<tokio::task::AbortHandle>,
    /// What the surface was last asked about the compositor's shortcuts.
    inhibiting: bool,
    /// What the next frame's [`Tx`] has to do.
    reveal: bool,
    scrolls: Vec<Scroll>,
    clipboard: Option<String>,
    /// Why the surface went, if that ends the process. [`run`] reads it once
    /// the event loop, which owns the launcher, has returned.
    fatal: Arc<Mutex<Option<String>>>,
    backing: Backing,
    /// The size last asked of a toplevel.
    window_size: (f32, f32),
}

impl std::fmt::Debug for Launcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Launcher")
            .field("window", &self.window)
            .finish_non_exhaustive()
    }
}

impl Launcher {
    /// The launcher `flags` describe, with no window yet. Futures run on
    /// `runtime`, and what they produce comes back through `post`.
    #[must_use]
    pub fn new(flags: AppFlags, runtime: tokio::runtime::Handle, post: Post) -> Self {
        Self::build(flags, LauncherApp::new, runtime, post)
    }

    /// [`Self::new`] over `index` rather than the machine's applications.
    #[must_use]
    pub fn with_index(
        flags: AppFlags,
        index: AppIndex,
        runtime: tokio::runtime::Handle,
        post: Post,
    ) -> Self {
        Self::build(
            flags,
            |flags| LauncherApp::new_over(index, flags),
            runtime,
            post,
        )
    }

    fn build(
        flags: AppFlags,
        app: impl FnOnce(AppFlags) -> (LauncherApp, compass_ui::task::Task<Message>),
        runtime: tokio::runtime::Handle,
        post: Post,
    ) -> Self {
        let link = flags.link.clone();
        let onboarding = flags.onboarding.clone();
        let hidden = flags.start_hidden && flags.link.is_some();
        let (app, task) = app(flags);
        // The HUD is a layer surface too; `on_backing` turns it off where
        // there is none.
        let mut app = app.with_hud(true);
        app.first_run(onboarding, hidden);
        let mut query = TextEdit::new("");
        query.focused = true;
        let mut launcher = Self {
            app,
            query,
            agreed: String::new(),
            filter: None,
            fields: BTreeMap::new(),
            on_field: None,
            query_touched: false,
            window: None,
            surface: None,
            link,
            runtime,
            pictures: Pictures::new(Arc::clone(&post)),
            highlights: Highlights::default(),
            post,
            clock: None,
            hud: None,
            hud_ticker: None,
            inhibiting: false,
            reveal: false,
            scrolls: Vec::new(),
            clipboard: None,
            fatal: Arc::default(),
            backing: Backing::Layer,
            window_size: launcher_options(Backing::Toplevel).1,
        };
        launcher.run(task);
        launcher.hear_assistive_technology();
        launcher
    }

    /// The launcher as drawn on `backing`, which decides whether it has a
    /// HUD, whether its window is sized, and what its view does about a
    /// compositor that takes the keyboard away.
    #[must_use]
    pub fn on_backing(mut self, backing: Backing) -> Self {
        self.backing = backing;
        // Without layer-shell the pill would be a window of its own, which
        // can take the focus the user's app should get back.
        self.app = self.app.with_hud(backing == Backing::Layer);
        self
    }

    /// Passes on what assistive technology asks of the window's tree, when
    /// the binary installed one (`compass_ui::accessibility`). The state
    /// keeps the tree itself in step after every update.
    fn hear_assistive_technology(&self) {
        let Some(mut requests) = compass_ui::accessibility::take_requests() else {
            return;
        };
        let post = Arc::clone(&self.post);
        self.runtime.spawn(async move {
            while let Some(request) = requests.recv().await {
                post(vec![Step::Deliver(Message::Accessibility(request))]);
            }
        });
    }

    /// Draws the launcher on `surface`, and opens it unless it starts hidden.
    pub fn attach(&mut self, surface: Box<dyn Surface>, hidden: bool) {
        self.surface = Some(surface);
        self.follow_settings();
        // Without an engine nothing could show a launcher that starts hidden.
        if !hidden || self.link.is_none() {
            self.command_at_start();
        }
    }

    /// Passes the host's appearance and configuration changes on as they
    /// come.
    fn follow_settings(&self) {
        for mut updates in self.app.live_updates() {
            let post = Arc::clone(&self.post);
            self.runtime.spawn(async move {
                while let Some(message) = updates.next().await {
                    post(vec![Step::Deliver(message)]);
                }
            });
        }
    }

    /// Runs the clock's tick only while there is a clock on screen.
    fn keep_time(&mut self) {
        let wanted = self.window.is_some_and(|shown| shown.presented) && self.app.wants_clock();
        if !wanted {
            if let Some(clock) = self.clock.take() {
                clock.abort();
            }
        } else if self.clock.is_none() {
            let post = Arc::clone(&self.post);
            let ticking = self.runtime.spawn(async move {
                let mut every = tokio::time::interval(std::time::Duration::from_secs(1));
                loop {
                    every.tick().await;
                    post(vec![Step::Deliver(Message::ClockTick)]);
                }
            });
            self.clock = Some(ticking.abort_handle());
        }
    }

    /// Opens the window as a summon would, with no engine waiting.
    fn command_at_start(&mut self) {
        // `Show` answers the engine, which has not asked: tell the state the
        // window is wanted without a command.
        let task = self.app.open_at_start();
        self.run(task);
    }

    /// Why [`run_on`] is to end in an error, once the surface has gone.
    #[must_use]
    pub fn failure(&self) -> Option<String> {
        self.fatal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The state the window draws.
    #[must_use]
    pub const fn app(&self) -> &LauncherApp {
        &self.app
    }

    /// Whether the window is on screen or on its way there.
    #[must_use]
    pub const fn is_on_screen(&self) -> bool {
        self.window.is_some()
    }

    /// Passes the engine's command on.
    pub fn command(&mut self, command: UiCommand) {
        self.send(Message::Command(command));
    }

    /// Updates the state with `message` and does what that calls for.
    pub fn send(&mut self, message: Message) {
        let task = self.app.update(message);
        self.run(task);
    }

    /// Takes what came off the event thread.
    pub fn take(&mut self, steps: Vec<Step>) {
        self.work(steps.into());
    }

    fn run(&mut self, task: compass_ui::task::Task<Message>) {
        let mut now = Vec::new();
        tasks::run(task, &mut now, &self.runtime, &self.post);
        self.work(now.into());
    }

    fn work(&mut self, mut steps: VecDeque<Step>) {
        while let Some(step) = steps.pop_front() {
            let task = match step {
                Step::Deliver(message) => self.app.update(message),
                Step::Then(task) => task,
                Step::Do(Effect::QueryMonitorSize(id)) if self.backing == Backing::Toplevel => {
                    let monitor = self.surface.as_ref().and_then(|surface| surface.monitor());
                    let monitor = monitor.map(|(width, height)| Size::new(width, height));
                    self.app.update(Message::MonitorSized(id, monitor))
                }
                Step::Do(effect) => {
                    self.perform(effect);
                    continue;
                }
            };
            let mut now = Vec::new();
            tasks::run(task, &mut now, &self.runtime, &self.post);
            // Before what was already waiting, as the task it came from was.
            for step in now.into_iter().rev() {
                steps.push_front(step);
            }
        }
        // The state may have cleared or replaced the field itself, or gone
        // to another view with its own.
        if self.agreed != self.app.field().1 {
            self.agreed = self.app.field().1.to_owned();
            if self.query.text != self.agreed {
                self.query = TextEdit::new(self.agreed.clone());
                self.query.focused = true;
            }
        }
        self.follow_panel();
        self.follow_form();
        self.follow_hud();
        self.follow_shortcuts();
        self.keep_time();
    }

    /// Inhibits the compositor's shortcuts exactly while a recorder records
    /// on a launcher that is on screen. Rune keeps the request over a hide,
    /// so it is withdrawn rather than left to the surface going. A toplevel is
    /// never inhibited, as the Iced launcher's is not.
    fn follow_shortcuts(&mut self) {
        let wanted = self.backing == Backing::Layer
            && self.window.is_some()
            && self.app.shortcuts_inhibited();
        if wanted != self.inhibiting
            && let Some(surface) = &self.surface
        {
            surface.inhibit_shortcuts(wanted);
            self.inhibiting = wanted;
        }
    }

    /// Gives the panel's filter the keyboard while the panel is open, and
    /// the search field it back after.
    fn follow_panel(&mut self) {
        let wanted = match self.app.panel_model() {
            Some(PanelModel::Actions { filter, .. }) => Some(filter),
            _ => None,
        };
        let Some(wanted) = wanted else {
            if self.filter.take().is_some() {
                self.query.focused = true;
            }
            return;
        };
        if self
            .filter
            .as_ref()
            .is_none_or(|(_, agreed)| *agreed != wanted)
        {
            let mut field = TextEdit::new(wanted.clone());
            field.focused = true;
            self.query.focused = false;
            self.filter = Some((field, wanted));
        }
    }

    /// Keeps a widget for each of the form's text fields, with the keyboard
    /// on the one the state has it on.
    fn follow_form(&mut self) {
        let form = match self.app.view_model() {
            Some(ViewModel {
                body: ViewBody::Form(form) | ViewBody::Settings { form, .. },
                ..
            }) => Some(form),
            _ => None,
        };
        let Some(form) = form else {
            if !self.fields.is_empty() || self.on_field.is_some() {
                self.fields.clear();
                self.on_field = None;
                self.query.focused = self.filter.is_none();
            }
            return;
        };
        let moved = form.focused != self.on_field;
        self.on_field = form.focused;
        for (position, value, secret) in form.fields.iter().enumerate().filter_map(text_of) {
            let stale = self
                .fields
                .get(&position)
                .is_none_or(|(_, agreed)| agreed != value);
            if stale {
                let entry = if secret {
                    Entry::Secret(SecretInput::new(value.to_owned()).single_line())
                } else {
                    let mut edit = TextEdit::new(value.to_owned());
                    edit.focused = form.focused == Some(position);
                    Entry::Plain(edit)
                };
                self.fields.insert(position, (entry, value.to_owned()));
            }
        }
        if moved {
            for (position, (entry, _)) in &mut self.fields {
                if let Entry::Plain(edit) = entry {
                    edit.focused = form.focused == Some(*position);
                }
            }
            // On no field at all, the settings' search has the keyboard.
            self.query.focused = form.focused.is_none() && self.filter.is_none();
            self.reveal = true;
        }
    }

    /// [`Self::field`] for a form's text field.
    fn plain_field(&mut self, position: usize) -> &mut TextEdit {
        self.touched();
        match self.fields.get_mut(&position) {
            Some((Entry::Plain(edit), _)) => edit,
            // Gone since the view that asked was built.
            _ => &mut self.query,
        }
    }

    /// A click on a form's field, or on one of its options.
    fn form_pressed(&mut self, position: usize, option: Option<usize>) {
        // The settings' and first-run controls answer with work to run.
        let task = self.app.control_press(position, option);
        if !matches!(task, compass_ui::task::Task::None) {
            self.run(task);
            return;
        }
        match self.app.form_press(position, option) {
            Some(message) => self.send(message),
            // Changed in place: only the widgets have to follow.
            None => self.work(VecDeque::new()),
        }
    }

    /// [`Self::plain_field`] for a password.
    fn secret_field(&mut self, position: usize) -> &mut SecretInput {
        self.touched();
        let (entry, _) = self
            .fields
            .entry(position)
            .or_insert_with(|| (Entry::Secret(SecretInput::default()), String::new()));
        if !matches!(entry, Entry::Secret(_)) {
            *entry = Entry::Secret(SecretInput::default());
        }
        match entry {
            Entry::Secret(secret) => secret,
            Entry::Plain(_) => unreachable!("just made a secret"),
        }
    }

    /// Whether Enter belongs to the field being typed in, as a new line.
    fn typing_lines(&self) -> bool {
        let Some(ViewModel {
            body: ViewBody::Form(form),
            ..
        }) = self.app.view_model()
        else {
            return false;
        };
        form.focused
            .and_then(|at| form.fields.get(at))
            .is_some_and(|field| {
                matches!(
                    field.kind,
                    FieldKind::Text {
                        multiline: true,
                        ..
                    }
                )
            })
    }

    fn perform(&mut self, effect: Effect) {
        match effect {
            // A hidden window keeps its last size, so each opening says it.
            Effect::OpenWindow { id, size } => {
                self.resize(size);
                self.open(id);
            }
            Effect::ResizeWindow(id, size) if self.window.is_some_and(|shown| shown.id == id) => {
                self.resize(size);
            }
            Effect::OpenHud(id) => {
                self.hud = Some((id, None));
                self.follow_hud();
                self.tick_hud();
            }
            Effect::CloseWindow(id) if self.hud.as_ref().is_some_and(|(hud, _)| *hud == id) => {
                self.hud = None;
                if let Some(ticker) = self.hud_ticker.take() {
                    ticker.abort();
                }
                if let Some(surface) = &self.surface {
                    surface.hide_hud();
                }
            }
            Effect::CloseWindow(id) => self.close(id),
            Effect::Reveal { .. } => self.reveal = true,
            Effect::ScrollBy { id, y } if SCROLLED_AS_LIST.contains(&&*id) => {
                self.scrolls.push(Scroll::By(y));
            }
            Effect::ScrollToStart(id) if SCROLLED_AS_LIST.contains(&&*id) => {
                self.scrolls.push(Scroll::ToStart);
                self.reveal = true;
            }
            Effect::ScrollToEnd(id) if SCROLLED_AS_LIST.contains(&&*id) => {
                self.scrolls.push(Scroll::ToEnd);
            }
            Effect::WriteClipboard(contents) => self.clipboard = Some(contents),
            Effect::Exit => {
                if let Some(surface) = &self.surface {
                    surface.quit();
                }
            }
            // The one field always has the keyboard, and the rest belong to
            // views and surfaces that are not ported.
            _ => {}
        }
    }

    /// The widest and tallest card the surface holds: a toplevel shrunk to
    /// fit its monitor, or by a dmenu list, bounds what is drawn in it.
    fn card_bounds(&self) -> (f32, f32) {
        match self.backing {
            Backing::Layer => (f32::INFINITY, f32::INFINITY),
            Backing::Toplevel => {
                let padding = f32::from(2 * SHADOW_PADDING);
                (self.window_size.0 - padding, self.window_size.1 - padding)
            }
        }
    }

    /// Sizes a toplevel. The layer surface covers its output whatever the
    /// card's size.
    fn resize(&mut self, size: Size) {
        if self.backing != Backing::Toplevel {
            return;
        }
        self.window_size = (size.width, size.height);
        if let Some(surface) = &self.surface {
            surface.resize(self.window_size);
        }
    }

    /// Puts what the HUD says now on its surface, when that has changed.
    fn follow_hud(&mut self) {
        let Some((_, shown)) = &mut self.hud else {
            return;
        };
        let Some(content) = self.app.hud_content() else {
            return;
        };
        let pill = Pill {
            text: content.text.clone(),
            icon: content.icon.clone().filter(|_| !content.icon_is_builtin()),
            icon_file: self.app.hud_icon_file(),
            family: self
                .app
                .font_family()
                .and_then(Family::try_intern)
                .unwrap_or_default(),
            palette: self.app.card_palette(),
        };
        if shown.as_ref() != Some(&pill) {
            if let Some(surface) = &self.surface {
                surface.show_hud(pill.clone());
            }
            *shown = Some(pill);
        }
    }

    /// Tells the state the time while the HUD is up, so it closes on time.
    fn tick_hud(&mut self) {
        if self.hud_ticker.is_some() {
            return;
        }
        let post = Arc::clone(&self.post);
        let ticking = self.runtime.spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_millis(100));
            loop {
                every.tick().await;
                post(vec![Step::Deliver(Message::HudTick(
                    std::time::Instant::now(),
                ))]);
            }
        });
        self.hud_ticker = Some(ticking.abort_handle());
    }

    fn open(&mut self, id: Id) {
        let Some(surface) = &self.surface else {
            return;
        };
        self.window = Some(Shown {
            id,
            presented: false,
        });
        surface.show();
        surface.after_presented(Box::new(move |launcher, presented| {
            match launcher.window {
                Some(shown) if shown.id == id => {}
                _ => return,
            }
            if !presented {
                launcher.lost(id);
                return;
            }
            launcher.window = Some(Shown {
                id,
                presented: true,
            });
            launcher.watch(id);
            launcher.send(Message::Opened(id));
            // The surface has the keyboard from its first frame. On a layer
            // surface Rune reports no loss, so `false` never arrives there; on
            // a toplevel `on_window_focus` tracks focus changes as they arrive.
            launcher.send(Message::WindowFocusChanged(true));
            // Sent once, so `summon_painted_ms` is not logged here: the frame
            // is already presented, and `summon_draw_ms` includes its paint.
            launcher.send(Message::FrameDrawn(id));
        }));
    }

    /// Rune hides a surface by itself too, and does not always say so: one
    /// whose output is removed only goes. So a surface that goes while it is
    /// still wanted counts as lost.
    fn watch(&self, id: Id) {
        let Some(surface) = &self.surface else {
            return;
        };
        surface.after_hidden(Box::new(move |launcher| {
            if launcher.window.is_some_and(|shown| shown.id == id) {
                launcher.lost(id);
            }
        }));
    }

    fn close(&mut self, id: Id) {
        if self.window.is_none_or(|shown| shown.id != id) {
            return;
        }
        self.window = None;
        if let Some(surface) = &self.surface {
            surface.hide();
            surface.after_hidden(Box::new(move |launcher| launcher.send(Message::Closed(id))));
        }
    }

    /// The surface failed, or was taken away.
    pub fn surface_lost(&mut self) {
        if let Some(shown) = self.window {
            self.lost(shown.id);
        }
    }

    /// Rune might put a lost surface back by itself; hiding it keeps the
    /// window what the state is told it is.
    fn lost(&mut self, id: Id) {
        let Some(shown) = self.window.take() else {
            return;
        };
        // Here too: with no engine nothing else runs before the process ends.
        self.follow_shortcuts();
        let mut failure = None;
        if let Some(surface) = &self.surface {
            failure = surface.failure();
            surface.hide();
        }
        // A toplevel that goes without Rune saying why was closed by the
        // user, through the window manager.
        let closed = self.backing == Backing::Toplevel && failure.is_none();
        let reason = failure.unwrap_or_else(|| "the launcher's surface was taken away".to_owned());
        if closed {
            tracing::debug!("the launcher's window was closed");
        } else {
            tracing::warn!(%reason, "the launcher's surface is gone");
        }
        if self.link.is_none() {
            // Nothing could show it again.
            if !closed {
                self.fatal
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get_or_insert(reason);
            }
            if let Some(surface) = &self.surface {
                surface.quit();
            }
        } else if shown.presented {
            self.send(Message::Closed(id));
        } else {
            self.send(Message::OpenFailed(id, reason));
        }
    }

    fn pressed(&mut self, event: &KeyEvent) -> bool {
        let (key, modifiers) = keys::convert(event);
        // A view that is not drawn takes no key but the one that leaves it:
        // Enter must not act on something nobody can see.
        let drawn = self.app.root_body().is_some()
            || self.app.question().is_some()
            || self.app.view_model().is_some();
        if !drawn && key != Key::Named(Named::Escape) {
            return keys::is_the_launchers(event);
        }
        // A new line in a text area is the field's, not the form's submit.
        if key == Key::Named(Named::Enter) && !modifiers.control() && self.typing_lines() {
            return false;
        }
        // What was typed before this key comes first.
        self.pass_on_typing();
        // A modifier alone comes up too, which is what ends a recording of it.
        if let rune::Key::Modifier { pressed: false, .. } = event.key {
            self.send(Message::Keyboard(LauncherKey::KeyReleased { key }));
            return false;
        }
        if key == Key::Named(Named::Enter)
            && let Some(message) = self.app.form_submit()
        {
            self.send(message);
        }
        if key == Key::Named(Named::Space)
            && let Some(message) = self.app.form_space()
        {
            self.send(message);
        }
        // Reading what was typed can scroll too; only this key's count.
        let asked_before = self.scrolls.len();
        self.send(Message::Keyboard(LauncherKey::KeyPressed {
            key,
            modifiers,
            repeat: false,
        }));
        // Home and End move the field's cursor, unless the state scrolled the
        // page with them.
        keys::is_the_launchers(event)
            || (matches!(event.key, rune::Key::Home | rune::Key::End)
                && self.scrolls.len() > asked_before)
    }

    /// Notes that the field is being edited, and reads it once the edit is
    /// done. Rune has no callback for a change, only the way to the text.
    fn field(&mut self) -> &mut TextEdit {
        self.touched();
        &mut self.query
    }

    /// [`Self::field`] for the panel's filter.
    fn filter_field(&mut self) -> &mut TextEdit {
        self.touched();
        match &mut self.filter {
            Some((field, _)) => field,
            // Gone since the view that asked was built.
            None => &mut self.query,
        }
    }

    fn touched(&mut self) {
        if !self.query_touched {
            self.query_touched = true;
            (self.post)(Vec::new());
        }
    }

    /// Passes on what was typed.
    pub fn read_field(&mut self) {
        self.query_touched = false;
        self.pass_on_typing();
    }

    fn pass_on_typing(&mut self) {
        if self.query.text != self.agreed {
            if let Some(typed) = self.app.typed(self.query.text.clone()) {
                self.agreed = self.query.text.clone();
                self.send(typed);
            } else {
                // A read-only field keeps what it said.
                self.query = TextEdit::new(self.agreed.clone());
                self.query.focused = self.filter.is_none();
            }
        }
        let mut typed = Vec::new();
        for (position, (entry, agreed)) in &mut self.fields {
            let text = match entry {
                Entry::Plain(edit) => edit.text.clone(),
                Entry::Secret(secret) => secret.expose_secret(str::to_owned),
            };
            if text != *agreed {
                agreed.clone_from(&text);
                typed.push((*position, text));
            }
        }
        for (position, text) in typed {
            if let Some(message) = self.app.form_typed(position, text) {
                self.on_field = Some(position);
                self.send(message);
            }
        }
        if let Some((field, agreed)) = &mut self.filter
            && field.text != *agreed
        {
            agreed.clone_from(&field.text);
            let filter = agreed.clone();
            self.send(Message::PanelFilterChanged(filter));
        }
    }

    /// Does what needs a frame's [`Tx`].
    fn finish(&mut self, tx: &mut Tx) {
        // Rune clamps each to the content's ends.
        for scroll in self.scrolls.drain(..) {
            match scroll {
                Scroll::By(y) => tx.scroll_by_f64(LIST, None, Some(f64::from(y))),
                Scroll::ToStart => tx.scroll_to_y(LIST, 0.0),
                Scroll::ToEnd => tx.scroll_to_bottom_instant(LIST),
            }
        }
        if std::mem::take(&mut self.reveal) {
            tx.scroll_into_view(SELECTED);
            tx.scroll_into_view(PANEL_SELECTED);
        }
        if let Some(contents) = self.clipboard.take() {
            tx.copy(contents);
        }
    }
}

/// The overlay's view: the card in the middle of the output.
pub fn view(launcher: &Launcher, _: &mut Cx<Launcher>) -> El {
    let app = &launcher.app;
    launcher.highlights.sweep();
    // A family Rune cannot find falls back to its sans.
    FAMILY.set(
        app.font_family()
            .and_then(Family::try_intern)
            .unwrap_or_default(),
    );
    let (palette, geometry) = (app.card_palette(), app.card_geometry());
    let query_size = f32::from(geometry.query_size);
    let input = text_input(&launcher.query, type_at(query_size))
        .key(SEARCH_FIELD)
        .label("Search")
        .single_line()
        .grow(1.0)
        .color(color(palette.text))
        .placeholder(app.field().0, color(palette.muted))
        .on_edit(Launcher::field)
        .on_input_key(on_key);
    // Where no field shows, it is still there to take the keys.
    let field = if app.shows_search_field() {
        row()
            .w_full()
            .h(f32::from(geometry.field_height))
            .px(14.0)
            .center_y()
            .radius(f32::from(geometry.field_radius))
            .fill(color(palette.field))
            .border(1.0, color(palette.border))
            .child(input)
    } else {
        row().w_full().h(0.0).clip_rounded(0.0).child(input)
    };
    let (card_width, card_max_height) = app.card_size();
    #[allow(clippy::cast_precision_loss)]
    let (most_width, most_height) = launcher.card_bounds();
    let card_width = (card_width as f32).min(most_width);
    let card_max_height = (card_max_height as f32).min(most_height);
    let room = card_max_height
        - 2.0 * f32::from(geometry.card_padding)
        - f32::from(geometry.field_height)
        - LIST_MARGIN;
    let footer = app.root_footer();
    let room = room - footer.as_ref().map_or(0.0, |_| FOOTER_HEIGHT + 6.0);
    let asked = app.question();
    let body = match app.root_body() {
        Some(RootBody::Rows(rows)) => list(launcher, rows, &palette, &geometry)
            .key(LIST)
            .max_h(room)
            .scroll(ScrollSpec {
                stick_bottom: false,
            }),
        Some(RootBody::Notice(message)) => notice(&message, &palette, &geometry),
        None if asked.is_some() => {
            col().children(asked.map(|asked| question(asked, &palette, &geometry)))
        }
        None => match app.view_model() {
            Some(model) => page(launcher, model, room, &palette, &geometry),
            None => notice(
                "This view is not in the Rune launcher yet. Press Escape to go back.",
                &palette,
                &geometry,
            ),
        },
    };
    // The panel floats inside the card, which grows to hold it.
    let body = match app.panel_room() {
        Some(panel) => body.min_h((panel - FOOTER_HEIGHT).min(room)),
        None => body,
    };
    let card = col()
        .key(CARD)
        .hit()
        .w(card_width)
        .padding(f32::from(geometry.card_padding))
        .gap(6.0)
        .radius(f32::from(geometry.card_radius))
        .fill(color(palette.card()).alpha(app.card_alpha()))
        .border(1.0, color(palette.border))
        // A click on the card itself is not a click beside it, whichever button.
        .on_background_press(|_: &mut Launcher, _: &mut Tx| {})
        .on_secondary_press(|_: &mut Launcher, _: PointerPress, _: &mut Tx| {})
        .on_middle_press(|_: &mut Launcher, _: &mut Tx| {})
        .child(field)
        .child(body);
    // Blur behind a translucent card, over its own rounded rectangle. Rune
    // follows its size and asks again on a new surface. An opaque card is not
    // marked, so nothing is asked for it.
    let card = if app.card_alpha() < 1.0 {
        card.system_material(SystemMaterial::Popover)
    } else {
        card
    };
    let card = match footer {
        Some(footer) => card.child(status_bar(footer, &palette)),
        // The action panel is anchored to the status bar's place.
        None => card.child(el().key(STATUS_BAR).w_full().h(0.0)),
    };
    let floating = app
        .panel_model()
        .map(|model| panel(launcher, model, &palette, &geometry));
    let around = el()
        .w_full()
        .h_full()
        .center()
        .child(card)
        .children(floating);
    // A toplevel is not held by an exclusive grab, so the compositor tells
    // the launcher when the user went elsewhere. Both the loss and the gain
    // are passed on: `Toggle` has to know the window was focused again.
    let around = if launcher.backing == Backing::Toplevel {
        around.on_window_focus(|launcher: &mut Launcher, focused: bool, tx: &mut Tx| {
            launcher.send(Message::WindowFocusChanged(focused));
            launcher.finish(tx);
        })
    } else {
        around
    };
    if !app.closes_on_focus_loss() {
        return around;
    }
    // The surface holds the keyboard, so a click elsewhere would go through it
    // and leave the launcher up. It takes that click instead (TIL-03).
    // The press is heard, not spent on taking the keyboard from the field.
    around
        .key("around")
        .hit()
        .preserve_focus_on_press(true)
        .on_background_press(|launcher: &mut Launcher, tx: &mut Tx| {
            launcher.send(Message::BackdropPressed);
            launcher.finish(tx);
        })
        .on_secondary_press(|launcher: &mut Launcher, _: PointerPress, tx: &mut Tx| {
            launcher.send(Message::BackdropPressed);
            launcher.finish(tx);
        })
        .on_middle_press(|launcher: &mut Launcher, tx: &mut Tx| {
            launcher.send(Message::BackdropPressed);
            launcher.finish(tx);
        })
}

/// A view drawn from its description: a status line, then its rows or text,
/// with the selected row's detail beside them.
fn page(
    launcher: &Launcher,
    model: ViewModel,
    room: f32,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let status = model.status.map(|status| {
        row().w_full().px(12.0).py(4.0).child(
            text(status)
                .font(type_at(12.0))
                .color(color(palette.muted))
                .w_full()
                .wrap(),
        )
    });
    let filter = model
        .filter
        .map(|filter| filter_row(filter, palette, geometry));
    let footer = model.footer.map(|footer| {
        let mark = if footer.failure { "⚠ " } else { "" };
        row().w_full().px(12.0).py(4.0).child(
            text(format!("{mark}{}", footer.text))
                .font(type_at(12.0))
                .color(color(palette.text))
                .w_full()
                .wrap(),
        )
    });
    let lines = [status.is_some(), filter.is_some(), footer.is_some()];
    let room = room
        - lines
            .iter()
            .filter(|line| **line)
            .map(|_| STATUS_LINE)
            .sum::<f32>();
    let scrolls = |el: El, key: &'static str| {
        el.key(key).max_h(room).scroll(ScrollSpec {
            stick_bottom: false,
        })
    };
    launcher.pictures.keep_documented(&model.art);
    let main = match model.body {
        ViewBody::Rows {
            items,
            art,
            selected,
        } => Some(scrolls(
            view_rows(launcher, items, art, selected, palette, geometry),
            LIST,
        )),
        ViewBody::Grid { sections, selected } => Some(scrolls(
            view_tiles(launcher, sections, selected, palette, geometry),
            LIST,
        )),
        ViewBody::Document(shown) => Some(scrolls(
            document(shown, &model.art, launcher, palette, geometry),
            LIST,
        )),
        ViewBody::Specimen {
            title,
            family,
            lines,
        } => Some(scrolls(specimen(title, &family, lines, palette), LIST)),
        ViewBody::Form(shown) => Some(scrolls(form(launcher, shown, palette, geometry), LIST)),
        ViewBody::Settings {
            sidebar,
            form: shown,
        } => {
            let size = f32::from(geometry.title_size);
            let mut pages = col().w_full().padding(6.0).gap(2.0);
            for (position, item) in sidebar.items.into_iter().enumerate() {
                let entry = row()
                    .w_full()
                    .px(10.0)
                    .py(5.0)
                    .radius(f32::from(geometry.row_radius))
                    .label(item.name.clone())
                    .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
                        let task = launcher.app.sidebar_press(position);
                        launcher.run(task);
                        launcher.finish(tx);
                    })
                    .child(
                        text(item.name)
                            .font(type_at(size))
                            .color(color(if sidebar.selected == Some(position) {
                                palette.selection_text
                            } else {
                                palette.text
                            }))
                            .w_full(),
                    );
                pages = pages.child(if sidebar.selected == Some(position) {
                    entry.fill(color(palette.selection))
                } else {
                    entry
                });
            }
            Some(
                row()
                    .w_full()
                    .child(col().w(180.0).child(scrolls(pages, SIDEBAR)))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .child(scrolls(form(launcher, shown, palette, geometry), LIST)),
                    ),
            )
        }
        ViewBody::Alert(alert) => Some(question(
            Question {
                title: alert.title,
                message: alert.message,
                keys: alert.keys,
            },
            palette,
            geometry,
        )),
        ViewBody::Empty => None,
    };
    let picture = model
        .picture
        .map(|source| launcher.pictures.preview(&source, PREVIEW_HEIGHT));
    let quoted = model.preformatted;
    let pane = (picture.is_some() || model.detail.is_some()).then(|| {
        let words = model.detail.map(|detail| {
            let shown = match quoted {
                Some(text) => quoted_document(&text, detail, palette),
                None => document(detail, &model.art, launcher, palette, geometry),
            };
            scrolls(shown, DETAIL)
        });
        col().grow(1.0).min_w(0.0).children(picture).children(words)
    });
    let main = match (main, pane) {
        (Some(main), Some(pane)) => Some(
            row()
                .w_full()
                .gap(8.0)
                .child(col().grow(1.0).min_w(0.0).child(main))
                .child(pane),
        ),
        (main, _) => main,
    };
    col()
        .w_full()
        .children(filter)
        .children(status)
        .children(main)
        .children(footer)
}

/// A font's preview: its samples, each drawn in the family.
fn specimen(title: String, family: &str, lines: Vec<SpecimenLine>, palette: &Palette) -> El {
    // Rune's pool of names being full leaves the launcher's font; a family it
    // cannot find falls back to its sans.
    let family = Family::try_intern(family);
    let sample = |position: usize, words: String, size: f32, weight: f32, italic: bool| {
        let mut style = face(size, weight).lh(size * 1.3);
        if let Some(family) = family {
            style.family = family;
        }
        if italic {
            style = style.italic();
        }
        text(words)
            .key(format!("specimen-{position}"))
            .font(style)
            .color(color(palette.text))
            .wrap()
            .w_full()
    };
    let mut body = col().w_full().padding(14.0).gap(8.0).child(
        text(title)
            .key("specimen-title")
            .font(type_at(12.0))
            .color(color(palette.muted)),
    );
    for (position, line) in lines.into_iter().enumerate() {
        body = body.child(match line {
            SpecimenLine::Heading(words) => sample(position, words, 28.0, 400.0, false),
            SpecimenLine::Regular(words) => sample(position, words, 16.0, 400.0, false),
            SpecimenLine::Bold(words) => sample(position, words, 16.0, 700.0, false),
            SpecimenLine::Italic(words) => sample(position, words, 16.0, 400.0, true),
            SpecimenLine::Rule => el()
                .key(format!("specimen-{position}"))
                .w_full()
                .h(1.0)
                .fill(color(palette.border)),
        });
    }
    body
}

/// A theme's colours as round dots.
fn swatch_dots(position: usize, swatches: [Rgb; 8]) -> El {
    let mut dots = row().gap(4.0).center_y();
    for (dot, swatch) in swatches.into_iter().enumerate() {
        dots = dots.child(
            el().key(format!("swatch-{position}-{dot}"))
                .w(10.0)
                .h(10.0)
                .radius(5.0)
                .fill(color(swatch)),
        );
    }
    dots
}

/// How tall a tile's art is, its name under it.
const TILE_ART: f32 = 72.0;

/// A grid view's tiles, in their sections' rows.
fn view_tiles(
    launcher: &Launcher,
    sections: Vec<TileSection>,
    selected: usize,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let mut grid = col().w_full().px(6.0).gap(8.0);
    for section in sections {
        if let Some(title) = section.title {
            grid = grid.child(
                row()
                    .w_full()
                    .px(6.0)
                    .pt(6.0)
                    .child(text(title).font(type_at(12.0)).color(color(palette.muted))),
            );
        }
        let columns = section.columns.max(1);
        // Every tile of a row the same width, however long its name is.
        #[allow(clippy::cast_precision_loss)]
        let width =
            (f32::from(geometry.card_width) - 28.0 - 8.0 * (columns - 1) as f32) / columns as f32;
        let mut tiles = section.tiles.into_iter().peekable();
        while tiles.peek().is_some() {
            let mut line = row().w_full().gap(8.0);
            for tile in tiles.by_ref().take(columns) {
                let chosen = tile.position == selected;
                let cell = tile_cell(launcher, tile, chosen, palette, geometry);
                line = line.child(col().w(width).child(cell));
            }
            grid = grid.child(line);
        }
    }
    grid
}

/// One tile: its art in an outlined square, its name under it.
fn tile_cell(
    launcher: &Launcher,
    tile: Tile,
    chosen: bool,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let art = match &tile.picture {
        RowPicture::Text(glyph) => {
            let mut face = type_at(34.0);
            if let Some(family) = tile.family.and_then(Family::try_intern) {
                face.family = family;
            }
            text(glyph.clone())
                .font(face)
                .color(color(palette.text))
                .max_lines(1)
        }
        picture => launcher
            .pictures
            .icon(picture, &tile.title, false, palette, geometry),
    };
    let position = tile.position;
    let shown = col()
        .w_full()
        .gap(4.0)
        .label(tile.title.clone())
        .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
            if let Some(click) = launcher.app.item_click(position) {
                launcher.send(click);
            }
            launcher.finish(tx);
        })
        .child(
            col()
                .w_full()
                .h(TILE_ART)
                .center()
                .radius(f32::from(geometry.row_radius))
                .border(
                    if chosen { 2.0 } else { 1.0 },
                    color(if chosen {
                        palette.accent
                    } else {
                        palette.border
                    }),
                )
                .child(art),
        )
        .child(
            text(tile.title)
                .font(type_at(12.0))
                .color(color(palette.muted))
                .max_lines(1),
        );
    if chosen {
        shown.key(SELECTED)
    } else {
        shown.key(format!("tile-{position}"))
    }
}

/// How tall a previewed image is drawn.
const PREVIEW_HEIGHT: f32 = 220.0;

/// A list view's rows, each with its icon, under its section's heading.
fn view_rows(
    launcher: &Launcher,
    items: Vec<Item>,
    art: Vec<RowArt>,
    selected: Option<usize>,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let mut rows = col().w_full().gap(f32::from(geometry.row_spacing));
    for (position, (item, art)) in items.into_iter().zip(art).enumerate() {
        if let Some(heading) = art.heading {
            rows = rows.child(
                row().w_full().px(12.0).pt(6.0).child(
                    text(heading)
                        .font(type_at(12.0))
                        .color(color(palette.muted)),
                ),
            );
        }
        let is_selected = selected == Some(position);
        let picture = launcher.app.row_picture(&art.icon);
        let icon = launcher
            .pictures
            .icon(&picture, &item.name, is_selected, palette, geometry);
        let mut item = item;
        if art.accessory.is_some() {
            item.description = art.subtitle;
        }
        let dots = art.swatches.map(|swatches| swatch_dots(position, swatches));
        let shown = plain_row(
            position,
            item,
            art.accessory,
            icon,
            is_selected,
            palette,
            geometry,
        );
        rows = rows.child(shown.children(dots));
    }
    rows
}

/// One row of a view: a title and what describes it.
fn plain_row(
    position: usize,
    item: Item,
    accessory: Option<String>,
    icon: El,
    selected: bool,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let (title_ink, muted) = if selected {
        (palette.selection_text, palette.selection_text)
    } else {
        (palette.text, palette.muted)
    };
    let line = |contents: String, size: u16, ink: Rgb| {
        text(contents)
            .font(type_at(f32::from(size)))
            .color(color(ink))
            .max_lines(1)
    };
    let mut labels =
        col()
            .grow(1.0)
            .min_w(0.0)
            .child(line(item.name.clone(), geometry.title_size, title_ink));
    if let Some(description) = item.description {
        labels = labels.child(line(description, geometry.subtitle_size, muted));
    }
    let shown = row()
        .w_full()
        .h(f32::from(geometry.row_height))
        .px(12.0)
        .center_y()
        .radius(f32::from(geometry.row_radius))
        .label(item.name)
        .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
            if let Some(click) = launcher.app.item_click(position) {
                launcher.send(click);
            }
            launcher.finish(tx);
        })
        .gap(10.0)
        .child(icon)
        .child(labels)
        .children(accessory.map(|said| line(said, geometry.subtitle_size, muted)));
    if selected {
        shown.key(SELECTED).fill(color(palette.selection))
    } else {
        shown.key(format!("row-{position}"))
    }
}

/// An image of a document that can be drawn now.
struct Drawn {
    /// The bytes of its block's text it stands for.
    at: std::ops::Range<usize>,
    /// The quotes it is in.
    quotes: Vec<Quote>,
    /// How deep the list it is in is nested.
    list: Option<usize>,
    /// As [`DocumentImage::opens_item`].
    opens_item: bool,
    element: El,
}

/// The image at `position` of a document, when its pixels are on hand.
fn pictured(
    position: usize,
    image: &DocumentImage,
    art: &DocumentArt,
    pictures: &Pictures,
) -> Option<Drawn> {
    let mut element = pictures
        .document_image(art.images.get(&image.url)?, false)?
        .key(format!("image-{position}"));
    if let Some(url) = image.link.clone() {
        element = element.focusable(false).label(url.clone()).on_press(
            move |launcher: &mut Launcher, tx: &mut Tx| {
                launcher.send(Message::ExtensionLinkClicked(url.clone()));
                launcher.finish(tx);
            },
        );
    }
    Some(Drawn {
        at: image.at.clone(),
        quotes: image.quotes.clone(),
        list: image.list,
        opens_item: image.opens_item,
        element,
    })
}

/// The words of a heading, paragraph or list item of a document and their
/// face, with each of `images` in its alternative text's place, on a line of
/// its own.
fn prose(
    position: usize,
    block: &Block,
    images: Vec<Drawn>,
    palette: &Palette,
    geometry: &Geometry,
) -> (El, TextStyle) {
    let body = f32::from(geometry.title_size);
    let largest = f32::from(geometry.query_size);
    let style = match block.heading {
        Some(1) => heading_type(largest, 800.0),
        Some(2) => heading_type(f32::midpoint(largest, body), 700.0),
        Some(_) => heading_type(body, 600.0),
        None => type_at(body),
    };
    // Strong text is never lighter than the heading it is in.
    let strong = match block.heading {
        Some(1) => 800.0,
        _ => 700.0,
    };
    let words = |key: String, text_: &str, spans: &[Span]| {
        let words = text(text_.to_owned())
            .key(key)
            .font(style)
            .color(color(palette.text))
            .wrap()
            .w_full();
        marked(words, spans, strong, palette)
    };
    let content = if images.is_empty() {
        words(format!("block-{position}"), &block.text, &block.spans)
    } else {
        let mut parts = col().w_full().gap(6.0);
        let mut written = 0;
        let mut after = |parts: El, from: usize, to: usize| {
            let between = &block.text[from..to.max(from)];
            let start = from + between.len() - between.trim_start().len();
            let between = between.trim();
            if between.is_empty() {
                return parts;
            }
            let key = match written {
                0 => format!("block-{position}"),
                part => format!("block-{position}-{part}"),
            };
            written += 1;
            let spans = cut(&block.spans, start..start + between.len());
            parts.child(words(key, between, &spans))
        };
        let mut from = 0;
        for image in images {
            parts = after(parts, from, image.at.start);
            parts = parts.child(col().w_full().items_start().child(image.element));
            from = from.max(image.at.end);
        }
        after(parts, from, block.text.len())
    };
    (content, style)
}

/// The parts of `spans`, which run on from each other, that lie in `range` of
/// the text they make up.
fn cut(spans: &[Span], range: std::ops::Range<usize>) -> Vec<Span> {
    let mut end = 0;
    spans
        .iter()
        .filter_map(|span| {
            let start = end;
            end += span.text.len();
            let from = range.start.max(start);
            let to = range.end.min(end);
            (from < to).then(|| Span {
                text: span.text[from - start..to - start].to_owned(),
                ..span.clone()
            })
        })
        .collect()
}

/// `words` with its spans' styles and links. It stays one text element, so a
/// long paragraph wraps as one flow.
fn marked(mut words: El, spans: &[Span], strong: f32, palette: &Palette) -> El {
    let mut styles = Vec::new();
    let mut links: Vec<(std::ops::Range<usize>, &str)> = Vec::new();
    let mut end = 0;
    for span in spans {
        let start = end;
        end += span.text.len();
        let mut style = TextSpan::new(start, end);
        if span.emphasis {
            style = style.italic();
        }
        if span.strong {
            style = style.weight(strong);
        }
        if span.code {
            style = style.mono().bg(color(palette.field), 2.0);
        }
        if span.strikethrough {
            words = words.strike(start, end, None);
        }
        if let Some(url) = &span.link {
            // The text keeps its own colour, which every theme can read.
            style = style.underline(color(palette.accent));
            match links.last_mut() {
                // One link whose text changes style part way.
                Some((range, last)) if range.end == start && *last == url => range.end = end,
                _ => links.push((start..end, url)),
            }
        }
        styles.push(style);
    }
    if !styles.is_empty() {
        words = words.spans(styles);
    }
    if links.is_empty() {
        return words;
    }
    // The keys stay the launcher's field's: a link is pressed, not focused.
    // Rune's own link menu would open addresses itself.
    words = words.focusable(false).link_menu(false);
    for (range, url) in links {
        words = words.link(Link::new(range, url));
    }
    words.on_link(|launcher: &mut Launcher, url: &str, tx: &mut Tx| {
        launcher.send(Message::ExtensionLinkClicked(url.to_owned()));
        launcher.finish(tx);
    })
}

/// `content` set in as far as its place in a list, beside its marker.
fn listed(
    position: usize,
    place: ListPlace,
    style: TextStyle,
    content: El,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let step = f32::from(geometry.icon_size);
    let mut gutter = col().min_w(step).items_end();
    if !place.marker.is_empty() {
        gutter = gutter.child(
            text(place.marker)
                .key(format!("marker-{position}"))
                .font(style)
                .color(color(palette.muted)),
        );
    }
    row()
        .w_full()
        .items_start()
        .gap(6.0)
        .child(el().w(step * place.depth as f32))
        .child(gutter)
        .child(col().grow(1.0).min_w(0.0).child(content))
}

/// A line of code, in a monospace face with its indentation, and in its
/// syntax colours when `runs` has them: one list of runs for each line of
/// `drawn`.
fn code_line(
    position: usize,
    drawn: &str,
    runs: Option<&[Vec<Run>]>,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let mut style = type_at(f32::from(geometry.subtitle_size));
    style.family = Family::Mono;
    let mut column = 0;
    let mut spans = Vec::new();
    let words = match runs {
        None => expand_tabs(drawn, &mut column),
        Some(lines) => {
            let mut words = String::new();
            for (number, line) in lines.iter().enumerate() {
                if number > 0 {
                    words.push_str(&expand_tabs("\n", &mut column));
                }
                for run in line {
                    let start = words.len();
                    words.push_str(&expand_tabs(&run.text, &mut column));
                    if let Some(rgb) = run.color {
                        spans.push(TextSpan::new(start, words.len()).color(exact(rgb)));
                    }
                }
            }
            words
        }
    };
    let ink = runs.map_or(color(palette.text), |_| exact(highlight::TEXT));
    let line = text(words)
        .key(format!("block-{position}"))
        .font(style)
        .color(ink)
        .wrap()
        .w_full();
    if spans.is_empty() {
        line
    } else {
        line.spans(spans)
    }
}

/// `text` with each tab taken to the next stop of four, as Rune draws none.
/// `column` is where the line has got to, for text that comes in pieces.
fn expand_tabs(text: &str, column: &mut usize) -> String {
    let mut expanded = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\t' => {
                let spaces = 4 - *column % 4;
                expanded.extend(std::iter::repeat_n(' ', spaces));
                *column += spaces;
            }
            '\n' => {
                expanded.push(character);
                *column = 0;
            }
            _ => {
                expanded.push(character);
                *column += 1;
            }
        }
    }
    expanded
}

/// A heading's face.
fn heading_type(size: f32, weight: f32) -> TextStyle {
    face(size, weight).lh(size * 1.3)
}

/// A piece of a document, before it is set in its lists and quotes.
struct Part {
    /// The quotes it is in, outermost first.
    quotes: Vec<Quote>,
    /// Its place in a list, when it is in one.
    place: Option<ListPlace>,
    /// The face of its marker.
    style: TextStyle,
    /// What keys its marker.
    position: usize,
    content: El,
}

/// The marker of the list item a block opens or belongs to.
fn marker_of(block: &mut Block) -> Option<&mut String> {
    match &mut block.kind {
        BlockKind::ListItem(place)
        | BlockKind::Code {
            item: Some(place), ..
        } => Some(&mut place.marker),
        _ => None,
    }
}

/// The marker of the item `block` opens, for the first part of the item that
/// is drawn: empty once one has taken it.
fn take_marker(block: Option<&mut Block>) -> String {
    block
        .and_then(marker_of)
        .map(std::mem::take)
        .unwrap_or_default()
}

/// Takes the lines of the code block whose first line was just taken, each with
/// its position.
fn rest_of_code(
    blocks: &mut std::iter::Peekable<impl Iterator<Item = (usize, Block)>>,
) -> Vec<(usize, String)> {
    let mut rest = Vec::new();
    while let Some((next, block)) =
        blocks.next_if(|(_, block)| matches!(block.kind, BlockKind::Code { starts: false, .. }))
    {
        if let BlockKind::Code { drawn, .. } = block.kind {
            rest.push((next, drawn));
        }
    }
    rest
}

/// A code block's lines, `first` and then the `rest` with their positions, in
/// one filled box: the dark one the colours are made for when it has them.
fn code_box(
    position: usize,
    first: &str,
    rest: Vec<(usize, String)>,
    language: Option<(&Highlights, &str)>,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let colours = language.and_then(|(highlights, language)| {
        let mut code = first.to_owned();
        for (_, drawn) in &rest {
            code.push('\n');
            code.push_str(drawn);
        }
        highlights.runs(language, &code)
    });
    let fill = colours
        .as_ref()
        .map_or(color(palette.field), |_| exact(highlight::FILL));
    // The runs of the lines not yet drawn; each `drawn` takes as many as it
    // has lines, blank ones above it included.
    let mut left = colours.as_deref();
    let mut line = |position, drawn: &str| {
        let runs = left.map(|runs| {
            let (these, after) = runs.split_at(drawn.split('\n').count().min(runs.len()));
            left = Some(after);
            these
        });
        code_line(position, drawn, runs, palette, geometry)
    };
    let mut lines = col()
        .key(format!("code-{position}"))
        .w_full()
        .px(10.0)
        .py(6.0)
        .radius(f32::from(geometry.row_radius))
        .fill(fill)
        .border(1.0, color(palette.border))
        .child(line(position, first));
    for (next, drawn) in rest {
        lines = lines.child(line(next, &drawn));
    }
    lines
}

/// Text to read with its images, rules and tables, a store page's
/// screenshots, then the facts listed with it.
fn document(
    shown: Document,
    art: &DocumentArt,
    launcher: &Launcher,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let pictures = &launcher.pictures;
    let plain = type_at(f32::from(geometry.title_size));
    // An image on its own, in its place in a list, with the marker of the
    // item it opens.
    let alone = |image: Drawn, position: usize, block: Option<&mut Block>| {
        let marker = if image.opens_item {
            take_marker(block)
        } else {
            String::new()
        };
        Part {
            quotes: image.quotes,
            place: image.list.map(|depth| ListPlace { marker, depth }),
            style: plain,
            position,
            content: col().w_full().items_start().child(image.element),
        }
    };

    let mut parts: Vec<Part> = Vec::new();
    let end = shown.blocks.len();
    let mut images = shown.images.iter().enumerate().peekable();
    let mut elements = shown.elements.into_iter().enumerate().peekable();
    let mut blocks = shown.blocks.into_iter().enumerate().peekable();
    loop {
        let next = blocks.peek().map_or(end, |(position, _)| *position);
        if let Some((number, element)) = elements.next_if(|(_, element)| element.block <= next) {
            while let Some((at, image)) =
                images.next_if(|(at, image)| *at < element.images.start && image.block <= next)
            {
                if let Some(image) = pictured(at, image, art, pictures) {
                    let block = blocks.peek_mut().map(|(_, block)| block);
                    parts.push(alone(image, next, block));
                }
            }
            // Whichever block has the marker of the item this opens is the
            // next one, or a table's first.
            let marker = match element.marker_of {
                Some(_) => take_marker(blocks.peek_mut().map(|(_, block)| block)),
                None => String::new(),
            };
            let drawn = match element.kind {
                ElementKind::Rule => el()
                    .key(format!("rule-{number}"))
                    .w_full()
                    .h(1.0)
                    .fill(color(palette.border)),
                // The table stands in place of the blocks that are its rows.
                ElementKind::Table(shown) => {
                    for _ in 0..shown.blocks {
                        blocks.next();
                    }
                    table(number, shown, palette, geometry)
                }
            };
            parts.push(Part {
                quotes: element.quotes,
                place: element.list.map(|depth| ListPlace { marker, depth }),
                style: plain,
                position: element.marker_of.unwrap_or(next),
                content: drawn,
            });
            // The images in a table's cells go under it.
            while let Some((at, image)) = images.next_if(|(at, _)| *at < element.images.end) {
                parts.extend(
                    pictured(at, image, art, pictures).map(|image| alone(image, next, None)),
                );
            }
            continue;
        }
        let Some((position, mut block)) = blocks.next() else {
            break;
        };
        let quotes = block.quotes.clone();
        let depth = match &block.kind {
            BlockKind::ListItem(place) => Some(place.depth),
            BlockKind::Code { item, .. } => item.as_ref().map(|place| place.depth),
            BlockKind::Text => None,
        };
        let mut here: Vec<Drawn> = Vec::new();
        while let Some((at, image)) = images.next_if(|(_, image)| image.block <= position) {
            match pictured(at, image, art, pictures) {
                // One with no words, outside the quotes or the list item the
                // block is in.
                Some(image)
                    if image.at.is_empty() && (image.quotes != quotes || image.list != depth) =>
                {
                    // Those before it with no words before them stay before.
                    let earlier = here.iter().take_while(|image| image.at == (0..0)).count();
                    for earlier in here.drain(..earlier) {
                        parts.push(alone(earlier, position, Some(&mut block)));
                    }
                    parts.push(alone(image, position, Some(&mut block)));
                }
                image => here.extend(image),
            }
        }
        // A block that only marked an item whose marker is now beside another
        // part of it.
        if block.text.is_empty()
            && here.is_empty()
            && marker_of(&mut block).is_some_and(|marker| marker.is_empty())
        {
            continue;
        }
        // A code block has no images of its own: these come before it.
        if matches!(block.kind, BlockKind::Code { .. }) {
            for image in here.drain(..) {
                parts.push(alone(image, position, Some(&mut block)));
            }
        }
        let (place, style, content) = if let BlockKind::Code {
            drawn,
            item,
            language,
            ..
        } = &block.kind
        {
            // The lines of a code block share one box.
            let rest = rest_of_code(&mut blocks);
            let lines = code_box(
                position,
                drawn,
                rest,
                language.as_deref().map(|name| (&launcher.highlights, name)),
                palette,
                geometry,
            );
            (item.clone(), plain, lines)
        } else {
            let (content, style) = prose(position, &block, here, palette, geometry);
            let place = match block.kind {
                BlockKind::ListItem(place) => Some(place),
                _ => None,
            };
            (place, style, content)
        };
        parts.push(Part {
            quotes,
            place,
            style,
            position,
            content,
        });
    }
    // Images after the last block, then the screenshots.
    for (at, image) in images {
        parts.extend(pictured(at, image, art, pictures).map(|image| alone(image, end, None)));
    }
    let mut column = col()
        .w_full()
        .padding(12.0)
        .gap(6.0)
        .children(quoted(parts, 0, 0, palette, geometry));
    for (at, shot) in art.screenshots.iter().enumerate() {
        if let Some(shot) = pictures.document_image(shot, true) {
            column = column.child(
                col()
                    .w_full()
                    .items_start()
                    .child(shot.key(format!("screenshot-{at}"))),
            );
        }
    }
    facts(column, shown.metadata, palette)
}

/// `parts` set in their lists, with each run of them that shares a quote at
/// `level`, and the quotes inside it, set in beside a bar. The first `lists`
/// lists are already indented by what is round them.
fn quoted(
    parts: Vec<Part>,
    level: usize,
    lists: usize,
    palette: &Palette,
    geometry: &Geometry,
) -> Vec<El> {
    let mut drawn = Vec::new();
    let mut parts = parts.into_iter().peekable();
    while let Some(part) = parts.next() {
        let Some(&quote) = part.quotes.get(level) else {
            // One no deeper than `lists` is the item's own, already set in.
            drawn.push(match part.place {
                Some(mut place) if place.depth >= lists => {
                    place.depth -= lists;
                    listed(
                        part.position,
                        place,
                        part.style,
                        part.content,
                        palette,
                        geometry,
                    )
                }
                _ => part.content,
            });
            continue;
        };
        let mut inside = vec![part];
        while let Some(next) = parts.next_if(|next| {
            next.quotes
                .get(level)
                .is_some_and(|q| q.number == quote.number)
        }) {
            inside.push(next);
        }
        // The item the quote is in is marked outside its bar.
        let item = inside.iter_mut().find_map(|part| {
            let place = part.place.as_mut().filter(|_| quote.lists > lists)?;
            (place.depth + 1 == quote.lists && !place.marker.is_empty())
                .then(|| (std::mem::take(&mut place.marker), part.position, part.style))
        });
        let barred = row()
            .key(format!("quote-{}", quote.number))
            .w_full()
            .items_stretch()
            .gap(9.0)
            .child(
                el().key(format!("quote-bar-{}", quote.number))
                    .w(3.0)
                    .fill(color(palette.border)),
            )
            .child(col().grow(1.0).min_w(0.0).gap(6.0).children(quoted(
                inside,
                level + 1,
                quote.lists,
                palette,
                geometry,
            )));
        drawn.push(if quote.lists > lists {
            let (marker, position, style) = item.unwrap_or_else(|| {
                let style = type_at(f32::from(geometry.title_size));
                (String::new(), 0, style)
            });
            let place = ListPlace {
                marker,
                depth: quote.lists - 1 - lists,
            };
            listed(position, place, style, barred, palette, geometry)
        } else {
            barred
        });
    }
    drawn
}

/// A table: a header set apart, then rows whose cells share out the width the
/// same way, so the columns line up.
fn table(number: usize, shown: Table, palette: &Palette, geometry: &Geometry) -> El {
    let body = f32::from(geometry.title_size);
    // Wider for a column that has more to say, within limits.
    let shares: Vec<f32> = (0..shown.columns.len())
        .map(|column| {
            let longest = std::iter::once(&shown.header)
                .chain(&shown.rows)
                .filter_map(|cells| cells.get(column))
                .map(|cell| cell.iter().map(|span| span.text.chars().count()).sum())
                .max()
                .unwrap_or(0_usize);
            f32::from(u16::try_from(longest.clamp(4, 32)).unwrap_or(32))
        })
        .collect();
    let line = |position: usize, cells: Vec<Vec<Span>>| {
        let header = position == 0;
        let mut line = row()
            .w_full()
            .items_start()
            .border_sides([0.0, 0.0, 1.0, 0.0], color(palette.border));
        for (column, cell) in cells.into_iter().enumerate() {
            let said: String = cell.iter().map(|span| span.text.as_str()).collect();
            let align = match shown.columns.get(column) {
                Some(ColumnAlign::Center) => Align::Center,
                Some(ColumnAlign::End) => Align::End,
                _ => Align::Start,
            };
            let style = if header {
                face(body, 700.0)
            } else {
                type_at(body)
            };
            let words = text(said)
                .font(style)
                .color(color(palette.text))
                .align(align)
                .wrap()
                .w_full();
            line = line.child(
                col()
                    .key(format!("cell-{number}-{position}-{column}"))
                    .grow(shares.get(column).copied().unwrap_or(1.0))
                    .flex_basis(0.0)
                    .min_w(0.0)
                    .px(8.0)
                    .py(4.0)
                    .child(marked(words, &cell, 700.0, palette)),
            );
        }
        line
    };
    let mut drawn = col().key(format!("table-{number}")).w_full().child(
        line(0, shown.header)
            .key(format!("table-header-{number}"))
            .fill(color(palette.field)),
    );
    for (position, cells) in shown.rows.into_iter().enumerate() {
        drawn = drawn.child(line(position + 1, cells));
    }
    drawn
}

/// A file's or a copied text as it is, monospace, in place of the blocks
/// `shown` describes it with, then the facts listed with it.
fn quoted_document(quoted: &str, shown: Document, palette: &Palette) -> El {
    let mut style = type_at(12.0);
    style.family = Family::Mono;
    let column = col().w_full().padding(12.0).gap(6.0).child(
        text(expand_tabs(&quoted.replace("\r\n", "\n"), &mut 0))
            .key(PREVIEW_TEXT)
            .font(style)
            .color(color(palette.text))
            .wrap()
            .w_full(),
    );
    facts(column, shown.metadata, palette)
}

/// `column` with the facts listed under it.
fn facts(mut column: El, metadata: Vec<Metadata>, palette: &Palette) -> El {
    for fact in metadata {
        column = column.child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    text(fact.label)
                        .font(type_at(12.0))
                        .color(color(palette.muted)),
                )
                .child(
                    col().grow(1.0).min_w(0.0).items_end().child(
                        text(fact.value)
                            .font(type_at(12.0))
                            .color(color(palette.text))
                            .wrap(),
                    ),
                ),
        );
    }
    column
}

/// A dropdown's options, the highlighted one filled as a selected row is.
fn dropdown_list(
    position: usize,
    options: &[String],
    highlighted: Option<usize>,
    palette: &Palette,
    size: f32,
) -> El {
    let mut list = col().w_full().gap(2.0);
    for (option, title) in options.iter().enumerate() {
        let ink = if highlighted == Some(option) {
            palette.selection_text
        } else {
            palette.text
        };
        let entry = row()
            .w_full()
            .px(10.0)
            .py(2.0)
            .label(title.clone())
            .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
                launcher.form_pressed(position, Some(option));
                launcher.finish(tx);
            })
            .child(
                text(title.clone())
                    .font(type_at(size))
                    .color(color(ink))
                    .w_full(),
            );
        list = list.child(if highlighted == Some(option) {
            entry.fill(color(palette.selection))
        } else {
            entry
        });
    }
    row().w_full().child(list)
}

/// A tag picker's tags, each ticked or not.
fn tag_list(position: usize, options: &[(String, bool)], palette: &Palette, size: f32) -> El {
    let mut tags = col().w_full().gap(4.0);
    for (option, (title, chosen)) in options.iter().enumerate() {
        let mark = if *chosen { "☑" } else { "☐" };
        tags = tags.child(
            row()
                .w_full()
                .label(title.clone())
                .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
                    launcher.form_pressed(position, Some(option));
                    launcher.finish(tx);
                })
                .child(
                    text(format!("{mark} {title}"))
                        .font(type_at(size))
                        .color(color(palette.text))
                        .w_full(),
                ),
        );
    }
    row().w_full().child(tags)
}

/// A preference or argument form: each field's label, its control, and its
/// help.
fn form(launcher: &Launcher, shown: Form, palette: &Palette, geometry: &Geometry) -> El {
    let line = |contents: String, size: f32, ink: Rgb| {
        text(contents)
            .font(type_at(size))
            .color(color(ink))
            .w_full()
    };
    let size = f32::from(geometry.title_size);
    let mut column = col().w_full().padding(12.0).gap(12.0);
    for (position, field) in shown.fields.into_iter().enumerate() {
        let focused = shown.focused == Some(position);
        let ink = if focused {
            palette.accent
        } else {
            palette.border
        };
        let boxed = |height: Option<f32>| {
            let boxed = row()
                .w_full()
                .px(10.0)
                .py(6.0)
                .radius(f32::from(geometry.row_radius))
                .fill(color(palette.field))
                .border(1.0, color(ink));
            match height {
                Some(height) => boxed.min_h(height),
                None => boxed,
            }
        };
        let choice = |value: String| {
            boxed(None)
                .label(field.label.clone())
                .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
                    launcher.form_pressed(position, None);
                    launcher.finish(tx);
                })
                .child(line(value, size, palette.text))
        };
        let control = match &field.kind {
            FieldKind::Text {
                placeholder,
                multiline,
                ..
            } => {
                let input = match launcher.fields.get(&position) {
                    Some((Entry::Plain(edit), _)) => {
                        let input = text_input(edit, type_at(size))
                            .on_edit(move |launcher: &mut Launcher| launcher.plain_field(position));
                        Some(if *multiline {
                            input
                        } else {
                            input.single_line()
                        })
                    }
                    Some((Entry::Secret(secret), _)) => {
                        Some(secret_input(secret, type_at(size)).on_secret_edit(
                            move |launcher: &mut Launcher| launcher.secret_field(position),
                        ))
                    }
                    None => None,
                };
                let input = input.map(|input| {
                    input
                        .key(format!("{FIELD}{position}"))
                        .label(field.label.clone())
                        .grow(1.0)
                        .color(color(palette.text))
                        .placeholder(
                            placeholder.clone().unwrap_or_default(),
                            color(palette.muted),
                        )
                        .on_input_key(on_key)
                });
                Some(boxed(multiline.then_some(72.0)).children(input))
            }
            FieldKind::Checkbox { checked } => {
                Some(choice(if *checked { "☑ On" } else { "☐ Off" }.to_owned()))
            }
            FieldKind::Dropdown {
                value,
                options,
                expanded,
                highlighted,
            } => {
                let shut = choice(value.clone().unwrap_or_else(|| "Choose…".to_owned()));
                if *expanded == Some(true) {
                    let list = dropdown_list(position, options, *highlighted, palette, size);
                    Some(
                        row()
                            .w_full()
                            .child(col().w_full().gap(2.0).child(shut).child(list)),
                    )
                } else {
                    Some(shut)
                }
            }
            FieldKind::Date { format, .. } => {
                let input = match launcher.fields.get(&position) {
                    Some((Entry::Plain(edit), _)) => Some(
                        text_input(edit, type_at(size))
                            .on_edit(move |launcher: &mut Launcher| launcher.plain_field(position))
                            .single_line()
                            .key(format!("{FIELD}{position}"))
                            .label(field.label.clone())
                            .grow(1.0)
                            .color(color(palette.text))
                            .placeholder(format.clone(), color(palette.muted))
                            .on_input_key(on_key),
                    ),
                    _ => None,
                };
                Some(boxed(None).children(input))
            }
            FieldKind::Tags { options } => {
                Some(boxed(None).child(tag_list(position, options, palette, size)))
            }
            FieldKind::Files { chosen } => Some(choice(if chosen.is_empty() {
                "Choose files…".to_owned()
            } else {
                chosen.join(", ")
            })),
            FieldKind::Switch { on } => Some(choice(if *on { "☑ On" } else { "☐ Off" }.to_owned())),
            FieldKind::Button { value } => {
                Some(choice(value.clone().unwrap_or_else(|| field.label.clone())))
            }
            FieldKind::Note { text } => Some(row().w_full().child(line(
                text.clone(),
                size,
                palette.muted,
            ))),
        };
        let label = if field.required {
            format!("{} *", field.label)
        } else {
            field.label.clone()
        };
        // A button with nothing to show wears its label itself.
        let heading = (!matches!(field.kind, FieldKind::Button { value: None }))
            .then(|| line(label, 12.0, palette.muted));
        let mut entry = col().w_full().gap(4.0).children(heading).children(control);
        if let Some(help) = field.description {
            entry = entry.child(line(help, 12.0, palette.muted).wrap());
        }
        column = column.child(if focused {
            entry.key(SELECTED)
        } else {
            entry.key(format!("entry-{position}"))
        });
    }
    column
}

/// The view's filter: each choice a chip, the one in force filled.
fn filter_row(filter: ViewFilter, palette: &Palette, geometry: &Geometry) -> El {
    let mut chips = row().w_full().px(10.0).gap(4.0).flex_wrap();
    for label in filter.options {
        let chosen = label == filter.chosen;
        let ink = if chosen {
            palette.selection_text
        } else {
            palette.muted
        };
        let pressed = label.clone();
        let chip = row()
            .px(8.0)
            .py(2.0)
            .radius(f32::from(geometry.row_radius))
            .label(label.clone())
            .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
                let task = launcher.app.filter_press(&pressed);
                launcher.run(task);
                launcher.finish(tx);
            })
            .child(text(label).font(type_at(12.0)).color(color(ink)));
        chips = chips.child(if chosen {
            chip.fill(color(palette.selection))
        } else {
            chip
        });
    }
    chips
}

/// A question in the list's place. Enter and Escape answer it.
fn question(asked: Question, palette: &Palette, geometry: &Geometry) -> El {
    let line = |contents: String, style: TextStyle, ink: Rgb| {
        text(contents).font(style).color(color(ink)).w_full()
    };
    col()
        .key(QUESTION)
        .w_full()
        .padding(18.0)
        .gap(8.0)
        .child(line(asked.title, face(16.0, 700.0).lh(21.0), palette.text))
        .child(line(
            asked.message,
            type_at(f32::from(geometry.title_size)),
            palette.text,
        ))
        .child(line(asked.keys, type_at(12.0), palette.muted))
}

/// The clock at the left; what Enter does and the panel's chord at the right.
fn status_bar(footer: RootFooter, palette: &Palette) -> El {
    let label = |contents: String, ink: Rgb| text(contents).font(type_at(12.0)).color(color(ink));
    let mut bar = row()
        .key(STATUS_BAR)
        .w_full()
        .h(FOOTER_HEIGHT)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .child(label(footer.title.unwrap_or_default(), palette.text))
        .child(el().grow(1.0));
    if let Some(primary) = footer.primary {
        bar = bar
            .child(label(primary.to_owned(), palette.text))
            .child(label("↵".to_owned(), palette.muted));
    }
    bar.child(label("Actions".to_owned(), palette.text))
        .child(label("Ctrl+B".to_owned(), palette.muted))
}

/// The action panel, above the right end of the status bar.
fn panel(launcher: &Launcher, model: PanelModel, palette: &Palette, geometry: &Geometry) -> El {
    let inset = panel_metric("inset");
    let line = |contents: String, size: u16, ink: Rgb| {
        text(contents)
            .font(type_at(f32::from(size)))
            .color(color(ink))
            .max_lines(1)
    };
    let shell = col()
        .key(PANEL)
        .hit()
        .anchored(STATUS_BAR, Side::Top, Align::End, 0.0)
        .w(panel_metric("width"))
        .padding(panel_metric("padding"))
        .gap(panel_metric("gap"))
        .radius(12.0)
        .fill(color(palette.surface))
        .border(1.0, color(palette.border));
    match model {
        PanelModel::Actions { lines, .. } => {
            let size = f32::from(geometry.title_size);
            let filter = launcher.filter.as_ref().map(|(field, _)| {
                text_input(field, type_at(size))
                    .key(PANEL_FIELD)
                    .label("Search actions")
                    .single_line()
                    .grow(1.0)
                    .color(color(palette.text))
                    .placeholder("Search…", color(palette.muted))
                    .on_edit(Launcher::filter_field)
                    .on_input_key(on_key)
            });
            let filter = row()
                .w_full()
                .h(panel_metric("filter-height"))
                .px(inset)
                .center_y()
                .children(filter);
            let empty = lines.is_empty();
            let mut list = col().w_full().gap(panel_metric("gap"));
            for entry in lines {
                list = list.child(match entry {
                    PanelLine::Divider => row()
                        .w_full()
                        .px(inset)
                        .py(panel_metric("divider-gap"))
                        .child(el().w_full().h(1.0).fill(color(palette.border))),
                    PanelLine::Header(name) => row()
                        .w_full()
                        .h(panel_metric("header-height"))
                        .px(inset)
                        .center_y()
                        .child(line(name, geometry.heading_size, palette.muted)),
                    PanelLine::Action {
                        position,
                        title,
                        shortcut,
                        selected,
                    } => action(position, title, shortcut, selected, palette, geometry),
                });
            }
            if empty {
                list = list.child(notice("No actions", palette, geometry));
            }
            shell.child(filter).child(
                list.max_h(f32::from(geometry.card_max_height).min(launcher.card_bounds().1) / 2.0)
                    .scroll(ScrollSpec {
                        stick_bottom: false,
                    }),
            )
        }
        PanelModel::Recorder {
            title,
            chord,
            status,
            error,
            remove_hint,
        } => {
            let status_ink = if error {
                Rgb::new(0xe5, 0x48, 0x4d)
            } else {
                palette.text
            };
            let capture = col()
                .w_full()
                .h(130.0)
                .gap(5.0)
                .center()
                .child(line(chord, geometry.title_size, palette.text))
                .child(line(status, geometry.subtitle_size, status_ink))
                .children(
                    remove_hint
                        .map(|hint| line(hint.to_owned(), geometry.subtitle_size, palette.muted)),
                );
            shell
                .child(
                    row()
                        .w_full()
                        .h(panel_metric("filter-height"))
                        .px(inset)
                        .center_y()
                        .child(line(title, geometry.title_size, palette.text)),
                )
                .child(el().w_full().h(1.0).fill(color(palette.border)))
                .child(capture)
        }
    }
}

/// One action's row, with its shortcut at the right.
fn action(
    position: usize,
    title: String,
    shortcut: Option<String>,
    selected: bool,
    palette: &Palette,
    geometry: &Geometry,
) -> El {
    let (ink, muted) = if selected {
        (palette.selection_text, palette.selection_text)
    } else {
        (palette.text, palette.muted)
    };
    let mut shown = row()
        .w_full()
        .px(panel_metric("inset"))
        .py(6.0)
        .gap(8.0)
        .center_y()
        .radius(f32::from(geometry.row_radius))
        .label(title.clone())
        .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
            launcher.send(Message::PanelClicked(position));
            launcher.finish(tx);
        })
        .child(
            text(title)
                .font(type_at(f32::from(geometry.title_size)))
                .color(color(ink))
                .max_lines(1),
        )
        .child(el().grow(1.0));
    if let Some(shortcut) = shortcut {
        shown = shown.child(
            text(shortcut)
                .font(type_at(f32::from(geometry.subtitle_size)))
                .color(color(muted)),
        );
    }
    if selected {
        shown.key(PANEL_SELECTED).fill(color(palette.selection))
    } else {
        shown.key(format!("action-{position}"))
    }
}

thread_local! {
    // The launcher's font, for the view being built.
    static FAMILY: Cell<Family> = const { Cell::new(Family::Sans) };
}

/// Regular text of `size`, with the line height the field has.
fn type_at(size: f32) -> TextStyle {
    face(size, 400.0).lh(size * 1.3)
}

/// The launcher's font at `size` and `weight`.
pub(crate) fn face(size: f32, weight: f32) -> TextStyle {
    let mut style = TextStyle::new(size, weight);
    style.family = FAMILY.get();
    style
}

fn notice(message: &str, palette: &Palette, geometry: &Geometry) -> El {
    row().w_full().center().padding(28.0).child(
        text(message.to_owned())
            .font(type_at(f32::from(geometry.title_size)))
            .color(color(palette.muted)),
    )
}

fn list(launcher: &Launcher, rows: Vec<RootListRow>, palette: &Palette, geometry: &Geometry) -> El {
    let mut list = col().w_full().gap(f32::from(geometry.row_spacing));
    for entry in rows {
        if let Some(heading) = &entry.heading {
            list = list.child(
                row().px(10.0).py(4.0).child(
                    text(heading.clone())
                        .font(type_at(12.0))
                        .color(color(palette.muted)),
                ),
            );
        }
        let picture = launcher.app.row_picture(&entry.icon);
        let icon =
            launcher
                .pictures
                .icon(&picture, &entry.title, entry.selected, palette, geometry);
        list = list.child(result(entry, icon, palette, geometry));
    }
    list
}

fn result(entry: RootListRow, icon: El, palette: &Palette, geometry: &Geometry) -> El {
    let (title_color, muted) = if entry.selected {
        (palette.selection_text, palette.selection_text)
    } else {
        (palette.text, palette.muted)
    };
    let position = entry.position;
    let line = |contents: String, size: u16, ink: Rgb| {
        text(contents)
            .font(type_at(f32::from(size)))
            .color(color(ink))
            .max_lines(1)
    };
    let mut labels = col().grow(1.0).min_w(0.0).child(line(
        entry.title.clone(),
        geometry.title_size,
        title_color,
    ));
    if let Some(subtitle) = entry.subtitle {
        labels = labels.child(line(subtitle, geometry.subtitle_size, muted));
    }
    let mut shown = row()
        .w_full()
        .h(f32::from(geometry.row_height))
        .px(12.0)
        .gap(12.0)
        .center_y()
        .radius(f32::from(geometry.row_radius))
        .label(entry.title)
        .on_press(move |launcher: &mut Launcher, tx: &mut Tx| {
            launcher.send(Message::ResultClicked(position));
            launcher.finish(tx);
        })
        .child(icon)
        .child(labels);
    if let Some(accessory) = entry.accessory {
        shown = shown.child(line(accessory, geometry.subtitle_size, muted));
    }
    if entry.selected {
        shown.key(SELECTED).fill(color(palette.selection))
    } else {
        shown.key(format!("row-{position}"))
    }
}

/// Every key goes to the state; the ones that move and act stop here, and the
/// rest go on to the field.
fn on_key(launcher: &mut Launcher, event: &KeyEvent, tx: &mut Tx) -> bool {
    // A release Rune made up, as it does when the focus goes, is not the
    // user letting go: it would end a recording they did not finish.
    if tx.key_inferred() && matches!(event.key, rune::Key::Modifier { .. }) {
        return false;
    }
    let taken = launcher.pressed(event);
    launcher.finish(tx);
    taken
}

/// `rgb` as it is written, decoded to the linear light Rune's colours are in,
/// so that a syntax colour is the one the Iced launcher draws.
fn exact(rgb: Rgb) -> Color {
    Color::srgb_u8(rgb.r, rgb.g, rgb.b)
}

pub(crate) fn color(rgb: Rgb) -> Color {
    let channel = |value: u8| f32::from(value) / 255.0;
    Color {
        r: channel(rgb.r),
        g: channel(rgb.g),
        b: channel(rgb.b),
        a: 1.0,
    }
}

/// What the launcher's overlay is drawn on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backing {
    /// A full-screen wlr-layer-shell surface, transparent but for the card.
    #[default]
    Layer,
    /// The overlay's xdg toplevel fallback, for a compositor without
    /// layer-shell (GNOME). The protocol gives a toplevel no position and no
    /// pass-through, so it is a window just big enough for the card and its
    /// shadow, and the compositor places it.
    Toplevel,
}

/// The launcher overlay's options and size on `backing`.
///
/// A pure function so that a test can read what the compositor will be asked
/// for. The layer surface sizes itself to the output, so its size is zero. A
/// toplevel's size is the one it starts with: the state resizes it.
#[must_use]
pub fn launcher_options(backing: Backing) -> (OverlayOptions, (f32, f32)) {
    match backing {
        Backing::Layer => (
            OverlayOptions {
                placement: Some(OverlayPlacement::FullScreen),
                keys: KeyPolicy::Exclusive,
                input: OverlayInput::Regions,
                ..OverlayOptions::default()
            },
            (0.0, 0.0),
        ),
        Backing::Toplevel => (
            OverlayOptions {
                placement: None,
                keys: KeyPolicy::Exclusive,
                input: OverlayInput::All,
                ..OverlayOptions::default()
            },
            (
                f32::from(GEOMETRY.card_width + 2 * SHADOW_PADDING),
                f32::from(GEOMETRY.card_max_height + 2 * SHADOW_PADDING),
            ),
        ),
    }
}

/// The Wayland surface role requested for `backing`.
#[must_use]
pub const fn wayland_surface(backing: Backing) -> WaylandSurface {
    match backing {
        Backing::Layer => WaylandSurface::Layer,
        Backing::Toplevel => WaylandSurface::Toplevel,
    }
}

/// The launcher's overlay on `backing`, as [`run_on`] asks Rune for it. Public
/// so that a test can give the headless runtime what the overlay has.
#[doc(hidden)]
#[must_use]
pub fn overlay_spec(backing: Backing) -> OverlaySpec<Launcher> {
    let (options, size) = launcher_options(backing);
    let spec = OverlaySpec::new(NAMESPACE, size, view)
        .options(options)
        .wayland(wayland_surface(backing))
        .wayland_layer(WaylandLayer::Top)
        .exclusive_zone(ExclusiveZone::None)
        .on_key(on_key)
        // Off by default: a shortcut of a modifier alone needs them.
        .modifier_keys()
        .on_availability(|launcher, availability, _| {
            if availability == Availability::Unavailable {
                launcher.surface_lost();
            }
        });
    match backing {
        Backing::Layer => spec,
        // Each opening fits the window to `rune::displays()`, which Rune
        // reads again only while something asks to hear of changes. There is
        // nothing to do on hearing of one.
        Backing::Toplevel => spec.on_displays(|_, _, _, _| {}),
    }
}

/// Runs the resident launcher on a layer surface until it is told to end.
///
/// See [`run_on`] for the errors.
///
/// # Errors
///
/// As [`run_on`].
pub fn run(flags: AppFlags) -> Result<(), RunError> {
    run_on(flags, Backing::Layer)
}

/// Runs the resident launcher on `backing` until it is told to end.
///
/// # Errors
///
/// [`RunError::Start`] when Rune's event loop cannot start, and
/// [`RunError::Stopped`] when it fails under a running launcher, as when the
/// connection to the compositor is lost, or when a launcher without an engine
/// loses its surface.
pub fn run_on(flags: AppFlags, backing: Backing) -> Result<(), RunError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| RunError::Start(error.to_string()))?;
    // The launcher is made before the overlay it posts to.
    let target: Arc<Mutex<Option<OverlayHandle<Launcher>>>> = Arc::default();
    let post: Post = {
        let target = Arc::clone(&target);
        Arc::new(move |steps| {
            let overlay = target
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(overlay) = overlay {
                overlay.update(move |launcher, tx| {
                    launcher.read_field();
                    launcher.take(steps);
                    launcher.finish(tx);
                });
            }
        })
    };
    let link = flags.link.clone();
    let start_hidden = flags.start_hidden;
    let launcher = Launcher::new(flags, runtime.handle().clone(), post).on_backing(backing);
    let fatal = Arc::clone(&launcher.fatal);
    let overlay_spec = overlay_spec(backing);

    // The process's arguments are `compass`'s, not Rune's. Setting the app id
    // lets Rune's toplevel fallback carry `org.tunaos.compass` on Wayland.
    rune::set_app_id(compass_ui::APP_ID);
    let mut app = App::new(AppSpec::new("Compass", (1.0, 1.0), || (), |(), _| el()))
        .args([])
        .windowless();
    let overlay = app.overlay(overlay_spec, launcher);
    let hud_spec = OverlaySpec::new(compass_ui::hud::NAMESPACE, (0.0, 0.0), pill_view)
        .options(OverlayOptions {
            placement: Some(OverlayPlacement::FullScreen),
            keys: KeyPolicy::None,
            input: OverlayInput::None,
            ..OverlayOptions::default()
        })
        .wayland_layer(WaylandLayer::Top)
        .exclusive_zone(ExclusiveZone::None);
    // The images decode off the event thread; the handle exists only once
    // the overlay does, so the redraw finds it through this.
    let hud_target: Arc<Mutex<Option<OverlayHandle<HudState>>>> = Arc::default();
    let redraw_hud: Post = {
        let target = Arc::clone(&hud_target);
        Arc::new(move |_| {
            let hud = target
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(hud) = hud {
                hud.update(|_, _| {});
            }
        })
    };
    let hud = app.overlay(
        hud_spec,
        HudState {
            pill: None,
            pictures: Pictures::new(redraw_hud),
        },
    );
    *hud_target.lock().unwrap_or_else(PoisonError::into_inner) = Some(hud.clone());
    *target.lock().unwrap_or_else(PoisonError::into_inner) = Some(overlay.clone());
    let window = Window {
        overlay: overlay.clone(),
        app: app.handle(),
        hud,
    };
    let started = Arc::new(AtomicBool::new(false));
    let running = Arc::clone(&started);
    overlay.update(move |launcher, tx| {
        running.store(true, Ordering::Relaxed);
        launcher.attach(Box::new(window), start_hidden);
        launcher.finish(tx);
    });
    if let Some(link) = &link {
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
                overlay.update(move |launcher, tx| {
                    launcher.command(command);
                    launcher.finish(tx);
                });
            }
            overlay.update(|launcher, _| launcher.send(Message::EngineDisconnected));
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layer_launcher_covers_the_output_and_passes_clicks_through() {
        let (options, size) = launcher_options(Backing::Layer);
        assert_eq!(options.placement, Some(OverlayPlacement::FullScreen));
        assert_eq!(options.input, OverlayInput::Regions);
        assert_eq!(options.keys, KeyPolicy::Exclusive);
        assert_eq!(size, (0.0, 0.0));
    }

    #[test]
    fn the_toplevel_launcher_is_a_card_sized_window_that_takes_every_click() {
        let (options, (width, height)) = launcher_options(Backing::Toplevel);
        assert_eq!(options.placement, None, "a toplevel cannot be placed");
        assert_eq!(options.input, OverlayInput::All, "it cannot pass clicks");
        assert_eq!(options.keys, KeyPolicy::Exclusive);
        let padding = f32::from(2 * SHADOW_PADDING);
        assert_eq!(width, f32::from(GEOMETRY.card_width) + padding);
        assert_eq!(height, f32::from(GEOMETRY.card_max_height) + padding);
        assert!(width > 0.0 && height > 0.0);
    }

    /// Rune re-reads its display list only while something asks to hear of
    /// changes. Without that, a resident launcher fits its toplevel to the
    /// monitors it started with.
    #[test]
    fn the_toplevel_launcher_keeps_runes_display_list_current() {
        assert!(overlay_spec(Backing::Toplevel).on_displays.is_some());
    }

    #[test]
    fn the_overlay_asks_for_modifier_keys_on_their_own() {
        for backing in [Backing::Layer, Backing::Toplevel] {
            assert!(overlay_spec(backing).runtime.modifier_keys, "{backing:?}");
        }
    }

    #[test]
    fn the_wayland_surface_role_follows_the_backing() {
        assert_eq!(wayland_surface(Backing::Layer), WaylandSurface::Layer);
        assert_eq!(wayland_surface(Backing::Toplevel), WaylandSurface::Toplevel);
    }
}
