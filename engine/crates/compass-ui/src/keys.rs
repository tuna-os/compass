//! The launcher's own key types, so the key handling is not written against a
//! toolkit and one launcher state can drive more than one front end (ADR-0025).
//!
//! The names mirror Iced's. A front end converts its events into these where
//! they enter the app; a key it has no name for here is [`Key::Unidentified`],
//! which matches no binding.

/// A key, by what it types or by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key<C = String> {
    /// A key with a name rather than a character.
    Named(Named),
    /// The text a character key stands for.
    Character(C),
    /// A key the launcher has no name for.
    Unidentified,
}

impl Key {
    /// The same key borrowing its text, to match it against string literals.
    #[must_use]
    pub fn as_ref(&self) -> Key<&str> {
        match self {
            Self::Named(named) => Key::Named(*named),
            Self::Character(text) => Key::Character(text),
            Self::Unidentified => Key::Unidentified,
        }
    }
}

/// The named keys the launcher tells apart.
#[allow(missing_docs)] // Each variant is the key of that name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Alt,
    AltGraph,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    Backspace,
    Control,
    Delete,
    End,
    Enter,
    Escape,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    Home,
    Hyper,
    Meta,
    PageDown,
    PageUp,
    Shift,
    Space,
    Super,
    Tab,
}

/// The modifiers held with a key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    /// Shift.
    pub const SHIFT: Self = Self(1);
    /// Control.
    pub const CTRL: Self = Self(1 << 1);
    /// Alt.
    pub const ALT: Self = Self(1 << 2);
    /// The logo (Super) key.
    pub const LOGO: Self = Self(1 << 3);

    /// No modifier.
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Whether Shift is held.
    #[must_use]
    pub const fn shift(self) -> bool {
        self.0 & Self::SHIFT.0 != 0
    }

    /// Whether Control is held.
    #[must_use]
    pub const fn control(self) -> bool {
        self.0 & Self::CTRL.0 != 0
    }

    /// Whether Alt is held.
    #[must_use]
    pub const fn alt(self) -> bool {
        self.0 & Self::ALT.0 != 0
    }

    /// Whether the logo key is held.
    #[must_use]
    pub const fn logo(self) -> bool {
        self.0 & Self::LOGO.0 != 0
    }
}

impl std::ops::BitOr for Modifiers {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// A change on the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyEvent {
    /// A key went down, or repeated while held.
    KeyPressed {
        /// Which key.
        key: Key,
        /// What was held with it.
        modifiers: Modifiers,
        /// Whether this is the key repeating.
        repeat: bool,
    },
    /// A key came up.
    KeyReleased {
        /// Which key.
        key: Key,
    },
    /// The held modifiers changed.
    ModifiersChanged(Modifiers),
}
