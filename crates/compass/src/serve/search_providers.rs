//! Other applications' `org.gnome.Shell.SearchProvider2` providers, the ones
//! GNOME Shell's overview searches: discovery, GNOME's switches
//! (`org.gnome.desktop.search-providers`), concurrent D-Bus querying with
//! `GetSubsearchResultSet` refinement, activation and `LaunchSearch`.
//!
//! Which providers are on and in what order is `compass_core::search_providers`'
//! policy. Compass's own overview provider and providers without a
//! `DesktopId` (GNOME Shell skips those too) are never listed. A provider that
//! does not answer within the client's timeout is left out of that answer;
//! the launcher shows its own results meanwhile.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, RwLock as SyncRwLock};
use std::time::{Duration, Instant};

use compass_core::root_items::RootConfig;
use compass_core::search_providers::{
    GnomeSearchSettings, gnome_enables, is_compass_itself, is_installed_store_hit,
    is_provider_enabled, is_subsearch, sort_providers,
};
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

/// How long GNOME's switches are trusted before they are read again, so a
/// change in GNOME Settings shows up within a few keystrokes without asking
/// the portal on every one.
const GNOME_SETTINGS_TTL: Duration = Duration::from_secs(5);

/// GNOME's switches as last read.
#[derive(Debug, Default)]
struct GnomeCache {
    settings: Option<GnomeSearchSettings>,
    read_at: Option<Instant>,
    /// Set by tests: never read the desktop's own settings.
    pinned: bool,
}

