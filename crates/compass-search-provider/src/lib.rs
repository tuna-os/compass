//! Search results from other applications, over GNOME Shell's
//! `org.gnome.Shell.SearchProvider2`.
//!
//! An application that wants to answer launcher searches installs a key file,
//! usually `<desktop-id>.search-provider.ini`, under
//! `$XDG_DATA_DIRS/gnome-shell/search-providers/` that names the bus, the
//! object and the interface version. Nothing about any application is known
//! here: [`discover`] reads whatever is installed, and [`SearchProviders`]
//! queries it.
//!
//! # A slow provider never holds up the rest
//!
//! Providers are third-party programs, and calling a bus name nobody owns
//! starts the application through bus activation. Every call is bounded by
//! [`SearchProviders::timeout`], and so is each provider's whole search, the
//! ids and their descriptions together. Providers are queried concurrently,
//! [`SearchProviders::search_stream`] yields each answer as it arrives, and one
//! that fails or times out is logged and left out.
//!
//! # The `.ini` reader is hand-written
//!
//! The file is a GKeyFile with one group and four plain keys. No crate in the
//! tree reads a bare key file: `freedesktop-desktop-entry` insists on a
//! `Desktop Entry` group.

pub mod serve;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::stream::{FuturesUnordered, Stream, StreamExt};
use zbus::zvariant::{OwnedValue, Value};

/// The directory under each data directory that holds the `.ini` files.
pub const PROVIDERS_SUBDIR: &str = "gnome-shell/search-providers";
/// The usual file suffix of a provider description. GNOME Shell reads every
/// file in the directory, and some applications (Calculator, Software) name
/// theirs `<id>-search-provider.ini`, so [`provider_id`] accepts any `.ini`.
pub const INI_SUFFIX: &str = ".search-provider.ini";

/// The id of the description in `file_name`: the name without
/// [`INI_SUFFIX`], `-search-provider.ini` or `.ini`. `None` for a file that is
/// not a key file.
#[must_use]
pub fn provider_id(file_name: &str) -> Option<&str> {
    file_name
        .strip_suffix(INI_SUFFIX)
        .or_else(|| file_name.strip_suffix("-search-provider.ini"))
        .or_else(|| file_name.strip_suffix(".ini"))
        .filter(|id| !id.is_empty())
}
/// The only interface version this crate speaks.
pub const SUPPORTED_VERSION: u32 = 2;
/// How long one call on one provider may take, bus activation included.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(1500);

const GROUP: &str = "Shell Search Provider";

/// What goes wrong talking to a provider or reading its description.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The description is missing a key or names an unusable value.
    #[error("invalid search provider description: {0}")]
    Description(String),
    /// The bus refused, or the provider answered with an error.
    #[error("search provider bus error: {0}")]
    Bus(#[from] zbus::Error),
    /// The provider did not answer in time.
    #[error("search provider {bus_name} did not answer in time")]
    Timeout {
        /// The provider's bus name.
        bus_name: String,
    },
}

impl Error {
    /// Whether the bus has no such service and cannot start one. In a sandbox
    /// this is the usual sign that the provider's bus name is not granted.
    #[must_use]
    pub fn is_service_unknown(&self) -> bool {
        const NAME: &str = "org.freedesktop.DBus.Error.ServiceUnknown";
        match self {
            Self::Bus(zbus::Error::MethodError(name, ..)) => name.as_str() == NAME,
            Self::Bus(zbus::Error::FDO(error)) => {
                matches!(**error, zbus::fdo::Error::ServiceUnknown(_))
            }
            _ => false,
        }
    }
}

/// One installed provider, as its `.ini` describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderInfo {
    /// The file name without its suffix ([`provider_id`]). It is the key a
    /// per-provider setting is stored under.
    pub id: String,
    /// The application's desktop file, when the description names one.
    pub desktop_id: Option<String>,
    /// The well-known name the provider owns or can be activated as.
    pub bus_name: String,
    /// The object that serves the interface.
    pub object_path: String,
    /// The interface version.
    pub version: u32,
    /// Whether the provider asks to start disabled (`DefaultDisabled=true`).
    pub default_disabled: bool,
}

