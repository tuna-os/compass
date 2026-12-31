//! End-to-end engine handling of `SearchProvider2` IPC requests against fake
//! providers on a private session bus: search, `GetSubsearchResultSet`
//! refinement, activation, `LaunchSearch`, self-exclusion, GNOME's
//! `org.gnome.desktop.search-providers` switches and order, and a provider too
//! slow to wait for. Nothing here reaches the developer's own bus.

#[path = "../../compass-search-provider/tests/support/bus.rs"]
#[allow(dead_code)]
mod bus;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use compass::serve::{EngineState, handle};
use compass_core::search_providers::GnomeSearchSettings;
use compass_core::{AppIndex, JsonFrecencyStore, SystemClock};
use compass_ipc::{Request, Response, SocketPath};
use compass_search_provider::ProviderInfo;
use tokio::sync::RwLock;
use zbus::zvariant::{OwnedValue, Value};

struct MockProvider {
    calls: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
impl MockProvider {
    fn get_initial_result_set(&self, terms: Vec<String>) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("initial {terms:?}"));
        vec!["doc-1".to_owned(), "doc-2".to_owned()]
    }

    fn get_subsearch_result_set(&self, previous: Vec<String>, terms: Vec<String>) -> Vec<String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("subsearch {previous:?} {terms:?}"));
        previous.into_iter().take(1).collect()
    }

    fn get_result_metas(&self, ids: Vec<String>) -> Vec<HashMap<String, OwnedValue>> {
        ids.into_iter()
            .map(|id| {
                let mut meta = HashMap::new();
                for (key, value) in [
                    ("id", id.clone()),
                    ("name", format!("Letter {id}")),
                    ("description", "~/Documents/letter.odt".to_owned()),
                    ("gicon", ". GThemedIcon x-office-document".to_owned()),
                ] {
                    meta.insert(
                        key.to_owned(),
                        OwnedValue::try_from(Value::from(value)).unwrap(),
                    );
                }
                meta
            })
            .collect()
    }

    fn activate_result(&self, id: String, terms: Vec<String>, _timestamp: u32) {
        self.calls
            .lock()
            .unwrap()
            .push(format!("activate {id} {terms:?}"));
    }

    fn launch_search(&self, terms: Vec<String>, _timestamp: u32) {
        self.calls.lock().unwrap().push(format!("launch {terms:?}"));
    }
}

