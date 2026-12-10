//! Compass as a search provider for a desktop overview.
//!
//! GNOME Shell, and any shell that speaks `org.gnome.Shell.SearchProvider2`,
//! can show Compass results next to its own. The shell only asks once the
//! user has switched the provider on: `org.tunaos.compass.search-provider.ini`
//! ships with `DefaultDisabled=true`, and `org.gnome.desktop.search-providers`
//! `enabled` is the switch. This module just answers.
//!
//! # What is offered
//!
//! Built-in commands, extension commands and quicklinks, by name
//! ([`EngineState::shell_query`](crate::serve::EngineState::shell_query)).
//! Never clipboard history, window titles, snippets' text, files or AI
//! answers: a provider's results go to whichever shell asks, so only the
//! catalogue of things Compass can run is offered, and each is a title and the
//! line under it.
//!
//! # Cold start
//!
//! The bus name is claimed as soon as the engine has its state, and
//! `org.tunaos.compass.SearchProvider.service` lets the bus start
//! `compass start --hidden` for a shell that asks while Compass is not
//! running. The shell queues its call until the name is owned.

use std::sync::Arc;

use compass_ipc::Request;
use compass_search_provider::serve::{self, Backend, Item, Provider};
use tokio::sync::RwLock;

use crate::serve::EngineState;

/// The well-known name the provider owns; named in the `.ini` and the
/// activation file, and covered by the Flatpak's `org.tunaos.compass.*`.
pub const BUS_NAME: &str = "org.tunaos.compass.SearchProvider";
/// The object that serves the interface.
pub const OBJECT_PATH: &str = "/org/tunaos/compass/SearchProvider";
/// The icon each result shows.
const ICON: &str = "org.tunaos.compass";

/// Answers the shell from the engine's state.
pub struct EngineBackend {
    state: Arc<RwLock<EngineState>>,
}

impl std::fmt::Debug for EngineBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineBackend").finish_non_exhaustive()
    }
}

impl EngineBackend {
    /// A backend over `state`.
    #[must_use]
    pub fn new(state: Arc<RwLock<EngineState>>) -> Self {
        Self { state }
    }
}

impl Backend for EngineBackend {
    async fn search(&self, terms: &[String]) -> Vec<Item> {
        let text = terms.join(" ");
        self.state
            .read()
            .await
            .shell_query(&text)
            .into_iter()
            .map(|hit| Item {
                id: hit.id,
                name: hit.title,
                description: hit.subtitle.filter(|line| !line.is_empty()),
            })
            .collect()
    }

    async fn activate(&self, id: &str) {
        let response = crate::serve::launch_entrypoint(&self.state, id.to_owned()).await;
        if let compass_ipc::Response::Error(error) = response {
            tracing::warn!(?error, "the overview asked for a result that would not run");
        }
    }

    async fn launch_search(&self, _terms: &[String]) {
        // The window cannot be given a query to show yet, so it opens empty.
        let response = crate::serve::handle(&self.state, Request::Show).await;
        if let compass_ipc::Response::Error(error) = response {
            tracing::warn!(
                ?error,
                "the overview asked for the launcher and it would not open"
            );
        }
    }
}

/// Serves the provider on the session bus until the engine stops.
pub async fn run(state: Arc<RwLock<EngineState>>) {
    let connection = match zbus::Connection::session().await {
        Ok(connection) => connection,
        Err(error) => {
            tracing::info!(%error, "no session bus; the overview search provider is off");
            return;
        }
    };
    let provider = Provider::new(EngineBackend::new(state), ICON);
    if let Err(error) = serve::serve(&connection, provider, OBJECT_PATH, BUS_NAME).await {
        tracing::warn!(%error, "could not serve the overview search provider");
        return;
    }
    tracing::info!(bus_name = BUS_NAME, "serving the overview search provider");
    // The connection owns the name; keep it alive.
    std::future::pending::<()>().await;
}