/// Reads one description. `id` is the file's name without its suffix.
///
/// # Errors
///
/// [`Error::Description`] when `BusName` or `ObjectPath` is missing or not a
/// valid D-Bus name or path, or when `Version` is not a number.
pub fn parse_provider(id: &str, text: &str) -> Result<ProviderInfo, Error> {
    let mut in_group = false;
    let mut values: HashMap<&str, &str> = HashMap::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_group = name == GROUP;
        } else if in_group && let Some((key, value)) = line.split_once('=') {
            values.entry(key.trim()).or_insert_with(|| value.trim());
        }
    }
    let required = |key: &str| {
        values
            .get(key)
            .filter(|value| !value.is_empty())
            .map(|value| (*value).to_owned())
            .ok_or_else(|| Error::Description(format!("{id}: no {key}")))
    };
    let bus_name = required("BusName")?;
    let object_path = required("ObjectPath")?;
    zbus::names::BusName::try_from(bus_name.as_str())
        .map_err(|err| Error::Description(format!("{id}: BusName: {err}")))?;
    zbus::zvariant::ObjectPath::try_from(object_path.as_str())
        .map_err(|err| Error::Description(format!("{id}: ObjectPath: {err}")))?;
    let version = match values.get("Version") {
        Some(raw) => raw
            .parse()
            .map_err(|_| Error::Description(format!("{id}: Version {raw:?} is not a number")))?,
        None => 1,
    };
    let default_disabled = values
        .get("DefaultDisabled")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));
    Ok(ProviderInfo {
        id: id.to_owned(),
        desktop_id: values.get("DesktopId").map(|value| (*value).to_owned()),
        bus_name,
        object_path,
        version,
        default_disabled,
    })
}

/// Every version 2 provider installed under `data_dirs`.
///
/// The directories are in `$XDG_DATA_DIRS` order and a file name found in an
/// earlier one hides the same name in a later one, as the specification says
/// for data files. A description that cannot be read, or that speaks another
/// version, is logged and skipped. The result is sorted by id so that the
/// order does not depend on the file system.
#[must_use]
pub fn discover(data_dirs: &[PathBuf]) -> Vec<ProviderInfo> {
    let mut found: HashMap<String, ProviderInfo> = HashMap::new();
    let mut hidden = std::collections::HashSet::new();
    for dir in data_dirs {
        let Ok(entries) = std::fs::read_dir(dir.join(PROVIDERS_SUBDIR)) else {
            continue;
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = provider_id(&file_name) else {
                continue;
            };
            if !hidden.insert(id.to_owned()) {
                continue;
            }
            match read_provider(id, &entry.path()) {
                Ok(info) if info.version == SUPPORTED_VERSION => {
                    found.insert(id.to_owned(), info);
                }
                Ok(info) => tracing::debug!(
                    provider = id,
                    version = info.version,
                    "search provider speaks an unsupported version"
                ),
                Err(err) => tracing::warn!(provider = id, %err, "skipping search provider"),
            }
        }
    }
    let mut providers: Vec<_> = found.into_values().collect();
    providers.sort_by(|a, b| a.id.cmp(&b.id));
    providers
}

fn read_provider(id: &str, path: &Path) -> Result<ProviderInfo, Error> {
    let text =
        std::fs::read_to_string(path).map_err(|err| Error::Description(format!("{id}: {err}")))?;
    parse_provider(id, &text)
}

/// The providers whose id is not in `disabled`.
pub fn enabled<'a>(
    providers: &'a [ProviderInfo],
    disabled: &'a [String],
) -> impl Iterator<Item = &'a ProviderInfo> {
    providers
        .iter()
        .filter(|provider| !disabled.contains(&provider.id))
}

/// How a result looks, from `GetResultMetas`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultMeta {
    /// The identifier the provider gave the result; pass it to
    /// [`SearchProviders::activate`].
    pub id: String,
    /// The title.
    pub name: String,
    /// A second line, when the provider sends one.
    pub description: Option<String>,
    /// The icon, when the provider names one.
    pub icon: Option<Icon>,
}

/// An icon a provider named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Icon {
    /// A name in the icon theme.
    Themed(String),
    /// A file path or `file://` URI.
    File(String),
}

