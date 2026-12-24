//! The person's AI settings, and what they add up to.
//!
//! `compass.json` stores them in its `ai` section (`compass_core::config`,
//! which owns the file and its schema); this is the shape the rest of the
//! engine hands this crate, so it does not depend on the config crate.

use crate::agent::Agent;
use crate::endpoint::Endpoint;
use crate::locality::Reach;
use crate::openai::ModelInfo;
use crate::{AiError, Client};

/// The wording of the remote opt-in, as the owner approved it on #483.
pub const REMOTE_WARNING: &str = "This sends your queries off this computer.";

/// The AI settings. [`Settings::default`] is off, with no endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// Whether AI features are on at all.
    pub enabled: bool,
    /// The endpoint, as written (`ai.endpoint`).
    pub endpoint: Option<String>,
    /// Whether a non-local endpoint may be used ([`REMOTE_WARNING`]).
    pub allow_remote: bool,
    /// The model used when a request names none.
    pub default_model: Option<String>,
    /// The coding agent AI features hand work to; none by default.
    pub default_agent: Option<Agent>,
}

impl Settings {
    /// How far queries may go.
    #[must_use]
    pub const fn reach(&self) -> Reach {
        if self.allow_remote {
            Reach::RemoteAllowed
        } else {
            Reach::LocalOnly
        }
    }

    /// Whether AI is on and has an endpoint: what `environment.canAccess(AI)`
    /// answers. Says nothing about whether the server is up.
    #[must_use]
    pub fn available(&self) -> bool {
        self.enabled && self.endpoint().is_some()
    }

    /// The endpoint text, `None` when unset or blank.
    #[must_use]
    pub fn endpoint(&self) -> Option<&str> {
        self.endpoint
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    /// The default model, `None` when unset or blank.
    #[must_use]
    pub fn default_model(&self) -> Option<&str> {
        self.default_model
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    }

    /// A client for the configured endpoint. Blocking: it may resolve a host
    /// name ([`crate::locality::precheck`]).
    ///
    /// # Errors
    ///
    /// [`AiError::Disabled`] while AI is off, [`AiError::NoEndpoint`],
    /// [`AiError::Endpoint`] or [`AiError::NotLocal`].
    pub fn client(&self) -> Result<Client, AiError> {
        if !self.enabled {
            return Err(AiError::Disabled);
        }
        let text = self.endpoint().ok_or(AiError::NoEndpoint)?;
        Client::new(Endpoint::parse(text)?, self.reach())
    }
}

/// Where the endpoint stands, for the AI Models command.
#[derive(Debug)]
pub enum Status {
    /// The endpoint answered with its models.
    Ready {
        /// The endpoint, as shown.
        endpoint: String,
        /// Its models, in the server's order.
        models: Vec<ModelInfo>,
    },
    /// AI is off, or the endpoint cannot be used or reached.
    Unavailable(AiError),
}

/// Asks the configured endpoint for its models. Blocking.
#[must_use]
pub fn probe(settings: &Settings) -> Status {
    let client = match settings.client() {
        Ok(client) => client,
        Err(err) => return Status::Unavailable(err),
    };
    match client.models() {
        Ok(models) => Status::Ready {
            endpoint: client.endpoint().display(),
            models,
        },
        Err(err) => Status::Unavailable(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_is_off_until_turned_on() {
        let settings = Settings::default();
        assert!(!settings.available());
        assert!(matches!(settings.client(), Err(AiError::Disabled)));
        let on = Settings {
            enabled: true,
            endpoint: Some("  ".into()),
            ..Settings::default()
        };
        assert!(!on.available());
        assert!(matches!(on.client(), Err(AiError::NoEndpoint)));
    }

    #[test]
    fn a_remote_endpoint_needs_the_opt_in() {
        let mut settings = Settings {
            enabled: true,
            endpoint: Some("http://198.51.100.4:11434".into()),
            ..Settings::default()
        };
        assert!(matches!(settings.client(), Err(AiError::NotLocal(_))));
        settings.allow_remote = true;
        assert!(settings.client().is_ok());
    }
}
