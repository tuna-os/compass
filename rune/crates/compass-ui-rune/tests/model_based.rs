//! [`Launcher`] against a model of a compositor and an engine.
//!
//! The engine sends one command at a time and waits; the compositor does what
//! it is asked some time later, or takes the surface away. Generated runs
//! interleave the two. The compositor stands in at [`Surface`], so what turns
//! Rune's signals into [`Event`]s is under test with the state they reach.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use compass_ui::{AppFlags, EngineLink, UiCommand, UiOutcome};
use compass_ui_rune::presence::{Action, Event, Presence};
use compass_ui_rune::window::{Launcher, OnHidden, OnPresented, Surface};
use proptest::prelude::*;
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
enum Step {
    Command(UiCommand),
    Escape,
    /// The person types.
    Type,
    /// The compositor catches up, and Rune passes on the news.
    Compositor,
    /// The compositor closes the surface, which Rune reports as unavailable.
    Close,
    /// The surface's output is removed, which Rune reports as nothing but a
    /// hide.
    Unplug,
}

fn command() -> impl Strategy<Value = UiCommand> {
    prop_oneof![
        3 => Just(UiCommand::Show),
        3 => Just(UiCommand::Hide),
        3 => Just(UiCommand::Toggle),
        2 => Just(UiCommand::Describe),
        1 => Just(UiCommand::Dmenu(1)),
        1 => Just(UiCommand::Launch(1)),
        1 => Just(UiCommand::Deeplink("compass://x".to_owned())),
        1 => Just(UiCommand::Hud { text: "x".to_owned(), icon: None }),
        1 => Just(UiCommand::Failure { title: "x".to_owned(), message: String::new() }),
    ]
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        4 => command().prop_map(Step::Command),
        1 => Just(Step::Escape),
        1 => Just(Step::Type),
        4 => Just(Step::Compositor),
        1 => Just(Step::Close),
        1 => Just(Step::Unplug),
    ]
}

/// What Rune's overlay does with what it is asked, as its source has it: a
/// hide from any cause discards what waits for a frame at once, and runs what
/// waits for a hide later, unless the surface is shown again first.
#[derive(Default)]
struct Overlay {
    on_screen: bool,
    presented: Vec<OnPresented>,
    discarded: Vec<OnPresented>,
    hidden: Vec<OnHidden>,
}

impl Overlay {
    fn gone(&mut self) {
        self.on_screen = false;
        self.discarded.append(&mut self.presented);
    }
}

#[derive(Clone, Default)]
struct Compositor(Arc<Mutex<Overlay>>);

impl Compositor {
    fn overlay(&self) -> MutexGuard<'_, Overlay> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Passes on all the news there is. Returns whether there was any.
    fn catch_up(&self, launcher: &mut Launcher) -> bool {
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

    fn quit(&self) {
        panic!("a driven launcher does not quit by itself");
    }
}

/// The world around a [`Launcher`].
struct World {
    runtime: Runtime<Launcher>,
    compositor: Compositor,
    outcomes: mpsc::UnboundedReceiver<UiOutcome>,
    waiting: Option<UiCommand>,
    /// An output went and Rune has not said so yet, so an answer may still
    /// speak of the surface that was on it.
    unheard: bool,
}

impl World {
    fn new() -> Self {
        let (_commands, receiver) = mpsc::unbounded_channel();
        let (sender, outcomes) = mpsc::unbounded_channel();
        let compositor = Compositor::default();
        let mut launcher = Launcher::new(&AppFlags {
            link: Some(EngineLink::new(receiver, sender)),
            pop_to_root_on_close: true,
            ..AppFlags::default()
        });
        launcher.attach(Box::new(compositor.clone()));
        let env = Env {
            system_dark: true,
            scale: 1.0,
        };
        let mut runtime = Runtime::new(
            launcher,
            compass_ui_rune::window::view,
            (1280.0, 800.0),
            env,
        );
        runtime.frame(0.0);
        Self {
            runtime,
            compositor,
            outcomes,
            waiting: None,
            unheard: false,
        }
    }

    fn visible(&self) -> bool {
        self.runtime.state.is_visible()
    }

    fn step(&mut self, step: Step) {
        match step {
            // The engine does not send while it waits.
            Step::Command(_) if self.waiting.is_some() => {}
            Step::Command(command) => {
                self.waiting = Some(command.clone());
                self.runtime.state.handle(Event::Command(command));
            }
            Step::Escape => self.runtime.state.handle(Event::Escape),
            Step::Type => {
                if self.visible() {
                    self.runtime.key(KeyEvent {
                        key: Key::Text("a".into()),
                        mods: Mods::default(),
                    });
                    self.runtime.frame(0.1);
                }
            }
            Step::Compositor => {
                self.compositor.catch_up(&mut self.runtime.state);
                self.unheard = false;
            }
            Step::Close => {
                if self.compositor.overlay().on_screen {
                    self.compositor.overlay().gone();
                    self.runtime.state.surface_lost();
                }
            }
            Step::Unplug => {
                let mut overlay = self.compositor.overlay();
                if overlay.on_screen {
                    overlay.gone();
                    self.unheard = true;
                }
            }
        }
        self.check_answers();
    }

