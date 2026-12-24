//! Inspecting and starting programs on the host — the interface, not an
//! implementation.
//!
//! An ACP agent is installed by the person on their host, not inside the
//! Flatpak sandbox. This trait lets a display-free crate ask the platform
//! whether a program is available and build the command that starts it,
//! without depending on any Linux-specific mechanism. [`NullHostPrograms`]
//! is the direct-spawn implementation used by tests.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;

/// A host command as data, before anything is run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCommandSpec {
    /// Program to run.
    pub program: OsString,
    /// Arguments, in order.
    pub args: Vec<OsString>,
    /// Environment variables to give the program.
    pub env: BTreeMap<String, String>,
}

impl HostCommandSpec {
    /// Build the command the caller will spawn.
    #[must_use]
    pub fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(&self.program);
        command.args(&self.args).envs(&self.env);
        command
    }
}

/// Finding and spawning programs on the host.
pub trait HostPrograms: std::fmt::Debug + Send + Sync {
    /// Whether the bare program name is installed on the host.
    fn has_program(&self, program: &str) -> bool;

    /// Build the command that runs `program` with `args`, `env` and `cwd` on
    /// the host.
    ///
    /// `cwd` must be a directory the current user owns and no other user can
    /// write to: agent CLIs load project configuration from it and its
    /// ancestors.
    fn command(
        &self,
        program: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        cwd: &Path,
    ) -> HostCommandSpec;
}

/// Direct-spawn implementation for tests and non-sandboxed builds.
#[derive(Debug, Clone, Copy, Default)]
pub struct NullHostPrograms;

impl HostPrograms for NullHostPrograms {
    fn has_program(&self, program: &str) -> bool {
        let program = Path::new(program);
        if program.components().count() != 1 {
            return false;
        }
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .any(|dir| dir.join(program).is_file())
    }

    fn command(
        &self,
        program: &str,
        args: &[String],
        env: &BTreeMap<String, String>,
        _cwd: &Path,
    ) -> HostCommandSpec {
        HostCommandSpec {
            program: program.into(),
            args: args.iter().map(OsString::from).collect(),
            env: env.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HostPrograms, NullHostPrograms};
    use std::collections::BTreeMap;
    use std::path::Path;

    #[test]
    fn null_host_programs_checks_the_local_path() {
        let host = NullHostPrograms;
        assert!(!host.has_program("compass-no-such-agent-on-path"));
        assert!(!host.has_program("../bin/sh"));
    }

    #[test]
    fn null_host_programs_builds_a_direct_command() {
        let host = NullHostPrograms;
        let env = BTreeMap::from([("OPENCODE_CONFIG_CONTENT".to_owned(), "{}".to_owned())]);
        let spec = host.command("opencode", &["acp".to_owned()], &env, Path::new("/tmp/x"));
        assert_eq!(spec.program, "opencode");
        assert_eq!(spec.args, ["acp"]);
        assert_eq!(spec.env, env);
        assert_eq!(spec.command().get_program(), "opencode");
    }
}
