//! Which browser this host serves, decided once from how it was spawned.
//!
//! The engine keys each browser's tabs by this id, replaces them on every
//! report and drops them on an empty one, so two live hosts must never share
//! an id. What the browser says at spawn is not enough for that: Chrome and
//! Chromium run the same extension and pass the same origin. Each browser
//! spawns its own host, so a random part per process settles it. A process id
//! would not, because sandboxed hosts each count from their own pid namespace.

use std::ffi::OsString;
use std::fmt;

use thiserror::Error;
use uuid::Uuid;

use crate::manifest::{specific_extension, specific_origin};

/// Why the spawn arguments do not name a browser.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IdentityError {
    /// Neither browser's calling convention matches.
    #[error("expected a chrome-extension:// origin, or a manifest path and an add-on id")]
    NotSpawnedByABrowser,
    /// The caller's origin or add-on id does not name one extension.
    #[error("{0:?} does not name one extension")]
    UnspecificCaller(String),
}

/// The id of the browser on the other end of this host's pipes.
///
/// It reads `family:caller:random`, for example
/// `firefox:tabs@tunaos.org:3f0c…`. The family is there for display; only the
/// whole string is an identity.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BrowserId(String);

impl BrowserId {
    /// Decides the id from the arguments after the program name.
    ///
    /// Chromium passes the caller's origin first. Firefox passes the manifest's
    /// path and then the add-on's id. Either may append more, which is ignored.
    ///
    /// # Errors
    ///
    /// [`IdentityError`] when no browser spawned the host this way.
    pub fn from_spawn_args(args: &[OsString]) -> Result<Self, IdentityError> {
        let first = args
            .first()
            .ok_or(IdentityError::NotSpawnedByABrowser)?
            .to_string_lossy();
        if let Some(rest) = first.strip_prefix("chrome-extension://") {
            if !specific_origin(&first) {
                return Err(IdentityError::UnspecificCaller(first.into_owned()));
            }
            return Ok(Self::unique("chromium", rest.trim_end_matches('/')));
        }
        let add_on = args
            .get(1)
            .ok_or(IdentityError::NotSpawnedByABrowser)?
            .to_string_lossy();
        if !specific_extension(&add_on) {
            return Err(IdentityError::UnspecificCaller(add_on.into_owned()));
        }
        Ok(Self::unique("firefox", &add_on))
    }

    fn unique(family: &str, caller: &str) -> Self {
        Self(format!("{family}:{caller}:{}", Uuid::new_v4().simple()))
    }

    /// The id as it goes on the wire.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BrowserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(args: &[&str]) -> Result<BrowserId, IdentityError> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        BrowserId::from_spawn_args(&args)
    }

    #[test]
    fn each_browsers_calling_convention_names_its_family_and_caller() {
        let chromium = id(&["chrome-extension://abcdef/", "--parent-window=0"]).unwrap();
        assert!(chromium.as_str().starts_with("chromium:abcdef:"));
        let firefox = id(&["/etc/host.json", "tabs@tunaos.org"]).unwrap();
        assert!(firefox.as_str().starts_with("firefox:tabs@tunaos.org:"));
    }

    #[test]
    fn the_same_spawn_arguments_never_give_the_same_id_twice() {
        let args = ["chrome-extension://abcdef/"];
        assert_ne!(id(&args).unwrap(), id(&args).unwrap());
    }

    #[test]
    fn arguments_that_name_no_single_extension_are_refused() {
        for args in [&[][..], &["/etc/host.json"][..]] {
            assert_eq!(id(args), Err(IdentityError::NotSpawnedByABrowser));
        }
        for args in [
            &["chrome-extension://*/"][..],
            &["chrome-extension:///", "tabs@tunaos.org"][..],
            &["/etc/host.json", ""][..],
            &["/etc/host.json", "*"][..],
        ] {
            assert!(matches!(id(args), Err(IdentityError::UnspecificCaller(_))));
        }
    }
}
