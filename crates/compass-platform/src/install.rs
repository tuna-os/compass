//! Installing a desktop application — the interface, not an implementation.
//!
//! An AI suggestion names an application to install. Building the native
//! install command belongs to the platform; running it after a confirmation
//! belongs to the caller. [`NullInstaller`] is the second implementation that
//! keeps the trait honest and lets a test check a caller's request without
//! installing anything.

use std::ffi::OsString;

/// A native install command as data, before anything is run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    /// Program to run.
    pub program: OsString,
    /// Arguments, in order.
    pub args: Vec<OsString>,
}

impl InstallPlan {
    /// Build the command the caller will spawn.
    #[must_use]
    pub fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(&self.program);
        command.args(&self.args);
        command
    }
}

/// Why an application could not be planned.
#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    /// The id is not a valid native application id.
    #[error("invalid application id: {0}")]
    InvalidAppId(String),
    /// This platform cannot install applications.
    #[error("application installation is not supported on this platform")]
    Unsupported,
}

/// Building the command that installs an application on this platform.
pub trait AppInstaller: std::fmt::Debug + Send + Sync {
    /// Build the install command for `app_id`.
    ///
    /// The caller must ask the person first. This trait only says what to run.
    fn install_plan(&self, app_id: &str) -> Result<InstallPlan, InstallError>;
}

/// An installer that installs nothing.
///
/// The second implementation that keeps [`AppInstaller`] an interface, and
/// what a test uses when it wants to check the request rather than the install.
#[derive(Debug, Clone, Copy, Default)]
pub struct NullInstaller;

impl AppInstaller for NullInstaller {
    fn install_plan(&self, _app_id: &str) -> Result<InstallPlan, InstallError> {
        Err(InstallError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::{AppInstaller, InstallError, NullInstaller};

    #[test]
    fn null_installer_refuses() {
        let installer: std::sync::Arc<dyn AppInstaller> = std::sync::Arc::new(NullInstaller);
        let error = installer.install_plan("org.gnome.Reader").unwrap_err();
        assert!(matches!(error, InstallError::Unsupported));
    }
}
