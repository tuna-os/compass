//! Other applications' `org.gnome.Shell.SearchProvider2` providers, the ones
//! GNOME Shell's overview searches: discovery, GNOME's switches
//! (`org.gnome.desktop.search-providers`), concurrent D-Bus querying with
//! `GetSubsearchResultSet` refinement, activation and `LaunchSearch`.
//!
//! Which providers are on and in what order is `compass_core::search_providers`'
//! policy. Compass's own overview provider and providers without a
//! `DesktopId` (GNOME Shell skips those too) are never listed. A provider that
//! does not answer within the client's timeout is left out.
//!
//! No provider waits for another. A search runs in its own task and gathers
//! answers as they arrive; `SearchProviders` is answered with the first, and
//! `MoreSearchProviderResults` with each later one, until every provider has
//! answered or run out of time. Only the latest search runs: a new one stops
//! the one before it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock as SyncRwLock};
use std::time::{Duration, Instant};

use compass_core::root_items::RootConfig;
use compass_core::search_providers::{
    GnomeSearchSettings, gnome_enables, is_compass_itself, is_installed_store_hit,
    is_provider_enabled, is_subsearch, sort_providers,
};
use compass_ipc::{
    ErrorKind, ProtocolError, Request, Response, SearchProviderCursor, SearchProviderGroup,
    SearchProviderHit, SearchProviderIcon, SearchProviderSummary,
};
use compass_search_provider::{
    Icon, ProviderAnswer, ProviderInfo, ProviderResults, SearchProviders,
};
use futures_util::StreamExt;
use tokio::sync::{Mutex, RwLock, watch};
use tokio::task::JoinHandle;

use super::EngineState;

/// How long a search's `GetInitialResultSet` / `GetSubsearchResultSet` ids stay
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

/// The latest search: still running, or kept so that the next query can
/// refine it.
#[derive(Debug)]
struct LatestSearch {
    id: u64,
    terms: Vec<String>,
    started_at: Instant,
    progress: watch::Receiver<Progress>,
    task: JoinHandle<()>,
}

impl Drop for LatestSearch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// What a search's providers have answered so far.
#[derive(Debug, Default)]
struct Progress {
    /// By the provider's position in the search order, which is not the order
    /// of arrival.
    groups: BTreeMap<usize, SearchProviderGroup>,
    /// Every id each provider returned, for `GetSubsearchResultSet`.
    ids: HashMap<String, Vec<String>>,
    /// Every provider has answered or run out of time.
    finished: bool,
}

impl Progress {
    fn answered(&self) -> u32 {
        u32::try_from(self.groups.len()).unwrap_or(u32::MAX)
    }
}

/// The groups so far, and how to ask for the rest while there may be more.
type SearchAnswer = (Vec<SearchProviderGroup>, Option<SearchProviderCursor>);

/// Waits until search `id` has more than `seen` answers or has finished.
async fn next_answer(id: u64, seen: u32, mut progress: watch::Receiver<Progress>) -> SearchAnswer {
    // An error means the search was replaced and nothing more is coming.
    let running = progress
        .wait_for(|progress| progress.finished || progress.answered() > seen)
        .await
        .is_ok();
    let progress = progress.borrow();
    let more = (running && !progress.finished).then(|| SearchProviderCursor {
        search: id,
        answered: progress.answered(),
    });
    (progress.groups.values().cloned().collect(), more)
}

/// Engine-side manager for external `SearchProvider2` providers.
pub struct SearchProviderService {
    data_roots: Vec<PathBuf>,
    state: SyncRwLock<ProviderState>,
    connection: Mutex<Option<zbus::Connection>>,
    latest: Mutex<Option<LatestSearch>>,
    next_search: AtomicU64,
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
            latest: Mutex::new(None),
            next_search: AtomicU64::new(0),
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
            latest: Mutex::new(None),
            next_search: AtomicU64::new(0),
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
        *self.latest.lock().await = None;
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

