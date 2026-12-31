//! AI Search (#483): answers from the person's own documents, written by
//! their local model, with links to the documents it read.
//!
//! The rules the owner approved on #483 shape every part of it:
//!
//! * **Off by default.** [`ask`] refuses with [`AiError::Disabled`] while AI
//!   is off, before it reads a folder or creates the index, and with
//!   [`AiError::NoFolders`] until the person picks folders.
//! * **Only the folders the person picks.** [`Index::rebuild`] walks those
//!   folders and nothing else: never the clipboard history, never window
//!   titles, and never Compass's own data (the caller passes it as an
//!   exclusion). Hidden files and what `.gitignore` leaves out are skipped,
//!   and only plain-text documents are read ([`TEXT_EXTENSIONS`]).
//! * **The index is Compass's, and it can be deleted.** It is one SQLite file
//!   under Compass's data directory; [`delete_index`] removes it.
//! * **Local only.** The question and the passages go to the model through
//!   [`Settings::client`], so the locality guard applies: a remote endpoint
//!   is refused unless `ai.allow_remote` is on.
//! * **Labelled, with sources.** An [`Answer`] keeps the generated text apart
//!   from the [`Source`]s it was given, and the prompt asks the model to cite
//!   them by number, so every claim can be followed back to a document.
//!
//! # Retrieval is SQLite FTS5
//!
//! The passages are found with FTS5's BM25 ranking over a Porter-stemmed
//! index, the SQLite the engine already links for the clipboard
//! (`compass-sqlcipher-sys`). It needs no embedding model, so it works with
//! any chat model the person has loaded. `compass-search`'s fuzzy matching
//! scores a short name against a query; a question against a page of prose
//! is what BM25 is for.
//!
//! # Degrading quietly
//!
//! When the model cannot be asked (no endpoint, the server is down, no model
//! loaded, the endpoint is not local), [`ask`] still answers with the
//! matching documents and a [`Answer::notice`] that says why there is no
//! generated answer. Only AI being off, no folders, a broken index or a
//! cancel are errors.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use compass_sqlcipher_sys::rusqlite::{self, Connection, params};

use crate::openai::{ChatMessage, ChatRequest};
use crate::{AiError, Settings};

/// The index's file name, under the directory the caller keeps it in.
pub const INDEX_FILE: &str = "ai-search.sqlite";

/// The extensions read as documents. Plain text only: Compass converts
/// nothing, and a format it would have to parse is left out rather than
/// sent to the model as bytes.
pub const TEXT_EXTENSIONS: &[&str] = &[
    "md", "markdown", "mdx", "txt", "text", "org", "rst", "adoc", "asciidoc", "tex",
];

/// Files larger than this are skipped.
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// At most this many documents are indexed, so a folder picked by mistake
/// (a whole home) cannot keep the indexer busy for an hour.
pub const MAX_FILES: usize = 20_000;
/// A passage is cut near this many bytes, at a paragraph or line break.
pub const CHUNK_BYTES: usize = 1_500;
/// How many passages go to the model.
pub const SOURCES: usize = 5;
/// An index older than this is built again before a search.
pub const MAX_AGE: Duration = Duration::from_secs(60 * 60);
/// At most this many words of a question are searched for.
const MAX_TERMS: usize = 32;

/// The schema's version; a different one is built again.
const SCHEMA_VERSION: &str = "1";

/// How the model is asked to answer.
const SYSTEM_PROMPT: &str = "You answer questions using only the numbered sources from the \
person's own documents. Cite the sources you use as [1], [2] and so on. If the sources do not \
answer the question, say so. Be brief.";

/// A document passage that matched, as it is shown and cited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// The document.
    pub path: PathBuf,
    /// Its file name.
    pub title: String,
    /// The matching passage.
    pub passage: String,
}

/// What [`ask`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    /// The generated answer, `None` when the model could not be asked.
    pub answer: Option<String>,
    /// The model that wrote it.
    pub model: Option<String>,
    /// Why there is no answer, or nothing to show, when that is so.
    pub notice: Option<String>,
    /// The passages the answer is built on, numbered from 1 in this order.
    pub sources: Vec<Source>,
}

