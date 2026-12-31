//! Serving `org.gnome.Shell.SearchProvider2`, the opposite direction from the
//! client in the crate root: GNOME Shell, or any desktop overview that speaks
//! the same interface, asks Compass for results.
//!
//! # What may leave the process
//!
//! A provider's results go to whichever shell asks, so the [`Backend`] hands
//! over only an [`Item`]: an id, a name and a one-line description. The crate
//! does not know what Compass keeps, and the backend decides what it offers.
//! The id the shell sends back to `ActivateResult` must be one this provider
//! served from its latest answers; anything else is ignored, so the interface
//! cannot be used to run an arbitrary entrypoint.
//!
//! # The shell's deadline
//!
//! The shell gives a provider about five seconds. A backend that is slower
//! than [`ANSWER_BUDGET`] is answered as "no results" rather than left to run
//! into the shell's own timeout.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;

use zbus::zvariant::Value;

/// The most results one answer carries.
pub const MAX_RESULTS: usize = 10;
/// The most terms and the longest term a query is cut to.
pub const MAX_TERMS: usize = 16;
/// The longest one term may be, in characters.
pub const MAX_TERM_CHARS: usize = 128;
/// How long the backend may take to search; under the shell's 5 s deadline.
pub const ANSWER_BUDGET: Duration = Duration::from_millis(3500);
/// The interface this module serves.
pub const INTERFACE: &str = "org.gnome.Shell.SearchProvider2";

/// One result offered to the shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// What `ActivateResult` is called with.
    pub id: String,
    /// The result's title.
    pub name: String,
    /// A secondary line, when there is one.
    pub description: Option<String>,
}

/// What Compass answers a shell with.
pub trait Backend: Send + Sync + 'static {
    /// The items matching `terms`, best first.
    fn search(&self, terms: &[String]) -> impl Future<Output = Vec<Item>> + Send;
    /// Runs the item the shell's user picked. `id` is one [`Self::search`]
    /// returned.
    fn activate(&self, id: &str) -> impl Future<Output = ()> + Send;
    /// Opens the launcher showing `terms` as the query.
    fn launch_search(&self, terms: &[String]) -> impl Future<Output = ()> + Send;
}

/// The interface object.
pub struct Provider<B> {
    backend: B,
    icon: String,
    served: Mutex<HashMap<String, Item>>,
}

impl<B: Backend> Provider<B> {
    /// Serves `backend`, showing `icon` (a themed icon name) on each result.
    pub fn new(backend: B, icon: impl Into<String>) -> Self {
        Self {
            backend,
            icon: icon.into(),
            served: Mutex::new(HashMap::new()),
        }
    }

    async fn answer(&self, terms: &[String]) -> Vec<String> {
        let terms = clamp_terms(terms);
        if terms.is_empty() {
            return Vec::new();
        }
        let items = match tokio::time::timeout(ANSWER_BUDGET, self.backend.search(&terms)).await {
            Ok(items) => items,
            Err(_) => {
                tracing::warn!("search provider answered too slowly for the shell; sent nothing");
                return Vec::new();
            }
        };
        let items: Vec<Item> = items.into_iter().take(MAX_RESULTS).collect();
        let ids = items.iter().map(|item| item.id.clone()).collect();
        // Replaced, not extended: what was served stops being activatable.
        *self.served.lock().unwrap_or_else(|e| e.into_inner()) = items
            .into_iter()
            .map(|item| (item.id.clone(), item))
            .collect();
        ids
    }
}

/// Drops empty terms and bounds the count and length of the rest.
#[must_use]
pub fn clamp_terms(terms: &[String]) -> Vec<String> {
    terms
        .iter()
        .map(|term| term.trim())
        .filter(|term| !term.is_empty())
        .take(MAX_TERMS)
        .map(|term| term.chars().take(MAX_TERM_CHARS).collect())
        .collect()
}

#[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
impl<B: Backend> Provider<B> {
    async fn get_initial_result_set(&self, terms: Vec<String>) -> Vec<String> {
        self.answer(&terms).await
    }

    async fn get_subsearch_result_set(
        &self,
        _previous_results: Vec<String>,
        terms: Vec<String>,
    ) -> Vec<String> {
        self.answer(&terms).await
    }

    fn get_result_metas(&self, identifiers: Vec<String>) -> Vec<HashMap<String, Value<'static>>> {
        let served = self.served.lock().unwrap_or_else(|e| e.into_inner());
        identifiers
            .iter()
            .filter_map(|id| served.get(id))
            .map(|item| {
                let mut meta = HashMap::new();
                meta.insert("id".to_owned(), Value::from(item.id.clone()));
                meta.insert("name".to_owned(), Value::from(item.name.clone()));
                meta.insert(
                    "gicon".to_owned(),
                    Value::from(format!(". GThemedIcon {}", self.icon)),
                );
                if let Some(description) = &item.description {
                    meta.insert("description".to_owned(), Value::from(description.clone()));
                }
                meta
            })
            .collect()
    }

    async fn activate_result(&self, identifier: String, _terms: Vec<String>, _timestamp: u32) {
        let known = self
            .served
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&identifier);
        if known {
            self.backend.activate(&identifier).await;
        } else {
            tracing::warn!("ignored activation of a result this provider did not serve");
        }
    }

    async fn launch_search(&self, terms: Vec<String>, _timestamp: u32) {
        self.backend.launch_search(&clamp_terms(&terms)).await;
    }
}

/// Exports `provider` at `object_path` and claims `bus_name`.
///
/// # Errors
///
/// The bus refused the object or the name.
pub async fn serve<B: Backend>(
    connection: &zbus::Connection,
    provider: Provider<B>,
    object_path: &str,
    bus_name: &str,
) -> zbus::Result<()> {
    connection.object_server().at(object_path, provider).await?;
    connection.request_name(bus_name).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_are_trimmed_and_bounded() {
        let many: Vec<String> = (0..40).map(|n| format!(" t{n} ")).collect();
        let clamped = clamp_terms(&many);
        assert_eq!(clamped.len(), MAX_TERMS);
        assert_eq!(clamped[0], "t0");
        assert!(clamp_terms(&["  ".to_owned()]).is_empty());
        let long = clamp_terms(&["x".repeat(1000)]);
        assert_eq!(long[0].chars().count(), MAX_TERM_CHARS);
    }
}
