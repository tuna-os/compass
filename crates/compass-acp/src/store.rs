//! Thread persistence: one versioned file per conversation.

use crate::{Thread, ThreadId};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MAX_THREAD_BYTES: u64 = 2 * 1024 * 1024;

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
    /// A saved thread exceeds the size this store accepts.
    #[error("thread store file too large")]
    TooLarge,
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&root)?;
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(&root)?;
        Ok(Self { root })
    }

    /// Use an explicit directory. Tests use this to stay off the real state dir.
    #[must_use]
    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    fn read_bytes(path: &Path) -> Result<Option<Vec<u8>>, StoreError> {
        use std::io::Read as _;

        let file = match std::fs::File::options().read(true).open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(MAX_THREAD_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_THREAD_BYTES {
            return Err(StoreError::TooLarge);
        }
        Ok(Some(bytes))
    }

    /// List saved conversations, newest first.
    pub fn list(&self) -> Result<Vec<Thread>, StoreError> {
        let mut threads = Vec::new();
        for entry in std::fs::read_dir(&self.root)? {
            let path = entry?.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Some(bytes) = Self::read_bytes(&path)? else {
                continue;
            };
            let StoredThread::V1(thread) = serde_json::from_slice(&bytes)?;
            threads.push(thread);
        }
        threads.sort_by(|left, right| right.id.0.cmp(&left.id.0));
        Ok(threads)
    }

    /// Load one conversation.
    pub fn get(&self, id: &ThreadId) -> Result<Option<Thread>, StoreError> {
        let Some(bytes) = Self::read_bytes(&self.path(id)?)? else {
            return Ok(None);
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
        #[cfg(unix)]
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&temp)?;
            file.write_all(&bytes)?;
        }
        #[cfg(not(unix))]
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
    use super::{MAX_THREAD_BYTES, StoreError, ThreadStore};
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

    #[cfg(unix)]
    #[test]
    fn saved_threads_are_private_to_this_user() {
        use std::os::unix::fs::MetadataExt;
        let root = std::env::temp_dir().join(format!("compass-ai-store-{}", ThreadId::new().0));
        std::fs::create_dir_all(&root).unwrap();
        let store = ThreadStore::with_root(root.clone());
        let thread = Thread::new("private");
        store.save(&thread).unwrap();
        let path = store.path(&thread.id).unwrap();
        assert_eq!(std::fs::metadata(path).unwrap().mode() & 0o077, 0);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_an_oversized_saved_thread() {
        let root = std::env::temp_dir().join(format!("compass-ai-store-{}", ThreadId::new().0));
        std::fs::create_dir_all(&root).unwrap();
        let store = ThreadStore::with_root(root.clone());
        let thread = Thread::new("oversized");
        let path = store.path(&thread.id).unwrap();
        std::fs::write(&path, vec![b'x'; (MAX_THREAD_BYTES + 1) as usize]).unwrap();

        assert!(matches!(store.get(&thread.id), Err(StoreError::TooLarge)));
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
