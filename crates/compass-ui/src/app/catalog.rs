//! Keeping this window's catalog in step with the engine's: asking for the
//! generation, and rescanning off the UI thread when it moved.

use super::{Arc, LauncherApp, Message, Page, Task};
use compass_core::AppIndex;

/// What is installed now, as scanned off the UI thread after the engine's
/// catalog generation moved.
#[derive(Debug)]
pub struct CatalogScan {
    applications: compass_core::AppIndex,
    extensions: Vec<compass_core::extension_commands::ExtensionCommand>,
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
        if generation == self.catalog_generation {
            return Task::none();
        }
        self.catalog_generation = generation;
        let applications = self.app_index.application_scan();
        let extension_dirs = self.app_index.extension_dirs().to_vec();
        Task::perform(
            async move {
                let (sender, receiver) = iced::futures::channel::oneshot::channel();
                std::thread::spawn(move || {
                    // A closed receiver means the window is going away.
                    let _ = sender.send(Arc::new(CatalogScan {
                        applications: applications.build(),
                        extensions: AppIndex::scan_extensions(&extension_dirs),
                    }));
                });
                receiver.await.ok()
            },
            move |scan| Message::CatalogScanned { generation, scan },
        )
    }

    /// Swaps in what [`Self::catalog_moved`] scanned and searches again, so
    /// no row points at a moved entry.
    pub(super) fn catalog_scanned(
        &mut self,
        generation: u64,
        scan: Option<Arc<CatalogScan>>,
    ) -> Task<Message> {
        if generation != self.catalog_generation {
            return Task::none();
        }
        let Some(scan) = scan.and_then(Arc::into_inner) else {
            tracing::warn!("the catalog scan did not finish");
            return Task::none();
        };
        self.app_index.replace_applications(scan.applications);
        self.app_index.set_extensions(scan.extensions);
        if matches!(self.page, Page::Root) {
            // The panel acts on the selected row, which this search replaces.
            self.panel = None;
            self.search_task()
        } else {
            self.results.clear();
            Task::none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{app, deliver, settle, task_messages};
    use compass_core::AppItem;
    use std::fs;

    #[test]
    fn a_moved_catalog_generation_rescans_and_the_same_one_does_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = app(dir.path());
        fs::write(
            dir.path().join("zephyr.desktop"),
            "[Desktop Entry]\nType=Application\nName=Zephyr\nExec=/bin/true\n",
        )
        .expect("write entry");
        let _ = app.update(Message::CatalogGeneration(Ok(0)));
        assert!(app.app_index.get("zephyr.desktop").is_none(), "unchanged");

        let task = app.update(Message::CatalogGeneration(Ok(1)));
        settle(&mut app, task);
        assert!(app.app_index.get("zephyr.desktop").is_some());
        let _ = app.update(Message::QueryChanged("zeph".into()));
        assert_eq!(
            app.selected_item().map(AppItem::key),
            Some("zephyr.desktop")
        );

        fs::remove_file(dir.path().join("zephyr.desktop")).expect("remove");
        let _ = app.update(Message::CatalogGeneration(Ok(1)));
        assert!(
            app.app_index.get("zephyr.desktop").is_some(),
            "same generation"
        );
        let _ = app.update(Message::CatalogGeneration(Err("no engine".into())));
        let task = app.update(Message::CatalogGeneration(Ok(2)));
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

        let task = app.update(Message::CatalogGeneration(Ok(1)));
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
        let older = task_messages(app.update(Message::CatalogGeneration(Ok(1))));
        fs::remove_file(dir.path().join("zephyr.desktop")).expect("remove");
        let newer = task_messages(app.update(Message::CatalogGeneration(Ok(2))));

        deliver(&mut app, newer);
        deliver(&mut app, older);
        assert!(app.app_index.get("zephyr.desktop").is_none());
    }
}
