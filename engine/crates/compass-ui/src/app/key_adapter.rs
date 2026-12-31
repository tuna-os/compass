//! Iced's keyboard events as [`crate::keys`] ones: the only place that reads
//! them.

use crate::keys::{Key, KeyEvent, Modifiers, Named};
use iced::keyboard;

/// An Iced keyboard event as the launcher's own.
pub(super) fn key_event(event: keyboard::Event) -> KeyEvent {
    match event {
        keyboard::Event::KeyPressed {
            key,
            modifiers: held,
            repeat,
            ..
        } => KeyEvent::KeyPressed {
            key: convert_key(&key),
            modifiers: convert_modifiers(held),
            repeat,
        },
        keyboard::Event::KeyReleased { key, .. } => KeyEvent::KeyReleased {
            key: convert_key(&key),
        },
        keyboard::Event::ModifiersChanged(held) => {
            KeyEvent::ModifiersChanged(convert_modifiers(held))
        }
    }
}

fn convert_key(key: &keyboard::Key) -> Key {
    match key.as_ref() {
        keyboard::Key::Character(text) => Key::Character(text.to_owned()),
        keyboard::Key::Named(named) => convert_named(named).map_or(Key::Unidentified, Key::Named),
        keyboard::Key::Unidentified => Key::Unidentified,
    }
}

fn convert_named(named: keyboard::key::Named) -> Option<Named> {
    use keyboard::key::Named as Theirs;
    Some(match named {
        Theirs::Alt => Named::Alt,
        Theirs::AltGraph => Named::AltGraph,
        Theirs::ArrowDown => Named::ArrowDown,
        Theirs::ArrowLeft => Named::ArrowLeft,
        Theirs::ArrowRight => Named::ArrowRight,
        Theirs::ArrowUp => Named::ArrowUp,
        Theirs::Backspace => Named::Backspace,
        Theirs::Control => Named::Control,
        Theirs::Delete => Named::Delete,
        Theirs::End => Named::End,
        Theirs::Enter => Named::Enter,
        Theirs::Escape => Named::Escape,
        Theirs::F1 => Named::F1,
        Theirs::F2 => Named::F2,
        Theirs::F3 => Named::F3,
        Theirs::F4 => Named::F4,
        Theirs::F5 => Named::F5,
        Theirs::F6 => Named::F6,
        Theirs::F7 => Named::F7,
        Theirs::F8 => Named::F8,
        Theirs::F9 => Named::F9,
        Theirs::F10 => Named::F10,
        Theirs::F11 => Named::F11,
        Theirs::F12 => Named::F12,
        Theirs::F13 => Named::F13,
        Theirs::F14 => Named::F14,
        Theirs::F15 => Named::F15,
        Theirs::F16 => Named::F16,
        Theirs::F17 => Named::F17,
        Theirs::F18 => Named::F18,
        Theirs::F19 => Named::F19,
        Theirs::F20 => Named::F20,
        Theirs::F21 => Named::F21,
        Theirs::F22 => Named::F22,
        Theirs::F23 => Named::F23,
        Theirs::F24 => Named::F24,
        Theirs::Home => Named::Home,
        Theirs::Hyper => Named::Hyper,
        Theirs::Meta => Named::Meta,
        Theirs::PageDown => Named::PageDown,
        Theirs::PageUp => Named::PageUp,
        Theirs::Shift => Named::Shift,
        Theirs::Space => Named::Space,
        Theirs::Super => Named::Super,
        Theirs::Tab => Named::Tab,
        _ => return None,
    })
}

fn convert_modifiers(held: keyboard::Modifiers) -> Modifiers {
    [
        (held.shift(), Modifiers::SHIFT),
        (held.control(), Modifiers::CTRL),
        (held.alt(), Modifiers::ALT),
        (held.logo(), Modifiers::LOGO),
    ]
    .into_iter()
    .filter(|(down, _)| *down)
    .fold(Modifiers::empty(), |all, (_, one)| all | one)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::key::{Named as IcedNamed, NativeCode, Physical};

    fn pressed(
        key: keyboard::Key,
        modifiers: keyboard::Modifiers,
        repeat: bool,
    ) -> keyboard::Event {
        keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat,
        }
    }

    fn released(key: keyboard::Key, modifiers: keyboard::Modifiers) -> keyboard::Event {
        keyboard::Event::KeyReleased {
            key: key.clone(),
            modified_key: key,
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: keyboard::Location::Standard,
            modifiers,
        }
    }

    #[test]
    fn the_key_adapter_keeps_every_modifier_and_never_invents_a_key() {
        let pairs = [
            (keyboard::Modifiers::SHIFT, Modifiers::SHIFT),
            (keyboard::Modifiers::CTRL, Modifiers::CTRL),
            (keyboard::Modifiers::ALT, Modifiers::ALT),
            (keyboard::Modifiers::LOGO, Modifiers::LOGO),
        ];
        let keys = [
            (
                keyboard::Key::Character("k".into()),
                Key::Character("k".to_owned()),
            ),
            (
                keyboard::Key::Named(IcedNamed::Enter),
                Key::Named(Named::Enter),
            ),
            (keyboard::Key::Named(IcedNamed::F24), Key::Named(Named::F24)),
            (keyboard::Key::Named(IcedNamed::CapsLock), Key::Unidentified),
            (keyboard::Key::Named(IcedNamed::F25), Key::Unidentified),
            (
                keyboard::Key::Named(IcedNamed::MediaPlayPause),
                Key::Unidentified,
            ),
            (keyboard::Key::Unidentified, Key::Unidentified),
        ];
        for mask in 0..1 << pairs.len() {
            let mut iced_modifiers = keyboard::Modifiers::empty();
            let mut modifiers = Modifiers::empty();
            for (bit, (theirs, ours)) in pairs.iter().enumerate() {
                if mask & (1 << bit) != 0 {
                    iced_modifiers |= *theirs;
                    modifiers |= *ours;
                }
            }
            assert_eq!(
                key_event(keyboard::Event::ModifiersChanged(iced_modifiers)),
                KeyEvent::ModifiersChanged(modifiers)
            );
            for (theirs, ours) in &keys {
                for repeat in [false, true] {
                    assert_eq!(
                        key_event(pressed(theirs.clone(), iced_modifiers, repeat)),
                        KeyEvent::KeyPressed {
                            key: ours.clone(),
                            modifiers,
                            repeat
                        }
                    );
                }
                assert_eq!(
                    key_event(released(theirs.clone(), iced_modifiers)),
                    KeyEvent::KeyReleased { key: ours.clone() }
                );
            }
        }
    }
}
