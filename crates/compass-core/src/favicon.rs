//! Which service a site's favicon is fetched from: `FaviconService`.
//!
//! A port of `src/server/src/favicon`, minus the fetching and the cache,
//! which are the window's (`compass_ui::remote_image`). The C++ asks one of
//! two web services for a domain's icon, chosen by `favicon_service` in the
//! configuration: `twenty` (its default), `google`, or `none` to fetch
//! nothing and show the placeholder the caller falls back to.
//!
//! Unlike the C++, a service is asked only about a host it can know
//! ([`is_public_host`]). The host of a copied link is sent to a third party
//! here, and a router's address or an intranet name tells that party what is
//! on the user's network while getting no icon back.

/// A favicon service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Service {
    /// `https://twenty-icons.com`, the C++ default.
    #[default]
    Twenty,
    /// Google's `s2/favicons`.
    Google,
    /// Favicons are not fetched.
    None,
}

/// The size asked for, in pixels: the first of the C++ requesters' sizes
/// (`{128, 64, 32, 16}`), which is the only one they ever ask for, the
/// fallback to the smaller ones not being connected.
pub const SIZE: u32 = 128;

/// The endings of names that are never in the public DNS: this machine
/// (`localhost`), the local link (`local`), private networks (`internal`,
/// `lan`, `home`, `corp`, `home.arpa`), Tor (`onion`) and the names reserved
/// for tests (`test`, `invalid`). Each is the labels a name ends with.
const PRIVATE_SUFFIXES: &[&[&str]] = &[
    &["localhost"],
    &["local"],
    &["internal"],
    &["lan"],
    &["home"],
    &["corp"],
    &["home", "arpa"],
    &["onion"],
    &["test"],
    &["invalid"],
];

/// Whether a public favicon service can know `host`: a name in the public DNS.
///
/// Not an IP address in any spelling, not a single-label name (`wiki`,
/// `localhost`), not a name under one of [`PRIVATE_SUFFIXES`], and not text
/// that is no host name at all. Such a host is on the user's own machine or
/// network, or nowhere.
#[must_use]
pub fn is_public_host(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host).to_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let [_, .., last] = labels.as_slice() else {
        return false;
    };
    labels.iter().all(|label| is_label(label))
        && is_top_level(last)
        && !PRIVATE_SUFFIXES
            .iter()
            .any(|suffix| labels.ends_with(suffix))
}

/// Whether `label` is one label of a host name: letters, digits, `-` and `_`.
/// An empty label is not, nor one with a colon or a bracket (IPv6), a slash,
/// a space or a percent sign.
fn is_label(label: &str) -> bool {
    !label.is_empty()
        && label
            .chars()
            .all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_')
}

/// Whether `label` can be a top-level domain: letters only, or the `xn--`
/// form of one in another script. A last label with a digit in it makes the
/// host an IPv4 address to a browser (`192.168.1.1`, `127.1`, `0x7f.0.0.1`).
fn is_top_level(label: &str) -> bool {
    label.starts_with("xn--") || label.chars().all(char::is_alphabetic)
}

impl Service {
    /// The service `favicon_service` names (`twenty`, `google`, `none`);
    /// `None` for anything else, which the C++ logs and ignores, keeping the
    /// service it had.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "twenty" => Some(Self::Twenty),
            "google" => Some(Self::Google),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    /// The service a configuration's top-level `favicon_service` names, the
    /// default when it names none or an unknown one.
    #[must_use]
    pub fn from_config(value: Option<&serde_json::Value>) -> Self {
        value
            .and_then(serde_json::Value::as_str)
            .and_then(Self::from_id)
            .unwrap_or_default()
    }

    /// The image URL for `domain`'s favicon, or `None` when favicons are off
    /// or `domain` is not one a service can know ([`is_public_host`]), which
    /// includes no domain at all.
    #[must_use]
    pub fn url(self, domain: &str) -> Option<String> {
        if !is_public_host(domain) {
            return None;
        }
        match self {
            Self::Twenty => Some(format!("https://twenty-icons.com/{domain}/{SIZE}")),
            Self::Google => Some(format!(
                "https://www.google.com/s2/favicons?domain={domain}&sz={SIZE}"
            )),
            Self::None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_service_asks_for_the_cpps_url_and_none_asks_nothing() {
        assert_eq!(
            Service::Twenty.url("example.com").as_deref(),
            Some("https://twenty-icons.com/example.com/128")
        );
        assert_eq!(
            Service::Google.url("example.com").as_deref(),
            Some("https://www.google.com/s2/favicons?domain=example.com&sz=128")
        );
        assert_eq!(Service::None.url("example.com"), None);
        assert_eq!(Service::Twenty.url(""), None);
    }

    #[test]
    fn a_host_on_the_users_own_machine_or_network_is_never_sent_to_a_service() {
        for host in [
            // An address, however it is written.
            "192.168.1.1",
            "10.0.0.7",
            "8.8.8.8",
            "127.1",
            "0x7f.0.0.1",
            "2130706433",
            "::1",
            "[::1]",
            "fe80::1",
            "::ffff:192.168.1.1",
            // A single label.
            "localhost",
            "wiki",
            "nas",
            // A name that is never in the public DNS.
            "printer.local",
            "git.corp.internal",
            "router.lan",
            "nas.home.arpa",
            "app.localhost",
            "intranet.corp",
            "media.home",
            "abcdefghijklmnop.onion",
            "staging.test",
            "nothing.invalid",
            // The same, as a link can spell it.
            "Router.LAN",
            "printer.local.",
            // Not a host name.
            "",
            ".",
            "example..com",
            "example.com/../x",
            "example.com?x=1",
            "a b.com",
            "%31%32%37.0.0.1",
        ] {
            for service in [Service::Twenty, Service::Google] {
                assert_eq!(service.url(host), None, "{host:?}");
            }
        }
    }

    #[test]
    fn a_public_name_is_still_asked_for_as_it_was_written() {
        for host in [
            "example.com",
            "docs.rs",
            "sub.domain.example.co.uk",
            "Example.COM",
            "example.com.",
            "my-site.io",
            "xn--bcher-kva.de",
            "b\u{fc}cher.de",
            "\u{43f}\u{440}\u{438}\u{43c}\u{435}\u{440}.\u{440}\u{444}",
            "example.xn--p1ai",
            // Ends like a private name without being under one.
            "mylan.dev",
            "local.example.com",
            "internal.example.org",
            "home.arpa.example.net",
        ] {
            assert_eq!(
                Service::Twenty.url(host),
                Some(format!("https://twenty-icons.com/{host}/128")),
                "{host:?}"
            );
        }
    }

    #[test]
    fn the_configuration_names_the_service_and_twenty_is_the_default() {
        let read = |value: serde_json::Value| Service::from_config(Some(&value));
        assert_eq!(read(serde_json::json!("google")), Service::Google);
        assert_eq!(read(serde_json::json!("none")), Service::None);
        assert_eq!(read(serde_json::json!("bing")), Service::Twenty);
        assert_eq!(Service::from_config(None), Service::Twenty);
    }
}
