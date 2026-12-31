//! Keeping this window's catalog in step with the engine's: asking for the
//! generation, rescanning off the UI thread when it moved, and swapping the
//! result in under a root list that may be in use.

use super::{Arc, Fallback, LauncherApp, Message, Page, RootRow, Task};
use compass_core::AppIndex;
use compass_core::commands::BuiltinCommand;
use compass_core::extension_commands::ExtensionCommand;

/// What is installed now, as scanned off the UI thread after the engine's
/// catalog generation moved.
#[derive(Debug)]
pub struct CatalogScan {
    applications: AppIndex,
    extensions: Vec<ExtensionCommand>,
}

/// Which scan an answer is from, and what it may still replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanTicket {
    generation: u64,
    applications: u64,
    extensions: u64,
}

/// How often each half of this window's catalog has been replaced, or asked
/// to be. A scan replaces a half only if nothing has since it started.
#[derive(Debug, Default)]
pub(super) struct CatalogEpochs {
    applications: u64,
    extensions: u64,
}

/// What a root row stands for, whatever position its entry is at.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum RowKey {
    /// A root item, by entrypoint id.
    Item(String),
    Fallback(String),
    FallbackCommand(&'static BuiltinCommand),
    /// A provider's hit, by provider and result id.
    Hit(String, String),
    Calculator,
    Update,
}

impl LauncherApp {
    /// Asks the engine whether its catalog moved since this window last
    /// looked.
    pub(super) fn catalog_task(&self) -> Task<Message> {
        let Some(backend) = self.backend.clone() else {
            return Task::none();
        };
        Task::perform(
            async move { backend.catalog_generation().await },
            Message::CatalogGeneration,
        )
    }

    /// The engine rescanned applications or extensions: this window scans
    /// its own copy again, as the C++'s one process reloads its root items on
    /// `appsChanged`.
    ///
    /// The scan runs on its own thread, not in `update`, which would hold up
    /// typing right after a summon. The old rows stay until it lands. A plain
    /// thread rather than `spawn_blocking`, so it needs no particular executor.
    pub(super) fn catalog_moved(&mut self, generation: u64) -> Task<Message> {
        if self.catalog_generation == Some(generation) {
            return Task::none();
        }
        self.catalog_generation = Some(generation);
        self.catalog_scanning = true;
        self.catalog_epochs.applications += 1;
        self.catalog_epochs.extensions += 1;
        let ticket = ScanTicket {
            generation,
            applications: self.catalog_epochs.applications,
            extensions: self.catalog_epochs.extensions,
        };
        let applications = self.app_index.application_scan();
        let extension_dirs = self.app_index.extension_dirs().to_vec();
        Task::perform(
            async move {
                let (sender, receiver) = iced::futures::channel::oneshot::channel();
                let spawned = std::thread::Builder::new().spawn(move || {
                    // A closed receiver means the window is going away.
                    let _ = sender.send(Arc::new(CatalogScan {
                        applications: applications.build(),
                        extensions: AppIndex::scan_extensions(&extension_dirs),
                    }));
                });
                if let Err(error) = spawned {
                    tracing::warn!(%error, "could not start the catalog scan");
                }
                receiver.await.ok()
            },
            move |scan| Message::CatalogScanned { ticket, scan },
        )
    }

    /// Takes what [`Self::catalog_moved`] scanned, less whatever has been
    /// replaced since. A scan that did not finish is forgotten, so the next
    /// summon tries again.
    pub(super) fn catalog_scanned(
        &mut self,
        ticket: ScanTicket,
        scan: Option<Arc<CatalogScan>>,
    ) -> Task<Message> {
        let newest = self.catalog_generation == Some(ticket.generation);
        if newest {
            self.catalog_scanning = false;
        }
        let Some(scan) = scan.and_then(Arc::into_inner) else {
            tracing::warn!("the catalog scan did not finish");
            if newest {
                self.catalog_generation = None;
            }
            return Task::none();
        };
        let applications =
            (ticket.applications == self.catalog_epochs.applications).then_some(scan.applications);
        let extensions =
            (ticket.extensions == self.catalog_epochs.extensions).then_some(scan.extensions);
        if applications.is_some() || extensions.is_some() {
            self.replace_catalog(applications, extensions);
        }
        Task::none()
    }

    /// Whether the engine may list applications this window does not have yet.
    pub(super) fn catalog_behind(&self) -> bool {
        self.catalog_scanning || self.catalog_generation.is_none()
    }

