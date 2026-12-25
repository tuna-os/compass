//! What the action panel shows, apart from any toolkit (ADR-0025). The Iced
//! view of the same state is `view_panel` in `panel.rs`. Its keys are already
//! the state's: a front end draws this, and sends what is typed in the filter
//! and what is clicked.

use super::LauncherApp;
use crate::action_panel::{self, RowKind};

/// The room kept around the panel, and the most it takes of the card.
const MARGIN: f32 = 8.0;
const ROOM_CAP: f32 = 360.0;

/// One line of the panel's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelLine {
    /// A rule between two sections.
    Divider,
    /// A section's name.
    Header(String),
    /// An action.
    Action {
        /// Its row, for [`crate::Message::PanelClicked`].
        position: usize,
        /// What it is called.
        title: String,
        /// Its shortcut, as a badge shows it.
        shortcut: Option<String>,
        /// Whether Enter runs it.
        selected: bool,
    },
}

/// What the panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelModel {
    /// The actions under what has been typed.
    Actions {
        /// The text in the panel's filter.
        filter: String,
        /// The list; empty when nothing matches.
        lines: Vec<PanelLine>,
    },
    /// The shortcut recorder, in the panel's place.
    Recorder {
        /// The item a shortcut is being given.
        title: String,
        /// The keys held so far.
        chord: String,
        /// What the recorder says.
        status: String,
        /// Whether that is a refusal.
        error: bool,
        /// How to remove the shortcut the item has, when it has one.
        remove_hint: Option<&'static str>,
    },
}

impl LauncherApp {
    /// The open action panel.
    #[must_use]
    pub fn panel_model(&self) -> Option<PanelModel> {
        let panel = self.panel.as_ref()?;
        if let Some(recorder) = &panel.recorder {
            return Some(PanelModel::Recorder {
                title: recorder.title.clone(),
                chord: recorder.tokens.join(" "),
                status: recorder.status.clone(),
                error: recorder.error,
                remove_hint: recorder
                    .current
                    .is_some()
                    .then_some(crate::shortcut_recorder::REMOVE_HINT),
            });
        }
        let lines = panel
            .rows
            .iter()
            .enumerate()
            .filter_map(|(position, row)| {
                let section = panel.sections.get(row.section)?;
                Some(match row.kind {
                    RowKind::Divider => PanelLine::Divider,
                    RowKind::Header => PanelLine::Header(section.name.to_uppercase()),
                    RowKind::Item => {
                        let action = section.actions.get(row.action?)?;
                        PanelLine::Action {
                            position,
                            title: action.title.clone(),
                            shortcut: action
                                .shortcut
                                .as_deref()
                                .map(compass_core::key_combo::badge),
                            selected: usize::try_from(panel.selected) == Ok(position),
                        }
                    }
                })
            })
            .collect();
        Some(PanelModel::Actions {
            filter: panel.filter.clone(),
            lines,
        })
    }

    /// How tall the card's content has to be for the panel to float inside
    /// it. It does not shrink as the filter narrows the list.
    #[must_use]
    pub fn panel_room(&self) -> Option<f32> {
        let panel = self.panel.as_ref()?;
        if panel.recorder.is_some() {
            return None;
        }
        let rows = action_panel::flatten(&panel.sections, "");
        Some((action_panel::natural_height(&rows) + 2.0 * MARGIN).min(ROOM_CAP))
    }
}
