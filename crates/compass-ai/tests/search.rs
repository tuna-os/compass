//! AI Search (#483) end to end: the folders it reads, the index it keeps,
//! the endpoint it may ask, and what it shows when it cannot.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::SystemTime;

use compass_ai::search::{self, Index, Request};
use compass_ai::{AiError, Settings};

/// A home with a picked folder (`docs`), a folder that is not picked
/// (`private`), and Compass's data under `docs` as an exclusion.
struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "docs/garden.md",
            "# Garden\n\nThe tomatoes go in the raised bed by the shed in May.",
        );
        write(
            "docs/recipes/bread.txt",
            "Bread needs flour, water, salt and yeast.",
        );
        write(
            "docs/.hidden/tomatoes.md",
            "Hidden tomatoes are never read.",
        );
        write("docs/photo.jpg", "tomatoes in a jpeg are not text");
        write(
            "docs/compass-data/clipboard.md",
            "tomatoes copied to the clipboard",
        );
        write(
            "private/diary.md",
            "Private tomatoes the person did not pick.",
        );
        Self { dir }
    }

    fn folders(&self) -> Vec<PathBuf> {
        vec![self.dir.path().join("docs")]
    }

    fn exclude(&self) -> Vec<PathBuf> {
        vec![self.dir.path().join("docs/compass-data")]
    }

    fn index(&self) -> PathBuf {
        self.dir
            .path()
            .join("state/ai-search")
            .join(search::INDEX_FILE)
    }
}

fn on(endpoint: &str) -> Settings {
    Settings {
        enabled: true,
        endpoint: Some(endpoint.to_owned()),
        ..Settings::default()
    }
}

fn ask(settings: &Settings, home: &Home, question: &str) -> Result<search::Answer, AiError> {
    let folders = home.folders();
    let exclude = home.exclude();
    let index = home.index();
    search::ask(
        settings,
        &Request {
            question,
            folders: &folders,
            exclude: &exclude,
            index: &index,
            rebuild: false,
        },
        &AtomicBool::new(false),
    )
}

fn paths(answer: &search::Answer, home: &Path) -> Vec<String> {
    answer
        .sources
        .iter()
        .map(|source| {
            source
                .path
                .strip_prefix(home)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// A loopback model server that answers the model list and one streamed
/// completion, and sends what it was asked down the channel.
fn serve() -> (String, mpsc::Receiver<(String, String)>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let port = server.server_addr().to_ip().unwrap().port();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            request.as_reader().read_to_string(&mut body).unwrap();
            let url = request.url().to_owned();
            let _ = tx.send((url.clone(), body));
            let response = if url == "/v1/models" {
                tiny_http::Response::from_string(r#"{"data":[{"id":"qwen3:8b"}]}"#)
            } else {
                let chunk = serde_json::json!({"choices": [{"delta": {"content": "In May, by the shed [1]."}}]});
                tiny_http::Response::from_string(format!("data: {chunk}\n\ndata: [DONE]\n\n"))
            };
            let _ = request.respond(response);
        }
    });
    (format!("http://127.0.0.1:{port}"), rx)
}

#[test]
fn ai_search_is_off_by_default_and_reads_and_writes_nothing() {
    let home = Home::new();
    let err = ask(&Settings::default(), &home, "tomatoes").unwrap_err();
    assert!(matches!(err, AiError::Disabled), "{err}");
    assert!(
        !home.index().exists() && !home.index().parent().unwrap().exists(),
        "no index is made while AI is off"
    );
}

#[test]
fn ai_search_needs_picked_folders() {
    let home = Home::new();
    let index = home.index();
    let err = search::ask(
        &on("http://127.0.0.1:9"),
        &Request {
            question: "tomatoes",
            folders: &[],
            exclude: &[],
            index: &index,
            rebuild: false,
        },
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, AiError::NoFolders), "{err}");
    assert!(!index.exists());
}

