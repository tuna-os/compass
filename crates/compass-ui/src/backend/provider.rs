//! Other applications' search results, as the root list shows them.

/// One row of another application's search results in the root list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRow {
    /// The provider's id, as the engine names it.
    pub provider: String,
    /// The provider's result id, or `None` for the provider's "show all
    /// results" row.
    pub result: Option<String>,
    /// The title.
    pub title: String,
    /// The line under it.
    pub subtitle: Option<String>,
}
