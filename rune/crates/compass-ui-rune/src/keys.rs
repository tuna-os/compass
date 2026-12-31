//! Rune's key events as [`compass_ui::keys`] ones.

use compass_ui::keys::{Key, Modifiers, Named};

/// A pressed key as the launcher names it.
#[must_use]
pub fn convert(event: &rune::KeyEvent) -> (Key, Modifiers) {
    let held = event.mods;
    let modifiers = [
        (held.shift, Modifiers::SHIFT),
        (held.ctrl, Modifiers::CTRL),
        (held.alt, Modifiers::ALT),
        (held.logo, Modifiers::LOGO),
    ]
    .into_iter()
    .filter(|(down, _)| *down)
    .fold(Modifiers::empty(), |all, (_, one)| all | one);
    (key(&event.key), modifiers)
}

fn key(key: &rune::Key) -> Key {
    let named = match key {
        rune::Key::Text(text) if text == " " => Named::Space,
        rune::Key::Text(text) => return Key::Character(text.clone()),
        rune::Key::Command(character) => return Key::Character(character.to_string()),
        rune::Key::Enter => Named::Enter,
        rune::Key::Backspace => Named::Backspace,
        rune::Key::Delete => Named::Delete,
        rune::Key::Left => Named::ArrowLeft,
        rune::Key::Right => Named::ArrowRight,
        rune::Key::Up => Named::ArrowUp,
        rune::Key::Down => Named::ArrowDown,
        rune::Key::Home => Named::Home,
        rune::Key::End => Named::End,
        rune::Key::PageUp => Named::PageUp,
        rune::Key::PageDown => Named::PageDown,
        rune::Key::Escape => Named::Escape,
        rune::Key::Tab => Named::Tab,
        rune::Key::Modifier { modifier, .. } => match named_modifier(*modifier) {
            Some(named) => named,
            None => return Key::Unidentified,
        },
        rune::Key::Function(number) => match function(*number) {
            Some(named) => named,
            None => return Key::Unidentified,
        },
        _ => return Key::Unidentified,
    };
    Key::Named(named)
}

/// Either side of a modifier under its one name; `None` for Fn, which no
/// shortcut can hold.
fn named_modifier(modifier: rune::Modifier) -> Option<Named> {
    use rune::Modifier as Side;
    Some(match modifier {
        Side::ShiftLeft | Side::ShiftRight => Named::Shift,
        Side::ControlLeft | Side::ControlRight => Named::Control,
        Side::AltLeft | Side::AltRight => Named::Alt,
        Side::AltGraph => Named::AltGraph,
        Side::SuperLeft | Side::SuperRight => Named::Super,
        Side::MetaLeft | Side::MetaRight => Named::Meta,
        Side::HyperLeft | Side::HyperRight => Named::Hyper,
        _ => return None,
    })
}

fn function(number: u8) -> Option<Named> {
    use Named::*;
    [
        F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18, F19, F20,
        F21, F22, F23, F24,
    ]
    .get(usize::from(number).checked_sub(1)?)
    .copied()
}

/// Whether the launcher keeps a key from the search field: the ones it moves
/// and acts with. Everything that edits text stays the field's.
#[must_use]
pub fn is_the_launchers(event: &rune::KeyEvent) -> bool {
    match &event.key {
        rune::Key::Command(character) => !matches!(character, 'a' | 'c' | 'v' | 'x' | 'z'),
        rune::Key::Enter
        | rune::Key::Up
        | rune::Key::Down
        | rune::Key::PageUp
        | rune::Key::PageDown
        | rune::Key::Escape
        | rune::Key::Tab
        | rune::Key::Function(_) => true,
        _ => false,
    }
}
