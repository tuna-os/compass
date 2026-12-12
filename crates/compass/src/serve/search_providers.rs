//! External `org.gnome.Shell.SearchProvider2` providers: discovery,
//! concurrent D-Bus querying with `GetSubsearchResultSet` refinement,
//! activation and `LaunchSearch`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock as SyncRwLock};
use std::time::{Duration, Instant};

use compass_core::root_items::RootConfig;
use compass_core::search_providers::{is_provider_enabled, is_subsearch};
use compass_ipc::{
    ErrorKind, ProtocolError, Request, Response, SearchProviderGroup, SearchProviderHit,
    SearchProviderIcon, SearchProviderSummary,
};
use compass_search_provider::{Icon, ProviderInfo, SearchProviders};
use tokio::sync::{Mutex, RwLock};

use super::EngineState;

/// How long cached `GetInitialResultSet` / `GetSubsearchResultSet` ids stay
/// eligible for refinement before a fresh `GetInitialResultSet` is issued.
const SUBSEARCH_TTL: Duration = Duration::from_secs(30);

#[derive(Debug)]
struct ProviderState {
    providers: Vec<ProviderInfo>,
    root_config: RootConfig,
}

#[derive(Debug)]
struct SubsearchCache {
    terms: Vec<String>,
    ids: HashMap<String, Vec<String>>,
    updated_at: Instant,
}

/// Engine-side manager for external `SearchProvider2` providers.
pub struct SearchProviderService {
    data_roots: Vec<PathBuf>,
    state: SyncRwLock<ProviderState>,
    connection: Mutex<Option<zbus::Connection>>,
    subsearch: Mutex<Option<SubsearchCache>>,
    timeout: Duration,
}

