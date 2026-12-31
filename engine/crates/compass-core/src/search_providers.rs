//! Policy and ranking rules for other applications' `SearchProvider2`
//! providers, the ones GNOME Shell's overview searches.
//!
//! External providers answer over D-Bus without scores, so Compass does not
//! fuzzy-match or interleave their hits with local root items:
//!
//! 1. **Order relative to local results.** Local matches (calculator, apps,
//!    commands, extensions, scripts, quicklinks) stay first in their own
//!    frecency-weighted order so async D-Bus answers never shift the top
//!    selection under the user's fingers. Enabled provider results follow,
//!    grouped by provider in GNOME's order ([`sort_providers`]), each keeping
//!    the provider's own ranking, ahead of fallback commands.
//! 2. **Which providers are on.** GNOME's own keys decide first, as they do
//!    for the overview ([`gnome_enables`]): `org.gnome.desktop.search-providers`
//!    `disable-external`, `disabled`, `enabled` and the provider's
//!    `DefaultDisabled`. A switch the person flips in Compass's settings is
//!    kept in `compass.json` (`providers.<provider-id>.enabled`, or
//!    `providers.search-providers.enabled` for all of them) and wins over
//!    GNOME's answer ([`is_provider_enabled`]).
//! 3. **Never itself.** Compass serves a provider of its own for the overview
//!    ([`is_compass_itself`]); it is never queried from the launcher.
//! 4. **Subsearch refinement.** Extending the previous query terms lets the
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

/// The desktop id of Bazaar, the Flatpak store whose provider offers apps to install.
pub const BAZAAR_DESKTOP_ID: &str = "io.github.kolunmi.Bazaar.desktop";

/// Whether a store provider's hit is for an application that is already
/// installed. Bazaar answers with AppStream ids, which are desktop ids with
/// or without `.desktop`; an installed app already has its own row, so the
/// store hit is dropped. Other providers' hits are never dropped.
#[must_use]
pub fn is_installed_store_hit(
    index: &AppIndex,
    provider_desktop_id: Option<&str>,
    hit_id: &str,
) -> bool {
    provider_desktop_id == Some(BAZAAR_DESKTOP_ID) && app_for_desktop_id(index, hit_id).is_some()
}

/// The GSettings schema GNOME Shell reads its search providers' switches from.
pub const GNOME_SCHEMA: &str = "org.gnome.desktop.search-providers";

/// The desktop id of Compass itself, which also names its own provider.
pub const COMPASS_DESKTOP_ID: &str = "org.tunaos.compass.desktop";

/// The bus-name prefix Compass's own overview provider owns.
pub const COMPASS_BUS_PREFIX: &str = "org.tunaos.compass";

/// `org.gnome.desktop.search-providers`, as far as the launcher needs it.
/// Every list holds desktop ids such as `org.gnome.Nautilus.desktop`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GnomeSearchSettings {
    /// `disable-external`: no other application's provider is searched.
    pub disable_external: bool,
    /// `disabled`: providers turned off although they are on by default.
    pub disabled: Vec<String>,
    /// `enabled`: providers turned on although they declare
    /// `DefaultDisabled=true`.
    pub enabled: Vec<String>,
    /// `sort-order`: the providers to list first, in this order.
    pub sort_order: Vec<String>,
}

impl GnomeSearchSettings {
    /// The schema's keys from `gsettings list-recursively` output (lines of
    /// `<schema> <key> <value>`). `None` when no line belongs to
    /// [`GNOME_SCHEMA`], as when the schema is not installed; a key that is
    /// missing or unreadable keeps its default.
    #[must_use]
    pub fn from_gsettings_listing(text: &str) -> Option<Self> {
        let mut settings = Self::default();
        let mut found = false;
        for line in text.lines() {
            let Some(rest) = line.trim().strip_prefix(GNOME_SCHEMA) else {
                continue;
            };
            let Some((key, value)) = rest.trim_start().split_once(char::is_whitespace) else {
                continue;
            };
            found = true;
            let value = value.trim();
            match key {
                "disable-external" => settings.disable_external = value == "true",
                "disabled" => settings.disabled = parse_gvariant_strv(value).unwrap_or_default(),
                "enabled" => settings.enabled = parse_gvariant_strv(value).unwrap_or_default(),
                "sort-order" => {
                    settings.sort_order = parse_gvariant_strv(value).unwrap_or_default();
                }
                _ => {}
            }
        }
        found.then_some(settings)
    }
}

