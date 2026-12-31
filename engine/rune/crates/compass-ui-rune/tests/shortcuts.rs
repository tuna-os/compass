//! What a shortcut recorder needs of the launcher: the compositor's shortcuts
//! while it records, as the stand-in compositor is asked for them, and the
//! modifier keys pressed and released on their own.

mod support;

use compass_ui::keys::{Key as Named, KeyEvent as Chord, Modifiers};
use compass_ui::{AppFlags, Message, PanelModel, UiCommand, ViewBody, ViewModel};
use compass_ui_rune::window::{Backing, overlay_spec};
use rune::{Key, KeyEvent, Modifier, Mods, PhysicalInput, PhysicalKeyCode as Code, PointerButton};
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
    let entry = open_the_settings_record_control(&mut world);
    assert!(!inhibited(&world));
    click_the_control(&mut world, &entry);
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

/// Opens the settings, and returns the key of the launcher hotkey's entry.
fn open_the_settings_record_control(world: &mut World) -> String {
    ctrl(world, ',');
    world.until("the settings", |world| hotkey(world).is_some());
    format!("entry-{}", hotkey(world).expect("a hotkey field").0)
}

/// The launcher hotkey's field: where it is, and what it shows.
fn hotkey(world: &World) -> Option<(usize, String)> {
    match world.runtime.state.app().view_model() {
        Some(ViewModel {
            body: ViewBody::Settings { form, .. },
            ..
        }) => form
            .fields
            .iter()
            .enumerate()
            .find(|(_, field)| field.label.to_lowercase().contains("hotkey"))
            .map(|(at, field)| (at, format!("{:?}", field.kind))),
        _ => None,
    }
}

fn click_the_control(world: &mut World, entry: &str) {
    let [x, y, width, height] = world
        .runtime
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(entry))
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
}

/// Gives the headless runtime what the overlay would have from its spec: the
/// handler for a key no field takes, and the opt-in to modifier keys.
fn as_the_overlay(world: &mut World) {
    let spec = overlay_spec(Backing::Layer);
    world.runtime.set_modifier_keys(spec.runtime.modifier_keys);
    world.runtime.on_key = spec.on_key;
}

/// Every modifier key the launcher names, with the key that sends it and how a
/// shortcut of it alone reads.
const MODIFIERS: [(Modifier, Code, &str); 13] = [
    (Modifier::ShiftLeft, Code::ShiftLeft, "shift"),
    (Modifier::ShiftRight, Code::ShiftRight, "shift"),
    (Modifier::ControlLeft, Code::ControlLeft, "ctrl"),
    (Modifier::ControlRight, Code::ControlRight, "ctrl"),
    (Modifier::AltLeft, Code::AltLeft, "alt"),
    (Modifier::AltRight, Code::AltRight, "alt"),
    (Modifier::AltGraph, Code::AltRight, "alt"),
    (Modifier::SuperLeft, Code::SuperLeft, "super"),
    (Modifier::SuperRight, Code::SuperRight, "super"),
    (Modifier::MetaLeft, Code::SuperLeft, "super"),
    (Modifier::MetaRight, Code::SuperRight, "super"),
    (Modifier::HyperLeft, Code::SuperLeft, "super"),
    (Modifier::HyperRight, Code::SuperRight, "super"),
];

/// The modifiers in force while `modifier` alone is down.
fn mods_of(modifier: Modifier) -> Mods {
    use Modifier::*;
    Mods {
        shift: matches!(modifier, ShiftLeft | ShiftRight),
        ctrl: matches!(modifier, ControlLeft | ControlRight),
        alt: matches!(modifier, AltLeft | AltRight),
        logo: matches!(modifier, SuperLeft | SuperRight),
        ..Mods::default()
    }
}

/// A modifier key going down or up, as a native host delivers it.
fn modifier(world: &mut World, modifier: Modifier, code: Code, pressed: bool) {
    let mods = if pressed {
        mods_of(modifier)
    } else {
        Mods::default()
    };
    world.runtime.physical_key_input(
        PhysicalInput::Key {
            key: code,
            mods,
            pressed,
            repeat: false,
            text: None,
            consumed_mods: Mods::default(),
        },
        KeyEvent {
            key: Key::Modifier { modifier, pressed },
            mods,
        },
        None,
    );
    world.runtime.frame(0.1);
    world.deliver();
    world.redraw();
}