    /// Scans the applications again here and now, for Refresh Apps.
    pub(super) fn rescan_applications_now(&mut self) {
        self.catalog_epochs.applications += 1;
        let fresh = self.app_index.application_scan().build();
        self.replace_catalog(Some(fresh), None);
    }

    /// Scans the extensions again here and now, after an install or uninstall.
    pub(super) fn rescan_extensions_now(&mut self) {
        self.catalog_epochs.extensions += 1;
        let fresh = AppIndex::scan_extensions(self.app_index.extension_dirs());
        self.replace_catalog(None, Some(fresh));
    }

    /// Swaps in new halves of the catalog. Root rows are positions into it,
    /// so each is found again by what it stands for, or dropped with it. The
    /// list is then stale: [`Self::refresh_root_task`] ranks it again.
    fn replace_catalog(
        &mut self,
        applications: Option<AppIndex>,
        extensions: Option<Vec<ExtensionCommand>>,
    ) {
        let selected = self.selected_row_key();
        let rows: Vec<(Option<RowKey>, RootRow)> = self
            .results
            .iter()
            .map(|&row| (self.row_key(row), row))
            .collect();
        if let Some(fresh) = applications {
            self.app_index.replace_applications(fresh);
        }
        if let Some(fresh) = extensions {
            self.app_index.set_extensions(fresh);
        }
        let first_favorite = usize::from(self.update_shown());
        let favorites = first_favorite..first_favorite + self.favorites_len;
        self.results.clear();
        for (position, (key, row)) in rows.into_iter().enumerate() {
            match key.and_then(|key| self.row_for_key(&key, row)) {
                Some(row) => self.results.push(row),
                None if favorites.contains(&position) => self.favorites_len -= 1,
                None => {}
            }
        }
        self.restore_selection(selected);
        self.root_stale = true;
    }

    /// Ranks a root list left stale by [`Self::replace_catalog`], keeping the
    /// selected row. With an engine the old rows stay until it answers.
    pub(super) fn refresh_root_task(&mut self) -> Task<Message> {
        self.root_stale = false;
        if let Some(backend) = self.backend.clone()
            && self.provider_scope.is_none()
        {
            self.search_in_place = true;
            // A search still in flight was asked after the engine rescanned,
            // and its answer serves. Provider hits are not from this catalog.
            if self.search_task.is_some() {
                return Task::none();
            }
            let query = self.query.clone();
            let generation = self.search_generation;
            let (task, handle) =
                Task::perform(async move { backend.search(query).await }, move |result| {
                    Message::SearchCompleted { generation, result }
                })
                .abortable();
            self.search_task = Some(handle.abort_on_drop());
            return task;
        }
        let selected = self.selected_row_key();
        self.search();
        self.restore_selection(selected);
        crate::scroll::reveal_root_selection()
    }

    pub(super) fn selected_row_key(&self) -> Option<RowKey> {
        self.row_key(self.selected_row()?)
    }

    /// Selects the row `key` stands for. When it is gone the first row is
    /// selected, and a panel over it closed.
    pub(super) fn restore_selection(&mut self, key: Option<RowKey>) {
        let Some(key) = key else {
            return;
        };
        let found = self
            .results
            .iter()
            .position(|&row| self.row_key(row).as_ref() == Some(&key));
        self.selected = found.unwrap_or(0);
        if found.is_none() && matches!(self.page, Page::Root) {
            self.panel = None;
        }
    }

    fn row_key(&self, row: RootRow) -> Option<RowKey> {
        Some(match row {
            RootRow::Fallback(Fallback::Command(command)) => RowKey::FallbackCommand(command),
            RootRow::Fallback(Fallback::Extension(index)) => {
                RowKey::Fallback(self.root_id(RootRow::Extension(index))?)
            }
            RootRow::Fallback(Fallback::Shortcut(index)) => {
                RowKey::Fallback(self.root_id(RootRow::Shortcut(index))?)
            }
            RootRow::SearchProvider(group_idx, hit_idx) => {
                let (group, hit) = self.search_provider_hit(group_idx, hit_idx)?;
                RowKey::Hit(group.provider_id.clone(), hit.id.clone())
            }
            RootRow::Calculator => RowKey::Calculator,
            RootRow::Update => RowKey::Update,
            item => RowKey::Item(self.root_id(item)?),
        })
    }

