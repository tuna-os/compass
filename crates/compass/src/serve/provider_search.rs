//! Results from the desktop's search providers, as a section apart from
//! root hits.
//!
//! The engine finds the providers installed on the desktop
//! (`compass_search_provider::discover`), searches them together and opens
//! a result on the provider that returned it. Nothing here ranks provider
//! results against root hits: they travel as their own sections, so root
//! ranking is untouched.
//!
//! Compass's own overview provider ([`crate::shell_search::BUS_NAME`]) is left
//! out, or a search would ask the engine about itself.
//!
//! The session bus is joined on the first request, not at start, and a
//! machine without one answers with no providers rather than an error.

use std::path::PathBuf;
use std::sync::Arc;

use compass_core::provider_results::{ProviderIcon, ProviderRef, ProviderResult, ProviderSection};
use compass_ipc::{ErrorKind, ProtocolError, Request, Response};
use compass_search_provider::{
    Icon, ProviderInfo, ProviderResults, ResultMeta, SearchProviders, terms,
};
use tokio::sync::{OnceCell, RwLock};

use super::EngineState;

/// The session-bus client, shared by every request.
#[derive(Clone, Default)]
pub(super) struct Providers {
    inner: Arc<Inner>,
}

#[derive(Default)]
struct Inner {
    client: OnceCell<Option<SearchProviders>>,
    /// Where descriptions are looked up; `$XDG_DATA_DIRS` when `None`.
    data_dirs: Option<Vec<PathBuf>>,
}

impl Providers {
    /// `client`, reading descriptions from `data_dirs`.
    #[cfg(test)]
    pub(super) fn with_client(client: SearchProviders, data_dirs: Vec<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                client: OnceCell::from(Some(client)),
                data_dirs: Some(data_dirs),
            }),
        }
    }

    async fn client(&self) -> Option<&SearchProviders> {
        self.inner
            .client
            .get_or_init(|| async {
                match zbus::Connection::session().await {
                    Ok(connection) => Some(SearchProviders::new(connection)),
                    Err(error) => {
                        tracing::info!(%error, "no session bus; provider search is off");
                        None
                    }
                }
            })
            .await
            .as_ref()
    }

    /// The providers installed, without Compass's own.
    async fn discover(&self) -> Vec<ProviderInfo> {
        let data_dirs = self
            .inner
            .data_dirs
            .clone()
            .unwrap_or_else(compass_core::xdg_dirs::data_dirs);
        let found =
            tokio::task::spawn_blocking(move || compass_search_provider::discover(&data_dirs))
                .await
                .unwrap_or_default();
        found
            .into_iter()
            .filter(|provider| provider.bus_name != crate::shell_search::BUS_NAME)
            .collect()
    }
}

/// Serves one provider-search request.
pub(super) async fn handle(state: &Arc<RwLock<EngineState>>, request: Request) -> Response {
    // The lock is not held across the bus: a slow provider must not stall
    // queries.
    let providers = state.read().await.provider_search.clone();
    match request {
        Request::ProviderList => Response::ProviderList {
            providers: providers
                .discover()
                .await
                .iter()
                .map(|info| wire_ref(&provider_ref(info)))
                .collect(),
        },
        Request::ProviderSearch { query } => {
            let terms = terms(&query);
            let Some(client) = providers.client().await.filter(|_| !terms.is_empty()) else {
                return Response::ProviderResults {
                    sections: Vec::new(),
                };
            };
            let found = providers.discover().await;
            let sections = client
                .search(&found, &terms)
                .await
                .iter()
                .map(section)
                .map(|section| wire_section(&section))
                .collect();
            Response::ProviderResults { sections }
        }
        Request::ProviderActivate {
            provider_id,
            result_id,
            query,
        } => {
            let Some(client) = providers.client().await else {
                return error(ErrorKind::Internal, "there is no session bus");
            };
            let found = providers.discover().await;
            let Some(provider) = found.iter().find(|info| info.id == provider_id) else {
                return error(
                    ErrorKind::BadRequest,
                    "that search provider is not installed",
                );
            };
            match client
                .activate(provider, &result_id, &terms(&query), 0)
                .await
            {
                Ok(()) => Response::Ack,
                Err(err) => {
                    tracing::warn!(provider = %provider_id, %err, "search provider would not open a result");
                    error(ErrorKind::Internal, "the search provider did not open it")
                }
            }
        }
        _ => error(ErrorKind::BadRequest, "not a provider search request"),
    }
}

fn error(kind: ErrorKind, message: &str) -> Response {
    Response::Error(ProtocolError::new(kind, message))
}

