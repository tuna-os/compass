//! Types exchanged with the engine for `SearchProvider2` providers.

/// Summary of one discovered `SearchProvider2` provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchProviderSummary {
    /// Provider id (the `.search-provider.ini` stem).
    pub id: String,
    /// Desktop entry id when declared in the `.ini`.
    pub desktop_id: Option<String>,
    /// Whether the provider is currently enabled.
    pub enabled: bool,
    /// Bus name the bus did not know on the last search, if any.
    pub unreachable_bus_name: Option<String>,
}

/// Icon reference for a `SearchProvider2` result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchProviderIcon {
    /// Name in the desktop icon theme.
    Themed(String),
    /// File path or `file://` URI.
    File(String),
}

/// One hit returned by a `SearchProvider2` provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchProviderHit {
    /// Result identifier passed back on activation.
    pub id: String,
    /// Primary title.
    pub name: String,
    /// Optional secondary line.
    pub description: Option<String>,
    /// Optional icon from `GetResultMetas`.
    pub icon: Option<SearchProviderIcon>,
}

/// One `SearchProvider2` provider's results for a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchProviderGroup {
    /// Provider id (the `.search-provider.ini` stem).
    pub provider_id: String,
    /// Desktop entry id when declared in the `.ini`.
    pub desktop_id: Option<String>,
    /// Results in the provider's own order.
    pub results: Vec<SearchProviderHit>,
}