    /// An answer is about the command, and true.
    fn check_answers(&mut self) {
        while let Ok(outcome) = self.outcomes.try_recv() {
            let command = self.waiting.take().expect("an answer nobody asked for");
            let on_screen = self.compositor.overlay().on_screen;
            match command {
                UiCommand::Show | UiCommand::Hide | UiCommand::Toggle => match outcome {
                    UiOutcome::Shown => assert!(on_screen || self.unheard, "{command:?}: shown"),
                    UiOutcome::Hidden => assert!(!on_screen, "{command:?} said hidden"),
                    UiOutcome::Failed(_) => assert!(!on_screen),
                },
                UiCommand::Describe => assert_eq!(
                    outcome,
                    if self.visible() {
                        UiOutcome::Shown
                    } else {
                        UiOutcome::Hidden
                    }
                ),
                _ => assert!(matches!(outcome, UiOutcome::Failed(why) if !why.is_empty())),
            }
        }
    }
}

/// Plays `steps`, then lets the compositor finish.
fn play(steps: Vec<Step>) -> World {
    let mut world = World::new();
    for step in steps {
        world.step(step);
    }
    while world.compositor.catch_up(&mut world.runtime.state) {
        world.check_answers();
    }
    world.unheard = false;
    world
}

proptest! {
    #[test]
    fn every_command_is_answered_exactly_once_with_where_the_window_ended(
        steps in proptest::collection::vec(step(), 0..60)
    ) {
        let world = play(steps);
        prop_assert!(world.waiting.is_none(), "{:?} was never answered", world.waiting);
        prop_assert_eq!(world.visible(), world.compositor.overlay().on_screen);
        if !world.visible() {
            prop_assert_eq!(world.runtime.state.query(), "");
        }
    }
}

#[test]
fn a_launcher_whose_output_is_removed_is_hidden_and_one_toggle_brings_it_back() {
    let mut world = play(vec![
        Step::Command(UiCommand::Show),
        Step::Compositor,
        Step::Type,
        Step::Unplug,
        Step::Compositor,
    ]);
    assert!(!world.visible());
    assert_eq!(world.runtime.state.query(), "");

    world.step(Step::Command(UiCommand::Toggle));
    world.step(Step::Compositor);
    assert!(world.waiting.is_none());
    assert!(world.compositor.overlay().on_screen);
}

#[test]
fn a_launcher_the_compositor_closes_comes_back_empty() {
    let world = play(vec![
        Step::Command(UiCommand::Show),
        Step::Compositor,
        Step::Type,
        Step::Close,
    ]);
    assert!(!world.visible());
    assert_eq!(world.runtime.state.query(), "");
}

/// Found by the property above: the first hide was taken for the second, so
/// the launcher passed for hidden while its second surface was still to come.
#[test]
fn news_of_an_earlier_surface_is_not_taken_for_the_current_one() {
    let world = play(vec![
        Step::Command(UiCommand::Show),
        Step::Compositor,
        Step::Escape,
        Step::Command(UiCommand::Show),
        Step::Escape,
        Step::Compositor,
        Step::Compositor,
        Step::Command(UiCommand::Hide),
    ]);
    assert!(world.waiting.is_none());
    assert!(!world.compositor.overlay().on_screen);
}

#[test]
fn a_command_whose_view_is_not_ported_says_so_and_leaves_the_window_alone() {
    let mut presence = Presence::new(true, true);
    let actions = presence.on(Event::Command(UiCommand::Dmenu(7)));
    assert_eq!(
        actions,
        [Action::Report(UiOutcome::Failed(
            "the Rune launcher cannot show a dmenu list yet".to_owned()
        ))]
    );
    assert!(!presence.is_visible());
}

#[test]
fn escape_hides_a_driven_launcher_and_ends_an_undriven_one() {
    let mut driven = Presence::new(true, false);
    assert_eq!(driven.open(), [Action::Show(1)]);
    assert_eq!(driven.on(Event::Escape), [Action::Hide(1)]);

    let mut undriven = Presence::new(false, false);
    assert_eq!(undriven.open(), [Action::Show(1)]);
    assert_eq!(undriven.on(Event::Escape), [Action::Quit]);
}

/// Nothing could show it again, and it would go on holding the launcher lease.
#[test]
fn an_undriven_launcher_that_loses_its_surface_ends() {
    for presented in [false, true] {
        let mut undriven = Presence::new(false, false);
        assert_eq!(undriven.open(), [Action::Show(1)]);
        if presented {
            assert!(undriven.on(Event::Presented(1)).is_empty());
        }
        assert_eq!(undriven.on(Event::Lost("gone".to_owned())), [Action::Quit]);
    }
}

#[test]
fn only_a_launcher_that_belongs_to_its_engine_ends_with_it() {
    let mut child = Presence::new(true, true);
    assert_eq!(child.on(Event::EngineDisconnected), [Action::Quit]);
    let mut by_hand = Presence::new(true, false);
    assert!(by_hand.on(Event::EngineDisconnected).is_empty());
}
