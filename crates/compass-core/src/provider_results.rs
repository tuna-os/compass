//! What a desktop search provider found, in the engine's own words.
//!
//! The provider protocol (`org.gnome.Shell.SearchProvider2`) is D-Bus, and
//! D-Bus is a Linux service, so nothing here names it: a result is an id, a
//! title, an optional second line and an optional icon, and a provider is an
//! id. The platform-bound crate that talks to the bus maps its answers onto
//! these types.
//!
//! Results are a section of their own beside root hits. They are not ranked
//! against applications and commands, so root ranking is untouched.

/// How a result is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderIcon {
    /// A name in the icon theme.
    Themed(String),
    /// A file path or `file://` URI.
    File(String),
}

/// One result a provider found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderResult {
    /// The provider's own id for the result; handed back to open it.
    pub id: String,
    /// The title.
    pub name: String,
    /// A second line, when the provider sends one.
    pub description: Option<String>,
    /// The icon, when the provider names one.
    pub icon: Option<ProviderIcon>,
}

/// Which provider answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRef {
    /// Stable id of the provider.
    pub id: String,
    /// The desktop entry of the application behind it, when known.
    pub desktop_id: Option<String>,
}

/// What one provider found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSection {
    /// Who answered.
    pub provider: ProviderRef,
    /// What it found, in its own order.
    pub results: Vec<ProviderResult>,
}