/// How a build went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IndexStats {
    /// Documents read.
    pub documents: usize,
    /// Passages stored.
    pub passages: usize,
}

/// The passage index, one SQLite file.
#[derive(Debug)]
pub struct Index {
    db: Connection,
}

impl Index {
    /// Opens the index at `path`, creating it and its directory.
    ///
    /// # Errors
    ///
    /// [`AiError::Index`] when the file cannot be opened or created.
    pub fn open(path: &Path) -> Result<Self, AiError> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|err| index_error(&err))?;
        }
        let db = compass_sqlcipher_sys::open(path, &[]).map_err(|err| index_error(&err))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE VIRTUAL TABLE IF NOT EXISTS passages USING fts5(
                 content, path UNINDEXED, title UNINDEXED,
                 tokenize = 'porter unicode61 remove_diacritics 2'
             );",
        )
        .map_err(|err| index_error(&err))?;
        Ok(Self { db })
    }

    fn meta(&self, key: &str) -> Option<String> {
        self.db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .ok()
    }

    /// Whether the index was built from `folders`, by this version, within
    /// [`MAX_AGE`] of `now`.
    #[must_use]
    pub fn is_current(&self, folders: &[PathBuf], now: SystemTime) -> bool {
        let built = self
            .meta("built_at")
            .and_then(|secs| secs.parse::<u64>().ok())
            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs));
        let fresh = built.is_some_and(|built| {
            now.duration_since(built)
                .ok()
                .is_none_or(|age| age <= MAX_AGE)
        });
        fresh
            && self.meta("schema").as_deref() == Some(SCHEMA_VERSION)
            && self.meta("folders") == Some(folders_key(folders))
    }

    /// Reads `folders` again and replaces the index with what is there.
    /// Anything under one of `exclude` is left out.
    ///
    /// # Errors
    ///
    /// [`AiError::Index`] when the index cannot be written.
    pub fn rebuild(
        &mut self,
        folders: &[PathBuf],
        exclude: &[PathBuf],
        now: SystemTime,
    ) -> Result<IndexStats, AiError> {
        let tx = self.db.transaction().map_err(|err| index_error(&err))?;
        tx.execute("DELETE FROM passages", [])
            .map_err(|err| index_error(&err))?;
        let mut stats = IndexStats::default();
        {
            let mut insert = tx
                .prepare("INSERT INTO passages (content, path, title) VALUES (?1, ?2, ?3)")
                .map_err(|err| index_error(&err))?;
            for path in documents(folders, exclude) {
                let Some(text) = read_document(&path) else {
                    continue;
                };
                let title = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let shown = path.to_string_lossy();
                for passage in chunks(&text, CHUNK_BYTES) {
                    insert
                        .execute(params![passage, shown, title])
                        .map_err(|err| index_error(&err))?;
                    stats.passages += 1;
                }
                stats.documents += 1;
            }
        }
        let built_at = now
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .to_string();
        for (key, value) in [
            ("schema", SCHEMA_VERSION.to_owned()),
            ("folders", folders_key(folders)),
            ("built_at", built_at),
        ] {
            tx.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
                params![key, value],
            )
            .map_err(|err| index_error(&err))?;
        }
        tx.commit().map_err(|err| index_error(&err))?;
        Ok(stats)
    }

    /// The `limit` passages that best match `question`, best first; none when
    /// the question has no words.
    ///
    /// # Errors
    ///
    /// [`AiError::Index`] when the index cannot be read.
    pub fn search(&self, question: &str, limit: usize) -> Result<Vec<Source>, AiError> {
        let Some(query) = match_query(question) else {
            return Ok(Vec::new());
        };
        let mut statement = self
            .db
            .prepare(
                "SELECT path, title, content FROM passages WHERE passages MATCH ?1 \
                 ORDER BY bm25(passages) LIMIT ?2",
            )
            .map_err(|err| index_error(&err))?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = statement
            .query_map(params![query, limit], |row| {
                Ok(Source {
                    path: PathBuf::from(row.get::<_, String>(0)?),
                    title: row.get(1)?,
                    passage: row.get(2)?,
                })
            })
            .map_err(|err| index_error(&err))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|err| index_error(&err))
    }
}

