//! Thread persistence: one versioned file per conversation.

use crate::{Thread, ThreadId};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Why a thread could not be saved or loaded.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// No XDG state directory is available.
    #[error("no XDG state directory")]
    NoStateDir,
    /// A filesystem operation failed.
    #[error("thread store: {0}")]
    Io(#[from] std::io::Error),
    /// A stored thread was malformed.
    #[error("thread store json: {0}")]
    Json(#[from] serde_json::Error),
    /// A thread id was not made by this crate.
    #[error("invalid thread id")]
    InvalidId,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "version")]
enum StoredThread {
    /// The current format.
    #[serde(rename = "1")]
    V1(Thread),
}

/// Reads and writes conversations under the XDG state directory.
#[derive(Debug, Clone)]
pub struct ThreadStore {
    root: PathBuf,
}

impl ThreadStore {
    /// Open the store, creating its directory.
    pub fn open() -> Result<Self, StoreError> {
        let root = compass_xdg::brand::state_home()
            .ok_or(StoreError::NoStateDir)?
            .join("compass")
            .join("ai")
            .join("threads");
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    /// Use an explicit directory. Tests use this to stay off the real state dir.
    #[must_use]
    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    /// List saved conversations, newest first.
    pub fn list(&self) -> Result<Vec<Thread>, StoreError> {
        let mut threads = Vec::new();
        for entry in std::fs::read_dir(&self.root)? {
            let path = entry?.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let bytes = std::fs::read(&path)?;
            let StoredThread::V1(thread) = serde_json::from_slice(&bytes)?;
            threads.push(thread);
        }
        threads.sort_by(|left, right| right.id.0.cmp(&left.id.0));
        Ok(threads)
    }

    /// Load one conversation.
    pub fn get(&self, id: &ThreadId) -> Result<Option<Thread>, StoreError> {
        let bytes = match std::fs::read(self.path(id)?) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let StoredThread::V1(thread) = serde_json::from_slice(&bytes)?;
        Ok(Some(thread))
    }

    /// Delete a saved conversation.
    pub fn delete(&self, id: &ThreadId) -> Result<(), StoreError> {
        match std::fs::remove_file(self.path(id)?) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Save a conversation atomically, so a crash cannot leave a half file.
    pub fn save(&self, thread: &Thread) -> Result<(), StoreError> {
        let path = self.path(&thread.id)?;
        let bytes = serde_json::to_vec_pretty(&StoredThread::V1(thread.clone()))?;
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, bytes)?;
        std::fs::rename(temp, path)?;
        Ok(())
    }

    fn path(&self, id: &ThreadId) -> Result<PathBuf, StoreError> {
        if id.0.is_empty() || !id.0.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(StoreError::InvalidId);
        }
        Ok(self.root.join(format!("{}.json", id.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::{StoreError, ThreadStore};
    use crate::{Role, Thread, ThreadId, Turn};

    #[test]
    fn saves_and_lists_threads() {
        let root = std::env::temp_dir().join(format!("compass-ai-store-{}", ThreadId::new().0));
        std::fs::create_dir_all(&root).unwrap();
        let store = ThreadStore::with_root(root.clone());
        let mut thread = Thread::new("Readers for book.epub");
        thread.turns.push(Turn::new(Role::User, "I need a reader"));
        store.save(&thread).unwrap();

        let loaded = store.get(&thread.id).unwrap().unwrap();
        assert_eq!(loaded.title, thread.title);
        assert_eq!(loaded.turns[0].text, "I need a reader");
        assert_eq!(store.list().unwrap().len(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_an_id_that_is_not_hex() {
        let store = ThreadStore::with_root(std::env::temp_dir());
        assert!(matches!(
            store.get(&ThreadId("../../other".to_owned())),
            Err(StoreError::InvalidId)
        ));
    }
}
