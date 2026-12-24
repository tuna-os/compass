//! The window's view on Rune's runtime, with no display.

use compass_ui::{AppFlags, EngineLink, UiCommand, UiOutcome};
use compass_ui_rune::presence::Event;
use compass_ui_rune::window::{CARD, Launcher, SEARCH_FIELD, view};
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use tokio::sync::mpsc;

const OUTPUT: (f32, f32) = (1280.0, 800.0);

fn runtime(launcher: Launcher) -> Runtime<Launcher> {
    let env = Env {
        system_dark: true,
        scale: 1.0,
    };
    let mut runtime = Runtime::new(launcher, view, OUTPUT, env);
    runtime.frame(0.0);
    runtime
}

fn press(runtime: &mut Runtime<Launcher>, key: Key) {
    runtime.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    runtime.frame(0.1);
}

#[test]
fn typing_reaches_the_field_without_a_click() {
    let mut runtime = runtime(Launcher::new(&AppFlags::default()));
    press(&mut runtime, Key::Text("fire".into()));
    assert_eq!(runtime.state.query(), "fire");
}

#[test]
fn the_card_is_in_the_middle_of_the_output() {
    let runtime = runtime(Launcher::new(&AppFlags::default()));
    let (x, y) = runtime.find(CARD).expect("the card is drawn");
    assert!((x - OUTPUT.0 / 2.0).abs() <= 1.0, "x is {x}");
    assert!((y - OUTPUT.1 / 2.0).abs() <= 1.0, "y is {y}");
    assert!(runtime.find(SEARCH_FIELD).is_some());
}

#[test]
fn escape_hides_the_launcher_and_the_next_summon_starts_empty() {
    let (_commands, receiver) = mpsc::unbounded_channel();
    let (sender, mut outcomes) = mpsc::unbounded_channel();
    let mut runtime = runtime(Launcher::new(&AppFlags {
        link: Some(EngineLink::new(receiver, sender)),
        pop_to_root_on_close: true,
        ..AppFlags::default()
    }));
    runtime.state.handle(Event::Command(UiCommand::Show));
    runtime.state.handle(Event::Presented(1));
    assert_eq!(outcomes.try_recv(), Ok(UiOutcome::Shown));

    press(&mut runtime, Key::Text("fire".into()));
    press(&mut runtime, Key::Escape);
    assert!(!runtime.state.is_visible());
    assert_eq!(runtime.state.query(), "");
    assert!(outcomes.try_recv().is_err(), "the engine asked for nothing");
}
