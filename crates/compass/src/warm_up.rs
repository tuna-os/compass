//! When a cold engine's deferred start-up work runs.
//!
//! The file indexer walks `$HOME` and Browse Fonts reads every font file. Done
//! at start they compete with the first summons for the same cores (#662), so
//! they wait for the launcher to have been shown, with a timer for a session
//! nobody summons. Either is still done sooner by the first request that needs
//! it.

use std::time::Duration;

use tokio::sync::watch;

/// How long after the first summon the work starts: the new window paints
/// first.
pub const SETTLE: Duration = Duration::from_secs(2);

/// How long after engine start the work starts when nothing summons.
pub const IDLE_FALLBACK: Duration = Duration::from_secs(30);

/// The gate the deferred work waits behind.
#[derive(Debug, Default)]
pub struct WarmUp {
    summoned: watch::Sender<bool>,
}

impl WarmUp {
    /// Records that the launcher was shown.
    pub fn summoned(&self) {
        self.summoned
            .send_if_modified(|summoned| !std::mem::replace(summoned, true));
    }

    /// Returns when the deferred work is due: [`SETTLE`] after the first
    /// summon, or [`IDLE_FALLBACK`] after this call, whichever comes first.
    pub async fn due(&self) {
        let mut summoned = self.summoned.subscribe();
        let after_summon = async {
            // The sender is `self`, so the channel cannot close here.
            let _ = summoned.wait_for(|summoned| *summoned).await;
            tokio::time::sleep(SETTLE).await;
        };
        tokio::select! {
            () = after_summon => {}
            () = tokio::time::sleep(IDLE_FALLBACK) => {}
        }
    }
}
