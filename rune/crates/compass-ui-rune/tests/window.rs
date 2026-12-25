//! The window's view on Rune's runtime, with no display.

mod support;

use compass_ui::{AppFlags, RootBody, UiCommand, UiOutcome};
use compass_ui_rune::window::{CARD, SEARCH_FIELD, SELECTED};
use rune::{Key, KeyEvent, Mods};
use support::{OUTPUT, World};

fn press(world: &mut World, key: Key) {
    world.runtime.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    world.runtime.frame(0.1);
    world.deliver();
}

fn shown() -> World {
    let mut world = World::alone(AppFlags::default());
    world.compositor.catch_up(&mut world.runtime.state);
    world.runtime.frame(0.1);
    world
}

fn titles(world: &World) -> Vec<String> {
    match world.runtime.state.app().root_body() {
        Some(RootBody::Rows(rows)) => rows.into_iter().map(|row| row.title).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn typing_reaches_the_launcher_without_a_click_and_brings_up_its_rows() {
    let mut world = shown();
    press(&mut world, Key::Text("reload".into()));
    assert_eq!(world.runtime.state.app().query(), "reload");
    world.until("a command matching the query", |world| {
        titles(world)
            .iter()
            .any(|title| title.to_lowercase().contains("reload"))
    });
    assert!(world.runtime.find(SELECTED).is_some());
}

#[test]
fn down_moves_the_selection() {
    let mut world = shown();
    press(&mut world, Key::Text("s".into()));
    world.until("two rows", |world| titles(world).len() > 1);
    let selected = |world: &World| match world.runtime.state.app().root_body() {
        Some(RootBody::Rows(rows)) => rows.iter().position(|row| row.selected),
        _ => None,
    };
    let before = selected(&world);
    press(&mut world, Key::Down);
    assert_eq!(selected(&world), before.map(|at| at + 1));
}

#[test]
fn the_card_is_in_the_middle_of_the_output() {
    let world = shown();
    let (x, y) = world.runtime.find(CARD).expect("the card is drawn");
    assert!((x - OUTPUT.0 / 2.0).abs() <= 1.0, "x is {x}");
    assert!((y - OUTPUT.1 / 2.0).abs() <= 1.0, "y is {y}");
    assert!(world.runtime.find(SEARCH_FIELD).is_some());
}

#[test]
fn escape_hides_the_launcher_and_the_next_summon_starts_empty() {
    let mut world = World::driven(
        AppFlags {
            pop_to_root_on_close: true,
            ..AppFlags::default()
        },
        true,
    );
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    assert_eq!(world.outcomes.try_recv(), Ok(UiOutcome::Shown));

    world.runtime.frame(0.1);
    press(&mut world, Key::Text("fire".into()));
    // As in the Iced launcher: the first Escape empties the field, the
    // second dismisses.
    press(&mut world, Key::Escape);
    assert_eq!(world.runtime.state.app().query(), "");
    assert!(world.runtime.state.app().is_visible());
    press(&mut world, Key::Escape);
    world.until("hidden", |world| !world.runtime.state.app().is_visible());
    assert!(!world.compositor.overlay().on_screen);
    assert_eq!(world.runtime.state.app().query(), "");
    assert!(
        world.outcomes.try_recv().is_err(),
        "the engine asked for nothing"
    );
}

/// The field is read after it is edited by a post to the event thread. Were
/// the view to count as an edit, every frame would post the next one.
#[test]
fn an_idle_launcher_posts_nothing() {
    let mut world = shown();
    press(&mut world, Key::Text("s".into()));
    world.until("rows", |world| !titles(world).is_empty());
    for _ in 0..50 {
        world.deliver();
    }
    for _ in 0..5 {
        world.runtime.frame(0.5);
        assert_eq!(world.deliver(), 0);
    }
}

#[test]
fn dbg_find() {
    let mut world = shown();
    press(&mut world, Key::Text("s".into()));
    world.until("rows", |world| titles(world).len() > 1);
    for i in 0..3 {
        world.deliver();
        world.runtime.frame(1.0 + i as f64);
        eprintln!(
            "sel {:?} row1 {:?} field {:?} titles {:?}",
            world.runtime.find(SELECTED),
            world.runtime.find("row-1"),
            world.runtime.find(SEARCH_FIELD),
            titles(&world)
        );
    }
}
