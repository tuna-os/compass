//! Iced's side of [`crate::task`]: the one place a neutral task becomes Iced
//! work.

use iced::widget::operation::{self, AbsoluteOffset, RelativeOffset};

use crate::message::Message;
use crate::task::{Effect, Task};

impl Task<Message> {
    /// This work, for Iced's runtime.
    pub fn into_iced(self) -> iced::Task<Message> {
        match self {
            Self::None => iced::Task::none(),
            Self::Done(message) => iced::Task::done(message),
            Self::Future(future) => iced::Task::future(future)
                .then(|out| out.map_or_else(iced::Task::none, iced::Task::done)),
            Self::Batch(tasks) => iced::Task::batch(tasks.into_iter().map(Self::into_iced)),
            Self::Chain(first, next) => first.into_iced().chain(next.into_iced()),
            Self::Effect(effect) => run(effect),
        }
    }
}

fn run(effect: Effect) -> iced::Task<Message> {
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
        Effect::OpenWindow { id, size } => crate::surface::iced_open(id, size),
        Effect::CloseWindow(id) => iced::window::close(id.into()),
        Effect::FocusWindow(id) => iced::window::gain_focus(id.into()),
        Effect::ResizeWindow(id, size) => crate::surface::iced_resize(id, size),
        Effect::QueryMonitorSize(id) => {
            iced::window::monitor_size(id.into()).map(move |size| Message::MonitorSized(id, size))
        }
        Effect::ApplyMaterial(id, region) => crate::material::iced_apply(id, region),
        Effect::FitSurface(id, size) => crate::surface::iced_fit_opened(id, size),
        Effect::OpenHud(id) => crate::surface::iced_open_hud(id),
        Effect::OpenBackdrop(id) => crate::surface::iced_open_backdrop(id),
        Effect::CutBackdrop { id, room, launcher } => {
            crate::surface::iced_cut_backdrop(id, room, launcher)
        }
    }
}
