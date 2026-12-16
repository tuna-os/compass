//! Other applications' search results in the root list.
//!
//! Every `org.gnome.Shell.SearchProvider2` provider installed on the machine
//! is asked, through [`compass_search_provider`], and its answer is passed on
//! untouched: this module knows no provider by name. Which providers are
//! asked is every one discovered except Compass's own, which would answer
//! itself; a setting to switch some off is a separate change.
//!
//! Providers are rediscovered on each search. Reading a handful of small
//! description files is cheaper than getting a stale list wrong after an
//! install.

use compass_ipc::{ErrorKind, ProtocolError, ProviderGroup, ProviderHit, ProviderIcon, Response};
use compass_search_provider::{Icon, ProviderInfo, SearchProviders, terms};
use tokio::sync::OnceCell;

/// The session-bus client, connected on first use. `None` when there is no
/// session bus, so the root list simply has no provider rows.
static CLIENT: OnceCell<Option<SearchProviders>> = OnceCell::const_new();

async fn client() -> Option<&'static SearchProviders> {
    CLIENT
        .get_or_init(|| async {
            match zbus::Connection::session().await {
                Ok(connection) => Some(SearchProviders::new(connection)),
                Err(error) => {
                    tracing::info!(%error, "no session bus; search providers are off");
                    None
                }
            }
        })
        .await
        .as_ref()
}

/// Every provider worth asking: the installed ones but Compass itself.
async fn installed() -> Vec<ProviderInfo> {
    let dirs = compass_core::xdg_dirs::data_dirs();
    let found = tokio::task::spawn_blocking(move || compass_search_provider::discover(&dirs))
        .await
        .unwrap_or_default();
    found
        .into_iter()
        .filter(|provider| provider.bus_name != crate::shell_search::BUS_NAME)
        .collect()
}

/// What to call a provider in a heading: its application's desktop id
/// without the suffix, else the provider's own id.
fn title(provider: &ProviderInfo) -> String {
    provider
        .desktop_id
        .as_deref()
        .map(|id| id.strip_suffix(".desktop").unwrap_or(id))
        .unwrap_or(provider.id.as_str())
        .to_owned()
}

fn hit(meta: compass_search_provider::ResultMeta) -> ProviderHit {
    ProviderHit {
        id: meta.id,
        name: meta.name,
        description: meta.description.filter(|line| !line.is_empty()),
        icon: meta.icon.map(|icon| match icon {
            Icon::Themed(name) => ProviderIcon::Themed(name),
            Icon::File(path) => ProviderIcon::File(path),
        }),
    }
}

/// Answers [`compass_ipc::Request::SearchProviders`].
pub(super) async fn search(query: &str) -> Response {
    let terms = terms(query);
    if terms.is_empty() {
        return Response::ProviderResults { groups: vec![] };
    }
    let Some(client) = client().await else {
        return Response::ProviderResults { groups: vec![] };
    };
    let providers = installed().await;
    let groups = client
        .search(&providers, &terms)
        .await
        .into_iter()
        .map(|answer| ProviderGroup {
            title: title(&answer.provider),
            provider: answer.provider.id,
            results: answer.results.into_iter().map(hit).collect(),
        })
        .collect();
    Response::ProviderResults { groups }
}

/// Which call to make on a provider.
pub(super) enum Call {
    /// `ActivateResult` with this result id.
    Activate(String),
    /// `LaunchSearch`.
    LaunchSearch,
}

/// Answers [`compass_ipc::Request::ActivateProviderResult`] and
/// [`compass_ipc::Request::LaunchProviderSearch`].
pub(super) async fn call(provider: &str, query: &str, call: Call) -> Response {
    let Some(client) = client().await else {
        return Response::Error(ProtocolError::new(
            ErrorKind::Unsupported,
            "there is no session bus to reach the search provider on",
        ));
    };
    let Some(info) = installed().await.into_iter().find(|info| info.id == provider) else {
        return Response::Error(ProtocolError::new(
            ErrorKind::BadRequest,
            format!("no search provider named {provider:?} is installed"),
        ));
    };
    let terms = terms(query);
    let result = match &call {
        Call::Activate(id) => client.activate(&info, id, &terms, 0).await,
        Call::LaunchSearch => client.launch_search(&info, &terms, 0).await,
    };
    match result {
        Ok(()) => Response::Ack,
        Err(error) => Response::Error(ProtocolError::new(
            ErrorKind::Unsupported,
            format!("the search provider did not answer: {error}"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(desktop_id: Option<&str>) -> ProviderInfo {
        ProviderInfo {
            id: "org.example.App.search-provider".into(),
            desktop_id: desktop_id.map(str::to_owned),
            bus_name: "org.example.App".into(),
            object_path: "/org/example/App".into(),
            version: 2,
        }
    }

    #[test]
    fn a_provider_is_titled_by_its_application_else_its_id() {
        assert_eq!(
            title(&info(Some("org.example.App.desktop"))),
            "org.example.App"
        );
        assert_eq!(title(&info(Some("plain"))), "plain");
        assert_eq!(title(&info(None)), "org.example.App.search-provider");
    }

    #[test]
    fn a_blank_description_is_no_description() {
        let meta = compass_search_provider::ResultMeta {
            id: "1".into(),
            name: "One".into(),
            description: Some(String::new()),
            icon: Some(Icon::Themed("x".into())),
        };
        let hit = hit(meta);
        assert_eq!(hit.description, None);
        assert_eq!(hit.icon, Some(ProviderIcon::Themed("x".into())));
    }

    #[tokio::test]
    async fn a_blank_query_asks_nobody() {
        let Response::ProviderResults { groups } = search("   ").await else {
            panic!("not provider results");
        };
        assert!(groups.is_empty());
    }
}
