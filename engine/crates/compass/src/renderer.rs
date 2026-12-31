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
//! it asks, and restarts, for itself. `start` lives as long as the session and
//! draws nothing, so it does not load the driver into its own process: it asks
//! a short-lived `compass renderer-probe` ([`ask`]). That also keeps a driver
//! that crashes or hangs from taking `start` with it.

use std::ffi::OsString;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result};
use compass_platform_linux::RENDERER_FALLBACK_ENV;
use compass_ui::renderer::{self, Fallback};

/// How long `start` waits for [`ask`] before it leaves the question to the
/// child. A cold driver load has been seen to take over 8 seconds in a VM
/// (ADR-0015).
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// The line `renderer-probe` prints for `fallback`.
pub const fn answer(fallback: Option<Fallback>) -> &'static str {
    match fallback {
        None => "none",
        Some(Fallback::Gl) => "gl",
        Some(Fallback::TinySkia) => "tiny-skia",
    }
}

/// What a `renderer-probe` that ended with `success` and printed `stdout` said,
/// or `None` when it failed or its last line is not an [`answer`].
fn read_answer(success: bool, stdout: &[u8]) -> Option<Option<Fallback>> {
    if !success {
        return None;
    }
    let last = std::str::from_utf8(stdout).ok()?.lines().next_back()?;
    [None, Some(Fallback::Gl), Some(Fallback::TinySkia)]
        .into_iter()
        .find(|fallback| answer(*fallback) == last)
}

/// The command that runs the probe in a process of its own.
pub fn probe_command(exe: &Path, verbose: u8) -> Command {
    let mut command = Command::new(exe);
    command
        .args(std::iter::repeat_n("-v", usize::from(verbose)))
        .arg("renderer-probe")
        .stdin(Stdio::null());
    command
}

/// Runs `probe` and reads its answer. `None` when it could not be run, failed,
/// said something else or took longer than `within`, after which it is killed.
/// Its log goes to this process's stderr.
pub fn ask(mut probe: Command, within: Duration) -> Option<Option<Fallback>> {
    probe.stdout(Stdio::piped());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    let answered = runtime.block_on(async {
        let child = tokio::process::Command::from(probe)
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        let output = tokio::time::timeout(within, child.wait_with_output())
            .await
            .ok()?
            .ok()?;
        read_answer(output.status.success(), &output.stdout)
    });
    if answered.is_none() {
        tracing::warn!("the renderer probe gave no answer; the launcher will ask for itself");
    }
    answered
}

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

    /// Property: what `renderer-probe` prints is read back as the same answer.
    #[test]
    fn every_answer_the_probe_prints_is_read_back() {
        for fallback in [None, Some(Fallback::Gl), Some(Fallback::TinySkia)] {
            let printed = format!("{}\n", answer(fallback));
            assert_eq!(read_answer(true, printed.as_bytes()), Some(fallback));
            // A driver that prints on stdout does so before the answer.
            let noisy = format!("driver says hello\n{printed}");
            assert_eq!(read_answer(true, noisy.as_bytes()), Some(fallback));
        }
    }

    /// Property: a probe that failed or was not understood counts as not asked.
    #[test]
    fn a_failed_or_garbled_probe_is_no_answer() {
        for fallback in [None, Some(Fallback::Gl), Some(Fallback::TinySkia)] {
            assert_eq!(read_answer(false, answer(fallback).as_bytes()), None);
        }
        for printed in [
            &b""[..],
            b"\n",
            b"g",
            b"GL",
            b"gl tiny-skia",
            b"gl\nsegfault",
            b"\xff\xfe",
        ] {
            assert_eq!(read_answer(true, printed), None, "{printed:?}");
        }
    }

    #[test]
    fn the_probe_is_this_executables_renderer_probe_command() {
        use clap::Parser as _;

        let command = probe_command(Path::new("/bin/compass"), 2);
        assert_eq!(command.get_program(), "/bin/compass");
        let args = std::iter::once(command.get_program()).chain(command.get_args());
        let cli = crate::Cli::try_parse_from(args).expect("the probe's command line");
        assert_eq!(cli.command, crate::Command::RendererProbe);
        assert_eq!(cli.verbose, 2);
    }

    #[test]
    fn a_probe_process_is_read_only_when_it_ends_well_and_in_time() {
        let shell = |script: &str| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            command
        };
        let soon = Duration::from_secs(10);
        assert_eq!(ask(shell("echo gl"), soon), Some(Some(Fallback::Gl)));
        assert_eq!(ask(shell("echo gl; exit 1"), soon), None);
        assert_eq!(ask(shell("echo gl; kill -SEGV $$"), soon), None);
        let started = std::time::Instant::now();
        assert_eq!(
            ask(shell("echo gl; exec sleep 30"), Duration::from_millis(100)),
            None
        );
        assert!(started.elapsed() < soon, "a hung probe was waited for");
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