/// Removes the index at `path`, with SQLite's journal files. Removing an
/// index that is not there is not an error.
///
/// # Errors
///
/// The filesystem's error when a file cannot be removed.
pub fn delete_index(path: &Path) -> io::Result<()> {
    let mut journal = path.as_os_str().to_owned();
    journal.push("-journal");
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    let mut shm = path.as_os_str().to_owned();
    shm.push("-shm");
    for file in [path.to_path_buf(), journal.into(), wal.into(), shm.into()] {
        match fs::remove_file(&file) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
    }
    Ok(())
}

/// The FTS5 query for a question: each word, quoted, any of them. `None`
/// when the question has no words. Quoting every word means nothing the
/// person types is read as FTS5 syntax.
#[must_use]
pub fn match_query(question: &str) -> Option<String> {
    let mut seen = HashSet::new();
    let terms: Vec<String> = question
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .filter(|word| seen.insert(word.clone()))
        .take(MAX_TERMS)
        .map(|word| format!("\"{word}\""))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

/// `text` cut into passages of about `size` bytes: at a blank line where
/// there is one in the second half of the window, else a line break, else a
/// space, else at a character boundary. Blank passages are dropped, and
/// every non-blank byte of `text` is in exactly one passage.
#[must_use]
pub fn chunks(text: &str, size: usize) -> Vec<&str> {
    let size = size.max(1);
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let end = if rest.len() <= size {
            rest.len()
        } else {
            let mut limit = size;
            while !rest.is_char_boundary(limit) {
                limit -= 1;
            }
            if limit == 0 {
                limit = rest.char_indices().nth(1).map_or(rest.len(), |(at, _)| at);
            }
            let window = &rest[..limit];
            let floor = limit / 2;
            ["\n\n", "\n", " "]
                .iter()
                .find_map(|cut| {
                    window
                        .rfind(cut)
                        .filter(|&at| at >= floor)
                        .map(|at| at + cut.len())
                })
                .unwrap_or(limit)
        };
        let (passage, after) = rest.split_at(end);
        if !passage.trim().is_empty() {
            out.push(passage.trim());
        }
        rest = after;
    }
    out
}

/// The conversation that asks for an answer from `sources`.
#[must_use]
pub fn prompt(question: &str, sources: &[Source]) -> Vec<ChatMessage> {
    let mut context = String::new();
    for (number, source) in sources.iter().enumerate() {
        context.push_str(&format!(
            "[{}] {} ({})\n{}\n\n",
            number + 1,
            source.title,
            source.path.display(),
            source.passage
        ));
    }
    vec![
        ChatMessage::system(SYSTEM_PROMPT),
        ChatMessage::user(format!(
            "Sources:\n\n{context}Question: {}",
            question.trim()
        )),
    ]
}

/// The documents under `folders` that AI Search reads, in walk order.
fn documents(folders: &[PathBuf], exclude: &[PathBuf]) -> impl Iterator<Item = PathBuf> {
    let exclude = exclude.to_vec();
    let mut seen = HashSet::new();
    folders
        .iter()
        .filter(|folder| folder.is_dir())
        .flat_map(|folder| {
            ignore::WalkBuilder::new(folder)
                .follow_links(false)
                .require_git(false)
                .build()
        })
        .filter_map(Result::ok)
        .map(ignore::DirEntry::into_path)
        .filter(move |path| !exclude.iter().any(|dir| path.starts_with(dir)))
        .filter(|path| is_document(path))
        .filter(move |path| seen.insert(path.clone()))
        .take(MAX_FILES)
}

/// Whether `path` is a plain-text document small enough to read.
fn is_document(path: &Path) -> bool {
    let text = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            TEXT_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ext))
        });
    text && fs::symlink_metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_FILE_BYTES)
}

/// A document's text, read no further than [`MAX_FILE_BYTES`]: a file that
/// grew after the walk sized it is cut short rather than read whole. `None`
/// when it cannot be read or is not UTF-8.
fn read_document(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let file = fs::OpenOptions::new().read(true).open(path).ok()?;
    let mut text = String::new();
    file.take(MAX_FILE_BYTES).read_to_string(&mut text).ok()?;
    Some(text)
}

