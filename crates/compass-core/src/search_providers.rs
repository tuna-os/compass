//! Policy and ranking rules for external `SearchProvider2` providers.
//!
//! External providers answer over D-Bus without scores, so Compass does not
//! fuzzy-match or interleave their hits with local root items:
//!
//! 1. **Order relative to local results.** Local matches (calculator, apps,
//!    commands, extensions, scripts, quicklinks) stay first in their own
//!    frecency-weighted order so async D-Bus answers never shift the top
//!    selection under the user's fingers. Enabled provider results follow,
//!    grouped by provider in deterministic order (preserving each provider's
//!    own ranking), ahead of fallback commands.
//! 2. **Per-provider enablement.** `compass.json` controls all providers via
//!    `providers.search-providers.enabled` and individual providers via
//!    `providers.<provider-id>.enabled` (or
//!    `providers.search-providers.entrypoints.<provider-id>.enabled`). When unset,
//!    a provider's own `DefaultDisabled` flag decides.
//! 3. **Subsearch refinement.** Extending the previous query terms lets the
//!    engine send `GetSubsearchResultSet` instead of `GetInitialResultSet`.

use crate::apps::{AppIndex, AppItem};
use crate::root_items::RootConfig;

/// The `compass.json` provider id that disables all external search providers
/// when set to `enabled: false`.
pub const MASTER_PROVIDER_ID: &str = "search-providers";

/// The main application entry matching a provider's `DesktopId`, if installed.
#[must_use]
pub fn app_for_desktop_id<'a>(index: &'a AppIndex, desktop_id: &str) -> Option<&'a AppItem> {
    let stem = desktop_id.strip_suffix(".desktop").unwrap_or(desktop_id);
    index.items().iter().find(|item| {
        !item.is_action()
            && (item.desktop_id() == desktop_id
                || item.desktop_id() == stem
                || item.desktop_id().strip_suffix(".desktop") == Some(stem))
    })
}

/// Whether `provider_id` is enabled under `config`, falling back to
/// `!default_disabled` when no explicit setting exists.
#[must_use]
pub fn is_provider_enabled(config: &RootConfig, provider_id: &str, default_disabled: bool) -> bool {
    if config
        .providers
        .get(MASTER_PROVIDER_ID)
        .and_then(|provider| provider.enabled)
        == Some(false)
    {
        return false;
    }
    if let Some(enabled) = config
        .providers
        .get(provider_id)
        .and_then(|provider| provider.enabled)
    {
        return enabled;
    }
    if let Some(enabled) = config
        .providers
        .get(MASTER_PROVIDER_ID)
        .and_then(|provider| provider.entrypoints.get(provider_id))
        .and_then(|item| item.enabled)
    {
        return enabled;
    }
    !default_disabled
}

/// Whether `next_terms` refines `previous_terms` and can use
/// `GetSubsearchResultSet`.
///
/// True when `previous_terms` is non-empty, `next_terms` has at least as many
/// words, every word before the last matches verbatim, and the word at
/// `previous_terms.len() - 1` starts with the previous last word (covering
/// both typing more characters on the last word and appending extra words).
#[must_use]
pub fn is_subsearch(previous_terms: &[String], next_terms: &[String]) -> bool {
    let Some((last_prev, prefix_prev)) = previous_terms.split_last() else {
        return false;
    };
    if next_terms.len() < previous_terms.len() {
        return false;
    }
    let prefix_matches = next_terms[..prefix_prev.len()] == *prefix_prev;
    prefix_matches && next_terms[prefix_prev.len()].starts_with(last_prev.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root_items::{ItemConfig, ProviderConfig};

    #[test]
    fn default_disabled_is_honoured_until_overridden() {
        let config = RootConfig::default();
        assert!(is_provider_enabled(&config, "org.tunaos.letters", false));
        assert!(!is_provider_enabled(&config, "org.tunaos.compass", true));

        let mut explicit_on = RootConfig::default();
        explicit_on.providers.insert(
            "org.tunaos.compass".to_owned(),
            ProviderConfig {
                enabled: Some(true),
                ..ProviderConfig::default()
            },
        );
        assert!(is_provider_enabled(
            &explicit_on,
            "org.tunaos.compass",
            true
        ));
    }

    #[test]
    fn explicit_disable_and_master_switch_override_providers() {
        let mut config = RootConfig::default();
        config.providers.insert(
            "org.tunaos.letters".to_owned(),
            ProviderConfig {
                enabled: Some(false),
                ..ProviderConfig::default()
            },
        );
        assert!(!is_provider_enabled(&config, "org.tunaos.letters", false));
        assert!(is_provider_enabled(&config, "org.tunaos.tables", false));

        let mut master_off = RootConfig::default();
        master_off.providers.insert(
            MASTER_PROVIDER_ID.to_owned(),
            ProviderConfig {
                enabled: Some(false),
                ..ProviderConfig::default()
            },
        );
        master_off.providers.insert(
            "org.tunaos.letters".to_owned(),
            ProviderConfig {
                enabled: Some(true),
                ..ProviderConfig::default()
            },
        );
        assert!(!is_provider_enabled(
            &master_off,
            "org.tunaos.letters",
            false
        ));
    }

    #[test]
    fn entrypoint_override_under_master_provider_is_respected() {
        let mut config = RootConfig::default();
        let mut provider = ProviderConfig::default();
        provider.entrypoints.insert(
            "org.tunaos.lifafa".to_owned(),
            ItemConfig {
                enabled: Some(false),
                ..ItemConfig::default()
            },
        );
        config
            .providers
            .insert(MASTER_PROVIDER_ID.to_owned(), provider);
        assert!(!is_provider_enabled(&config, "org.tunaos.lifafa", false));
    }

    #[test]
    fn subsearch_detects_refinement_and_rejects_backtracks() {
        let terms = |items: &[&str]| items.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(!is_subsearch(&[], &terms(&["doc"])));
        assert!(is_subsearch(&terms(&["doc"]), &terms(&["doc"])));
        assert!(is_subsearch(&terms(&["doc"]), &terms(&["document"])));
        assert!(is_subsearch(&terms(&["doc"]), &terms(&["doc", "budget"])));
        assert!(is_subsearch(
            &terms(&["doc", "bud"]),
            &terms(&["doc", "budget"])
        ));
        assert!(!is_subsearch(&terms(&["document"]), &terms(&["doc"])));
        assert!(!is_subsearch(&terms(&["doc", "budget"]), &terms(&["doc"])));
        assert!(!is_subsearch(&terms(&["doc"]), &terms(&["mail"])));
    }
}
