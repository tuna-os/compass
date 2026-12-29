//! Starting the launcher on a renderer this machine can run.
//!
//! [`compass_ui::renderer`] decides; this carries it out. Iced takes its
//! renderer from the environment only, and changing this process's own
//! environment is `unsafe`, which the workspace forbids. So the launcher
//! replaces itself with the same command line plus the one variable. It stays
//! the same process, so `compass start` still has its child.
//!
//! Asking loads the graphics driver, so `compass start` asks once and tells
//! every child the answer ([`crate::supervise`]); only a launcher run without
//! it asks, and restarts, for itself.

use std::ffi::OsString;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};
use compass_platform_linux::RENDERER_FALLBACK_ENV;
use compass_ui::renderer::{self, Fallback};

/// The fallback this process still has to switch to. `probe` is not called when
/// `start` has `probed` already, and put its answer in this environment.
pub fn needed(probed: bool, probe: impl FnOnce() -> Option<Fallback>) -> Option<Fallback> {
    if probed { None } else { probe() }
}

/// Puts `fallback` in the environment `command` starts with.
pub fn select(command: &mut Command, fallback: Fallback) {
    let (name, value) = fallback.env();
    command.env(name, value).env(RENDERER_FALLBACK_ENV, name);
}

/// Returns when the renderer Iced would pick is usable or the person's own
/// choice, and otherwise restarts this process on one that is. Call it before
/// the process holds anything a restart would lose.
///
/// # Errors
///
/// When the restart fails.
pub fn ensure_usable(probed: bool) -> Result<()> {
    let Some(fallback) = needed(probed, renderer::fallback) else {
        return Ok(());
    };
    let (name, value) = fallback.env();
    tracing::warn!(
        renderer = value,
        "the graphics driver cannot run the launcher's shaders; switching renderer. Set {name} to \
         choose one yourself"
    );
    let exe = std::env::current_exe().context("finding the compass executable")?;
    let error = restart(&exe, std::env::args_os().skip(1), fallback).exec();
    Err(error).with_context(|| format!("restarting the launcher with {name}={value}"))
}

/// The same command line, on `fallback`.
fn restart(exe: &Path, args: impl Iterator<Item = OsString>, fallback: Fallback) -> Command {
    let mut command = Command::new(exe);
    command.args(args);
    select(&mut command, fallback);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Otherwise applications would inherit a renderer the person never chose.
    #[test]
    fn every_fallback_is_one_the_app_launcher_takes_back_out() {
        for fallback in [Fallback::Gl, Fallback::TinySkia] {
            assert!(compass_platform_linux::RENDERER_FALLBACKS.contains(&fallback.env()));
        }
    }

    #[test]
    fn the_restart_keeps_the_command_line_and_adds_the_renderer() {
        for (fallback, name, value) in [
            (Fallback::Gl, "WGPU_BACKEND", "gl"),
            (Fallback::TinySkia, "ICED_BACKEND", "tiny-skia"),
        ] {
            let args = ["--socket", "/run/c.sock", "launcher-child", "--hidden"];
            let command = restart(
                Path::new("/bin/compass"),
                args.iter().map(OsString::from),
                fallback,
            );
            assert_eq!(command.get_program(), "/bin/compass");
            assert!(command.get_args().eq(args));
            let env: Vec<_> = command.get_envs().collect();
            assert!(env.contains(&(name.as_ref(), Some(value.as_ref()))));
            assert!(env.contains(&(RENDERER_FALLBACK_ENV.as_ref(), Some(name.as_ref()))));
        }
    }
}