/// Reads a serialized `GIcon` (`g_icon_to_string`): a path or URI for a file
/// icon, `. GThemedIcon name…` for a themed one, a bare name for the
/// shorthand. Other classes are not drawable here and give `None`.
#[must_use]
pub fn parse_gicon(serialized: &str) -> Option<Icon> {
    let serialized = serialized.trim();
    if serialized.is_empty() {
        return None;
    }
    if let Some(rest) = serialized.strip_prefix(". ") {
        let mut words = rest.split_whitespace();
        return match words.next()? {
            "GThemedIcon" => words.next().map(|name| Icon::Themed(name.to_owned())),
            "GFileIcon" => words.next().map(|file| Icon::File(file.to_owned())),
            _ => None,
        };
    }
    if serialized.starts_with('/') || serialized.starts_with("file://") {
        Some(Icon::File(serialized.to_owned()))
    } else if serialized.contains(char::is_whitespace) {
        None
    } else {
        Some(Icon::Themed(serialized.to_owned()))
    }
}

/// A string, looking through the variant a dictionary value arrives in.
fn as_string(value: &OwnedValue) -> Option<String> {
    let mut value = Value::from(value.clone());
    while let Value::Value(inner) = value {
        value = *inner;
    }
    match value {
        Value::Str(text) => Some(text.to_string()),
        _ => None,
    }
}

/// Builds a [`ResultMeta`] from one `a{sv}` entry. An entry without `id` or
/// `name` is unusable and gives `None`.
#[must_use]
pub fn meta_from_dict(dict: &HashMap<String, OwnedValue>) -> Option<ResultMeta> {
    let text = |key: &str| -> Option<String> { dict.get(key).and_then(as_string) };
    let name = text("name").filter(|name| !name.is_empty())?;
    Some(ResultMeta {
        id: text("id")?,
        name,
        description: text("description").filter(|d| !d.is_empty()),
        icon: text("gicon").as_deref().and_then(parse_gicon),
    })
}

#[zbus::proxy(interface = "org.gnome.Shell.SearchProvider2", gen_blocking = false)]
trait SearchProvider2 {
    fn get_initial_result_set(&self, terms: &[&str]) -> zbus::Result<Vec<String>>;
    fn get_subsearch_result_set(
        &self,
        previous_results: &[&str],
        terms: &[&str],
    ) -> zbus::Result<Vec<String>>;
    fn get_result_metas(
        &self,
        identifiers: &[&str],
    ) -> zbus::Result<Vec<HashMap<String, OwnedValue>>>;
    fn activate_result(&self, identifier: &str, terms: &[&str], timestamp: u32)
    -> zbus::Result<()>;
    fn launch_search(&self, terms: &[&str], timestamp: u32) -> zbus::Result<()>;
}

/// One provider's answer to a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderResults {
    /// Who answered.
    pub provider: ProviderInfo,
    /// What it found, in the provider's own order.
    pub results: Vec<ResultMeta>,
}

/// What [`SearchProviders::search_stream`] says about one provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderAnswer {
    /// It found something.
    Results {
        /// The described results.
        results: ProviderResults,
        /// Every id it returned, for the next refinement.
        ids: Vec<String>,
    },
    /// The bus does not know its name ([`Error::is_service_unknown`]).
    Unknown,
}

/// A client for every provider on one session bus.
#[derive(Debug, Clone)]
pub struct SearchProviders {
    connection: zbus::Connection,
    timeout: Duration,
    max_results: usize,
}

impl SearchProviders {
    /// Wraps a session-bus connection, with [`DEFAULT_TIMEOUT`] and at most
    /// ten results per provider.
    #[must_use]
    pub fn new(connection: zbus::Connection) -> Self {
        Self {
            connection,
            timeout: DEFAULT_TIMEOUT,
            max_results: 10,
        }
    }

    /// Replaces the per-call timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Replaces how many results are described per provider. Metas are
    /// fetched only for these, so a provider that returns thousands of ids
    /// costs one list and a short call.
    #[must_use]
    pub fn with_max_results(mut self, max_results: usize) -> Self {
        self.max_results = max_results;
        self
    }