/// A string array as `gsettings` prints it, in GVariant text form:
/// `['a.desktop', "it's.desktop"]`, or `@as []` when empty. `None` for
/// anything else.
#[must_use]
pub fn parse_gvariant_strv(text: &str) -> Option<Vec<String>> {
    let text = text.trim();
    let text = text.strip_prefix("@as").map_or(text, str::trim_start);
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let mut items = Vec::new();
    let mut chars = inner.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(quote) = chars.next() else {
            return Some(items);
        };
        if !matches!(quote, '\'' | '"') {
            return None;
        }
        let mut item = String::new();
        loop {
            match chars.next()? {
                '\\' => item.push(match chars.next()? {
                    'n' => '\n',
                    't' => '\t',
                    'r' => '\r',
                    'u' => {
                        let hex: String = chars.by_ref().take(4).collect();
                        char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                    }
                    other => other,
                }),
                c if c == quote => break,
                c => item.push(c),
            }
        }
        items.push(item);
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        match chars.next() {
            None => return Some(items),
            Some(',') => {}
            Some(_) => return None,
        }
    }
}

/// Whether GNOME Shell would search this provider, as `remoteSearch.js`
/// decides it. `settings` is `None` where the schema is not installed: then
/// only the provider's own `DefaultDisabled` counts. A provider without a
/// desktop id cannot be named in the keys, so it too keeps its default.
#[must_use]
pub fn gnome_enables(
    settings: Option<&GnomeSearchSettings>,
    desktop_id: Option<&str>,
    default_disabled: bool,
) -> bool {
    let (Some(settings), Some(desktop_id)) = (settings, desktop_id) else {
        return settings.is_none_or(|settings| !settings.disable_external) && !default_disabled;
    };
    if settings.disable_external {
        return false;
    }
    if default_disabled {
        settings.enabled.iter().any(|id| id == desktop_id)
    } else {
        !settings.disabled.iter().any(|id| id == desktop_id)
    }
}

/// Whether `provider_id` is searched: a switch in `compass.json` when the
/// person set one (the `search-providers` master switch off turns every
/// provider off), else `gnome_default`, GNOME's own answer from
/// [`gnome_enables`].
#[must_use]
pub fn is_provider_enabled(config: &RootConfig, provider_id: &str, gnome_default: bool) -> bool {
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
    gnome_default
}

/// Whether a provider is Compass's own overview provider (or a development
/// build of it), which the launcher must never ask: it would be searching
/// itself.
#[must_use]
pub fn is_compass_itself(bus_name: &str, desktop_id: Option<&str>) -> bool {
    let own_bus = bus_name == COMPASS_BUS_PREFIX
        || bus_name
            .strip_prefix(COMPASS_BUS_PREFIX)
            .is_some_and(|rest| rest.starts_with('.'));
    own_bus || desktop_id == Some(COMPASS_DESKTOP_ID)
}