#[tokio::test]
async fn engine_queries_refines_activates_and_excludes_self() {
    let Some(bus) = bus::start_or_skip("engine_queries_refines_activates_and_excludes_self") else {
        return;
    };

    let calls = Arc::new(Mutex::new(Vec::new()));
    let server_conn = zbus::connection::Builder::address(bus.address())
        .unwrap()
        .name("org.tunaos.letters")
        .unwrap()
        .serve_at(
            "/org/tunaos/letters/SearchProvider",
            MockProvider {
                calls: Arc::clone(&calls),
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();

    let client_conn = zbus::connection::Builder::address(bus.address())
        .unwrap()
        .build()
        .await
        .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let index = AppIndex::builder().dir(dir.path()).build();
    let frecency = Box::new(JsonFrecencyStore::in_memory(Arc::new(SystemClock)));
    let state = Arc::new(RwLock::new(EngineState::with_index(
        index,
        frecency,
        SocketPath::exact(dir.path().join("ipc.sock")),
        50,
    )));

    state
        .read()
        .await
        .set_search_providers(
            vec![
                // Not named by a desktop id: GNOME Shell skips it, so does Compass.
                ProviderInfo {
                    id: "org.tunaos.nameless".to_owned(),
                    desktop_id: None,
                    bus_name: "org.tunaos.letters".to_owned(),
                    object_path: "/org/tunaos/letters/SearchProvider".to_owned(),
                    version: 2,
                    default_disabled: false,
                },
                ProviderInfo {
                    id: "org.tunaos.letters".to_owned(),
                    desktop_id: Some("org.tunaos.letters.desktop".to_owned()),
                    bus_name: "org.tunaos.letters".to_owned(),
                    object_path: "/org/tunaos/letters/SearchProvider".to_owned(),
                    version: 2,
                    default_disabled: false,
                },
                ProviderInfo {
                    id: "org.tunaos.compass".to_owned(),
                    desktop_id: Some("org.tunaos.compass.desktop".to_owned()),
                    bus_name: compass::shell_search::BUS_NAME.to_owned(),
                    object_path: compass::shell_search::OBJECT_PATH.to_owned(),
                    version: 2,
                    default_disabled: true,
                },
            ],
            Some(client_conn),
            None,
        )
        .await;

    let listed = handle(&state, Request::ListSearchProviders).await;
    match listed {
        Response::SearchProviders { providers } => {
            assert_eq!(providers.len(), 1, "Compass's own provider is excluded");
            assert_eq!(providers[0].id, "org.tunaos.letters");
            assert!(providers[0].enabled);
        }
        other => panic!("unexpected ListSearchProviders answer: {other:?}"),
    }

    let first = handle(
        &state,
        Request::SearchProviders {
            query: "budget".to_owned(),
        },
    )
    .await;
    match first {
        Response::SearchProviderResults { groups, .. } => {
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].results.len(), 2);
            assert_eq!(groups[0].results[0].name, "Letter doc-1");
        }
        other => panic!("unexpected SearchProviders answer: {other:?}"),
    }

    let second = handle(
        &state,
        Request::SearchProviders {
            query: "budget 2026".to_owned(),
        },
    )
    .await;
    match second {
        Response::SearchProviderResults { groups, .. } => {
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].results.len(), 1);
            assert_eq!(groups[0].results[0].id, "doc-1");
        }
        other => panic!("unexpected refinement answer: {other:?}"),
    }

    let ack = handle(
        &state,
        Request::ActivateSearchProviderResult {
            provider_id: "org.tunaos.letters".to_owned(),
            result_id: "doc-1".to_owned(),
            terms: vec!["budget".to_owned(), "2026".to_owned()],
        },
    )
    .await;
    assert!(matches!(ack, Response::Ack), "{ack:?}");

    let ack = handle(
        &state,
        Request::LaunchSearchProvider {
            provider_id: "org.tunaos.letters".to_owned(),
            terms: vec!["budget".to_owned()],
        },
    )
    .await;
    assert!(matches!(ack, Response::Ack), "{ack:?}");

    let unknown = handle(
        &state,
        Request::ActivateSearchProviderResult {
            provider_id: "org.tunaos.compass".to_owned(),
            result_id: "doc-1".to_owned(),
            terms: Vec::new(),
        },
    )
    .await;
    assert!(
        matches!(unknown, Response::Error(ref error) if error.kind == compass_ipc::ErrorKind::BadRequest),
        "Compass's own provider is unknown to the launcher: {unknown:?}"
    );

    let recorded = calls.lock().unwrap().clone();
    assert_eq!(
        recorded,
        vec![
            r#"initial ["budget"]"#,
            r#"subsearch ["doc-1", "doc-2"] ["budget", "2026"]"#,
            r#"activate doc-1 ["budget", "2026"]"#,
            r#"launch ["budget"]"#,
        ]
    );

    drop(server_conn);
}

/// A provider that answers every search with one result named after itself,
/// after `delay`.
struct NamedProvider {
    label: &'static str,
    delay: Duration,
}

#[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
impl NamedProvider {
    async fn get_initial_result_set(&self, _terms: Vec<String>) -> Vec<String> {
        tokio::time::sleep(self.delay).await;
        vec![format!("{}-1", self.label)]
    }

    fn get_subsearch_result_set(&self, previous: Vec<String>, _terms: Vec<String>) -> Vec<String> {
        previous
    }

    fn get_result_metas(&self, ids: Vec<String>) -> Vec<HashMap<String, OwnedValue>> {
        ids.into_iter()
            .map(|id| {
                let mut meta = HashMap::new();
                for (key, value) in [("id", id), ("name", self.label.to_owned())] {
                    meta.insert(
                        key.to_owned(),
                        OwnedValue::try_from(Value::from(value)).unwrap(),
                    );
                }
                meta
            })
            .collect()
    }

    async fn activate_result(&self, _id: String, _terms: Vec<String>, _timestamp: u32) {
        tokio::time::sleep(self.delay).await;
    }

