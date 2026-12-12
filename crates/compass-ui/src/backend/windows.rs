//! Window switching and workspace management types for [`super::WindowBackend`].

use super::BackendFuture;

/// One open window, as the switcher draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowRow {
    /// Handle for activate and close.
    pub id: u32,
    /// The window's title.
    pub title: String,
    /// The application's name when recognised, else its `WM_CLASS`.
    pub app: String,
    /// Its `WM_CLASS`, searched at a low weight.
    pub wm_class: String,
    /// The owning process, so the launcher can leave out its own window.
    pub pid: Option<u32>,
    /// Whether it can be closed.
    pub can_close: bool,
    /// Whether the engine recognised its application, which is what Quit
    /// and Force Quit act on.
    pub app_known: bool,
}

/// Whether an application is running, as its root row's panel asks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppRuntimeInfo {
    /// It has a window.
    pub running: bool,
    /// One of its windows has focus.
    pub frontmost: bool,
    /// Its windows, the first the one Focus Window raises.
    pub windows: Vec<WindowRow>,
}

/// Window switching, which only the engine can do (through the Shell
/// extension).
pub trait WindowBackend: std::fmt::Debug + Send + Sync {
    /// The open windows, the one worth switching to first.
    fn list_windows(&self) -> BackendFuture<'_, Vec<WindowRow>>;

    /// Focus and raise a window.
    fn activate_window(&self, id: u32) -> BackendFuture<'_, ()>;

    /// Ask a window to close.
    fn close_window(&self, id: u32) -> BackendFuture<'_, ()>;

    /// Whether the application with this desktop id is running.
    fn app_runtime(&self, id: String) -> BackendFuture<'_, AppRuntimeInfo> {
        let _ = id;
        Box::pin(async { Err("Quitting applications needs the engine".to_owned()) })
    }

    /// Quit (or with `force`, Force Quit) the application with this
    /// desktop id.
    fn quit_app(&self, id: String, force: bool) -> BackendFuture<'_, ()> {
        let _ = (id, force);
        Box::pin(async { Err("Quitting applications needs the engine".to_owned()) })
    }

    /// Quit (or Force Quit) the application a window belongs to.
    fn quit_window_app(&self, window: u32, force: bool) -> BackendFuture<'_, ()> {
        let _ = (window, force);
        Box::pin(async { Err("Quitting applications needs the engine".to_owned()) })
    }

    /// What the compositor's window manager can do, which decides the
    /// window-management commands root search offers.
    fn window_manager_capabilities(
        &self,
    ) -> BackendFuture<'_, compass_core::window_switcher::Capabilities> {
        Box::pin(async { Err(WORKSPACES_NEED_ENGINE.to_owned()) })
    }

    /// The workspaces, for Switch Workspaces.
    fn list_workspaces(&self) -> BackendFuture<'_, Vec<WorkspaceRow>> {
        Box::pin(async { Err(WORKSPACES_NEED_ENGINE.to_owned()) })
    }

    /// Switch to a workspace, by its id.
    fn focus_workspace(&self, id: String) -> BackendFuture<'_, ()> {
        let _ = id;
        Box::pin(async { Err(WORKSPACES_NEED_ENGINE.to_owned()) })
    }

    /// Toggle fullscreen or floating on the window the person was in, or
    /// the overview. An error is the sentence to show.
    fn toggle_window_state(&self, toggle: WindowToggle) -> BackendFuture<'_, ()> {
        let _ = toggle;
        Box::pin(async { Err(WORKSPACES_NEED_ENGINE.to_owned()) })
    }
}

/// What a window-management request says without an engine.
pub const WORKSPACES_NEED_ENGINE: &str =
    "Window management needs the Compass engine, and this window is running without one";

/// What a window-management toggle acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowToggle {
    /// The window in and out of fullscreen.
    Fullscreen,
    /// The window between floating and tiled.
    Floating,
    /// The compositor's overview.
    Overview,
}

/// One workspace, as Switch Workspaces draws it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceRow {
    /// The compositor's id, to switch to it.
    pub id: String,
    /// What it is called.
    pub name: String,
    /// The monitor it is on.
    pub monitor: Option<String>,
    /// How many windows are on it.
    pub window_count: usize,
    /// The applications with a window on it, as (name, icon).
    pub apps: Vec<(String, Option<String>)>,
    /// Whether it is the active one.
    pub active: bool,
}
