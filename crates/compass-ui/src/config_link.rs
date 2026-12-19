//! `compass.json` as the window receives it after a change on disk.
//!
//! Watching a file is the binary's business, like the portal behind
//! [`crate::appearance`]: `compass` watches the file and sends each newly
//! read configuration here, and the window applies what it holds of it
//! (`LauncherApp::apply_reloaded_config`). A test feeds it by hand.

use std::sync::Arc;

use compass_core::Config;

use crate::watch_link::{WatchLink, WatchSender};

/// The window's end of the configuration channel.
pub type ConfigLink = WatchLink<Arc<Config>>;

/// The feeder's end.
pub type ConfigSender = WatchSender<Arc<Config>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_the_watcher_sends_is_what_the_window_receives_once() {
        let (link, sender) = ConfigLink::new();
        sender.send(Arc::new(Config::default())).expect("send");
        let mut updates = link.take_updates().expect("the receiver is there once");
        assert!(link.take_updates().is_none());
        assert_eq!(updates.recv().await.as_deref(), Some(&Config::default()));
    }
}