    /// Starts asking every enabled provider at once, reusing
    /// `GetSubsearchResultSet` when `query` refines the previous query, and
    /// answers as soon as one has results. The rest come from
    /// [`Self::more_results`].
    async fn search(self: &Arc<Self>, query: &str) -> SearchAnswer {
        let terms = compass_search_provider::terms(query);
        if terms.is_empty() {
            *self.latest.lock().await = None;
            return SearchAnswer::default();
        }
        let gnome = self.gnome_settings().await;
        let active = self.enabled_providers(gnome.as_ref());
        if active.is_empty() {
            *self.latest.lock().await = None;
            return SearchAnswer::default();
        }
        let Some(connection) = self.session_connection().await else {
            return SearchAnswer::default();
        };
        let client = SearchProviders::new(connection).with_timeout(self.timeout);

        let mut latest = self.latest.lock().await;
        let previous = latest
            .as_ref()
            .filter(|search| {
                search.started_at.elapsed() < SUBSEARCH_TTL && is_subsearch(&search.terms, &terms)
            })
            .map(|search| search.progress.borrow().ids.clone())
            .unwrap_or_default();
        let id = self.next_search.fetch_add(1, Ordering::Relaxed);
        let (sender, progress) = watch::channel(Progress::default());
        let task =
            tokio::spawn(Arc::clone(self).gather(client, active, terms.clone(), previous, sender));
        *latest = Some(LatestSearch {
            id,
            terms,
            started_at: Instant::now(),
            progress: progress.clone(),
            task,
        });
        drop(latest);
        next_answer(id, 0, progress).await
    }

    /// Waits for providers that had not answered when `cursor` was given out.
    async fn more_results(
        &self,
        cursor: SearchProviderCursor,
    ) -> Result<SearchAnswer, ProtocolError> {
        let progress = self
            .latest
            .lock()
            .await
            .as_ref()
            .filter(|search| search.id == cursor.search)
            .map(|search| search.progress.clone())
            .ok_or_else(|| {
                ProtocolError::new(
                    ErrorKind::BadRequest,
                    "another search has replaced this one",
                )
            })?;
        Ok(next_answer(cursor.search, cursor.answered, progress).await)
    }

    /// Runs one search, publishing each provider's answer as it arrives.
    async fn gather(
        self: Arc<Self>,
        client: SearchProviders,
        active: Vec<ProviderInfo>,
        terms: Vec<String>,
        previous: HashMap<String, Vec<String>>,
        progress: watch::Sender<Progress>,
    ) {
        let answers = client.search_stream(&active, &terms, &previous);
        let mut answers = std::pin::pin!(answers);
        while let Some((position, answer)) = answers.next().await {
            let (results, ids) = match answer {
                ProviderAnswer::Results { results, ids } => (results, ids),
                ProviderAnswer::Unknown => {
                    self.remember_unreachable(&active[position]);
                    continue;
                }
            };
            // Counts only: the query and the results are the user's.
            // scripts/vmtest/gnomeos-search-providers.sh reads this line.
            tracing::debug!(
                provider = %results.provider.id,
                results = results.results.len(),
                "search provider answered"
            );
            progress.send_modify(|progress| {
                progress.ids.insert(results.provider.id.clone(), ids);
                progress.groups.insert(position, group(results));
            });
        }
        progress.send_modify(|progress| progress.finished = true);
    }

    fn remember_unreachable(&self, provider: &ProviderInfo) {
        let mut guard = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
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

fn group(answer: ProviderResults) -> SearchProviderGroup {
    SearchProviderGroup {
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

/// The answer without what root search already lists: software Compass knows
/// to be installed.
async fn results_response(
    state: &Arc<RwLock<EngineState>>,
    (mut groups, more): SearchAnswer,
) -> Response {
    let guard = state.read().await;
    let index = guard.app_index();
    for group in &mut groups {
        let desktop_id = group.desktop_id.as_deref();
        group
            .results
            .retain(|hit| !is_installed_store_hit(index, desktop_id, &hit.id));
    }
    groups.retain(|group| !group.results.is_empty());
    Response::SearchProviderResults { groups, more }
}

/// Handles `SearchProvider2` discovery, search and activation requests.
pub(super) async fn handle(state: &Arc<RwLock<EngineState>>, request: Request) -> Response {
    let service = Arc::clone(&state.read().await.search_providers);
    match request {
        Request::ListSearchProviders => Response::SearchProviders {
            providers: service.list().await,
        },
        Request::SearchProviders { query } => {
            let answer = service.search(&query).await;
            results_response(state, answer).await
        }
        Request::MoreSearchProviderResults { cursor } => match service.more_results(cursor).await {
            Ok(answer) => results_response(state, answer).await,
            Err(err) => Response::Error(err),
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
