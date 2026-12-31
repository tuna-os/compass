//! What a state change asks its front end to do, in toolkit-neutral terms
//! (ADR-0025): `LauncherApp::update` returns a [`Task`], and each front end
//! turns it into its own toolkit's work. Iced's adapter is
//! `app/task_adapter.rs`.
//!
//! Events still arrive through each front end's own subscription.

use std::borrow::Cow;
use std::future::Future;
use std::pin::Pin;

use compass_platform::MaterialRegion;
use futures_util::future::{AbortHandle, Abortable};
/// The size type [`Effect`] speaks in, for a front end that is not Iced.
pub use iced::Size;

use crate::window;

/// The name a view gives a text field or a scrollable.
pub type WidgetName = Cow<'static, str>;

/// Something only the window can do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// Puts the keyboard in the named field, or in none if no field has that
    /// name.
    Focus(WidgetName),
    /// Moves the keyboard to the next field.
    FocusNext,
    /// Moves the keyboard to the previous field.
    FocusPrevious,
    /// Scrolls down by `y` pixels (up when negative).
    ScrollBy {
        /// The scrollable.
        id: WidgetName,
        /// Pixels.
        y: f32,
    },
    /// Scrolls to the start.
    ScrollToStart(WidgetName),
    /// Scrolls to the end.
    ScrollToEnd(WidgetName),
    /// Scrolls just far enough to show the selected element.
    Reveal {
        /// The scrollable.
        scroll: &'static str,
        /// The selected element.
        selection: &'static str,
        /// Room to leave around it, in pixels.
        margin: f32,
    },
    /// Puts text on the clipboard.
    WriteClipboard(String),
    /// Ends the launcher's process.
    Exit,
    /// Opens the launcher window; the front end reports it as `Opened`.
    OpenWindow {
        /// The window.
        id: window::Id,
        /// How large it should be.
        size: Size,
    },
    /// Closes a window or surface.
    CloseWindow(window::Id),
    /// Raises a window and gives it the keyboard.
    FocusWindow(window::Id),
    /// Resizes a window.
    ResizeWindow(window::Id, Size),
    /// Asks for the size of the output a window is on, reported as
    /// `MonitorSized`.
    QueryMonitorSize(window::Id),
    /// Sets, or with `None` takes away, the blur behind a window.
    ApplyMaterial(window::Id, Option<MaterialRegion>),
    /// Gives a layer surface its size once the room is known.
    FitSurface(window::Id, Size),
    /// Opens the HUD's surface.
    OpenHud(window::Id),
    /// Opens the surface that takes clicks outside the launcher.
    OpenBackdrop(window::Id),
    /// Leaves the launcher's rectangle out of the backdrop's input region.
    CutBackdrop {
        /// The backdrop.
        id: window::Id,
        /// The backdrop's size.
        room: Size,
        /// The launcher's size.
        launcher: Size,
    },
}

/// A future whose output may have been dropped, by abort or by
/// [`Task::discard`].
pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = Option<T>> + Send>>;

/// Work to do after a state change. It does nothing until a front end runs it.
#[must_use = "a task does nothing unless a front end runs it"]
pub enum Task<T> {
    /// Nothing.
    None,
    /// A message to deliver.
    Done(T),
    /// A message that arrives later.
    Future(BoxFuture<T>),
    /// Run side by side.
    Batch(Vec<Task<T>>),
    /// The second starts when the first has finished.
    Chain(Box<Task<T>>, Box<Task<T>>),
    /// Something the window does.
    Effect(Effect),
}

impl<T> std::fmt::Debug for Task<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::None => f.write_str("None"),
            Self::Done(_) => f.write_str("Done"),
            Self::Future(_) => f.write_str("Future"),
            Self::Batch(tasks) => f.debug_tuple("Batch").field(tasks).finish(),
            Self::Chain(a, b) => f.debug_tuple("Chain").field(a).field(b).finish(),
            Self::Effect(effect) => f.debug_tuple("Effect").field(effect).finish(),
        }
    }
}

/// Stops the futures of an abortable task.
#[derive(Debug)]
pub struct Handle {
    futures: Vec<AbortHandle>,
    on_drop: bool,
}

impl Handle {
    /// Drops whatever has not finished; its messages never arrive.
    pub fn abort(&self) {
        self.futures.iter().for_each(AbortHandle::abort);
    }

    /// This handle, aborting when it is dropped.
    #[must_use]
    pub fn abort_on_drop(mut self) -> Self {
        self.on_drop = true;
        self
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        if self.on_drop {
            self.abort();
        }
    }
}

