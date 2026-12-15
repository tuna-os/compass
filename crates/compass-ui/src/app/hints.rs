//! The launcher root's first-run hints: one at a time, until it is learned.
//!
//! A hint ends when the user dismisses it or opens the command it names.
//! `ViewMemory` already remembers builtin views between launches, so the
//! hints need neither a settings section nor a state file of their own.

use super::LauncherApp;
use compass_core::commands::CommandKind;

/// The value left in `ViewMemory` once a hint no longer needs showing.
const DONE: &str = "done";

/// A hint about a feature Compass already ships.
#[derive(Clone, Copy)]
pub(super) enum Hint {
    Snippets,
    Quicklinks,
    Ai,
}

impl Hint {
    /// The order a new user meets the features in.
    const ALL: [Self; 3] = [Self::Snippets, Self::Quicklinks, Self::Ai];

    fn key(self) -> &'static str {
        match self {
            Self::Snippets => "hints.snippets",
            Self::Quicklinks => "hints.quicklinks",
            Self::Ai => "hints.ai",
        }
    }

    pub(super) fn text(self) -> &'static str {
        match self {
            Self::Snippets => {
                "Type a snippet keyword to expand its text. Use Create Snippet to add one."
            }
            Self::Quicklinks => {
                "Quicklinks open sites and files from the search field. Use Manage Shortcuts to add one."
            }
            Self::Ai => "Enable AI mode with the launcher.ai_enabled setting in Open Settings.",
        }
    }
}

impl LauncherApp {
    /// The first hint the user has neither dismissed nor outgrown.
    pub(super) fn next_hint(&self) -> Option<Hint> {
        if !self.onboarding_hints {
            return None;
        }
        Hint::ALL.into_iter().find(|hint| {
            if self.view.view_memory.get(hint.key()).is_some() {
                return false;
            }
            !matches!(*hint, Hint::Ai) || !self.ai_enabled
        })
    }

    pub(super) fn dismiss_hint(&mut self) {
        if let Some(hint) = self.next_hint() {
            self.finish_hint(hint);
        }
    }

    /// Opening the command a hint names counts as learning the feature.
    pub(super) fn finish_hint_for(&mut self, kind: CommandKind) {
        let hint = match kind {
            CommandKind::CreateSnippet | CommandKind::ManageSnippets => Some(Hint::Snippets),
            CommandKind::CreateShortcut | CommandKind::ManageShortcuts => Some(Hint::Quicklinks),
            CommandKind::AiChat => Some(Hint::Ai),
            _ => None,
        };
        if let Some(hint) = hint {
            self.finish_hint(hint);
        }
    }

    pub(super) fn finish_hint(&mut self, hint: Hint) {
        if self.view.view_memory.get(hint.key()).is_none() {
            self.view.view_memory.set(hint.key(), DONE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{app, click};
    use crate::message::Message;

    fn shown(app: &LauncherApp, text: &str) -> bool {
        iced_test::simulator(app.view()).find(text).is_ok()
    }

    #[test]
    fn a_new_user_sees_one_hint_and_can_dismiss_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app(dir.path());
        app.onboarding_hints = true;

        assert!(
            shown(&app, Hint::Snippets.text()),
            "the first hint is painted"
        );
        assert!(
            !shown(&app, Hint::Quicklinks.text()),
            "only one hint at a time"
        );

        let messages = click(&app, "Dismiss");
        assert!(
            messages.iter().any(|m| matches!(m, Message::HintDismissed)),
            "{messages:?}"
        );
        let _ = app.update(Message::HintDismissed);

        assert!(
            !shown(&app, Hint::Snippets.text()),
            "a dismissed hint stays gone"
        );
        assert!(
            shown(&app, Hint::Quicklinks.text()),
            "the next hint takes its place"
        );
    }

    #[test]
    fn the_hint_points_at_the_commands_that_end_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app(dir.path());
        app.onboarding_hints = true;
        app.view.view_memory.set(Hint::Snippets.key(), DONE);

        let command = compass_core::commands::BUILTIN_COMMANDS
            .iter()
            .find(|command| command.kind == CommandKind::CreateShortcut)
            .unwrap();
        let _ = app.open_command(command);

        assert!(
            !shown(&app, Hint::Quicklinks.text()),
            "using quicklinks ends the hint"
        );
        assert!(
            matches!(app.next_hint(), Some(Hint::Ai)),
            "the sequence moves on"
        );
    }

    #[test]
    fn enabling_ai_ends_the_ai_hint_without_a_dismissal() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app(dir.path());
        app.onboarding_hints = true;
        app.view.view_memory.set(Hint::Snippets.key(), DONE);
        app.view.view_memory.set(Hint::Quicklinks.key(), DONE);
        app.ai_enabled = true;

        assert!(app.next_hint().is_none());
        assert!(!shown(&app, Hint::Ai.text()));
    }

    #[test]
    fn harnesses_without_onboarding_get_no_hints() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path());

        assert!(app.next_hint().is_none());
        assert!(!shown(&app, Hint::Snippets.text()));
    }
}