    /// The per-call timeout.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    async fn proxy(&self, provider: &ProviderInfo) -> Result<SearchProvider2Proxy<'_>, Error> {
        Ok(SearchProvider2Proxy::builder(&self.connection)
            .destination(provider.bus_name.clone())?
            .path(provider.object_path.clone())?
            .build()
            .await?)
    }

    async fn bounded<T>(
        &self,
        provider: &ProviderInfo,
        call: impl Future<Output = zbus::Result<T>>,
    ) -> Result<T, Error> {
        tokio::time::timeout(self.timeout, call)
            .await
            .map_err(|_| Error::Timeout {
                bus_name: provider.bus_name.clone(),
            })?
            .map_err(Error::from)
    }

    /// Searches one provider.
    ///
    /// With `previous`, the ids an earlier, shorter query returned, the
    /// provider is asked to narrow them (`GetSubsearchResultSet`), which is
    /// cheaper than a fresh search. Its answer is then described.
    ///
    /// # Errors
    ///
    /// [`Error::Bus`] when the provider cannot be reached or refuses,
    /// [`Error::Timeout`] when it does not answer in time.
    pub async fn search_one(
        &self,
        provider: &ProviderInfo,
        terms: &[String],
        previous: Option<&[String]>,
    ) -> Result<ProviderResults, Error> {
        self.search_one_with_ids(provider, terms, previous)
            .await
            .map(|(results, _)| results)
    }

    /// Like [`Self::search_one`], also returning the full untruncated id list
    /// from the provider so callers can pass it back on refinement
    /// (`GetSubsearchResultSet`).
    ///
    /// # Errors
    ///
    /// As [`search_one`](Self::search_one).
    pub async fn search_one_with_ids(
        &self,
        provider: &ProviderInfo,
        terms: &[String],
        previous: Option<&[String]>,
    ) -> Result<(ProviderResults, Vec<String>), Error> {
        let proxy = self.proxy(provider).await?;
        let terms: Vec<&str> = terms.iter().map(String::as_str).collect();
        let all_ids = match previous {
            Some(previous) => {
                let previous: Vec<&str> = previous.iter().map(String::as_str).collect();
                self.bounded(provider, proxy.get_subsearch_result_set(&previous, &terms))
                    .await?
            }
            None => {
                self.bounded(provider, proxy.get_initial_result_set(&terms))
                    .await?
            }
        };
        let ids: Vec<&str> = all_ids
            .iter()
            .take(self.max_results)
            .map(String::as_str)
            .collect();
        let results = if ids.is_empty() {
            Vec::new()
        } else {
            self.bounded(provider, proxy.get_result_metas(&ids))
                .await?
                .iter()
                .filter_map(meta_from_dict)
                .collect()
        };
        Ok((
            ProviderResults {
                provider: provider.clone(),
                results,
            },
            all_ids,
        ))
    }

    /// Searches every provider at once and returns the ones that answered
    /// with something, in the order given. A provider that fails or is too
    /// slow is logged and left out.
    pub async fn search(
        &self,
        providers: &[ProviderInfo],
        terms: &[String],
    ) -> Vec<ProviderResults> {
        self.search_with_previous(providers, terms, &HashMap::new())
            .await
            .into_iter()
            .map(|(answer, _)| answer)
            .collect()
    }

    /// Searches every provider at once, passing any cached `previous` id list
    /// per provider id (`GetSubsearchResultSet`), and returning each
    /// provider's answer alongside its untruncated id list for the next
    /// refinement. This waits for the slowest provider, for up to
    /// [`Self::timeout`]; [`Self::search_stream`] does not.
    pub async fn search_with_previous(
        &self,
        providers: &[ProviderInfo],
        terms: &[String],
        previous: &HashMap<String, Vec<String>>,
    ) -> Vec<(ProviderResults, Vec<String>)> {
        let mut answers: Vec<_> = self
            .search_stream(providers, terms, previous)
            .filter_map(|(position, answer)| async move {
                match answer {
                    ProviderAnswer::Results { results, ids } => Some((position, (results, ids))),
                    ProviderAnswer::Unknown => None,
                }
            })
            .collect()
            .await;
        answers.sort_by_key(|(position, _)| *position);
        answers.into_iter().map(|(_, answer)| answer).collect()
    }

    /// Searches every provider at once and yields each answer as it arrives,
    /// with the provider's position in `providers`, so a slow provider holds
    /// back only its own results. Each provider has [`Self::timeout`] for its
    /// whole search, and the stream ends once every one has answered or run
    /// out of time.
    ///
    /// A provider that finds nothing yields nothing. One whose bus name is
    /// unknown yields [`ProviderAnswer::Unknown`] and is not logged here: the
    /// caller decides how often to say so. Every other failure is logged and
    /// the provider left out.
    pub fn search_stream<'a>(
        &'a self,
        providers: &'a [ProviderInfo],
        terms: &'a [String],
        previous: &'a HashMap<String, Vec<String>>,
    ) -> impl Stream<Item = (usize, ProviderAnswer)> + 'a {
        providers
            .iter()
            .enumerate()
            .map(|(position, provider)| async move {
                let previous = previous.get(&provider.id).map(Vec::as_slice);
                let search = self.search_one_with_ids(provider, terms, previous);
                let answer = tokio::time::timeout(self.timeout, search)
                    .await
                    .unwrap_or_else(|_| {
                        Err(Error::Timeout {
                            bus_name: provider.bus_name.clone(),
                        })
                    });
                match answer {
                    Ok((results, _)) if results.results.is_empty() => None,
                    Ok((results, ids)) => {
                        Some((position, ProviderAnswer::Results { results, ids }))
                    }
                    Err(err) if err.is_service_unknown() => {
                        Some((position, ProviderAnswer::Unknown))
                    }
                    Err(err) => {
                        tracing::warn!(provider = %provider.id, %err, "search provider failed");
                        None
                    }
                }
            })
            .collect::<FuturesUnordered<_>>()
            .filter_map(std::future::ready)
    }

    /// Sends a request to open something. The provider may reply only once its
    /// application is up, which can take longer than any search may: GNOME
    /// Shell does not treat that as a failure, and neither does this. The
    /// request has been delivered by then, so running out of time is success.
    async fn open(
        &self,
        provider: &ProviderInfo,
        call: impl Future<Output = zbus::Result<()>>,
    ) -> Result<(), Error> {
        match self.bounded(provider, call).await {
            Err(Error::Timeout { bus_name }) => {
                tracing::debug!(%bus_name, "search provider is still opening its application");
                Ok(())
            }
            other => other,
        }
    }

    /// Asks the provider to open a result (`ActivateResult`). An application
    /// still starting after [`Self::timeout`] is not an error.
    ///
    /// # Errors
    ///
    /// [`Error::Bus`] when the provider cannot be reached or refuses.
    pub async fn activate(
        &self,
        provider: &ProviderInfo,
        result_id: &str,
        terms: &[String],
        timestamp: u32,
    ) -> Result<(), Error> {
        let proxy = self.proxy(provider).await?;
        let terms: Vec<&str> = terms.iter().map(String::as_str).collect();
        self.open(
            provider,
            proxy.activate_result(result_id, &terms, timestamp),
        )
        .await
    }

    /// Asks the provider to show its own search for `terms`
    /// (`LaunchSearch`), the "show all results" action. An application still
    /// starting after [`Self::timeout`] is not an error.
    ///
    /// # Errors
    ///
    /// [`Error::Bus`] when the provider cannot be reached or refuses.
    pub async fn launch_search(
        &self,
        provider: &ProviderInfo,
        terms: &[String],
        timestamp: u32,
    ) -> Result<(), Error> {
        let proxy = self.proxy(provider).await?;
        let terms: Vec<&str> = terms.iter().map(String::as_str).collect();
        self.open(provider, proxy.launch_search(&terms, timestamp))
            .await
    }
}

