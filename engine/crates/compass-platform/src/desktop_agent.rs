//! A desktop's own choice of default coding agent — the interface.
//!
//! Compass keeps its own `ai.default_agent` setting. A desktop may own the same
//! choice for every program in the session, and then Compass follows it, so
//! the person
//! chooses once. Which desktop that is, and how it is read, is a platform
//! backend's business: shared crates only see this trait, and
//! [`compass_core::agents::resolve`] decides between the two answers.

use std::future::Future;
use std::pin::Pin;

/// The future a [`DesktopAgentSetting`] returns.
pub type DesktopAgentFuture<'a> = Pin<Box<dyn Future<Output = Option<String>> + Send + 'a>>;

/// Reading the desktop's default coding agent.
pub trait DesktopAgentSetting: std::fmt::Debug + Send + Sync {
    /// The desktop's setting as it reads it, empty when the desktop has the
    /// setting and nothing is chosen. `None` when this desktop has no such
    /// setting or it could not be read, which leaves the choice to Compass's
    /// own setting.
    fn default_agent(&self) -> DesktopAgentFuture<'_>;
}

/// A desktop with no setting of its own: Compass's own setting decides.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoDesktopAgentSetting;

impl DesktopAgentSetting for NoDesktopAgentSetting {
    fn default_agent(&self) -> DesktopAgentFuture<'_> {
        Box::pin(async { None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_desktop_setting_leaves_the_choice_to_compass() {
        let setting: std::sync::Arc<dyn DesktopAgentSetting> =
            std::sync::Arc::new(NoDesktopAgentSetting);
        let mut future = setting.default_agent();
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert_eq!(
            future.as_mut().poll(&mut context),
            std::task::Poll::Ready(None)
        );
    }
}
