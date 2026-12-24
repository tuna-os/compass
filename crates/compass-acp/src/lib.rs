#![deny(missing_docs)]

//! Agent-backed AI conversations for the Compass launcher.
//!
//! A turn sends only the context the person selected — a file's metadata or
//! clipboard text — to an ACP agent over one connection. The agent's reply is
//! parsed into one of three suggestions. Nothing is installed, written or
//! changed here: the UI confirms each action before carrying it out.
//!
//! Each turn uses a fresh connection and resumes the stored ACP session id when
//! the agent supports `session/load`. That keeps process lifecycle out of the
//! crate; the cost is one spawn per turn.

mod acp;
mod catalog;
mod engine;
mod store;

pub use acp::{AcpError, Provider, TURN_TIMEOUT, run_turn};
pub use catalog::ReaderApp;
pub use engine::{AiEngine, AiEvent, Command, Suggestion, SuggestionKind, parse_answer};
pub use store::{StoreError, ThreadStore};

use serde::{Deserialize, Serialize};

/// One AI conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    /// Local id used by the launcher.
    pub id: ThreadId,
    /// ACP session id, when the agent has one.
    pub session_id: Option<String>,
    /// Short title shown in the thread list.
    pub title: String,
    /// Messages in order.
    pub turns: Vec<Turn>,
}

impl Thread {
    /// Start a thread with no messages.
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            id: ThreadId::new(),
            session_id: None,
            title: title.into(),
            turns: Vec::new(),
        }
    }
}

/// Local identifier of a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ThreadId(pub String);

impl ThreadId {
    /// Make an id from the current time. One thread per launcher summon is
    /// plenty, so no counter or dependency is needed.
    #[must_use]
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        Self(format!("{nanos:x}"))
    }
}

impl Default for ThreadId {
    fn default() -> Self {
        Self::new()
    }
}

/// Who wrote a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// What the person typed.
    User,
    /// What the agent answered.
    Assistant,
}

/// One message in a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    /// Author of the message.
    pub role: Role,
    /// Text shown in the chat.
    pub text: String,
    /// Milliseconds since the Unix epoch.
    pub created_at: u64,
    /// File selected for this turn, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<std::path::PathBuf>,
}

impl Turn {
    /// Make a message with the current time.
    #[must_use]
    pub fn new(role: Role, text: impl Into<String>) -> Self {
        Self::with_path(role, text, None)
    }

    /// Make a message that remembers the file it was about.
    #[must_use]
    pub fn with_path(
        role: Role,
        text: impl Into<String>,
        path: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            role,
            text: text.into(),
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_millis() as u64),
            path,
        }
    }
}

/// The only data that leaves Compass for a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextChip {
    /// A file selected in the launcher.
    File {
        /// Display name.
        name: String,
        /// Full path.
        path: std::path::PathBuf,
        /// File metadata that fits in one line.
        metadata: String,
    },
    /// Text selected in clipboard history.
    Clipboard {
        /// Bounded excerpt.
        excerpt: String,
        /// Whether the excerpt was cut short.
        truncated: bool,
    },
}

impl ContextChip {
    /// Maximum clipboard characters sent in a prompt.
    pub const MAX_CLIPBOARD_CHARS: usize = 4096;

    /// Build a clipboard chip, cutting the text to the limit.
    #[must_use]
    pub fn clipboard(text: &str) -> Self {
        if text.chars().count() <= Self::MAX_CLIPBOARD_CHARS {
            Self::Clipboard {
                excerpt: text.to_owned(),
                truncated: false,
            }
        } else {
            let excerpt: String = text.chars().take(Self::MAX_CLIPBOARD_CHARS).collect();
            Self::Clipboard {
                excerpt,
                truncated: true,
            }
        }
    }

    /// Short text for the chip in the UI.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::File { name, .. } => name.clone(),
            Self::Clipboard { .. } => "Clipboard".to_owned(),
        }
    }
}