/// Puts providers in GNOME Shell's order: those named in `sort_order` first,
/// in that order, then the rest by `key`'s desktop id (or provider id when it
/// has none). The sort is stable, and the result does not depend on the
/// order the providers came in.
pub fn sort_providers<T>(
    providers: &mut [T],
    sort_order: &[String],
    key: impl Fn(&T) -> (Option<&str>, &str),
) {
    let rank = |item: &T| {
        let (desktop_id, id) = key(item);
        let position = desktop_id
            .and_then(|desktop_id| sort_order.iter().position(|entry| entry == desktop_id));
        (
            position.unwrap_or(usize::MAX),
            desktop_id.unwrap_or(id).to_owned(),
            id.to_owned(),
        )
    };
    providers.sort_by_cached_key(rank);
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
    fn bazaar_hits_for_installed_apps_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("org.example.Installed.desktop"),
            "[Desktop Entry]\nType=Application\nName=Installed\nExec=true\n",
        )
        .unwrap();
        let index = AppIndex::builder().dir(dir.path()).build();
        let bazaar = Some(BAZAAR_DESKTOP_ID);
        assert!(is_installed_store_hit(
            &index,
            bazaar,
            "org.example.Installed"
        ));
        assert!(is_installed_store_hit(
            &index,
            bazaar,
            "org.example.Installed.desktop"
        ));
        assert!(!is_installed_store_hit(
            &index,
            bazaar,
            "org.example.Missing"
        ));
        assert!(!is_installed_store_hit(
            &index,
            Some("org.gnome.Nautilus.desktop"),
            "org.example.Installed"
        ));
        assert!(!is_installed_store_hit(
            &index,
            None,
            "org.example.Installed"
        ));
    }

    fn gnome(disabled: &[&str], enabled: &[&str]) -> GnomeSearchSettings {
        GnomeSearchSettings {
            disable_external: false,
            disabled: disabled.iter().map(|s| (*s).to_owned()).collect(),
            enabled: enabled.iter().map(|s| (*s).to_owned()).collect(),
            sort_order: Vec::new(),
        }
    }

    #[test]
    fn gnome_disabled_and_enabled_lists_decide_like_the_shell() {
        let files = Some("org.gnome.Nautilus.desktop");
        let settings = gnome(
            &["org.gnome.Nautilus.desktop"],
            &["org.example.Opt.desktop"],
        );
        assert!(!gnome_enables(Some(&settings), files, false));
        assert!(gnome_enables(
            Some(&settings),
            Some("org.gnome.Calculator.desktop"),
            false
        ));
        // `disabled` does not apply to a DefaultDisabled provider, `enabled` does.
        assert!(gnome_enables(
            Some(&settings),
            Some("org.example.Opt.desktop"),
            true
        ));
        assert!(!gnome_enables(Some(&settings), files, true));
        // No schema: the provider's own default.
        assert!(gnome_enables(None, files, false));
        assert!(!gnome_enables(None, files, true));
        let off = GnomeSearchSettings {
            disable_external: true,
            ..GnomeSearchSettings::default()
        };
        assert!(!gnome_enables(Some(&off), files, false));
        assert!(!gnome_enables(Some(&off), None, false));
    }

    #[test]
    fn a_compass_switch_wins_over_gnome() {
        let config = RootConfig::default();
        assert!(is_provider_enabled(&config, "org.tunaos.letters", true));
        assert!(!is_provider_enabled(&config, "org.tunaos.letters", false));

        let mut explicit_on = RootConfig::default();
        explicit_on.providers.insert(
            "org.tunaos.letters".to_owned(),
            ProviderConfig {
                enabled: Some(true),
                ..ProviderConfig::default()
            },
        );
        assert!(is_provider_enabled(
            &explicit_on,
            "org.tunaos.letters",
            false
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
        assert!(!is_provider_enabled(&config, "org.tunaos.letters", true));
        assert!(is_provider_enabled(&config, "org.tunaos.tables", true));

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
            true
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
        assert!(!is_provider_enabled(&config, "org.tunaos.lifafa", true));
    }

    #[test]
    fn gsettings_listing_is_read() {
        let text = "org.gnome.desktop.search-providers disable-external false\n\
            org.gnome.desktop.search-providers disabled ['org.gnome.Nautilus.desktop']\n\
            org.gnome.desktop.search-providers enabled @as []\n\
            org.gnome.desktop.search-providers sort-order ['org.gnome.Settings.desktop', \"it's.desktop\"]\n";
        let settings = GnomeSearchSettings::from_gsettings_listing(text).unwrap();
        assert!(!settings.disable_external);
        assert_eq!(settings.disabled, ["org.gnome.Nautilus.desktop"]);
        assert!(settings.enabled.is_empty());
        assert_eq!(
            settings.sort_order,
            ["org.gnome.Settings.desktop", "it's.desktop"]
        );
        assert_eq!(GnomeSearchSettings::from_gsettings_listing(""), None);
        assert_eq!(
            GnomeSearchSettings::from_gsettings_listing("No such schema “x”"),
            None
        );
    }

    #[test]
    fn malformed_string_arrays_are_refused() {
        assert_eq!(parse_gvariant_strv("@as []"), Some(Vec::new()));
        assert_eq!(parse_gvariant_strv("[]"), Some(Vec::new()));
        assert_eq!(parse_gvariant_strv("['a' 'b']"), None);
        assert_eq!(parse_gvariant_strv("['a"), None);
        assert_eq!(parse_gvariant_strv("'a'"), None);
        assert_eq!(parse_gvariant_strv("[a]"), None);
    }

    #[test]
    fn compass_never_counts_as_another_provider() {
        assert!(is_compass_itself("org.tunaos.compass.SearchProvider", None));
        assert!(is_compass_itself("org.tunaos.compass", None));
        assert!(is_compass_itself(
            "org.example.Other",
            Some(COMPASS_DESKTOP_ID)
        ));
        assert!(!is_compass_itself("org.tunaos.compassion", None));
        assert!(!is_compass_itself(
            "org.gnome.Nautilus",
            Some("org.gnome.Nautilus.desktop")
        ));
    }

    #[test]
    fn sort_order_comes_first_then_desktop_ids() {
        let mut providers = vec![
            (Some("c.desktop"), "c"),
            (None, "a"),
            (Some("b.desktop"), "b"),
            (Some("z.desktop"), "z"),
        ];
        let order = ["z.desktop".to_owned(), "b.desktop".to_owned()];
        sort_providers(&mut providers, &order, |(desktop_id, id)| (*desktop_id, id));
        let ids: Vec<_> = providers.iter().map(|(_, id)| *id).collect();
        assert_eq!(ids, ["z", "b", "a", "c"]);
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