    fn launch_search(&self, _terms: Vec<String>, _timestamp: u32) {}
}

async fn serve_named(
    address: &str,
    label: &'static str,
    delay: Duration,
) -> (zbus::Connection, ProviderInfo) {
    let bus_name = format!("org.mock.{label}");
    let object_path = format!("/org/mock/{label}");
    let connection = zbus::connection::Builder::address(address)
        .unwrap()
        .name(bus_name.as_str())
        .unwrap()
        .serve_at(object_path.as_str(), NamedProvider { label, delay })
        .unwrap()
        .build()
        .await
        .unwrap();
    let info = ProviderInfo {
        id: format!("org.mock.{label}"),
        desktop_id: Some(format!("org.mock.{label}.desktop")),
        bus_name,
        object_path,
        version: 2,
        default_disabled: label.starts_with("Opt"),
    };
    (connection, info)
}

/// Asks for the rest of a search until every provider has answered or timed
/// out, and returns the last answer's groups.
async fn finished(
    state: &Arc<RwLock<EngineState>>,
    mut answer: Response,
) -> Vec<compass_ipc::SearchProviderGroup> {
    loop {
        match answer {
            Response::SearchProviderResults { groups, more: None } => return groups,
            Response::SearchProviderResults {
                more: Some(cursor), ..
            } => answer = handle(state, Request::MoreSearchProviderResults { cursor }).await,
            other => panic!("unexpected SearchProviders answer: {other:?}"),
        }
    }
}

/// GNOME's switches decide which providers answer and in what order, and a
/// provider slower than the timeout is left out without holding back the
/// others: the answer comes well before the slow one would have.
#[tokio::test]
async fn gnome_switches_order_and_a_slow_provider_shape_the_answer() {
    let Some(bus) = bus::start_or_skip("gnome_switches_order_and_a_slow_provider_shape_the_answer")
    else {
        return;
    };
    let mut servers = Vec::new();
    let mut providers = Vec::new();
    for (label, delay) in [
        ("Files", Duration::ZERO),
        ("Calculator", Duration::ZERO),
        ("OptIn", Duration::ZERO),
        ("OptOut", Duration::ZERO),
        ("Slow", Duration::from_secs(10)),
    ] {
        let (connection, info) = serve_named(bus.address(), label, delay).await;
        servers.push(connection);
        providers.push(info);
    }
    let client_conn = zbus::connection::Builder::address(bus.address())
        .unwrap()
        .build()
        .await
        .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let index = AppIndex::builder().dir(dir.path()).build();
    let frecency = Box::new(JsonFrecencyStore::in_memory(Arc::new(SystemClock)));
    let state = Arc::new(RwLock::new(EngineState::with_index(
        index,
        frecency,
        SocketPath::exact(dir.path().join("ipc.sock")),
        50,
    )));
    let gnome = GnomeSearchSettings {
        disable_external: false,
        disabled: vec!["org.mock.Files.desktop".to_owned()],
        enabled: vec!["org.mock.OptIn.desktop".to_owned()],
        sort_order: vec![
            "org.mock.OptIn.desktop".to_owned(),
            "org.mock.Files.desktop".to_owned(),
        ],
    };
    state
        .read()
        .await
        .set_search_providers(providers, Some(client_conn), Some(gnome))
        .await;

    match handle(&state, Request::ListSearchProviders).await {
        Response::SearchProviders { providers } => {
            let enabled: Vec<_> = providers
                .iter()
                .map(|provider| (provider.id.as_str(), provider.enabled))
                .collect();
            assert_eq!(
                enabled,
                [
                    ("org.mock.Calculator", true),
                    ("org.mock.Files", false),
                    ("org.mock.OptIn", true),
                    ("org.mock.OptOut", false),
                    ("org.mock.Slow", true),
                ]
            );
        }
        other => panic!("unexpected ListSearchProviders answer: {other:?}"),
    }

    let started = Instant::now();
    let answer = handle(
        &state,
        Request::SearchProviders {
            query: "anything".to_owned(),
        },
    )
    .await;
    let groups = finished(&state, answer).await;
    let waited = started.elapsed();
    let order: Vec<_> = groups
        .iter()
        .map(|group| group.provider_id.as_str())
        .collect();
    // `sort-order` first (OptIn; Files is disabled), then the rest by desktop
    // id; Slow timed out.
    assert_eq!(order, ["org.mock.OptIn", "org.mock.Calculator"]);
    assert!(
        waited < Duration::from_secs(5),
        "the answer waited {waited:?} for the slow provider"
    );

    let refused = handle(
        &state,
        Request::ActivateSearchProviderResult {
            provider_id: "org.mock.Files".to_owned(),
            result_id: "Files-1".to_owned(),
            terms: Vec::new(),
        },
    )
    .await;
    assert!(
        matches!(refused, Response::Error(ref error) if error.kind == compass_ipc::ErrorKind::BadRequest),
        "a provider GNOME has disabled is not activated: {refused:?}"
    );

    drop(servers);
}

