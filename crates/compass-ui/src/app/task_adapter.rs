//! Iced's side of [`crate::task`]: the one place a neutral task becomes Iced
//! work.

use iced::widget::operation::{self, AbsoluteOffset, RelativeOffset};

use crate::task::{Effect, Task};

impl<T: Send + 'static> Task<T> {
    /// This work, for Iced's runtime.
    pub fn into_iced(self) -> iced::Task<T> {
        match self {
            Self::None => iced::Task::none(),
            Self::Done(message) => iced::Task::done(message),
            Self::Future(future) => iced::Task::future(future)
                .then(|out| out.map_or_else(iced::Task::none, iced::Task::done)),
            Self::Batch(tasks) => iced::Task::batch(tasks.into_iter().map(Self::into_iced)),
            Self::Chain(first, next) => first.into_iced().chain(next.into_iced()),
            Self::Effect(effect) => run(effect),
            Self::Host(task) => task,
        }
    }
}

fn run<T: Send + 'static>(effect: Effect) -> iced::Task<T> {
    match effect {
        Effect::Focus(name) => operation::focus(name.into_owned()),
        Effect::FocusNext => operation::focus_next(),
        Effect::FocusPrevious => operation::focus_previous(),
        Effect::ScrollBy { id, y } => {
            operation::scroll_by(id.into_owned(), AbsoluteOffset { x: 0.0, y })
        }
        Effect::ScrollToStart(id) => operation::snap_to(id.into_owned(), RelativeOffset::START),
        Effect::ScrollToEnd(id) => operation::snap_to(id.into_owned(), RelativeOffset::END),
        Effect::Reveal {
            scroll,
            selection,
            margin,
        } => crate::scroll::reveal_operation(scroll, selection, margin),
        Effect::WriteClipboard(text) => iced::clipboard::write(text),
        Effect::Exit => iced::exit(),
    }
}