#[derive(Debug)]
struct ProviderState {
    providers: Vec<ProviderInfo>,
    root_config: RootConfig,
    /// Provider ids whose bus name the bus did not know (`ServiceUnknown`),
    /// skipped until the next rescan so a provider the sandbox cannot reach
    /// costs one warning, not one per keystroke.
    unreachable: HashSet<String>,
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
    gnome: Mutex<GnomeCache>,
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
        let providers = discover_others(&data_roots);
        tracing::info!(providers = providers.len(), "discovered search providers");
        Self {
            data_roots,
            state: SyncRwLock::new(ProviderState {
                providers,
                root_config,
                unreachable: HashSet::new(),
            }),
            connection: Mutex::new(None),
            subsearch: Mutex::new(None),
            gnome: Mutex::new(GnomeCache::default()),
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
                unreachable: HashSet::new(),
            }),
            connection: Mutex::new(None),
            subsearch: Mutex::new(None),
            gnome: Mutex::new(GnomeCache::default()),
            timeout: compass_search_provider::DEFAULT_TIMEOUT,
        }
    }

    /// Re-reads `.search-provider.ini` files when backed by environment roots.
    pub fn rescan(&self) {
        if self.data_roots.is_empty() {
            return;
        }
        let providers = discover_others(&self.data_roots);
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.providers = providers;
        guard.unreachable.clear();
    }

    /// Updates the root configuration used to decide which providers are on.
    pub fn set_root_config(&self, root_config: RootConfig) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.root_config = root_config;
    }

    /// Replaces providers, the D-Bus connection and GNOME's switches, for
    /// tests. The providers are filtered as discovered ones are.
    pub async fn set_providers(
        &self,
        providers: Vec<ProviderInfo>,
        connection: Option<zbus::Connection>,
        gnome: Option<GnomeSearchSettings>,
    ) {
        {
            let mut guard = self
                .state
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.providers = providers.into_iter().filter(is_other_application).collect();
            guard.providers.sort_by(|a, b| a.id.cmp(&b.id));
            guard.unreachable.clear();
        }
        *self.connection.lock().await = connection;
        *self.subsearch.lock().await = None;
        *self.gnome.lock().await = GnomeCache {
            settings: gnome,
            read_at: None,
            pinned: true,
        };
    }

    /// GNOME's switches, read again when the last read is older than
    /// [`GNOME_SETTINGS_TTL`].
    async fn gnome_settings(&self) -> Option<GnomeSearchSettings> {
        let mut cache = self.gnome.lock().await;
        let fresh = cache
            .read_at
            .is_some_and(|at| at.elapsed() < GNOME_SETTINGS_TTL);
        if !cache.pinned && !fresh {
            cache.settings = match self.session_connection().await {
                Some(connection) => {
                    compass_platform_linux::gnome_search::read_search_settings(&connection).await
                }
                None => None,
            };
            cache.read_at = Some(Instant::now());
        }
        cache.settings.clone()
    }

    /// Every discovered provider and whether it is currently enabled.
    pub async fn list(&self) -> Vec<SearchProviderSummary> {
        self.rescan();
        let gnome = self.gnome_settings().await;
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
                enabled: is_enabled(&guard.root_config, gnome.as_ref(), provider),
                unreachable_bus_name: guard
                    .unreachable
                    .contains(&provider.id)
                    .then(|| provider.bus_name.clone()),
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

    /// The providers to search, in GNOME's `sort-order`.
    fn enabled_providers(&self, gnome: Option<&GnomeSearchSettings>) -> Vec<ProviderInfo> {
        let guard = self
            .state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut active: Vec<ProviderInfo> = guard
            .providers
            .iter()
            .filter(|provider| !guard.unreachable.contains(&provider.id))
            .filter(|provider| is_enabled(&guard.root_config, gnome, provider))
            .cloned()
            .collect();
        drop(guard);
        let sort_order = gnome.map_or(&[][..], |gnome| gnome.sort_order.as_slice());
        sort_providers(&mut active, sort_order, |provider| {
            (provider.desktop_id.as_deref(), provider.id.as_str())
        });
        active
    }

    async fn enabled_provider(&self, provider_id: &str) -> Result<ProviderInfo, ProtocolError> {
        let gnome = self.gnome_settings().await;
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
        if !is_enabled(&guard.root_config, gnome.as_ref(), provider) {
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
        let gnome = self.gnome_settings().await;
        let active = self.enabled_providers(gnome.as_ref());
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
        let (answers, unknown) = client.search_reporting(&active, &terms, &previous).await;
        self.remember_unreachable(&active, &unknown);

        let mut next_ids = HashMap::with_capacity(answers.len());
        let mut groups = Vec::with_capacity(answers.len());
        for (answer, raw_ids) in answers {
            // Counts only: the query and the results are the user's.
            // scripts/vmtest/gnomeos-search-providers.sh reads this line.
            tracing::debug!(
                provider = %answer.provider.id,
                results = answer.results.len(),
                "search provider answered"
            );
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

    fn remember_unreachable(&self, active: &[ProviderInfo], unknown: &[String]) {
        if unknown.is_empty() {
            return;
        }
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for provider in active.iter().filter(|p| unknown.contains(&p.id)) {
            if guard.unreachable.insert(provider.id.clone()) {
                tracing::warn!(
                    provider = %provider.id,
                    bus_name = %provider.bus_name,
                    "search provider is not reachable; in a Flatpak, grant it with \
                     `flatpak override --talk-name={}`",
                    provider.bus_name
                );
            }
        }
    }

    async fn provider_client(
        &self,
        provider_id: &str,
    ) -> Result<(ProviderInfo, SearchProviders), ProtocolError> {
        let provider = self.enabled_provider(provider_id).await?;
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

fn discover_others(data_roots: &[PathBuf]) -> Vec<ProviderInfo> {
    compass_search_provider::discover(data_roots)
        .into_iter()
        .filter(is_other_application)
        .collect()
}

/// Not Compass itself, and named by a desktop id as GNOME Shell requires.
fn is_other_application(provider: &ProviderInfo) -> bool {
    if is_compass_itself(&provider.bus_name, provider.desktop_id.as_deref()) {
        return false;
    }
    if provider.desktop_id.is_none() {
        tracing::debug!(provider = %provider.id, "skipping a search provider without a DesktopId");
        return false;
    }
    true
}

fn is_enabled(
    config: &RootConfig,
    gnome: Option<&GnomeSearchSettings>,
    provider: &ProviderInfo,
) -> bool {
    is_provider_enabled(
        config,
        &provider.id,
        gnome_enables(
            gnome,
            provider.desktop_id.as_deref(),
            provider.default_disabled,
        ),
    )
}

/// Handles `SearchProvider2` discovery, search and activation requests.
pub(super) async fn handle(state: &Arc<RwLock<EngineState>>, request: Request) -> Response {
    let service = Arc::clone(&state.read().await.search_providers);
    match request {
        Request::ListSearchProviders => Response::SearchProviders {
            providers: service.list().await,
        },
        Request::SearchProviders { query } => {
            let mut groups = service.search(&query).await;
            let guard = state.read().await;
            let index = guard.app_index();
            for group in &mut groups {
                let desktop_id = group.desktop_id.as_deref();
                group
                    .results
                    .retain(|hit| !is_installed_store_hit(index, desktop_id, &hit.id));
            }
            groups.retain(|group| !group.results.is_empty());
            Response::SearchProviderResults { groups }
        }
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
