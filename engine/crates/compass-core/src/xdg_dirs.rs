//! The handful of XDG base-directory lookups the core needs.
//!
//! Everything here reads process environment variables. Nothing else in this crate does, so a
//! test that avoids these functions cannot accidentally touch the invoking user's home directory.

use std::path::{Path, PathBuf};

/// Which desktop the session is, for `OnlyShowIn`/`NotShowIn` among others: `compass-xdg` owns
/// the rule, and this is the same function rather than a second copy of it (#457).
pub use compass_xdg::xdg_dirs::{DEFAULT_DATA_DIRS, current_desktops, desktops_from};

/// The application directories, in precedence order.
///
/// DELEGATES rather than reimplementing, and that is the fix for a class of bug rather than a
/// style preference. This function used to be a character-for-character copy of
/// [`compass_xdg::application_dirs`], with `compass-xdg` owning the matching `icon_dirs`. So the
/// applications the launcher indexes and the icons it draws for them were resolved by two
/// separate copies of the same logic, and #95 -- a Flatpak sandbox exposing host data under
/// paths neither copy knew about -- had to be fixed in both or the launcher would have found
/// applications and then drawn none of their icons.
#[must_use]
pub fn application_dirs() -> Vec<PathBuf> {
    compass_xdg::application_dirs()
}

/// The extra data roots a Flatpak sandbox needs, with its inputs supplied explicitly.
///
/// Re-exported rather than having `compass` depend on `compass-xdg` directly: `compass-core` is
/// already the seam that crate sits behind, and `compass doctor` needs this to report the
/// directories the index really searches.
#[must_use]
pub fn sandbox_data_roots_for(in_flatpak: bool, home: Option<&Path>) -> Vec<PathBuf> {
    compass_xdg::sandbox_data_roots_for(in_flatpak, home)
}

/// `$XDG_DATA_HOME`, falling back to `~/.local/share`.
#[must_use]
pub fn data_home() -> Option<PathBuf> {
    compass_xdg::data_home()
}

/// `$XDG_STATE_HOME/compass`, falling back to `~/.local/state/compass`: the
/// C++'s `Omnicast::stateDir()`, where the log, the view memory and the
/// onboarding record live.
#[must_use]
pub fn state_dir() -> Option<PathBuf> {
    Some(compass_xdg::brand::state_home()?.join("compass"))
}

/// The engine's log file's name, in [`state_dir`].
pub const LOG_FILE_NAME: &str = "compass.log";

/// `$XDG_STATE_HOME/compass/compass.log`: the file the engine logs to
/// (`compass::logs`) and Show Log File shows.
#[must_use]
pub fn log_file() -> Option<PathBuf> {
    Some(state_dir()?.join(LOG_FILE_NAME))
}

/// The home directory, or nothing when even the fallback cannot say.
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    compass_xdg::home_dir()
}

/// `$XDG_CONFIG_HOME`, falling back to `~/.config`.
#[must_use]
pub fn config_home() -> Option<PathBuf> {
    compass_xdg::config_home()
}

/// `$XDG_CACHE_HOME`, falling back to `~/.cache`.
#[must_use]
pub fn cache_home() -> Option<PathBuf> {
    compass_xdg::cache_home()
}

/// `$XDG_DATA_DIRS`, falling back to [`DEFAULT_DATA_DIRS`].
#[must_use]
pub fn data_dirs() -> Vec<PathBuf> {
    compass_xdg::data_dirs()
}

/// The directories in `$PATH`.
#[must_use]
pub fn exec_search_path() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default()
}
