//! Finding and starting host programs on Linux.
//!
//! Inside a Flatpak the sandbox `PATH` is `/app/bin:/usr/bin`, so an agent CLI
//! installed in `~/.local/bin` is neither detected nor startable directly.
//! [`LinuxHostPrograms`] goes through `flatpak-spawn --host` there, reusing the
//! same host boundary as [`super::host_command`].

use compass_platform::{HostCommandSpec, HostPrograms};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

/// Linux implementation of [`HostPrograms`].
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxHostPrograms;

/// A bare command name is safe to hand to `sh -c 'command -v -- "$1"' sh`.
fn is_bare_program(program: &str) -> bool {
    !program.is_empty()
        && program
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'+'))
}

impl HostPrograms for LinuxHostPrograms {
    fn has_program(&self, program: &str) -> bool {
        if !is_bare_program(program) {
            return false;
        }
        if crate::launch::is_flatpak() {
            std::process::Command::new("flatpak-spawn")
                .args(["--host", "sh", "-c", "command -v -- \"$1\"", "sh", program])
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false)
        } else {
            compass_platform::NullHostPrograms.has_program(program)
        }
    }

    fn command(
        &self,
        program: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        cwd: &Path,
    ) -> HostCommandSpec {
        if crate::launch::is_flatpak() {
            let mut flatpak_args = vec![OsString::from("--host")];
            for (key, value) in env {
                flatpak_args.push(format!("--env={key}={value}").into());
            }
            flatpak_args.push(format!("--directory={}", cwd.display()).into());
            flatpak_args.push("--".into());
            flatpak_args.push(program.into());
            flatpak_args.extend(args.iter().map(OsString::from));
            HostCommandSpec {
                program: "flatpak-spawn".into(),
                args: flatpak_args,
                env: BTreeMap::new(),
            }
        } else {
            HostCommandSpec {
                program: program.into(),
                args: args.iter().map(OsString::from).collect(),
                env: env.clone(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LinuxHostPrograms, is_bare_program};
    use compass_platform::HostPrograms;
    use std::collections::BTreeMap;
    use std::path::Path;

    #[test]
    fn bare_program_names_are_validated() {
        assert!(is_bare_program("opencode"));
        assert!(is_bare_program("claude-agent-acp"));
        assert!(!is_bare_program(""));
        assert!(!is_bare_program("/bin/sh"));
        assert!(!is_bare_program("sh -c id"));
        assert!(!is_bare_program("$(id)"));
    }

    #[test]
    fn unavailable_programs_are_not_found_on_the_host() {
        let host = LinuxHostPrograms;
        assert!(!host.has_program("compass-no-such-agent-on-path"));
        assert!(!host.has_program("sh -c id"));
    }

    #[test]
    fn command_carries_env_and_cwd() {
        let host = LinuxHostPrograms;
        let env = BTreeMap::from([("OPENCODE_CONFIG_CONTENT".to_owned(), "{}".to_owned())]);
        let spec = host.command(
            "opencode",
            &["acp".to_owned()],
            &env,
            Path::new("/home/user/.local/state/compass/ai/session"),
        );
        let argv: Vec<String> = std::iter::once(spec.program.to_string_lossy().into_owned())
            .chain(
                spec.args
                    .iter()
                    .map(|arg| arg.to_string_lossy().into_owned()),
            )
            .collect();
        let has_env = if crate::launch::is_flatpak() {
            argv.contains(&"--env=OPENCODE_CONFIG_CONTENT={}".to_owned())
        } else {
            spec.env
                .get("OPENCODE_CONFIG_CONTENT")
                .is_some_and(|v| v == "{}")
        };
        assert!(has_env, "{argv:?}");
        if crate::launch::is_flatpak() {
            assert!(
                argv.contains(&"--directory=/home/user/.local/state/compass/ai/session".to_owned()),
                "{argv:?}"
            );
        }
        assert!(argv.contains(&"opencode".to_owned()), "{argv:?}");
        assert!(argv.contains(&"acp".to_owned()), "{argv:?}");
    }
}
