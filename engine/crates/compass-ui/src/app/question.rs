//! The question the card is asking, apart from any toolkit (ADR-0025). Both
//! front ends draw it from here; its keys are the state's.

use super::{LauncherApp, answer_keys, link_keys};

/// A question waiting for Enter or Escape, in the card's place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// What is asked.
    pub title: String,
    /// What answering does.
    pub message: String,
    /// The keys that answer.
    pub keys: String,
}

impl LauncherApp {
    /// The question being asked, if one is.
    #[must_use]
    pub fn question(&self) -> Option<Question> {
        if let Some(link) = &self.link_confirm {
            Some(Question {
                title: format!("Allow {} to run from a link?", link.title),
                message: "A link from outside Compass can run this command. Allow Once runs it now, Always Allow remembers this command, and Deny runs nothing.".to_owned(),
                keys: link_keys().to_owned(),
            })
        } else if let Some(pending) = &self.agent_confirm {
            Some(Question {
                title: format!("Allow Compass to open {}?", pending.name),
                message: format!(
                    "This runs {} on your computer, outside Compass's sandbox and with your permissions. Allow Once runs it now, Always Allow remembers it until you take it back in Script Permissions, and Deny runs nothing.",
                    pending.program
                ),
                keys: link_keys().to_owned(),
            })
        } else if let Some(confirm) = &self.confirm {
            Some(Question {
                title: confirm.title.clone(),
                message: confirm.message.clone(),
                keys: answer_keys(&confirm.confirm_text),
            })
        } else {
            self.power_confirm.map(|power| Question {
                title: compass_core::power_commands::CONFIRM_TITLE.to_owned(),
                message: compass_core::power_commands::CONFIRM_BODY.to_owned(),
                keys: answer_keys(power.name),
            })
        }
    }
}
