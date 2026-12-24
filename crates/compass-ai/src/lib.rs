//! Compass's local-AI foundation (#531, the base of #483).
//!
//! The rules the owner approved on compass#483 are what shape this crate:
//!
//! * **Off by default, everywhere.** [`Settings::default`] is disabled, and
//!   [`Settings::client`] refuses to build a [`Client`] until the person turns
//!   AI on and names an endpoint.
//! * **Compass ships and downloads no model.** There is no download path in
//!   here: the only thing this crate talks to is the endpoint the person
//!   configured, a llama.cpp, Ollama, Lemonade or LM Studio server speaking the
//!   OpenAI-compatible API.
//! * **Local only, enforced in code.** An endpoint is a unix socket or an HTTP
//!   URL on this computer. [`locality`] refuses a literal non-loopback address
//!   before anything is sent, and every connection the client opens goes
//!   through [`locality::GuardedResolver`], which resolves the host and refuses
//!   it unless every address is loopback. So a host name that resolves
//!   elsewhere, or starts to, is refused at the moment of connecting, not at
//!   the moment of configuring. Proxies and redirects are off for the same
//!   reason: either would carry a query off the computer.
//! * **Remote needs its own switch.** [`Reach::RemoteAllowed`] comes only from
//!   [`Settings::allow_remote`], the setting worded
//!   [`REMOTE_WARNING`].
//!
//! * **No agent unless chosen.** [`Settings::default_agent`] is `None` until
//!   the person picks one; on Tuna Desktop the choice is the shell's
//!   (`org.tuna.shell default-agent`, see [`agent`]).
//!
//! The client is deliberately general — [`Client::models`] and
//! [`Client::chat`] over a list of [`ChatMessage`]s — and the AI search
//! provider (#483, [`search`]) asks its questions through it rather than
//! through a client of its own.
//!
//! It is blocking, like the rest of the engine's HTTP (`ureq`): run it on a
//! worker thread or tokio's blocking pool, never on an input or frame path.

#![deny(missing_docs)]

pub mod agent;
mod client;
mod endpoint;
pub mod locality;
mod openai;
pub mod search;
mod settings;
pub mod sse;
#[cfg(unix)]
mod unix;

pub use agent::Agent;
pub use client::{CancelFlag, Client, choose_model};
pub use endpoint::{Endpoint, EndpointError};
pub use locality::{LocalityError, Reach};
pub use openai::{
    ChatMessage, ChatRequest, Creativity, ModelInfo, is_raycast_model_id, parse_models,
    temperature_for,
};
pub use settings::{REMOTE_WARNING, Settings, Status, probe};

/// Everything that can stop an AI request, each a sentence a person can act on.
#[derive(Debug, thiserror::Error)]
pub enum AiError {
    /// AI is off in the settings, which is the default.
    #[error(
        "AI is turned off. Turn it on in Compass's settings, under Advanced, to use a local model."
    )]
    Disabled,
    /// AI is on but no endpoint is set.
    #[error("No AI endpoint is set. Set one in Compass's settings, under Advanced.")]
    NoEndpoint,
    /// The endpoint is not one Compass can use.
    #[error(transparent)]
    Endpoint(#[from] EndpointError),
    /// The endpoint is not on this computer and the remote opt-in is off.
    #[error(transparent)]
    NotLocal(#[from] LocalityError),
    /// No model was asked for, none is the default, and the server lists none.
    #[error("The AI endpoint has no models. Load one in your model server first.")]
    NoModel,
    /// The server answered with an error status.
    #[error("The AI endpoint answered {status}: {message}")]
    Status {
        /// The HTTP status.
        status: u16,
        /// What it said, or the reason phrase.
        message: String,
    },
    /// The server's answer was not what the OpenAI API describes.
    #[error("The AI endpoint sent something Compass could not read: {0}")]
    Protocol(String),
    /// The request was cancelled by its caller.
    #[error("The AI request was cancelled")]
    Cancelled,
    /// The endpoint could not be reached.
    #[error("Could not reach the AI endpoint: {0}")]
    Transport(String),
    /// AI Search has no folders to read; it reads only the ones picked.
    #[error(
        "AI Search reads only the folders you pick. Add them in Compass's settings, under Advanced."
    )]
    NoFolders,
    /// The AI Search index could not be opened, read or written.
    #[error("The AI Search index could not be used: {0}")]
    Index(String),
}
