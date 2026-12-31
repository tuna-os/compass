//! The launcher's windows as the state knows them (ADR-0025): an opaque id a
//! front end maps to whatever it opened.

/// One window or surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(iced::window::Id);

impl Id {
    /// An id no other window has.
    #[must_use]
    pub fn unique() -> Self {
        Self(iced::window::Id::unique())
    }
}

impl From<iced::window::Id> for Id {
    fn from(id: iced::window::Id) -> Self {
        Self(id)
    }
}

impl From<Id> for iced::window::Id {
    fn from(id: Id) -> Self {
        id.0
    }
}
