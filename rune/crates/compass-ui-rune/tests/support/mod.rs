//! A launcher with a stand-in compositor and no event loop.
//!
//! Each test file uses the part of this it needs.

#![allow(dead_code)]

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use compass_ui::keys::{Key, KeyEvent, Modifiers, Named};
use compass_ui::{AppFlags, EngineLink, Message, UiOutcome};
use compass_ui_rune::tasks::{Post, Step};
use compass_ui_rune::window::{Backing, Launcher, OnHidden, OnPresented, Pill, Surface, view};
use rune::{Env, Runtime};
use tokio::sync::mpsc;

pub const OUTPUT: (f32, f32) = (1280.0, 800.0);

/// What Rune's overlay does with what it is asked, as its source has it: a
/// hide from any cause discards what waits for a frame at once, and runs what
/// waits for a hide later, unless the surface is shown again first.
#[derive(Default)]
pub struct Overlay {
    pub on_screen: bool,
    presented: Vec<OnPresented>,
    discarded: Vec<OnPresented>,
    hidden: Vec<OnHidden>,
    pub quit: bool,
    /// What the HUD says, while it is up.
    pub hud: Option<String>,
    /// The emoji and the builtin icon file the HUD shows before it.
    pub hud_icon: (Option<String>, Option<std::path::PathBuf>),
    /// The size last asked of the window.
    pub size: Option<(f32, f32)>,
    /// The monitor the window is on, when the toolkit knows it.
    pub monitor: Option<(f32, f32)>,
    /// Each request about the compositor's shortcuts, oldest first.
    pub inhibits: Vec<bool>,
}

impl Overlay {
    pub fn gone(&mut self) {
        self.on_screen = false;
        self.discarded.append(&mut self.presented);
    }
}

#[derive(Clone, Default)]
pub struct Compositor(Arc<Mutex<Overlay>>);

impl Compositor {
    pub fn overlay(&self) -> MutexGuard<'_, Overlay> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Passes on all the news there is. Returns whether there was any.
    pub fn catch_up(&self, launcher: &mut Launcher) -> bool {
        let (discarded, presented, hidden) = {
            let mut overlay = self.overlay();
            let discarded = std::mem::take(&mut overlay.discarded);
            let (presented, hidden) = if overlay.on_screen {
                (std::mem::take(&mut overlay.presented), Vec::new())
            } else {
                (Vec::new(), std::mem::take(&mut overlay.hidden))
            };
            (discarded, presented, hidden)
        };
        let any = !(discarded.is_empty() && presented.is_empty() && hidden.is_empty());
        discarded.into_iter().for_each(|then| then(launcher, false));
        presented.into_iter().for_each(|then| then(launcher, true));
        hidden.into_iter().for_each(|then| then(launcher));
        any
    }
}

impl Surface for Compositor {
    fn show(&self) {
        self.overlay().on_screen = true;
    }

    fn hide(&self) {
        self.overlay().gone();
    }

    fn after_presented(&self, then: OnPresented) {
        self.overlay().presented.push(then);
    }

    fn after_hidden(&self, then: OnHidden) {
        self.overlay().hidden.push(then);
    }

    fn failure(&self) -> Option<String> {
        None
    }

    fn resize(&self, size: (f32, f32)) {
        self.overlay().size = Some(size);
    }

    fn monitor(&self) -> Option<(f32, f32)> {
        self.overlay().monitor
    }

    fn quit(&self) {
        self.overlay().quit = true;
    }

    fn show_hud(&self, pill: Pill) {
        let mut overlay = self.overlay();
        overlay.hud = Some(pill.text);
        overlay.hud_icon = (pill.icon, pill.icon_file);
    }

    fn hide_hud(&self) {
        let mut overlay = self.overlay();
        overlay.hud = None;
        overlay.hud_icon = (None, None);
    }

    fn inhibit_shortcuts(&self, inhibit: bool) {
        self.overlay().inhibits.push(inhibit);
    }
}

type Posted = Arc<Mutex<Vec<Vec<Step>>>>;

/// The world around a [`Launcher`].
pub struct World {
    pub runtime: Runtime<Launcher>,
    pub compositor: Compositor,
    pub outcomes: mpsc::UnboundedReceiver<UiOutcome>,
    posted: Posted,
    _tasks: tokio::runtime::Runtime,
}

impl World {
    /// A launcher driven by an engine, started hidden or not.
    pub fn driven(flags: AppFlags, hidden: bool) -> Self {
        Self::driven_on(flags, hidden, Backing::Layer)
    }

    /// A launcher driven by an engine on `backing`, started hidden or not.
    pub fn driven_on(flags: AppFlags, hidden: bool, backing: Backing) -> Self {
        let (_commands, receiver) = mpsc::unbounded_channel();
        let (sender, outcomes) = mpsc::unbounded_channel();
        let flags = AppFlags {
            link: Some(EngineLink::new(receiver, sender)),
            ..flags
        };
        Self::new(flags, hidden, backing, outcomes)
    }

    /// A launcher with no engine.
    pub fn alone(flags: AppFlags) -> Self {
        Self::alone_on(flags, Backing::Layer)
    }

    /// [`Self::alone`] on `backing`.
    pub fn alone_on(flags: AppFlags, backing: Backing) -> Self {
        let (_sender, outcomes) = mpsc::unbounded_channel();
        Self::new(flags, false, backing, outcomes)
    }

    fn new(
        flags: AppFlags,
        hidden: bool,
        backing: Backing,
        outcomes: mpsc::UnboundedReceiver<UiOutcome>,
    ) -> Self {
        let tasks = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime");
        let posted: Posted = Arc::default();
        let post: Post = {
            let posted = Arc::clone(&posted);
            Arc::new(move |steps| {
                posted
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(steps);
            })
        };
        let compositor = Compositor::default();
        // An empty index: the tests must not depend on what is installed
        // on the machine that runs them, and its commands are enough rows.
        let mut launcher = Launcher::with_index(
            flags,
            compass_core::AppIndex::builder().build(),
            tasks.handle().clone(),
            post,
        )
        .on_backing(backing);
        launcher.attach(Box::new(compositor.clone()), hidden);
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut runtime = Runtime::new(launcher, view, OUTPUT, env);
        runtime.frame(0.0);
        Self {
            runtime,
            compositor,
            outcomes,
            posted,
            _tasks: tasks,
        }
    }

    /// Does what was posted to the event thread. Returns how many posts.
    pub fn deliver(&mut self) -> usize {
        let posted =
            std::mem::take(&mut *self.posted.lock().unwrap_or_else(PoisonError::into_inner));
        let posts = posted.len();
        for steps in posted {
            self.runtime.state.read_field();
            self.runtime.state.take(steps);
        }
        if posts > 0 {
            self.redraw();
        }
        posts
    }

    /// Draws the state as it is now. On a real overlay every update does;
    /// the headless runtime has to be told the state changed under it.
    pub fn redraw(&mut self) {
        self.runtime.invalidate();
        self.runtime.frame(0.1);
    }

    /// Delivers until `done`, or fails after a few seconds.
    pub fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.compositor.catch_up(&mut self.runtime.state);
            self.deliver();
            if done(self) {
                self.redraw();
                return;
            }
            assert!(Instant::now() < deadline, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn escape(&mut self) {
        self.runtime
            .state
            .send(Message::Keyboard(KeyEvent::KeyPressed {
                key: Key::Named(Named::Escape),
                modifiers: Modifiers::empty(),
                repeat: false,
            }));
    }
}
