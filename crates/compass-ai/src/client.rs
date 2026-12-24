//! The OpenAI-compatible client: the model list and streamed chat.

use std::io::{self, Read as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ureq::Agent;
use ureq::unversioned::transport::DefaultConnector;

use crate::endpoint::Endpoint;
use crate::locality::{self, GuardedResolver, Reach};
use crate::openai::{ChatRequest, ModelInfo, is_raycast_model_id, parse_models};
use crate::{AiError, sse};

/// Set to stop a [`Client::chat`] at its next read.
pub type CancelFlag = Arc<AtomicBool>;

/// How long connecting may take. The server is on this computer, so a
/// connection that takes longer is not going to come.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the model list may take.
const MODELS_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the first byte of a chat answer may take: a server that loads
/// the model on demand (Ollama, Lemonade) can take minutes on a cold start.
const FIRST_BYTE_TIMEOUT: Duration = Duration::from_secs(300);
/// The size of one read of a streamed body.
const READ_SIZE: usize = 8 * 1024;
/// How much of an error body is kept.
const ERROR_BODY_LIMIT: u64 = 16 * 1024;

/// A client for one endpoint, with the locality guard on every connection.
#[derive(Debug, Clone)]
pub struct Client {
    endpoint: Endpoint,
    agent: Agent,
}

impl Client {
    /// A client for `endpoint`, checked against `reach` first
    /// ([`locality::precheck`], which resolves a host name and so blocks).
    ///
    /// # Errors
    ///
    /// [`AiError::NotLocal`] when the endpoint is not on this computer and
    /// `reach` does not allow that.
    pub fn new(endpoint: Endpoint, reach: Reach) -> Result<Self, AiError> {
        locality::precheck(&endpoint, reach)?;
        let agent = agent(&endpoint, reach);
        Ok(Self { endpoint, agent })
    }

    /// The endpoint this talks to.
    #[must_use]
    pub const fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// `GET /v1/models`.
    ///
    /// # Errors
    ///
    /// [`AiError`] when the server cannot be reached or answers badly.
    pub fn models(&self) -> Result<Vec<ModelInfo>, AiError> {
        let response = self
            .agent
            .get(self.endpoint.url("models"))
            .config()
            .timeout_global(Some(MODELS_TIMEOUT))
            .build()
            .call()
            .map_err(transport)?;
        let mut response = check_status(response)?;
        let body = response.body_mut().read_to_string().map_err(transport)?;
        parse_models(&body)
    }

    /// The model to use: `requested` unless it is empty or one of Raycast's
    /// cloud ids, else `default`, else the first the server lists.
    ///
    /// # Errors
    ///
    /// [`AiError::NoModel`] when nothing names a model and the server lists
    /// none; the model list's errors when it has to be asked.
    pub fn pick_model(
        &self,
        requested: Option<&str>,
        default: Option<&str>,
    ) -> Result<String, AiError> {
        if let Some(model) = choose_model(requested, default) {
            return Ok(model.to_owned());
        }
        self.models()?
            .into_iter()
            .next()
            .map(|model| model.id)
            .ok_or(AiError::NoModel)
    }

    /// `POST /v1/chat/completions`, streamed: calls `on_delta` with each
    /// piece of text as it arrives and returns the whole answer.
    ///
    /// `cancel` is checked before every read; once set, this returns
    /// [`AiError::Cancelled`] and drops the connection, which is how a
    /// server learns to stop generating.
    ///
    /// # Errors
    ///
    /// [`AiError`] when the server cannot be reached, answers with an error,
    /// or the request is cancelled.
    pub fn chat(
        &self,
        request: &ChatRequest,
        cancel: &AtomicBool,
        mut on_delta: impl FnMut(&str),
    ) -> Result<String, AiError> {
        let body = serde_json::to_string(request)
            .map_err(|err| AiError::Protocol(format!("the request: {err}")))?;
        let response = self
            .agent
            .post(self.endpoint.url("chat/completions"))
            .header("Content-Type", "application/json")
            .header("Accept", "text/event-stream")
            .send(body)
            .map_err(transport)?;
        let response = check_status(response)?;
        let mut reader = response.into_body().into_reader();
        let reads = std::iter::from_fn(move || {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let mut buffer = vec![0; READ_SIZE];
            match reader.read(&mut buffer) {
                Ok(0) => None,
                Ok(read) => {
                    buffer.truncate(read);
                    Some(Ok(buffer))
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => Some(Ok(Vec::new())),
                Err(err) => Some(Err(err)),
            }
        });
        let mut answer = String::new();
        for delta in sse::deltas(reads) {
            let delta = delta?;
            on_delta(&delta);
            answer.push_str(&delta);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(AiError::Cancelled);
        }
        Ok(answer)
    }
}

/// The model a request names, without asking the server: see
/// [`Client::pick_model`].
#[must_use]
pub fn choose_model<'a>(requested: Option<&'a str>, default: Option<&'a str>) -> Option<&'a str> {
    let usable = |id: &&str| !id.trim().is_empty();
    requested
        .filter(usable)
        .filter(|id| !is_raycast_model_id(id))
        .or_else(|| default.filter(usable))
}

fn agent(endpoint: &Endpoint, reach: Reach) -> Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let config = Agent::config_builder()
        // A proxy or a redirect would carry the query somewhere the guard
        // never saw; neither is followed.
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent("Compass")
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_recv_response(Some(FIRST_BYTE_TIMEOUT))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build();
    match endpoint {
        Endpoint::Http { .. } => {
            Agent::with_parts(config, DefaultConnector::new(), GuardedResolver::new(reach))
        }
        #[cfg(unix)]
        Endpoint::Unix { path } => Agent::with_parts(
            config,
            crate::unix::UnixConnector::new(path.clone()),
            crate::unix::NoResolver,
        ),
        #[cfg(not(unix))]
        Endpoint::Unix { .. } => {
            Agent::with_parts(config, DefaultConnector::new(), GuardedResolver::new(reach))
        }
    }
}

fn transport(err: ureq::Error) -> AiError {
    AiError::Transport(err.to_string())
}

/// The response, or [`AiError::Status`] with what the server said.
fn check_status(
    mut response: ureq::http::Response<ureq::Body>,
) -> Result<ureq::http::Response<ureq::Body>, AiError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let text = response
        .body_mut()
        .with_config()
        .limit(ERROR_BODY_LIMIT)
        .read_to_string()
        .unwrap_or_default();
    let message = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|value| {
            let error = value.get("error")?;
            Some(
                error
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .map_or_else(|| error.to_string(), ToOwned::to_owned),
            )
        })
        .or_else(|| (!text.trim().is_empty()).then(|| text.trim().to_owned()))
        .unwrap_or_else(|| status.canonical_reason().unwrap_or("error").to_owned());
    Err(AiError::Status {
        status: status.as_u16(),
        message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_raycast_cloud_model_falls_back_to_the_default() {
        assert_eq!(
            choose_model(Some("openai-gpt-4o-mini"), Some("qwen3:8b")),
            Some("qwen3:8b")
        );
        assert_eq!(
            choose_model(Some("gemma3"), Some("qwen3:8b")),
            Some("gemma3")
        );
        assert_eq!(choose_model(Some(" "), None), None);
        assert_eq!(choose_model(None, Some("")), None);
    }
}
