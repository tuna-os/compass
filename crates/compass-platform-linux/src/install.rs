//! Installing applications on Linux.
//!
//! The install runs on the host, where the application will run. Building that
//! command uses [`host_command`](super::host_command), the one place that
//! decides between `flatpak-spawn --host` and a direct spawn. Nothing here
//! runs it: the caller asks for confirmation first.

use compass_platform::{AppInstaller, InstallError, InstallPlan};

/// Installs applications with the host's Flatpak command.
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxInstaller;

impl AppInstaller for LinuxInstaller {
    fn install_plan(&self, app_id: &str) -> Result<InstallPlan, InstallError> {
        validate_app_id(app_id)?;
        let mut command = super::host_command("flatpak");
        command.args(["install", "--noninteractive", app_id]);
        Ok(InstallPlan {
            program: command.get_program().into(),
            args: command.get_args().map(Into::into).collect(),
        })
    }
}

/// A Flatpak id is reverse-DNS: non-empty segments that start with a letter.
/// Rejecting other input here keeps an app id from becoming a command option.
fn validate_app_id(app_id: &str) -> Result<(), InstallError> {
    let valid = !app_id.is_empty()
        && app_id.len() <= 255
        && app_id.contains('.')
        && app_id.split('.').all(|segment| {
            !segment.is_empty()
                && segment
                    .as_bytes()
                    .first()
                    .is_some_and(|byte| byte.is_ascii_alphabetic())
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        });

    if valid {
        Ok(())
    } else {
        Err(InstallError::InvalidAppId(app_id.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::{AppInstaller, InstallError, InstallPlan, LinuxInstaller};

    fn strings(plan: &InstallPlan) -> Vec<&str> {
        std::iter::once(plan.program.to_str().unwrap())
            .chain(plan.args.iter().map(|arg| arg.to_str().unwrap()))
            .collect()
    }

    #[test]
    fn plan_installs_the_app_on_the_host() {
        let plan = LinuxInstaller.install_plan("org.gnome.Reader").unwrap();
        let argv = strings(&plan);
        if std::path::Path::new("/.flatpak-info").exists() {
            assert_eq!(
                argv,
                [
                    "flatpak-spawn",
                    "--host",
                    "flatpak",
                    "install",
                    "--noninteractive",
                    "org.gnome.Reader"
                ]
            );
        } else {
            assert_eq!(
                argv,
                ["flatpak", "install", "--noninteractive", "org.gnome.Reader"]
            );
        }
        assert_eq!(plan.command().get_program(), plan.program);
    }

    #[test]
    fn rejects_ids_that_are_not_one_app() {
        for id in [
            "",
            "org..Reader",
            "-org.Reader",
            "org.gnome.Reader install",
            "org.gnome.Reader;rm",
            "org.gnome.Reader\nrm",
            "snap-name",
            &"a".repeat(256),
        ] {
            let error = LinuxInstaller.install_plan(id).unwrap_err();
            assert!(matches!(error, InstallError::InvalidAppId(_)), "{id:?}");
        }
    }

    #[test]
    fn satisfies_the_platform_interface() {
        let installer: std::sync::Arc<dyn AppInstaller> = std::sync::Arc::new(LinuxInstaller);
        assert!(installer.install_plan("org.gnome.Reader").is_ok());
    }
}