/// Splits a query into the terms a provider expects: whitespace-separated
/// words, as GNOME Shell does.
#[must_use]
pub fn terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "[Shell Search Provider]\nDesktopId=org.tunaos.Letters.desktop\nBusName=org.tunaos.Letters.SearchProvider\nObjectPath=/org/tunaos/Letters/SearchProvider\nVersion=2\n";

    #[test]
    fn service_unknown_is_told_apart_from_other_bus_errors() {
        let unknown = Error::Bus(zbus::fdo::Error::ServiceUnknown("x".into()).into());
        assert!(unknown.is_service_unknown());
        let other = Error::Bus(zbus::fdo::Error::AccessDenied("x".into()).into());
        assert!(!other.is_service_unknown());
        let slow = Error::Timeout {
            bus_name: "x".into(),
        };
        assert!(!slow.is_service_unknown());
    }

    #[test]
    fn parses_a_description() {
        let info = parse_provider("org.tunaos.Letters.search-provider", INI).unwrap();
        assert_eq!(info.bus_name, "org.tunaos.Letters.SearchProvider");
        assert_eq!(info.object_path, "/org/tunaos/Letters/SearchProvider");
        assert_eq!(info.version, 2);
        assert_eq!(
            info.desktop_id.as_deref(),
            Some("org.tunaos.Letters.desktop")
        );
        assert!(!info.default_disabled);
    }

    #[test]
    fn parses_default_disabled() {
        let disabled =
            "[Shell Search Provider]\nBusName=a.b\nObjectPath=/a\nDefaultDisabled=true\n";
        assert!(parse_provider("x", disabled).unwrap().default_disabled);
        let enabled =
            "[Shell Search Provider]\nBusName=a.b\nObjectPath=/a\nDefaultDisabled=false\n";
        assert!(!parse_provider("x", enabled).unwrap().default_disabled);
    }

    #[test]
    fn a_missing_version_is_version_one() {
        let text = "[Shell Search Provider]\nBusName=a.b\nObjectPath=/a\n";
        assert_eq!(parse_provider("x", text).unwrap().version, 1);
    }

    #[test]
    fn rejects_missing_and_malformed_values() {
        assert!(parse_provider("x", "[Shell Search Provider]\nBusName=a.b\n").is_err());
        assert!(parse_provider("x", "[Other]\nBusName=a.b\nObjectPath=/a\n").is_err());
        assert!(
            parse_provider(
                "x",
                "[Shell Search Provider]\nBusName=nodots\nObjectPath=/a\n"
            )
            .is_err()
        );
        assert!(
            parse_provider("x", "[Shell Search Provider]\nBusName=a.b\nObjectPath=a\n").is_err()
        );
        assert!(
            parse_provider(
                "x",
                "[Shell Search Provider]\nBusName=a.b\nObjectPath=/a\nVersion=two\n"
            )
            .is_err()
        );
    }

    #[test]
    fn gicon_forms() {
        assert_eq!(
            parse_gicon(". GThemedIcon mail-unread mail"),
            Some(Icon::Themed("mail-unread".into()))
        );
        assert_eq!(
            parse_gicon("/usr/share/x.png"),
            Some(Icon::File("/usr/share/x.png".into()))
        );
        assert_eq!(parse_gicon("folder"), Some(Icon::Themed("folder".into())));
        assert_eq!(parse_gicon(". GEmblemedIcon x"), None);
        assert_eq!(parse_gicon(""), None);
    }

    #[test]
    fn terms_split_on_whitespace() {
        assert_eq!(terms("  quarterly   report "), ["quarterly", "report"]);
        assert!(terms("   ").is_empty());
    }

    #[test]
    fn discovery_prefers_earlier_dirs_and_skips_other_versions() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        for (dir, name, text) in [
            (&first, "a.search-provider.ini", INI),
            (
                &second,
                "a.search-provider.ini",
                "[Shell Search Provider]\nBusName=other.name\nObjectPath=/o\nVersion=2\n",
            ),
            (&second, "b.search-provider.ini", INI),
            (
                &second,
                "old.search-provider.ini",
                "[Shell Search Provider]\nBusName=old.name\nObjectPath=/o\nVersion=1\n",
            ),
            (&second, "broken.search-provider.ini", "nonsense"),
            (&second, "readme.txt", "x"),
            (&second, "org.gnome.Calculator-search-provider.ini", INI),
        ] {
            let path = dir.path().join(PROVIDERS_SUBDIR);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join(name), text).unwrap();
        }
        let found = discover(&[first.path().into(), second.path().into()]);
        let ids: Vec<_> = found.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "org.gnome.Calculator"]);
        assert_eq!(found[0].bus_name, "org.tunaos.Letters.SearchProvider");
    }

    #[test]
    fn provider_ids_drop_every_suffix_gnome_ships() {
        assert_eq!(
            provider_id("org.gnome.Nautilus.search-provider.ini"),
            Some("org.gnome.Nautilus")
        );
        assert_eq!(
            provider_id("org.gnome.Calculator-search-provider.ini"),
            Some("org.gnome.Calculator")
        );
        assert_eq!(
            provider_id("io.github.Example.ini"),
            Some("io.github.Example")
        );
        assert_eq!(provider_id("readme.txt"), None);
        assert_eq!(provider_id(".ini"), None);
    }

    #[test]
    fn disabled_providers_are_filtered() {
        let a = parse_provider("a", INI).unwrap();
        let b = parse_provider("b", INI).unwrap();
        let all = [a, b];
        let disabled = ["a".to_owned()];
        let ids: Vec<_> = enabled(&all, &disabled).map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["b"]);
    }
}
