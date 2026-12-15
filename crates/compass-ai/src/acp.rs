//! One-turn ACP conversations.
//!
//! We open a connection per turn and deny every tool permission the agent
//! asks for. That keeps the child's authority with the agent's own CLI login
//! while Compass decides what, if anything, to do with the answer.

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    ContentBlock, InitializeRequest, LoadSessionRequest, NewSessionRequest, PromptRequest,
    RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    SessionNotification, SessionUpdate, TextContent,
};
use agent_client_protocol::{AcpAgent, Agent};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// An agent command that speaks ACP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// Command line used to start the ACP server.
    pub command: String,
}

impl Provider {
    /// The first provider: the user's own OpenCode login.
    #[must_use]
    pub fn opencode() -> Self {
        Self {
            command: "opencode acp".to_owned(),
        }
    }

    /// Build a provider from a command line.
    #[must_use]
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
        }
    }

    /// Known ACP agents installed on this machine.
    ///
    /// The list is deliberately small: these are the commands with a stable
    /// ACP mode. A custom command can still be entered in settings.
    #[must_use]
    pub fn detect_all() -> Vec<Self> {
        ["opencode acp", "claude-agent-acp", "codex-acp"]
            .into_iter()
            .map(Self::new)
            .filter(Self::is_available)
            .collect()
    }

    /// Name shown for this provider in the UI.
    #[must_use]
    pub fn name(&self) -> &str {
        self.command.split_whitespace().next().unwrap_or("agent")
    }

    /// Whether the program is on `PATH`.
    #[must_use]
    pub fn is_available(&self) -> bool {
        let program = self.command.split_whitespace().next().unwrap_or("");
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .any(|dir| dir.join(program).is_file())
    }
}

/// Why a turn failed.
#[derive(Debug, thiserror::Error)]
pub enum AcpError {
    /// The provider command is not usable.
    #[error("agent command: {0}")]
    Command(String),
    /// ACP negotiation or request failed.
    #[error("agent protocol: {0}")]
    Protocol(String),
    /// A turn took too long; the agent was abandoned.
    #[error("the agent did not answer in time")]
    Timeout,
}

/// A turn never takes longer than this before the UI shows an error.
pub const TURN_TIMEOUT: Duration = Duration::from_secs(60);

fn protocol_error(error: impl std::fmt::Display) -> agent_client_protocol::Error {
    agent_client_protocol::Error::new(
        agent_client_protocol::ErrorCode::INTERNAL_ERROR,
        error.to_string(),
    )
}

fn text_of(block: &ContentBlock) -> Option<&str> {
    match block {
        ContentBlock::Text(text) => Some(&text.text),
        _ => None,
    }
}

async fn new_session_on(
    connection: &agent_client_protocol::v1::ConnectionTo<Agent>,
    cwd: PathBuf,
) -> Result<String, agent_client_protocol::Error> {
    connection
        .send_request(NewSessionRequest::new(cwd))
        .block_task()
        .await
        .map(|response| response.session_id.to_string())
        .map_err(protocol_error)
}

/// Send `text` to the provider and collect the agent's answer.
///
/// Returns the answer and the ACP session id, if the agent gave one.
pub async fn run_turn(
    provider: &Provider,
    cwd: &Path,
    instructions: &str,
    text: &str,
    session_id: Option<&str>,
) -> Result<(String, Option<String>), AcpError> {
    let agent = AcpAgent::from_str(&provider.command)
        .map_err(|error| AcpError::Command(error.to_string()))?;

    let answer = Arc::new(Mutex::new(String::new()));
    let chunks = Arc::clone(&answer);

    let session = tokio::time::timeout(
        TURN_TIMEOUT,
        agent_client_protocol::Client
            .v1()
            .on_receive_notification(
                async move |notification: SessionNotification, _cx| {
                    if let SessionUpdate::AgentMessageChunk(chunk) = notification.update
                        && let (Some(text), Ok(mut answer)) =
                            (text_of(&chunk.content), chunks.lock())
                    {
                        answer.push_str(text);
                    }
                    Ok::<(), agent_client_protocol::Error>(())
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .on_receive_request(
                async move |_request: RequestPermissionRequest, responder, _connection| {
                    responder.respond(RequestPermissionResponse::new(
                        RequestPermissionOutcome::Cancelled,
                    ))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_with(
                agent,
                |connection: agent_client_protocol::v1::ConnectionTo<Agent>| async move {
                    connection
                        .send_request(InitializeRequest::new(ProtocolVersion::V1))
                        .block_task()
                        .await
                        .map_err(protocol_error)?;

                    let prompt = format!("{instructions}\n\nUser request: {text}");
                    let cwd = cwd.to_path_buf();
                    let session_id = match session_id {
                        Some(id) if !id.is_empty() => {
                            match connection
                                .send_request(LoadSessionRequest::new(id.to_owned(), cwd.clone()))
                                .block_task()
                                .await
                            {
                                Ok(_) => id.to_owned(),
                                Err(_) => new_session_on(&connection, cwd).await?,
                            }
                        }
                        _ => new_session_on(&connection, cwd).await?,
                    };

                    connection
                        .send_request(PromptRequest::new(
                            agent_client_protocol::v1::schema::SessionId::from(session_id.clone()),
                            vec![ContentBlock::Text(TextContent::new(prompt))],
                        ))
                        .block_task()
                        .await
                        .map_err(protocol_error)?;
                    Ok(session_id)
                },
            ),
    )
    .await
    .map_err(|_| AcpError::Timeout)?
    .map_err(|error| AcpError::Protocol(error.to_string()))?;

    let answer = answer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    Ok((answer, Some(session)))
}
