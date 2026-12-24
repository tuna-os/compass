//! Shared channel-to-Iced-subscription bridge for host-fed settings.
//!
//! `compass-ui` must not know how the host watches portals or config files
//! (ADR-0013). Each live stream arrives over an unbounded channel wrapped in a
//! [`WatchLink`]: a cloneable, hashable handle whose `id` keeps Iced's
//! subscription identity stable across re-evaluations and whose receiver is
//! handed out once when the stream starts.

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

/// Distinguishes two links so Iced does not treat their subscriptions as one.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// The window's end of a live-update channel.
#[derive(Debug)]
pub struct WatchLink<T> {
    id: u64,
    updates: Arc<Mutex<Option<mpsc::UnboundedReceiver<T>>>>,
}

impl<T> Clone for WatchLink<T> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            updates: Arc::clone(&self.updates),
        }
    }
}

/// The feeder's end of a [`WatchLink`].
pub type WatchSender<T> = mpsc::UnboundedSender<T>;

impl<T: Send + 'static> WatchLink<T> {
    /// A new link, and the sender that drives it.
    #[must_use]
    pub fn new() -> (Self, WatchSender<T>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        (
            Self {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                updates: Arc::new(Mutex::new(Some(receiver))),
            },
            sender,
        )
    }

    /// Takes the receiver, leaving `None` behind.
    ///
    /// Public so a host can assert what it fed a link without an Iced runtime.
    pub fn take_updates(&self) -> Option<mpsc::UnboundedReceiver<T>> {
        self.updates.lock().ok()?.take()
    }

    /// A subscription yielding each item sent on the channel.
    ///
    /// Ends when the feeder drops its sender, which leaves the window on
    /// whatever it last drew rather than reverting to a default.
    pub fn subscription(&self) -> iced::Subscription<T> {
        iced::Subscription::run_with(self.clone(), |link| {
            let updates = link.take_updates();
            iced::futures::stream::unfold(updates, |updates| async move {
                let mut updates = updates?;
                let next = updates.recv().await?;
                Some((next, Some(updates)))
            })
        })
    }
}

impl<T> Hash for WatchLink<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}
