//! The rest of the desktop's interface settings, as the window receives them:
//! the accent colour and the text scaling factor.
//!
//! libadwaita applications follow `org.freedesktop.appearance accent-color`
//! (falling back to GNOME's `org.gnome.desktop.interface accent-color`) and
//! GTK follows `text-scaling-factor`, both live. The launcher does the same
//! so that it does not stay blue, or small, after the user changes them in
//! Settings. As with [`crate::appearance`], this crate does not know a portal
//! is on the other end: `compass` feeds the channel, and a test can too.

use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use crate::accent::AccentColor;

/// Distinguishes two links so Iced does not treat their subscriptions as one.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// The smallest and largest text scale the launcher's layout accepts. GNOME
/// allows 0.5 to 3.0; past these bounds rows would clip or the card overflow.
pub const TEXT_SCALE_RANGE: (f32, f32) = (0.75, 1.5);

/// One changed interface setting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InterfaceChange {
    /// The desktop's accent, already mapped to one of libadwaita's.
    Accent(AccentColor),
    /// `org.gnome.desktop.interface text-scaling-factor`.
    TextScale(f32),
}

/// The launcher's text scale for an interface font of `points` and the
/// desktop's text scaling `factor`: 11 pt at 1.0 is what the geometry was
/// designed for, and the result is clamped to [`TEXT_SCALE_RANGE`].
#[must_use]
pub fn font_scale(points: Option<f32>, factor: Option<f32>) -> f32 {
    let points = points.filter(|p| p.is_finite() && *p > 0.0).unwrap_or(11.0);
    let factor = factor.filter(|f| f.is_finite() && *f > 0.0).unwrap_or(1.0);
    (points / 11.0 * factor).clamp(TEXT_SCALE_RANGE.0, TEXT_SCALE_RANGE.1)
}

/// The window's end of the interface channel.
#[derive(Debug, Clone)]
pub struct InterfaceLink {
    id: u64,
    updates: Arc<Mutex<Option<mpsc::UnboundedReceiver<InterfaceChange>>>>,
}

/// The feeder's end.
pub type InterfaceSender = mpsc::UnboundedSender<InterfaceChange>;

impl InterfaceLink {
    /// A new link, and the sender that drives it.
    #[must_use]
    pub fn new() -> (Self, InterfaceSender) {
        let (sender, receiver) = mpsc::unbounded_channel();
        (
            Self {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                updates: Arc::new(Mutex::new(Some(receiver))),
            },
            sender,
        )
    }

    fn take_updates(&self) -> Option<mpsc::UnboundedReceiver<InterfaceChange>> {
        self.updates.lock().ok()?.take()
    }

    /// A subscription yielding each change. It ends when the feeder drops
    /// its sender, leaving the window on what it last drew.
    pub fn subscription(&self) -> iced::Subscription<InterfaceChange> {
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

impl Hash for InterfaceLink {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_text_scales_the_launcher_like_gtk() {
        assert_eq!(font_scale(None, None), 1.0);
        assert_eq!(font_scale(Some(11.0), Some(1.25)), 1.25);
        assert_eq!(font_scale(Some(14.0), None), 14.0 / 11.0);
    }

    #[test]
    fn extreme_settings_are_clamped_and_nonsense_is_ignored() {
        assert_eq!(font_scale(Some(11.0), Some(3.0)), TEXT_SCALE_RANGE.1);
        assert_eq!(font_scale(Some(6.0), Some(0.5)), TEXT_SCALE_RANGE.0);
        assert_eq!(font_scale(Some(f32::NAN), Some(-1.0)), 1.0);
    }

    #[tokio::test]
    async fn what_the_feeder_sends_is_what_the_window_receives() {
        let (link, sender) = InterfaceLink::new();
        sender
            .send(InterfaceChange::Accent(AccentColor::Teal))
            .expect("send");
        let mut updates = link.take_updates().expect("the receiver is there once");
        assert_eq!(
            updates.recv().await,
            Some(InterfaceChange::Accent(AccentColor::Teal))
        );
        assert!(link.take_updates().is_none());
    }
}