#[test]
fn only_the_picked_folders_plain_text_is_indexed() {
    let home = Home::new();
    let mut index = Index::open(&home.index()).unwrap();
    let stats = index
        .rebuild(&home.folders(), &home.exclude(), SystemTime::now())
        .unwrap();
    assert_eq!(stats.documents, 2, "garden.md and bread.txt: {stats:?}");
    let found = index.search("tomatoes", 10).unwrap();
    let found: Vec<_> = found.iter().map(|source| source.title.as_str()).collect();
    assert_eq!(
        found,
        ["garden.md"],
        "not hidden files, not images, not Compass's data, not an unpicked folder"
    );
    assert!(index.is_current(&home.folders(), SystemTime::now()));
    assert!(
        !index.is_current(&[home.dir.path().to_path_buf()], SystemTime::now()),
        "other folders mean a new index"
    );
    assert!(!index.is_current(&home.folders(), SystemTime::now() + search::MAX_AGE * 2));
}

#[test]
fn an_answer_is_generated_from_numbered_sources_by_a_loopback_server() {
    let home = Home::new();
    let (base, requests) = serve();
    let answer = ask(&on(&base), &home, "When do the tomatoes go in?").unwrap();
    assert_eq!(answer.answer.as_deref(), Some("In May, by the shed [1]."));
    assert_eq!(answer.model.as_deref(), Some("qwen3:8b"));
    assert_eq!(answer.notice, None);
    assert_eq!(paths(&answer, home.dir.path()), ["docs/garden.md"]);
    let (_, chat) = requests
        .iter()
        .find(|(url, _)| url == "/v1/chat/completions")
        .unwrap();
    let chat: serde_json::Value = serde_json::from_str(&chat).unwrap();
    let user = chat["messages"][1]["content"].as_str().unwrap();
    assert!(user.contains("[1] garden.md"), "{user}");
    assert!(user.contains("raised bed by the shed"), "{user}");
    assert!(
        user.ends_with("Question: When do the tomatoes go in?"),
        "{user}"
    );
    assert!(
        !user.contains("Private"),
        "an unpicked folder never reaches the model"
    );
}

#[test]
fn a_remote_endpoint_never_gets_the_question_without_the_opt_in() {
    let home = Home::new();
    // TEST-NET-2: never this computer.
    let answer = ask(&on("http://198.51.100.4:11434"), &home, "tomatoes").unwrap();
    assert_eq!(answer.answer, None, "nothing was generated");
    assert_eq!(answer.model, None);
    let notice = answer.notice.as_deref().unwrap();
    assert!(notice.contains("not on this computer"), "{notice}");
    assert_eq!(
        paths(&answer, home.dir.path()),
        ["docs/garden.md"],
        "the local documents are still shown"
    );
}

#[test]
fn no_server_still_shows_the_matching_documents() {
    let home = Home::new();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let answer = ask(
        &on(&format!("http://127.0.0.1:{port}")),
        &home,
        "bread flour",
    )
    .unwrap();
    assert_eq!(answer.answer, None);
    assert!(
        answer
            .notice
            .as_deref()
            .unwrap()
            .starts_with("No generated answer.")
    );
    assert_eq!(paths(&answer, home.dir.path()), ["docs/recipes/bread.txt"]);

    let no_endpoint = Settings {
        enabled: true,
        ..Settings::default()
    };
    let answer = ask(&no_endpoint, &home, "bread").unwrap();
    assert_eq!(answer.answer, None);
    assert_eq!(answer.sources.len(), 1);
}

#[test]
fn delete_index_removes_it_and_tolerates_it_being_gone() {
    let home = Home::new();
    drop(ask(&on("http://127.0.0.1:9"), &home, "").unwrap());
    assert!(home.index().exists(), "a search builds the index");
    search::delete_index(&home.index()).unwrap();
    assert!(!home.index().exists());
    search::delete_index(&home.index()).unwrap();
}