fn provider_ref(info: &ProviderInfo) -> ProviderRef {
    ProviderRef {
        id: info.id.clone(),
        desktop_id: info.desktop_id.clone(),
    }
}

fn result(meta: &ResultMeta) -> ProviderResult {
    ProviderResult {
        id: meta.id.clone(),
        name: meta.name.clone(),
        description: meta.description.clone(),
        icon: meta.icon.as_ref().map(|icon| match icon {
            Icon::Themed(name) => ProviderIcon::Themed(name.clone()),
            Icon::File(path) => ProviderIcon::File(path.clone()),
        }),
    }
}

/// One provider's answer as the engine's own section type.
fn section(answer: &ProviderResults) -> ProviderSection {
    ProviderSection {
        provider: provider_ref(&answer.provider),
        results: answer.results.iter().map(result).collect(),
    }
}

fn wire_ref(provider: &ProviderRef) -> compass_ipc::ProviderEntry {
    compass_ipc::ProviderEntry {
        id: provider.id.clone(),
        desktop_id: provider.desktop_id.clone(),
    }
}

fn wire_section(section: &ProviderSection) -> compass_ipc::ProviderSection {
    compass_ipc::ProviderSection {
        provider: wire_ref(&section.provider),
        results: section
            .results
            .iter()
            .map(|result| compass_ipc::ProviderResult {
                id: result.id.clone(),
                name: result.name.clone(),
                description: result.description.clone(),
                icon: result.icon.as_ref().map(|icon| match icon {
                    ProviderIcon::Themed(name) => compass_ipc::ProviderIcon::Themed(name.clone()),
                    ProviderIcon::File(path) => compass_ipc::ProviderIcon::File(path.clone()),
                }),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::Mutex;
    use std::time::Duration;

    use zbus::zvariant::{OwnedValue, Value};

    use super::*;

    fn info(id: &str) -> ProviderInfo {
        ProviderInfo {
            id: id.to_owned(),
            desktop_id: Some(format!("{id}.desktop")),
            bus_name: format!("org.example.{id}"),
            object_path: "/org/example/SearchProvider".to_owned(),
            version: 2,
            default_disabled: false,
        }
    }

    #[test]
    fn a_provider_answer_maps_onto_the_engines_result_type() {
        let answer = ProviderResults {
            provider: info("notes"),
            results: vec![
                ResultMeta {
                    id: "n1".into(),
                    name: "Shopping".into(),
                    description: Some("Yesterday".into()),
                    icon: Some(Icon::Themed("notes".into())),
                },
                ResultMeta {
                    id: "n2".into(),
                    name: "Plain".into(),
                    description: None,
                    icon: Some(Icon::File("/tmp/a.png".into())),
                },
                ResultMeta {
                    id: "n3".into(),
                    name: "Bare".into(),
                    description: None,
                    icon: None,
                },
            ],
        };
        let section = section(&answer);
        assert_eq!(section.provider.id, "notes");
        assert_eq!(
            section.provider.desktop_id.as_deref(),
            Some("notes.desktop")
        );
        let icons: Vec<_> = section.results.iter().map(|r| r.icon.clone()).collect();
        assert_eq!(
            icons,
            [
                Some(ProviderIcon::Themed("notes".into())),
                Some(ProviderIcon::File("/tmp/a.png".into())),
                None
            ]
        );
        assert_eq!(section.results[0].description.as_deref(), Some("Yesterday"));
        let wire = wire_section(&section);
        assert_eq!(wire.results.len(), 3);
        assert_eq!(wire.results[0].id, "n1");
        assert_eq!(
            wire.results[1].icon,
            Some(compass_ipc::ProviderIcon::File("/tmp/a.png".into()))
        );
    }

    struct Fake {
        calls: Arc<Mutex<Vec<String>>>,
    }

    #[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
    impl Fake {
        fn get_initial_result_set(&self, terms: Vec<String>) -> Vec<String> {
            self.calls.lock().unwrap().push(format!("search {terms:?}"));
            vec!["r1".to_owned()]
        }

        fn get_subsearch_result_set(
            &self,
            previous: Vec<String>,
            _terms: Vec<String>,
        ) -> Vec<String> {
            previous
        }

        fn get_result_metas(&self, ids: Vec<String>) -> Vec<HashMap<String, OwnedValue>> {
            ids.into_iter()
                .map(|id| {
                    [
                        ("id", id.clone()),
                        ("name", format!("Result {id}")),
                        ("description", "From the fake".to_owned()),
                    ]
                    .into_iter()
                    .map(|(key, value)| {
                        (
                            key.to_owned(),
                            OwnedValue::try_from(Value::from(value)).unwrap(),
                        )
                    })
                    .collect()
                })
                .collect()
        }

        fn activate_result(&self, id: String, terms: Vec<String>, _timestamp: u32) {
            self.calls
                .lock()
                .unwrap()
                .push(format!("activate {id} {terms:?}"));
        }

        fn launch_search(&self, _terms: Vec<String>, _timestamp: u32) {}
    }

    struct Bus(Child);

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A private session bus, or `None` without `dbus-daemon`.
    fn private_bus() -> Option<(Bus, String)> {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--print-address", "--nofork"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut line = String::new();
        BufReader::new(child.stdout.take()?)
            .read_line(&mut line)
            .ok()?;
        Some((Bus(child), line.trim().to_owned()))
    }

    #[tokio::test]
    async fn the_engine_discovers_searches_and_activates_through_a_fake_provider() {
        let Some((_bus, address)) = private_bus() else {
            assert!(
                !std::env::var("COMPASS_REQUIRE_DBUS").is_ok_and(|v| v != "0"),
                "dbus-daemon is required"
            );
            eprintln!("skipped: no dbus-daemon");
            return;
        };
        let calls = Arc::new(Mutex::new(Vec::new()));
        let _provider = zbus::connection::Builder::address(address.as_str())
            .unwrap()
            .name("org.example.fake")
            .unwrap()
            .serve_at(
                "/org/example/SearchProvider",
                Fake {
                    calls: Arc::clone(&calls),
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap();

        let data = tempfile::tempdir().unwrap();
        let dir = data.path().join(compass_search_provider::PROVIDERS_SUBDIR);
        std::fs::create_dir_all(&dir).unwrap();
        let ini = |bus: &str| {
            format!(
                "[Shell Search Provider]\nDesktopId=x.desktop\nBusName={bus}\n\
                 ObjectPath=/org/example/SearchProvider\nVersion=2\n"
            )
        };
        std::fs::write(
            dir.join("fake.search-provider.ini"),
            ini("org.example.fake"),
        )
        .unwrap();
        // Compass's own provider is installed too, and must not be asked.
        std::fs::write(
            dir.join("compass.search-provider.ini"),
            ini(crate::shell_search::BUS_NAME),
        )
        .unwrap();

        let connection = zbus::connection::Builder::address(address.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();
        let client = SearchProviders::new(connection).with_timeout(Duration::from_secs(2));
        let state = Arc::new(RwLock::new(EngineState::with_index(
            compass_core::AppIndex::builder().build(),
            Box::new(compass_core::JsonFrecencyStore::in_memory(Arc::new(
                compass_core::SystemClock,
            ))),
            compass_ipc::SocketPath::exact("/nonexistent/ipc.sock"),
            10,
        )));
        state.write().await.provider_search =
            Providers::with_client(client, vec![data.path().to_owned()]);

        let Response::ProviderList { providers } = handle(&state, Request::ProviderList).await
        else {
            panic!("expected the provider list");
        };
        assert_eq!(
            providers.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
            ["fake"]
        );

        let Response::ProviderResults { sections } = handle(
            &state,
            Request::ProviderSearch {
                query: "milk eggs".into(),
            },
        )
        .await
        else {
            panic!("expected results");
        };
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].provider.id, "fake");
        assert_eq!(sections[0].results[0].id, "r1");
        assert_eq!(sections[0].results[0].name, "Result r1");

        let activated = handle(
            &state,
            Request::ProviderActivate {
                provider_id: "fake".into(),
                result_id: "r1".into(),
                query: "milk eggs".into(),
            },
        )
        .await;
        assert_eq!(activated, Response::Ack);
        let unknown = handle(
            &state,
            Request::ProviderActivate {
                provider_id: "nope".into(),
                result_id: "r1".into(),
                query: String::new(),
            },
        )
        .await;
        assert!(matches!(unknown, Response::Error(_)));
        assert_eq!(
            *calls.lock().unwrap(),
            [
                r#"search ["milk", "eggs"]"#.to_owned(),
                r#"activate r1 ["milk", "eggs"]"#.to_owned()
            ]
        );
    }

    #[tokio::test]
    async fn a_blank_query_searches_nothing() {
        let state = Arc::new(RwLock::new(EngineState::with_index(
            compass_core::AppIndex::builder().build(),
            Box::new(compass_core::JsonFrecencyStore::in_memory(Arc::new(
                compass_core::SystemClock,
            ))),
            compass_ipc::SocketPath::exact("/nonexistent/ipc.sock"),
            10,
        )));
        let response = handle(&state, Request::ProviderSearch { query: "  ".into() }).await;
        assert_eq!(
            response,
            Response::ProviderResults {
                sections: Vec::new()
            }
        );
    }
}
