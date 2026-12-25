//! [`Launcher`] against a model of a compositor and an engine.
//!
//! The engine sends one command at a time and waits; the compositor does what
//! it is asked some time later, or takes the surface away. Generated runs
//! interleave the two. The compositor stands in at
//! [`compass_ui_rune::window::Surface`], so what turns Rune's signals into the
//! launcher's messages is under test with the state they reach.

mod support;

use compass_ui::{AppFlags, UiCommand, UiOutcome};
use proptest::prelude::*;
use support::World;

#[derive(Debug, Clone)]
enum Act {
    Command(UiCommand),
    Escape,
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

fn act() -> impl Strategy<Value = Act> {
    prop_oneof![
        4 => command().prop_map(Act::Command),
        1 => Just(Act::Escape),
        4 => Just(Act::Compositor),
        1 => Just(Act::Close),
        1 => Just(Act::Unplug),
    ]
}

struct Model {
    world: World,
    waiting: Option<UiCommand>,
    /// An output went and Rune has not said so yet, so an answer may still
    /// speak of the surface that was on it.
    unheard: bool,
}

impl Model {
    fn new() -> Self {
        Self {
            world: World::driven(AppFlags::default(), true),
            waiting: None,
            unheard: false,
        }
    }

    fn step(&mut self, act: Act) {
        match act {
            // The engine does not send while it waits.
            Act::Command(_) if self.waiting.is_some() => {}
            Act::Command(command) => {
                self.waiting = Some(command.clone());
                self.world.runtime.state.command(command);
            }
            Act::Escape => self.world.escape(),
            Act::Compositor => {
                self.world
                    .compositor
                    .catch_up(&mut self.world.runtime.state);
                self.unheard = false;
            }
            Act::Close => {
                if self.world.compositor.overlay().on_screen {
                    self.world.compositor.overlay().gone();
                    self.world.runtime.state.surface_lost();
                }
            }
            Act::Unplug => {
                let mut overlay = self.world.compositor.overlay();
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
        while let Ok(outcome) = self.world.outcomes.try_recv() {
            let command = self.waiting.take().expect("an answer nobody asked for");
            let on_screen = self.world.compositor.overlay().on_screen;
            match command {
                UiCommand::Show
                | UiCommand::Hide
                | UiCommand::Toggle
                | UiCommand::Dmenu(_)
                | UiCommand::Launch(_)
                | UiCommand::Deeplink(_) => match outcome {
                    UiOutcome::Shown => assert!(on_screen || self.unheard, "{command:?}: shown"),
                    UiOutcome::Hidden => assert!(!on_screen, "{command:?} said hidden"),
                    UiOutcome::Failed(_) => assert!(!on_screen),
                },
                // The state's own answer, about where it is heading.
                UiCommand::Describe | UiCommand::Failure { .. } => {
                    assert!(!matches!(outcome, UiOutcome::Failed(_)), "{outcome:?}");
                }
                // A HUD is a surface of its own, which this window has none of.
                _ => assert!(matches!(outcome, UiOutcome::Failed(why) if !why.is_empty())),
            }
        }
    }

    /// Lets the compositor finish.
    fn finish(&mut self) {
        while self
            .world
            .compositor
            .catch_up(&mut self.world.runtime.state)
        {
            self.check_answers();
        }
        self.unheard = false;
    }
}

fn play(acts: Vec<Act>) -> Model {
    let mut model = Model::new();
    for act in acts {
        model.step(act);
    }
    model.finish();
    model
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn every_command_is_answered_exactly_once_with_where_the_window_ended(
        acts in proptest::collection::vec(act(), 0..40)
    ) {
        let model = play(acts);
        prop_assert!(model.waiting.is_none(), "{:?} was never answered", model.waiting);
        prop_assert_eq!(
            model.world.runtime.state.app().is_visible(),
            model.world.compositor.overlay().on_screen
        );
    }
}

#[test]
fn a_launcher_whose_output_is_removed_is_hidden_and_one_toggle_brings_it_back() {
    let mut model = play(vec![
        Act::Command(UiCommand::Show),
        Act::Compositor,
        Act::Unplug,
        Act::Compositor,
    ]);
    assert!(!model.world.runtime.state.app().is_visible());

    model.step(Act::Command(UiCommand::Toggle));
    model.step(Act::Compositor);
    assert!(model.waiting.is_none());
    assert!(model.world.compositor.overlay().on_screen);
}

#[test]
fn a_surface_lost_before_its_first_frame_fails_the_show() {
    let mut model = Model::new();
    model.world.runtime.state.command(UiCommand::Show);
    model.world.compositor.overlay().gone();
    model.world.runtime.state.surface_lost();
    assert!(matches!(
        model.world.outcomes.try_recv(),
        Ok(UiOutcome::Failed(_))
    ));
}

/// Nothing could show it again, and it would go on holding the launcher lease.
#[test]
fn a_launcher_with_no_engine_that_loses_its_surface_ends() {
    let mut world = World::alone(AppFlags::default());
    world.compositor.overlay().gone();
    world.runtime.state.surface_lost();
    assert!(world.compositor.overlay().quit);
}
