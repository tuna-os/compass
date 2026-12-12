//! End-to-end engine handling of `SearchProvider2` IPC requests against a
//! private session bus: search, `GetSubsearchResultSet` refinement,
//! activation, `LaunchSearch`, and self-exclusion.

#[path = "../../compass-search-provider/tests/support/bus.rs"]
#[allow(dead_code)]
mod bus;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use compass::serve::{EngineState, handle};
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

    state.read().await.set_search_providers(
        vec![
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
    );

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
        Response::SearchProviderResults { groups } => {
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
        Response::SearchProviderResults { groups } => {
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
