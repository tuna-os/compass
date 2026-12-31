//! Handing one process's scanned applications to another, which builds the same
//! index without scanning.

use std::collections::HashMap;
use std::sync::Arc;

use compass_xdg::DesktopEntry;

use super::{AppIndex, AppIndexBuilder, AppItem, application_item};

/// The applications one index found, for another process to build the same
/// index from without scanning.
///
/// Precedence, shadowing and visibility are already decided in it.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ApplicationSnapshot {
    /// The shown applications, in scan order; actions come from their entry.
    shown: Vec<SnapshotApp>,
    /// [`AppIndex::hidden_applications`].
    hidden: Vec<SnapshotApp>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct SnapshotApp {
    desktop_id: String,
    entry: DesktopEntry,
    launchable: bool,
}

impl From<&AppItem> for SnapshotApp {
    fn from(item: &AppItem) -> SnapshotApp {
        SnapshotApp {
            desktop_id: item.desktop_id.clone(),
            entry: DesktopEntry::clone(&item.entry),
            launchable: item.launchable,
        }
    }
}

impl AppIndexBuilder {
    /// Builds the index over `snapshot`'s applications without scanning for
    /// any. Commands and extensions are as [`Self::build`] has them, and a
    /// later rescan reads this builder's directories. [`AppIndex::skipped`] is
    /// empty: the scan's diagnostics stay with whoever scanned.
    #[must_use]
    pub fn build_from(self, snapshot: ApplicationSnapshot) -> AppIndex {
        let mut items = Vec::new();
        let mut by_key = HashMap::new();
        for app in snapshot.shown {
            self.push_application(
                &app.desktop_id,
                app.entry,
                app.launchable,
                &mut items,
                &mut by_key,
            );
        }
        let hidden = snapshot
            .hidden
            .into_iter()
            .map(|app| application_item(&app.desktop_id, Arc::new(app.entry), app.launchable))
            .collect();
        self.assemble(items, by_key, Vec::new(), hidden)
    }
}

impl AppIndex {
    /// What [`AppIndexBuilder::build_from`] needs to hold these applications
    /// too.
    #[must_use]
    pub fn application_snapshot(&self) -> ApplicationSnapshot {
        ApplicationSnapshot {
            shown: self
                .items
                .iter()
                .filter(|item| !item.is_action())
                .map(SnapshotApp::from)
                .collect(),
            hidden: self.hidden.iter().map(SnapshotApp::from).collect(),
        }
    }
}