fn tap(world: &mut World, key: Modifier, code: Code) {
    modifier(world, key, code, true);
    modifier(world, key, code, false);
}

#[test]
fn a_modifier_pressed_and_released_alone_completes_a_recording_in_the_action_panel() {
    for (key, code, shown) in MODIFIERS {
        let mut world = summoned(Backing::Layer);
        as_the_overlay(&mut world);
        open_the_recorder(&mut world);

        modifier(&mut world, key, code, true);
        assert!(recording(&world), "{key:?}: held, nothing is recorded yet");
        modifier(&mut world, key, code, false);
        assert!(!recording(&world), "{key:?}: released, it is recorded");

        open_the_recorder(&mut world);
        let Some(PanelModel::Recorder { chord, .. }) = world.runtime.state.app().panel_model()
        else {
            panic!("the recorder");
        };
        assert_eq!(chord.to_lowercase(), shown, "{key:?}");
    }
}

/// Two modifiers make one shortcut, recorded when the last of them comes up.
#[test]
fn modifiers_held_together_are_recorded_when_the_last_is_released() {
    let mut world = summoned(Backing::Layer);
    as_the_overlay(&mut world);
    open_the_recorder(&mut world);
    modifier(&mut world, Modifier::ControlLeft, Code::ControlLeft, true);
    modifier(&mut world, Modifier::ShiftLeft, Code::ShiftLeft, true);
    modifier(&mut world, Modifier::ShiftLeft, Code::ShiftLeft, false);
    assert!(recording(&world));
    modifier(&mut world, Modifier::ControlLeft, Code::ControlLeft, false);
    assert!(!recording(&world));
}

/// The record control was clicked, so no text field need have the keyboard.
#[test]
fn a_modifier_pressed_and_released_alone_is_recorded_from_the_settings() {
    let mut world = summoned(Backing::Layer);
    as_the_overlay(&mut world);
    let entry = open_the_settings_record_control(&mut world);
    click_the_control(&mut world, &entry);
    assert!(inhibited(&world), "recording");

    tap(&mut world, Modifier::SuperLeft, Code::SuperLeft);
    assert!(!inhibited(&world), "completed");
    world.until("the hotkey shown", |world| {
        hotkey(world).is_some_and(|(_, shown)| shown.to_uppercase().contains("SUPER"))
    });
}

#[test]
fn a_modifier_outside_the_recorder_changes_neither_the_query_nor_the_selection() {
    let mut world = summoned(Backing::Layer);
    as_the_overlay(&mut world);
    while world.outcomes.try_recv().is_ok() {}

    for typed in ["", "re"] {
        if !typed.is_empty() {
            press(&mut world, Key::Text(typed.into()));
            world.until("a selected row", |world| {
                world.runtime.state.app().selected_row().is_some()
            });
            press(&mut world, Key::Down);
        }
        let row = world.runtime.state.app().selected_row();
        for (key, code, _) in MODIFIERS {
            tap(&mut world, key, code);
            assert_eq!(world.runtime.state.app().query(), typed, "{key:?}");
            assert_eq!(world.runtime.state.app().selected_row(), row, "{key:?}");
            assert!(world.runtime.state.app().panel_model().is_none(), "{key:?}");
        }
    }
    assert!(world.outcomes.try_recv().is_err(), "nothing was done");
}

/// Rune releases the keys it holds when the focus goes. The user has not let
/// go of them, and Iced's launcher hears of no release then.
#[test]
fn a_modifier_held_as_the_focus_is_lost_records_nothing() {
    let mut world = summoned(Backing::Layer);
    as_the_overlay(&mut world);
    open_the_recorder(&mut world);
    modifier(&mut world, Modifier::SuperLeft, Code::SuperLeft, true);
    world.runtime.physical_input(PhysicalInput::FocusLost);
    world.runtime.frame(0.1);
    world.deliver();
    world.redraw();
    assert!(recording(&world));
}