    /// The row for `key` in the catalog as it is now; `old` is the row it
    /// was taken from.
    fn row_for_key(&self, key: &RowKey, old: RootRow) -> Option<RootRow> {
        match key {
            RowKey::Item(id) => self.row_for_id(id),
            RowKey::Fallback(id) => match self.row_for_id(id)? {
                RootRow::Extension(index) => Some(RootRow::Fallback(Fallback::Extension(index))),
                RootRow::Shortcut(index) => Some(RootRow::Fallback(Fallback::Shortcut(index))),
                _ => None,
            },
            RowKey::FallbackCommand(_) | RowKey::Hit(..) | RowKey::Calculator | RowKey::Update => {
                Some(old)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::RootRow;
    use crate::app::test_support::{TestBackend, app, deliver, settle, task_messages};
    use crate::backend::Generations;
    use crate::message::Direction;
    use compass_core::AppItem;
    use std::fs;

    fn at(catalog: u64) -> Generations {
        Generations {
            catalog,
            ..Generations::default()
        }
    }

    #[test]
    fn a_moved_catalog_generation_rescans_and_the_same_one_does_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = app(dir.path());
        fs::write(
            dir.path().join("zephyr.desktop"),
            "[Desktop Entry]\nType=Application\nName=Zephyr\nExec=/bin/true\n",
        )
        .expect("write entry");
        let _ = app.update(Message::CatalogGeneration(Ok(at(0))));
        assert!(app.app_index.get("zephyr.desktop").is_none(), "unchanged");

        let task = app.update(Message::CatalogGeneration(Ok(at(1))));
        settle(&mut app, task);
        assert!(app.app_index.get("zephyr.desktop").is_some());
        let _ = app.update(Message::QueryChanged("zeph".into()));
        assert_eq!(
            app.selected_item().map(AppItem::key),
            Some("zephyr.desktop")
        );

        fs::remove_file(dir.path().join("zephyr.desktop")).expect("remove");
        let _ = app.update(Message::CatalogGeneration(Ok(at(1))));
        assert!(
            app.app_index.get("zephyr.desktop").is_some(),
            "same generation"
        );
        let _ = app.update(Message::CatalogGeneration(Err("no engine".into())));
        let task = app.update(Message::CatalogGeneration(Ok(at(2))));
        settle(&mut app, task);
        assert!(app.app_index.get("zephyr.desktop").is_none());
    }

    fn write_entry(dir: &std::path::Path, name: &str) {
        fs::write(
            dir.join(format!("{name}.desktop")),
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n"),
        )
        .expect("write entry");
    }

    #[test]
    fn a_moved_generation_leaves_the_index_alone_until_the_scan_is_delivered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = app(dir.path());
        write_entry(dir.path(), "zephyr");

        let task = app.update(Message::CatalogGeneration(Ok(at(1))));
        assert!(
            app.app_index.get("zephyr.desktop").is_none(),
            "update() scanned the filesystem"
        );
        deliver(&mut app, task_messages(task));
        assert!(app.app_index.get("zephyr.desktop").is_some());
    }

    #[test]
    fn a_scan_overtaken_by_a_newer_generation_is_dropped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = app(dir.path());
        write_entry(dir.path(), "zephyr");
        let older = task_messages(app.update(Message::CatalogGeneration(Ok(at(1)))));
        fs::remove_file(dir.path().join("zephyr.desktop")).expect("remove");
        let newer = task_messages(app.update(Message::CatalogGeneration(Ok(at(2)))));

        deliver(&mut app, newer);
        deliver(&mut app, older);
        assert!(app.app_index.get("zephyr.desktop").is_none());
    }

    fn selected_key(app: &LauncherApp) -> Option<String> {
        app.selected_item().map(|item| item.key().to_owned())
    }

    /// A window on two applications that both match "zq", the second selected.
    fn second_of_two_selected(dir: &std::path::Path) -> LauncherApp {
        write_entry(dir, "zqb");
        write_entry(dir, "zqc");
        let mut app = app(dir);
        let _ = app.update(Message::QueryChanged("zq".into()));
        let _ = app.update(Message::MoveSelection(Direction::Down));
        assert!(app.selected_item().is_some());
        app
    }

    /// The same over an engine that answers `alpha`, then `beta`.
    fn backend_beta_selected(dir: &std::path::Path) -> LauncherApp {
        write_entry(dir, "alpha");
        write_entry(dir, "beta");
        let mut app = app(dir);
        app.backend = Some(Arc::new(TestBackend {
            keys: vec!["applications:alpha".into(), "applications:beta".into()],
            ..TestBackend::default()
        }));
        let task = app.update(Message::QueryChanged("a".into()));
        deliver(&mut app, task_messages(task));
        let _ = app.update(Message::MoveSelection(Direction::Down));
        assert_eq!(selected_key(&app).as_deref(), Some("beta.desktop"));
        app
    }