impl std::fmt::Debug for SearchProviderService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let count = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .providers
            .len();
        f.debug_struct("SearchProviderService")
            .field("providers", &count)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl SearchProviderService {
    /// Discovers installed providers from XDG data roots, excluding Compass's
    /// own overview provider so the launcher never queries itself.
    #[must_use]
    pub fn from_environment(root_config: RootConfig) -> Self {
        let data_roots = compass_xdg::data_roots();
        let providers = discover_excluding_self(&data_roots);
        tracing::info!(providers = providers.len(), "discovered search providers");
        Self {
            data_roots,
            state: SyncRwLock::new(ProviderState {
                providers,
                root_config,
            }),
            connection: Mutex::new(None),
            subsearch: Mutex::new(None),
            timeout: compass_search_provider::DEFAULT_TIMEOUT,
        }
    }

    /// An isolated service with no discovered providers, for tests.
    #[must_use]
    pub fn offline() -> Self {
        Self {
            data_roots: Vec::new(),
            state: SyncRwLock::new(ProviderState {
                providers: Vec::new(),
                root_config: RootConfig::default(),
            }),
            connection: Mutex::new(None),
            subsearch: Mutex::new(None),
            timeout: compass_search_provider::DEFAULT_TIMEOUT,
        }
    }

    /// Re-reads `.search-provider.ini` files when backed by environment roots.
    pub fn rescan(&self) {
        if self.data_roots.is_empty() {
            return;
        }
        let providers = discover_excluding_self(&self.data_roots);
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.providers = providers;
    }

    /// Updates the root configuration used to decide which providers are on.
    pub fn set_root_config(&self, root_config: RootConfig) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.root_config = root_config;
    }

    /// Replaces providers and optionally the D-Bus connection, for tests.
    pub fn set_providers(
        &self,
        providers: Vec<ProviderInfo>,
        connection: Option<zbus::Connection>,
    ) {
        {
            let mut guard = self
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.providers = providers
                .into_iter()
                .filter(|p| p.bus_name != crate::shell_search::BUS_NAME)
                .collect();
        }
        if let Ok(mut conn) = self.connection.try_lock() {
            *conn = connection;
        }
        if let Ok(mut cache) = self.subsearch.try_lock() {
            *cache = None;
        }
    }

    /// Every discovered provider and whether it is currently enabled.
    #[must_use]
    pub fn list(&self) -> Vec<SearchProviderSummary> {
        self.rescan();
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .providers
            .iter()
            .map(|provider| SearchProviderSummary {
                id: provider.id.clone(),
                desktop_id: provider.desktop_id.clone(),
                enabled: is_provider_enabled(
                    &guard.root_config,
                    &provider.id,
                    provider.default_disabled,
                ),
            })
            .collect()
    }

    async fn session_connection(&self) -> Option<zbus::Connection> {
        let mut guard = self.connection.lock().await;
        if let Some(conn) = guard.as_ref() {
            return Some(conn.clone());
        }
        match zbus::Connection::session().await {
            Ok(conn) => {
                *guard = Some(conn.clone());
                Some(conn)
            }
            Err(error) => {
                tracing::debug!(%error, "no session bus; external search providers unavailable");
                None
            }
        }
    }

    fn enabled_providers(&self) -> Vec<ProviderInfo> {
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .providers
            .iter()
            .filter(|provider| {
                provider.bus_name != crate::shell_search::BUS_NAME
                    && is_provider_enabled(
                        &guard.root_config,
                        &provider.id,
                        provider.default_disabled,
                    )
            })
            .cloned()
            .collect()
    }

    fn enabled_provider(&self, provider_id: &str) -> Result<ProviderInfo, ProtocolError> {
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(provider) = guard.providers.iter().find(|p| p.id == provider_id) else {
            return Err(ProtocolError::new(
                ErrorKind::BadRequest,
                format!("unknown search provider {provider_id:?}"),
            ));
        };
        if !is_provider_enabled(&guard.root_config, &provider.id, provider.default_disabled) {
            return Err(ProtocolError::new(
                ErrorKind::BadRequest,
                format!("search provider {provider_id:?} is disabled"),
            ));
        }
        Ok(provider.clone())
    }

    /// Queries every enabled provider concurrently, reusing `GetSubsearchResultSet`
    /// when `query` refines the previous query.
    pub async fn search(&self, query: &str) -> Vec<SearchProviderGroup> {
        let terms = compass_search_provider::terms(query);
        if terms.is_empty() {
            *self.subsearch.lock().await = None;
            return Vec::new();
        }
        let active = self.enabled_providers();
        if active.is_empty() {
            *self.subsearch.lock().await = None;
            return Vec::new();
        }
        let Some(connection) = self.session_connection().await else {
            return Vec::new();
        };

        let previous = {
            let cache = self.subsearch.lock().await;
            cache
                .as_ref()
                .filter(|c| {
                    c.updated_at.elapsed() < SUBSEARCH_TTL && is_subsearch(&c.terms, &terms)
                })
                .map(|c| c.ids.clone())
                .unwrap_or_default()
        };

        let client = SearchProviders::new(connection).with_timeout(self.timeout);
        let answers = client
            .search_with_previous(&active, &terms, &previous)
            .await;

        let mut next_ids = HashMap::with_capacity(answers.len());
        let mut groups = Vec::with_capacity(answers.len());
        for (answer, raw_ids) in answers {
            next_ids.insert(answer.provider.id.clone(), raw_ids);
            groups.push(SearchProviderGroup {
                provider_id: answer.provider.id,
                desktop_id: answer.provider.desktop_id,
                results: answer
                    .results
                    .into_iter()
                    .map(|meta| SearchProviderHit {
                        id: meta.id,
                        name: meta.name,
                        description: meta.description,
                        icon: meta.icon.map(|icon| match icon {
                            Icon::Themed(name) => SearchProviderIcon::Themed(name),
                            Icon::File(path) => SearchProviderIcon::File(path),
                        }),
                    })
                    .collect(),
            });
        }

        *self.subsearch.lock().await = Some(SubsearchCache {
            terms,
            ids: next_ids,
            updated_at: Instant::now(),
        });

        groups
    }

    async fn provider_client(
        &self,
        provider_id: &str,
    ) -> Result<(ProviderInfo, SearchProviders), ProtocolError> {
        let provider = self.enabled_provider(provider_id)?;
        let Some(connection) = self.session_connection().await else {
            return Err(ProtocolError::new(
                ErrorKind::Unsupported,
                "session D-Bus is unavailable",
            ));
        };
        Ok((
            provider,
            SearchProviders::new(connection).with_timeout(self.timeout),
        ))
    }

    /// Calls `ActivateResult` on `provider_id`.
    pub async fn activate(
        &self,
        provider_id: &str,
        result_id: &str,
        terms: &[String],
    ) -> Result<(), ProtocolError> {
        let (provider, client) = self.provider_client(provider_id).await?;
        client
            .activate(&provider, result_id, terms, 0)
            .await
            .map_err(|err| {
                ProtocolError::new(
                    ErrorKind::Internal,
                    format!("could not open the search result: {err}"),
                )
            })
    }

    /// Calls `LaunchSearch` on `provider_id`.
    pub async fn launch_search(
        &self,
        provider_id: &str,
        terms: &[String],
    ) -> Result<(), ProtocolError> {
        let (provider, client) = self.provider_client(provider_id).await?;
        client
            .launch_search(&provider, terms, 0)
            .await
            .map_err(|err| {
                ProtocolError::new(
                    ErrorKind::Internal,
                    format!("could not open the search provider: {err}"),
                )
            })
    }
}

fn discover_excluding_self(data_roots: &[PathBuf]) -> Vec<ProviderInfo> {
    compass_search_provider::discover(data_roots)
        .into_iter()
        .filter(|provider| provider.bus_name != crate::shell_search::BUS_NAME)
        .collect()
}

/// Handles `SearchProvider2` discovery, search and activation requests.
pub(super) async fn handle(state: &Arc<RwLock<EngineState>>, request: Request) -> Response {
    let service = Arc::clone(&state.read().await.search_providers);
    match request {
        Request::ListSearchProviders => Response::SearchProviders {
            providers: service.list(),
        },
        Request::SearchProviders { query } => Response::SearchProviderResults {
            groups: service.search(&query).await,
        },
        Request::ActivateSearchProviderResult {
            provider_id,
            result_id,
            terms,
        } => match service.activate(&provider_id, &result_id, &terms).await {
            Ok(()) => Response::Ack,
            Err(err) => Response::Error(err),
        },
        Request::LaunchSearchProvider { provider_id, terms } => {
            match service.launch_search(&provider_id, &terms).await {
                Ok(()) => Response::Ack,
                Err(err) => Response::Error(err),
            }
        }
        _ => Response::Error(ProtocolError::new(
            ErrorKind::BadRequest,
            "not a search provider request",
        )),
    }
}