impl<T: Send + 'static> Task<T> {
    /// Nothing to do.
    pub fn none() -> Self {
        Self::None
    }

    /// Delivers `message`.
    pub fn done(message: T) -> Self {
        Self::Done(message)
    }

    /// Runs `future` and delivers what `message` makes of its output.
    pub fn perform<A>(
        future: impl Future<Output = A> + Send + 'static,
        message: impl FnOnce(A) -> T + Send + 'static,
    ) -> Self {
        Self::Future(Box::pin(async move { Some(message(future.await)) }))
    }

    /// Delivers the output of `future`.
    pub fn future(future: impl Future<Output = T> + Send + 'static) -> Self {
        Self::Future(Box::pin(async move { Some(future.await) }))
    }

    /// Runs every task side by side.
    pub fn batch(tasks: impl IntoIterator<Item = Self>) -> Self {
        Self::Batch(tasks.into_iter().collect())
    }

    /// Runs `next` after this one.
    pub fn chain(self, next: Self) -> Self {
        Self::Chain(Box::new(self), Box::new(next))
    }

    /// Does the work and delivers no message.
    pub fn discard<O: Send + 'static>(self) -> Task<O> {
        match self {
            Self::None | Self::Done(_) => Task::None,
            Self::Future(future) => Task::Future(Box::pin(async move {
                future.await;
                None
            })),
            Self::Batch(tasks) => Task::Batch(tasks.into_iter().map(Self::discard).collect()),
            Self::Chain(a, b) => Task::Chain(Box::new(a.discard()), Box::new(b.discard())),
            Self::Effect(effect) => Task::Effect(effect),
        }
    }

    /// The task, and a handle that stops its futures.
    pub fn abortable(self) -> (Self, Handle) {
        let mut handles = Vec::new();
        let task = self.wrap(&mut handles);
        let handle = Handle {
            futures: handles,
            on_drop: false,
        };
        (task, handle)
    }

    fn wrap(self, handles: &mut Vec<AbortHandle>) -> Self {
        match self {
            Self::Future(future) => {
                let (handle, registration) = AbortHandle::new_pair();
                handles.push(handle);
                let future = Abortable::new(future, registration);
                Self::Future(Box::pin(async move { future.await.ok().flatten() }))
            }
            Self::Batch(tasks) => Self::Batch(tasks.into_iter().map(|t| t.wrap(handles)).collect()),
            Self::Chain(a, b) => Self::Chain(Box::new(a.wrap(handles)), Box::new(b.wrap(handles))),
            other => other,
        }
    }
}

/// Puts the keyboard in the named field.
pub fn focus<T>(name: impl Into<WidgetName>) -> Task<T> {
    Task::Effect(Effect::Focus(name.into()))
}

/// Moves the keyboard to the next field.
pub fn focus_next<T>() -> Task<T> {
    Task::Effect(Effect::FocusNext)
}

/// Moves the keyboard to the previous field.
pub fn focus_previous<T>() -> Task<T> {
    Task::Effect(Effect::FocusPrevious)
}

/// Scrolls the named scrollable by `y` pixels.
pub fn scroll_by<T>(id: impl Into<WidgetName>, y: f32) -> Task<T> {
    Task::Effect(Effect::ScrollBy { id: id.into(), y })
}

/// Scrolls the named scrollable to its start.
pub fn scroll_to_start<T>(id: impl Into<WidgetName>) -> Task<T> {
    Task::Effect(Effect::ScrollToStart(id.into()))
}

/// Scrolls the named scrollable to its end.
pub fn scroll_to_end<T>(id: impl Into<WidgetName>) -> Task<T> {
    Task::Effect(Effect::ScrollToEnd(id.into()))
}

/// Puts `text` on the clipboard.
pub fn write_clipboard<T>(text: impl Into<String>) -> Task<T> {
    Task::Effect(Effect::WriteClipboard(text.into()))
}

/// Closes the window `id`.
pub fn close_window<T>(id: window::Id) -> Task<T> {
    Task::Effect(Effect::CloseWindow(id))
}

/// Raises the window `id` and gives it the keyboard.
pub fn focus_window<T>(id: window::Id) -> Task<T> {
    Task::Effect(Effect::FocusWindow(id))
}

/// Ends the launcher's process.
pub fn exit<T>() -> Task<T> {
    Task::Effect(Effect::Exit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T>(future: BoxFuture<T>) -> Option<T> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn only_future<T>(task: Task<T>) -> BoxFuture<T> {
        match task {
            Task::Future(future) => future,
            other => panic!("expected a future, got {other:?}"),
        }
    }

    #[test]
    fn an_aborted_task_delivers_nothing_and_an_unaborted_one_delivers() {
        let (task, handle) = Task::perform(async { 1 }, |n| n).abortable();
        handle.abort();
        assert_eq!(run(only_future(task)), None);

        let (task, _handle) = Task::perform(async { 1 }, |n| n + 1).abortable();
        assert_eq!(run(only_future(task)), Some(2));
    }

    #[test]
    fn a_handle_that_aborts_on_drop_stops_its_task_when_replaced() {
        let (task, handle) = Task::perform(async { 1 }, |n| n).abortable();
        drop(handle.abort_on_drop());
        assert_eq!(run(only_future(task)), None);
    }

    #[test]
    fn a_discarded_task_still_runs_and_delivers_nothing() {
        let (sent, received) = std::sync::mpsc::channel();
        let task: Task<()> = Task::future(async move { sent.send(()).unwrap() }).discard();
        assert_eq!(run(only_future(task)), None);
        assert_eq!(received.try_recv(), Ok(()));
    }
}
