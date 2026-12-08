//! The narrow message set the prototype proves.
//!
//! This is deliberately not the extension API's `BrowserExtension/getTabs`:
//! the native host speaks to the WebExtension, and the WebExtension speaks to
//! Compass only through this host. Every request in here must have a reason to
//! cross that process boundary.
//!
//! Browser identity has exactly one source: the `browserId` the extension gives
//! in `connect`. The host echoes it in `connected`, checks it on every tab push
//! and uses it for every tab it relays. No other source may supply an id.

use serde::{Deserialize, Serialize};

/// The version this host implements. The extension and the host must agree;
/// a mismatch is an error, never a guess.
pub const PROTOCOL_VERSION: u32 = 2;

/// A message from the WebExtension to the native host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostRequest {
    /// The first message on the channel. The extension names the browser it is
    /// running in and the native host name it chose to connect to.
    Connect {
        /// Must equal [`PROTOCOL_VERSION`].
        version: u32,
        /// The extension's real browser id, the host's one source of identity.
        browser_id: String,
        /// The native host name the extension used to reach this binary.
        native_host_name: String,
    },
    /// The extension's full tab list, pushed whenever it changes.
    TabsChanged {
        /// Must equal the id given in `connect`.
        browser_id: String,
        /// One entry per tab the user can focus.
        tabs: Vec<Tab>,
    },
}

/// A message from the native host back to the WebExtension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum HostResponse {
    /// The handshake succeeded and the host accepted the extension's identity.
    Connected {
        /// The version both sides will use.
        version: u32,
        /// The browser id the extension chose and the host accepted.
        browser_id: String,
        /// The native host name the extension chose.
        native_host_name: String,
    },
    /// The action was performed.
    Ok,
    /// The engine asked the browser to focus one tab. (v2.)
    Focus {
        /// The browser's own tab id.
        tab_id: i64,
    },
    /// The request was refused, with a reason suitable for the extension's log.
    Error {
        /// Why it was refused.
        message: String,
    },
}

/// One tab, as the WebExtension sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    /// The browser's own tab id.
    pub id: i64,
    /// The page title, when the browser reports one.
    pub title: Option<String>,
    /// The page URL.
    pub url: String,
    /// Whether this is the active tab in its window.
    pub active: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wire_names_are_camel_case() {
        assert_eq!(
            serde_json::to_string(&HostRequest::Connect {
                version: 2,
                browser_id: "org.chromium.Chromium.abc".into(),
                native_host_name: "org.tunaos.compass.browser".into(),
            })
            .unwrap(),
            r#"{"type":"connect","version":2,"browserId":"org.chromium.Chromium.abc","nativeHostName":"org.tunaos.compass.browser"}"#
        );
        assert_eq!(
            serde_json::to_string(&HostRequest::TabsChanged {
                browser_id: "firefox".into(),
                tabs: vec![Tab {
                    id: 7,
                    title: None,
                    url: "https://example.com".into(),
                    active: true,
                }],
            })
            .unwrap(),
            r#"{"type":"tabsChanged","browserId":"firefox","tabs":[{"id":7,"title":null,"url":"https://example.com","active":true}]}"#
        );
    }

    #[test]
    fn an_unknown_request_is_a_parse_error_not_a_panic() {
        assert!(serde_json::from_str::<HostRequest>(r#"{"type":"openUrl"}"#).is_err());
        assert!(serde_json::from_str::<HostRequest>(r#"{"type":"getTabs"}"#).is_err());
    }
}