/// The folders as the index records them.
fn folders_key(folders: &[PathBuf]) -> String {
    folders
        .iter()
        .map(|folder| folder.to_string_lossy())
        .collect::<Vec<_>>()
        .join("\n")
}

fn index_error(err: &dyn std::fmt::Display) -> AiError {
    AiError::Index(err.to_string())
}

/// What AI Search needs besides the AI settings.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// The question.
    pub question: &'a str,
    /// The folders the person picked (`ai.search_folders`).
    pub folders: &'a [PathBuf],
    /// Never read, even inside a picked folder: Compass's own data.
    pub exclude: &'a [PathBuf],
    /// The index file.
    pub index: &'a Path,
    /// Build the index again first, whatever its age.
    pub rebuild: bool,
}

/// Answers `request.question` from the person's documents. Blocking: it may
/// build the index and waits for the model; run it on a worker thread.
///
/// # Errors
///
/// [`AiError::Disabled`] while AI is off and [`AiError::NoFolders`] with no
/// folders, both before anything is read or written; [`AiError::Index`] when
/// the index cannot be used; [`AiError::Cancelled`]. A model that cannot be
/// asked is not an error: see the module docs.
pub fn ask(
    settings: &Settings,
    request: &Request<'_>,
    cancel: &AtomicBool,
) -> Result<Answer, AiError> {
    if !settings.enabled {
        return Err(AiError::Disabled);
    }
    if request.folders.is_empty() {
        return Err(AiError::NoFolders);
    }
    let mut index = Index::open(request.index)?;
    let now = SystemTime::now();
    if request.rebuild || !index.is_current(request.folders, now) {
        index.rebuild(request.folders, request.exclude, now)?;
    }
    if request.question.trim().is_empty() {
        return Ok(Answer::default());
    }
    let sources = index.search(request.question, SOURCES)?;
    if sources.is_empty() {
        return Ok(Answer {
            notice: Some("Nothing in your AI Search folders matches.".to_owned()),
            ..Answer::default()
        });
    }
    match generate(settings, request.question, &sources, cancel) {
        Ok((answer, model)) => Ok(Answer {
            answer: Some(answer),
            model: Some(model),
            notice: None,
            sources,
        }),
        Err(AiError::Cancelled) => Err(AiError::Cancelled),
        Err(err) => Ok(Answer {
            answer: None,
            model: None,
            notice: Some(format!("No generated answer. {err}")),
            sources,
        }),
    }
}

/// The model's answer and the model's id.
fn generate(
    settings: &Settings,
    question: &str,
    sources: &[Source],
    cancel: &AtomicBool,
) -> Result<(String, String), AiError> {
    let client = settings.client()?;
    let model = client.pick_model(None, settings.default_model())?;
    let request = ChatRequest::new(model.clone(), prompt(question, sources));
    let answer = client.chat(&request, cancel, |_| {})?;
    Ok((answer.trim().to_owned(), model))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_quoted_word_by_word() {
        assert_eq!(
            match_query("What's the NEAR plan? plan").as_deref(),
            Some(r#""what" OR "s" OR "the" OR "near" OR "plan""#)
        );
        assert_eq!(match_query(" ?! "), None);
    }

    #[test]
    fn a_document_is_read_no_further_than_the_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        let grown = dir.path().join("grown.txt");
        let limit = usize::try_from(MAX_FILE_BYTES).unwrap();
        fs::write(&grown, "a".repeat(limit + 100)).unwrap();
        let text = read_document(&grown).expect("an oversized file is cut short, not dropped");
        assert_eq!(text.len(), limit);

        let small = dir.path().join("small.txt");
        fs::write(&small, "tomatoes").unwrap();
        assert_eq!(read_document(&small).as_deref(), Some("tomatoes"));
    }

    #[test]
    fn a_document_that_cannot_be_read_as_text_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let binary = dir.path().join("binary.txt");
        fs::write(&binary, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(read_document(&binary), None);
        assert_eq!(read_document(&dir.path().join("missing.txt")), None);
    }

    #[test]
    fn chunks_break_at_paragraphs() {
        let text = format!("{}\n\n{}", "a".repeat(10), "b".repeat(10));
        assert_eq!(chunks(&text, 15), ["aaaaaaaaaa", "bbbbbbbbbb"]);
    }
}