/// A provider that has answered is shown before one that never answers has used
/// up its time, and opening a result in an application slower than that time
/// is acknowledged, not reported as a failure.
#[tokio::test]
async fn an_answer_is_shown_while_a_provider_that_never_answers_is_still_asked() {
    let Some(bus) =
        bus::start_or_skip("an_answer_is_shown_while_a_provider_that_never_answers_is_still_asked")
    else {
        return;
    };
    let (_files, files) = serve_named(bus.address(), "Files", Duration::ZERO).await;
    let (_never, never) = serve_named(bus.address(), "Never", Duration::from_secs(3600)).await;
    let client_conn = zbus::connection::Builder::address(bus.address())
        .unwrap()
        .build()
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(RwLock::new(EngineState::with_index(
        AppIndex::builder().dir(dir.path()).build(),
        Box::new(JsonFrecencyStore::in_memory(Arc::new(SystemClock))),
        SocketPath::exact(dir.path().join("ipc.sock")),
        50,
    )));
    state
        .read()
        .await
        .set_search_providers(vec![never, files], Some(client_conn), None)
        .await;

    let started = Instant::now();
    let first = handle(
        &state,
        Request::SearchProviders {
            query: "anything".to_owned(),
        },
    )
    .await;
    let waited = started.elapsed();
    let Response::SearchProviderResults { groups, more } = first else {
        panic!("unexpected SearchProviders answer: {first:?}");
    };
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].provider_id, "org.mock.Files");
    assert!(
        waited < compass_search_provider::DEFAULT_TIMEOUT,
        "the answer waited {waited:?}, until the other provider timed out"
    );
    let cursor = more.expect("the other provider is still being asked");
    let rest = handle(&state, Request::MoreSearchProviderResults { cursor }).await;
    assert_eq!(
        rest,
        Response::SearchProviderResults { groups, more: None },
        "a provider that timed out ends the search and keeps the other's results"
    );

    // Replacing a search ends it at once for whoever still waits on it.
    let ask = |query: &str| {
        handle(
            &state,
            Request::SearchProviders {
                query: query.to_owned(),
            },
        )
    };
    let Response::SearchProviderResults {
        more: Some(stale), ..
    } = ask("something").await
    else {
        panic!("the provider that never answers is still being asked");
    };
    ask("else").await;
    let refused = handle(&state, Request::MoreSearchProviderResults { cursor: stale }).await;
    assert!(
        matches!(refused, Response::Error(ref error) if error.kind == compass_ipc::ErrorKind::BadRequest),
        "{refused:?}"
    );

    let opened = handle(
        &state,
        Request::ActivateSearchProviderResult {
            provider_id: "org.mock.Never".to_owned(),
            result_id: "Never-1".to_owned(),
            terms: vec!["anything".to_owned()],
        },
    )
    .await;
    assert!(matches!(opened, Response::Ack), "{opened:?}");
}