    fn start_scan(app: &mut LauncherApp, generation: u64) -> Vec<Message> {
        task_messages(app.update(Message::CatalogGeneration(Ok(at(generation)))))
    }

    #[test]
    fn the_swap_keeps_the_selected_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = second_of_two_selected(dir.path());
        let (before, rows) = (selected_key(&app), app.results.len());
        // Sorts ahead of both, so every position moves.
        write_entry(dir.path(), "zqa");
        let scan = start_scan(&mut app, 1);
        deliver(&mut app, scan);
        assert_eq!(app.results.len(), rows + 1);
        assert_eq!(selected_key(&app), before);
    }

    #[test]
    fn the_engine_answer_after_a_swap_keeps_the_selected_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = backend_beta_selected(dir.path());
        write_entry(dir.path(), "aaa");
        let scan = start_scan(&mut app, 1);
        let mut search = Vec::new();
        for message in scan {
            search.extend(task_messages(app.update(message)));
        }
        assert!(app.results.len() >= 2, "the old rows stay until the answer");
        assert_eq!(selected_key(&app).as_deref(), Some("beta.desktop"));
        deliver(&mut app, search);
        assert_eq!(selected_key(&app).as_deref(), Some("beta.desktop"));
    }

    #[test]
    fn a_selected_entry_that_is_gone_gives_way_to_the_first_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = second_of_two_selected(dir.path());
        let (gone, rows) = (selected_key(&app).expect("a row"), app.results.len());
        fs::remove_file(dir.path().join(gone)).expect("remove");
        let scan = start_scan(&mut app, 1);
        deliver(&mut app, scan);
        assert_eq!(app.selected, 0);
        assert_eq!(app.results.len(), rows - 1);
    }

    #[test]
    fn a_scan_that_lands_on_another_page_leaves_the_root_with_its_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = second_of_two_selected(dir.path());
        let (before, rows) = (selected_key(&app), app.results.len());
        write_entry(dir.path(), "zqa");
        let scan = start_scan(&mut app, 1);
        let _ = app.open_browse_apps();
        deliver(&mut app, scan);
        let task = app.update(Message::Back);
        settle(&mut app, task);
        assert_eq!(app.results.len(), rows + 1);
        assert_eq!(selected_key(&app), before);
    }

    #[test]
    fn a_synchronous_rescan_is_not_undone_by_an_older_scan() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = app(dir.path());
        let older = start_scan(&mut app, 1);
        write_entry(dir.path(), "zephyr");
        let _ = app.open_compass_command("refresh-apps");
        deliver(&mut app, older);
        assert!(app.app_index.get("zephyr.desktop").is_some());
    }

    #[test]
    fn a_failed_scan_is_tried_again_at_the_next_summon() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = app(dir.path());
        let mut failed = start_scan(&mut app, 1);
        for message in &mut failed {
            if let Message::CatalogScanned { scan, .. } = message {
                *scan = None;
            }
        }
        deliver(&mut app, failed);
        write_entry(dir.path(), "zephyr");
        let again = start_scan(&mut app, 1);
        deliver(&mut app, again);
        assert!(app.app_index.get("zephyr.desktop").is_some());
    }

    #[test]
    fn an_application_the_scan_has_not_delivered_yet_is_left_out_of_an_answer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = backend_beta_selected(dir.path());
        let _scanning = app.update(Message::CatalogGeneration(Ok(at(1))));
        let _pending = app.update(Message::QueryChanged("al".into()));
        let _ = app.update(Message::SearchCompleted {
            generation: app.search_generation,
            result: Ok(vec!["applications:new".into(), "applications:alpha".into()]),
        });
        assert_eq!(app.error, None);
        assert_eq!(selected_key(&app).as_deref(), Some("alpha.desktop"));
    }

    #[test]
    fn an_uninstall_keeps_root_rows_on_their_own_commands() {
        let dir = tempfile::tempdir().expect("tempdir");
        for name in ["first", "second"] {
            let ext = dir.path().join("extensions").join(name);
            fs::create_dir_all(&ext).expect("dir");
            fs::write(
                ext.join("package.json"),
                format!(
                    r#"{{"name": "{name}", "title": "{name}", "author": "someone",
                        "commands": [{{"name": "go", "title": "Greet {name}", "mode": "no-view"}}]}}"#
                ),
            )
            .expect("manifest");
        }
        let mut app = LauncherApp::with_index(
            AppIndex::builder()
                .dir(dir.path())
                .extension_dirs([dir.path().join("extensions")])
                .build(),
        );
        let _ = app.update(Message::QueryChanged("greet".into()));
        let title = |app: &LauncherApp| match app.selected_row() {
            Some(RootRow::Extension(index)) => {
                Some(app.app_index.extensions()[index].title.clone())
            }
            _ => None,
        };
        let _ = app.update(Message::MoveSelection(Direction::Down));
        let kept = title(&app).expect("an extension row");
        let removed = if kept.ends_with("first") {
            "second"
        } else {
            "first"
        };
        fs::remove_dir_all(dir.path().join("extensions").join(removed)).expect("remove");
        app.store_changed(removed, false);
        assert_eq!(title(&app), Some(kept));
    }

    #[test]
    fn an_open_panel_stays_only_while_its_row_does() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = second_of_two_selected(dir.path());
        let _ = app.update(Message::TogglePanel);
        assert!(app.panel.is_some());
        let scan = start_scan(&mut app, 1);
        deliver(&mut app, scan);
        assert!(app.panel.is_some(), "the row is still there");

        let gone = selected_key(&app).expect("a row");
        fs::remove_file(dir.path().join(gone)).expect("remove");
        let scan = start_scan(&mut app, 2);
        deliver(&mut app, scan);
        assert!(app.panel.is_none());
    }

    #[test]
    fn an_engine_answer_that_arrives_on_another_page_is_asked_for_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = backend_beta_selected(dir.path());
        let scan = start_scan(&mut app, 1);
        let mut search = Vec::new();
        for message in scan {
            search.extend(task_messages(app.update(message)));
        }
        let _ = app.open_browse_apps();
        deliver(&mut app, search);
        assert!(app.search_task.is_none());
        let task = app.update(Message::Back);
        assert!(app.search_task.is_some(), "asked again");
        settle(&mut app, task);
        assert_eq!(selected_key(&app).as_deref(), Some("beta.desktop"));
    }

    #[test]
    fn an_overtaken_scan_still_delivers_the_half_nothing_replaced() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ext = dir.path().join("extensions/hello");
        let mut app = LauncherApp::with_index(
            AppIndex::builder()
                .dir(dir.path())
                .extension_dirs([dir.path().join("extensions")])
                .build(),
        );
        fs::create_dir_all(&ext).expect("dir");
        fs::write(
            ext.join("package.json"),
            r#"{"name": "hello", "title": "Hello", "author": "someone",
                "commands": [{"name": "go", "title": "Go", "mode": "no-view"}]}"#,
        )
        .expect("manifest");
        let scan = start_scan(&mut app, 1);
        let _ = app.open_compass_command("refresh-apps");
        deliver(&mut app, scan);
        assert_eq!(app.app_index.extensions().len(), 1);
    }

    #[test]
    fn an_error_from_an_answer_that_beat_the_generation_goes_when_the_rows_arrive() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_entry(dir.path(), "alpha");
        let mut app = app(dir.path());
        app.backend = Some(Arc::new(TestBackend {
            keys: vec!["applications:new".into(), "applications:alpha".into()],
            ..TestBackend::default()
        }));
        write_entry(dir.path(), "new");
        let task = app.update(Message::QueryChanged("a".into()));
        deliver(&mut app, task_messages(task));
        assert!(app.error.is_some(), "this window has not scanned it");

        let scan = start_scan(&mut app, 1);
        deliver(&mut app, scan);
        assert_eq!(app.error, None);
        assert!(app.results.len() >= 2, "both rows are shown");
        assert_eq!(selected_key(&app).as_deref(), Some("new.desktop"));
    }

    /// Fails the search that is on its way.
    fn fail_search(app: &mut LauncherApp) {
        let _pending = app.update(Message::QueryChanged("a".into()));
        let _ = app.update(Message::SearchCompleted {
            generation: app.search_generation,
            result: Err("offline".into()),
        });
        assert!(app.error.is_some());
    }

    #[test]
    fn a_failed_search_is_no_longer_reported_once_the_refresh_is_answered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = backend_beta_selected(dir.path());
        fail_search(&mut app);
        let scan = start_scan(&mut app, 1);
        deliver(&mut app, scan);
        assert_eq!(app.error, None);
        assert!(!app.results.is_empty());
    }

    #[test]
    fn a_refresh_keeps_a_notice_that_is_not_about_the_search() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = backend_beta_selected(dir.path());
        fail_search(&mut app);
        let scan = start_scan(&mut app, 1);
        let _ = app.open_compass_command("reload-scripts");
        let notice = app.error.clone();
        deliver(&mut app, scan);
        assert_eq!(app.error, notice);
        assert!(!app.results.is_empty());
    }
}
