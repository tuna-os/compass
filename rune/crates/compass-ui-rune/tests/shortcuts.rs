//! The compositor's shortcuts while a shortcut recorder records, as the
//! launcher asks the stand-in compositor for them.

mod support;

use compass_ui::keys::{Key as Named, KeyEvent as Chord, Modifiers};
use compass_ui::{AppFlags, Message, PanelModel, UiCommand, ViewBody, ViewModel};
use compass_ui_rune::window::Backing;
use rune::{Key, KeyEvent, Mods, PointerButton};
use support::World;

fn key(world: &mut World, key: Key, mods: Mods) {
    world.runtime.key(KeyEvent { key, mods });
    world.runtime.frame(0.1);
    world.deliver();
    world.redraw();
}

fn press(world: &mut World, pressed: Key) {
    key(world, pressed, Mods::default());
}

fn ctrl(world: &mut World, character: char) {
    let mods = Mods {
        ctrl: true,
        ..Mods::default()
    };
    key(world, Key::Command(character), mods);
}

/// Whether the last request to the compositor was to inhibit, after checking
/// that no request repeated the one before it.
fn inhibited(world: &World) -> bool {
    let asked = world.compositor.overlay().inhibits.clone();
    assert!(
        asked
            .iter()
            .enumerate()
            .all(|(at, wanted)| *wanted == (at % 2 == 0)),
        "asked only on a change: {asked:?}"
    );
    asked.last() == Some(&true)
}

fn summoned(backing: Backing) -> World {
    let mut world = World::driven_on(AppFlags::default(), true, backing);
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    world
}

fn recording(world: &World) -> bool {
    matches!(
        world.runtime.state.app().panel_model(),
        Some(PanelModel::Recorder { .. })
    )
}

/// Opens the action panel of a root command and picks its shortcut action.
fn open_the_recorder(world: &mut World) {
    if world.runtime.state.app().panel_model().is_none() {
        if world.runtime.state.app().query().is_empty() {
            press(world, Key::Text("reload".into()));
        }
        world.until("a selected row", |world| {
            world.runtime.state.app().root_body().is_some()
        });
        ctrl(world, 'b');
        press(world, Key::Text("global shortcut".into()));
    }
    // A cancelled recording leaves the panel filtered to the action.
    press(world, Key::Enter);
    assert!(recording(world), "the recorder takes the panel's place");
}

#[test]
fn shortcuts_are_inhibited_exactly_while_the_recorder_records_and_given_back_on_cancel_and_completion()
 {
    let mut world = summoned(Backing::Layer);
    press(&mut world, Key::Text("reload".into()));
    ctrl(&mut world, 'b');
    assert!(!inhibited(&world), "the panel alone takes nothing");

    press(&mut world, Key::Escape);
    open_the_recorder(&mut world);
    assert!(inhibited(&world));
    press(&mut world, Key::Escape);
    assert!(!recording(&world));
    assert!(!inhibited(&world), "cancelled");

    open_the_recorder(&mut world);
    assert!(inhibited(&world));
    ctrl(&mut world, 'k');
    assert!(
        !recording(&world),
        "an accepted shortcut ends the recording"
    );
    assert!(!inhibited(&world), "completed");
}

#[test]
fn shortcuts_are_given_back_when_the_launcher_is_hidden() {
    let mut world = summoned(Backing::Layer);
    open_the_recorder(&mut world);
    assert!(inhibited(&world));

    world.runtime.state.command(UiCommand::Hide);
    assert!(!inhibited(&world), "released as the surface is hidden");
    world.until("hidden", |world| !world.runtime.state.app().is_visible());
    assert!(!inhibited(&world));

    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    assert!(!recording(&world), "a dismissal ends the recording");
    assert!(!inhibited(&world));
}

#[test]
fn shortcuts_are_given_back_when_the_surface_is_lost_and_taken_again_while_it_still_records() {
    let mut world = summoned(Backing::Layer);
    open_the_recorder(&mut world);
    world.compositor.overlay().gone();
    world.runtime.state.surface_lost();
    assert!(!inhibited(&world));
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    assert!(
        recording(&world),
        "a lost surface does not end the recording"
    );
    assert!(inhibited(&world), "so it is taken again");
}

#[test]
fn a_toplevel_launcher_never_asks_to_inhibit_shortcuts() {
    let mut world = summoned(Backing::Toplevel);
    open_the_recorder(&mut world);
    assert!(world.compositor.overlay().inhibits.is_empty());
}

/// The settings' record control is pressed with the pointer, which reaches the
/// state without a message of its own.
#[test]
fn a_click_on_the_settings_record_control_inhibits_shortcuts_until_the_hotkey_is_recorded() {
    let mut world = summoned(Backing::Layer);
    ctrl(&mut world, ',');
    let hotkey = |world: &World| match world.runtime.state.app().view_model() {
        Some(ViewModel {
            body: ViewBody::Settings { form, .. },
            ..
        }) => form
            .fields
            .iter()
            .position(|field| field.label.to_lowercase().contains("hotkey")),
        _ => None,
    };
    world.until("the settings", |world| hotkey(world).is_some());
    let entry = format!("entry-{}", hotkey(&world).expect("a hotkey field"));
    assert!(!inhibited(&world));

    let [x, y, width, height] = world
        .runtime
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(entry.as_str()))
        .expect("the hotkey's entry is drawn")
        .rect;
    // Its control is under its heading.
    let (x, y) = (x + width / 2.0, y + height.min(48.0) - 10.0);
    world.runtime.pointer_move(x, y);
    world.runtime.frame(0.1);
    world.runtime.button_down(x, y, PointerButton::Primary);
    world.runtime.frame(0.1);
    world.runtime.button_up(x, y, PointerButton::Primary);
    world.runtime.frame(0.1);
    world.deliver();
    assert!(inhibited(&world), "the settings' recorder is recording");

    // The headless runtime has no overlay to take a key no field has, so the
    // chord goes to the state.
    world
        .runtime
        .state
        .send(Message::Keyboard(Chord::KeyPressed {
            key: Named::Character("k".into()),
            modifiers: Modifiers::CTRL,
            repeat: false,
        }));
    assert!(!inhibited(&world), "completed");
}