/// A provider the bus does not know (a Flatpak without its `--talk-name`) is
/// not asked again on every keystroke: it is marked unreachable, listed with
/// its bus name, and left alone even once it appears, until a rescan.
#[tokio::test]
async fn a_provider_the_bus_does_not_know_is_skipped_until_rescan() {
    let Some(bus) = bus::start_or_skip("a_provider_the_bus_does_not_know_is_skipped_until_rescan")
    else {
        return;
    };
    let client_conn = zbus::connection::Builder::address(bus.address())
        .unwrap()
        .build()
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(RwLock::new(EngineState::with_index(
        AppIndex::builder().dir(dir.path()).build(),
        Box::new(JsonFrecencyStore::in_memory(Arc::new(SystemClock))),
        SocketPath::exact(dir.path().join("ipc.sock")),
        50,
    )));
    let provider = ProviderInfo {
        id: "org.mock.Late".to_owned(),
        desktop_id: Some("org.mock.Late.desktop".to_owned()),
        bus_name: "org.mock.Late".to_owned(),
        object_path: "/org/mock/Late".to_owned(),
        version: 2,
        default_disabled: false,
    };
    state
        .read()
        .await
        .set_search_providers(vec![provider], Some(client_conn), None)
        .await;
    let search = |query: &str| {
        handle(
            &state,
            Request::SearchProviders {
                query: query.to_owned(),
            },
        )
    };
    let listed_bus_name = || async {
        match handle(&state, Request::ListSearchProviders).await {
            Response::SearchProviders { providers } => providers[0].unreachable_bus_name.clone(),
            other => panic!("unexpected ListSearchProviders answer: {other:?}"),
        }
    };

    assert_eq!(listed_bus_name().await, None);
    let first = search("budget").await;
    assert!(matches!(&first, Response::SearchProviderResults { groups, .. } if groups.is_empty()));
    assert_eq!(listed_bus_name().await.as_deref(), Some("org.mock.Late"));

    let (_late, _) = serve_named(bus.address(), "Late", Duration::ZERO).await;
    match search("budget plan").await {
        Response::SearchProviderResults { groups, .. } => {
            assert!(
                groups.is_empty(),
                "the unreachable provider was queried again"
            );
        }
        other => panic!("unexpected SearchProviders answer: {other:?}"),
    }
}

/// Collects what a `tracing_subscriber` layer writes.
#[derive(Clone, Default)]
struct LogBuffer(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogBuffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Property: a provider that answers is logged by id and result count, and the
/// log never carries the query, a result's name or a result's id.
/// `scripts/vmtest/gnomeos-search-providers.sh` reads this exact line.
#[tokio::test]
async fn an_answer_is_logged_as_a_count_without_the_query_or_the_results() {
    let Some(bus) =
        bus::start_or_skip("an_answer_is_logged_as_a_count_without_the_query_or_the_results")
    else {
        return;
    };
    let _server = zbus::connection::Builder::address(bus.address())
        .unwrap()
        .name("org.mock.Letters")
        .unwrap()
        .serve_at(
            "/org/mock/Letters",
            MockProvider {
                calls: Arc::default(),
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();
    let client = zbus::connection::Builder::address(bus.address())
        .unwrap()
        .build()
        .await
        .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(RwLock::new(EngineState::with_index(
        AppIndex::builder().dir(dir.path()).build(),
        Box::new(JsonFrecencyStore::in_memory(Arc::new(SystemClock))),
        SocketPath::exact(dir.path().join("ipc.sock")),
        50,
    )));
    let provider = ProviderInfo {
        id: "org.mock.Letters".to_owned(),
        desktop_id: Some("org.mock.Letters.desktop".to_owned()),
        bus_name: "org.mock.Letters".to_owned(),
        object_path: "/org/mock/Letters".to_owned(),
        version: 2,
        default_disabled: false,
    };
    state
        .read()
        .await
        .set_search_providers(vec![provider], Some(client), None)
        .await;

    let buffer = LogBuffer::default();
    let writer = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter("info,compass::serve::search_providers=debug")
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);
    let answer = handle(
        &state,
        Request::SearchProviders {
            query: "budget".to_owned(),
        },
    )
    .await;
    drop(guard);

    assert!(
        matches!(&answer, Response::SearchProviderResults { groups, .. } if groups[0].results.len() == 2),
        "{answer:?}"
    );
    let log = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    assert!(
        log.contains("search provider answered provider=org.mock.Letters results=2\n"),
        "{log:?}"
    );
    for private in ["budget", "Letter doc", "doc-1", "letter.odt"] {
        assert!(!log.contains(private), "{private:?} was logged: {log}");
    }
}
