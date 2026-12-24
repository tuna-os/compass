//! [`Presence`] against a model of a compositor and an engine.
//!
//! The engine sends one command at a time and waits; the compositor does what
//! it is asked some time later, or takes the surface away. Generated runs
//! interleave the two.

use compass_ui::{UiCommand, UiOutcome};
use compass_ui_rune::presence::{Action, Event, Presence};
use proptest::prelude::*;

#[derive(Debug, Clone)]
enum Step {
    Command(UiCommand),
    Escape,
    /// The compositor carries out the oldest request it has not got to.
    Compositor,
    /// The compositor closes the surface.
    Lose,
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
        4 => Just(Step::Compositor),
        1 => Just(Step::Lose),
    ]
}

/// The world around a [`Presence`].
struct World {
    presence: Presence,
    /// Whether the surface exists for the compositor.
    on_screen: bool,
    requests: std::collections::VecDeque<Action>,
    waiting: Option<UiCommand>,
}

impl World {
    fn send(&mut self, event: Event) {
        for action in self.presence.on(event) {
            self.take(action);
        }
    }

    fn take(&mut self, action: Action) {
        match action {
            Action::Show(_) | Action::Hide(_) => self.requests.push_back(action),
            Action::Report(outcome) => {
                let command = self.waiting.take().expect("an answer nobody asked for");
                self.check(&command, &outcome);
            }
            Action::Quit => panic!("a driven launcher does not quit by itself"),
        }
    }

    /// The answer is about the command, and true.
    fn check(&self, command: &UiCommand, outcome: &UiOutcome) {
        match command {
            UiCommand::Show | UiCommand::Hide | UiCommand::Toggle => match outcome {
                UiOutcome::Shown => assert!(self.on_screen, "{command:?} said shown"),
                UiOutcome::Hidden => assert!(!self.on_screen, "{command:?} said hidden"),
                UiOutcome::Failed(_) => assert!(!self.on_screen),
            },
            UiCommand::Describe => assert_eq!(
                *outcome,
                if self.presence.is_visible() {
                    UiOutcome::Shown
                } else {
                    UiOutcome::Hidden
                }
            ),
            _ => assert!(matches!(outcome, UiOutcome::Failed(why) if !why.is_empty())),
        }
    }

    fn compositor(&mut self) {
        match self.requests.pop_front() {
            Some(Action::Show(show)) => {
                self.on_screen = true;
                self.send(Event::Presented(show));
            }
            Some(Action::Hide(show)) => {
                self.on_screen = false;
                self.send(Event::Hidden(show));
            }
            _ => {}
        }
    }
}

/// Plays `steps`, then lets the compositor finish.
fn play(steps: Vec<Step>) -> World {
    let mut world = World {
        presence: Presence::new(true, true),
        on_screen: false,
        requests: std::collections::VecDeque::new(),
        waiting: None,
    };
    for step in steps {
        match step {
            // The engine does not send while it waits.
            Step::Command(_) if world.waiting.is_some() => {}
            Step::Command(command) => {
                world.waiting = Some(command.clone());
                world.send(Event::Command(command));
            }
            Step::Escape => world.send(Event::Escape),
            Step::Compositor => world.compositor(),
            Step::Lose => {
                // Rune drops what it had queued for a surface it lost.
                if world.on_screen || !world.requests.is_empty() {
                    world.on_screen = false;
                    world.requests.clear();
                    world.send(Event::Lost("closed by the compositor".to_owned()));
                }
            }
        }
    }
    while !world.requests.is_empty() {
        world.compositor();
    }
    world
}

proptest! {
    #[test]
    fn every_command_is_answered_exactly_once_with_where_the_window_ended(
        steps in proptest::collection::vec(step(), 0..60)
    ) {
        let world = play(steps);
        prop_assert!(world.waiting.is_none(), "{:?} was never answered", world.waiting);
        prop_assert_eq!(world.presence.is_visible(), world.on_screen);
    }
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
    assert!(!world.on_screen);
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

#[test]
fn only_a_launcher_that_belongs_to_its_engine_ends_with_it() {
    let mut child = Presence::new(true, true);
    assert_eq!(child.on(Event::EngineDisconnected), [Action::Quit]);
    let mut by_hand = Presence::new(true, false);
    assert!(by_hand.on(Event::EngineDisconnected).is_empty());
}
