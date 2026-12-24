//! Opening the AI page, driving its engine, and running confirmed actions.

use super::{LauncherApp, Message, Page, Task};
use crate::ai_page::{AI_PROMPT, AiMessage, AiPage};
use compass_acp::{AiEvent, ContextChip, Provider, SuggestionKind, ThreadStore};

/// Whole sentences shown for outcomes and failures.
const STORE_FAILED: &str = "Conversations could not be opened.";
const INSTALL_FAILED: &str = "The install command could not be planned or run.";
const NOT_IN_CATALOG: &str = "Installed, but the app is not in the catalog yet.";

/// Metadata only: the file's bytes never leave Compass.
fn file_chip(path: &str, name: &str) -> ContextChip {
    let metadata = std::fs::metadata(path)
        .map(|info| format!("{} bytes", info.len()))
        .unwrap_or_else(|_| "File".to_owned());
    ContextChip::File {
        name: name.to_owned(),
        path: path.into(),
        metadata,
    }
}

impl LauncherApp {
    /// The ACP command from compass.json, or the built-in default.
    fn configured_provider(&self) -> Provider {
        self.config_path
            .as_deref()
            .and_then(|path| compass_core::Config::load_from(path).ok())
            .map(|config| Provider::new(config.launcher().ai_provider()))
            .unwrap_or_else(Provider::opencode)
    }

    /// Only reachable from the AI command, which exists when AI is opted in.
    pub(super) fn open_ai(&mut self) -> Task<Message> {
        if !self.ai_enabled {
            return Task::none();
        }
        let store = match ThreadStore::open() {
            Ok(store) => store,
            Err(_) => {
                self.error = Some(STORE_FAILED.to_owned());
                return Task::none();
            }
        };
        let mut page = AiPage::new(store);
        page.set_providers(self.configured_provider().command, &*self.host_programs);
        if let Some(file) = self.last_file.clone() {
            page.context = Some(file_chip(&file.0, &file.1));
        }
        page.refresh_threads();
        self.page = Page::Ai(page);
        iced::widget::operation::focus(AI_PROMPT)
    }

    /// Attaches the first clipboard row as an excerpt, never its file contents.
    fn ai_clipboard_task(&self) -> Task<Message> {
        let Some(clipboard) = self.clipboard.clone() else {
            return Task::none();
        };
        Task::perform(
            async move { clipboard.clipboard_history(String::new(), 1).await },
            |result| {
                let excerpt = result
                    .ok()
                    .and_then(|rows| rows.into_iter().next())
                    .map(|row| row.preview)
                    .unwrap_or_default();
                Message::Ai(AiMessage::ClipboardLoaded(excerpt))
            },
        )
    }

    /// Handle one AI message. The whole page lives in `Page::Ai`.
    pub(super) fn ai_message(&mut self, message: Message) -> Task<Message> {
        let Message::Ai(message) = message else {
            return Task::none();
        };
        if !self.ai_enabled {
            return Task::none();
        }
        match message {
            AiMessage::PromptChanged(text) => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.prompt = text;
                Task::none()
            }
            AiMessage::Focus => iced::widget::operation::focus(AI_PROMPT),
            AiMessage::CancelTurn => {
                let Page::Ai(page) = &self.page else {
                    return Task::none();
                };
                page.cancel_turn();
                Task::none()
            }
            AiMessage::Leave => {
                self.page = Page::Root;
                Task::none()
            }
            AiMessage::ClipboardLoaded(excerpt) => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                if excerpt.is_empty() || page.context.is_some() {
                    return Task::none();
                }
                page.context = Some(ContextChip::clipboard(&excerpt));
                Task::none()
            }
            AiMessage::UseClipboard => self.ai_clipboard_task(),
            AiMessage::UseFile => {
                let Some((path, name)) = self.last_file.clone() else {
                    let Page::Ai(page) = &mut self.page else {
                        return Task::none();
                    };
                    page.status = Some("No file is selected.".to_owned());
                    return Task::none();
                };
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.context = Some(file_chip(&path, &name));
                Task::none()
            }
            AiMessage::ClearContext => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.context = None;
                Task::none()
            }
            AiMessage::Submit => self.ai_submit(),
            AiMessage::Tick => self.ai_drain(),
            AiMessage::RefreshThreads => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.refresh_threads();
                Task::none()
            }
            AiMessage::OpenThread(thread) => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.open_thread(thread);
                Task::none()
            }
            AiMessage::DeleteThread(id) => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                if page.thread.id == id {
                    page.clear_thread();
                }
                if page.store.delete(&id).is_err() {
                    page.status = Some(STORE_FAILED.to_owned());
                }
                page.refresh_threads();
                Task::none()
            }
            AiMessage::SelectProvider(provider) => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.select_provider(provider);
                Task::none()
            }
            AiMessage::Consent => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.consented = true;
                page.status = None;
                Task::none()
            }
            AiMessage::AskConfirm(kind) => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.pending = Some(kind);
                page.status = None;
                Task::none()
            }
            AiMessage::CancelConfirm => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.pending = None;
                Task::none()
            }
            AiMessage::Confirm => self.ai_confirm(),
            AiMessage::DismissResult => {
                let Page::Ai(page) = &mut self.page else {
                    return Task::none();
                };
                page.suggestion = None;
                page.pending = None;
                Task::none()
            }
            AiMessage::ActionDone(result) => self.ai_action_done(result),
            AiMessage::InstallDone { app_id, result } => self.ai_install_done(app_id, result),
        }
    }

    fn ai_submit(&mut self) -> Task<Message> {
        let Page::Ai(page) = &mut self.page else {
            return Task::none();
        };
        let text = page.prompt.trim().to_owned();
        if text.is_empty() || page.busy {
            return Task::none();
        }
        if !page.consented {
            return Task::none();
        }
        if let Err(error) = page.ensure_engine(std::sync::Arc::clone(&self.host_programs)) {
            page.status = Some(error);
            return Task::none();
        }
        page.refresh_thread();
        page.show_user(text.clone());
        let thread = page.thread.clone();
        let context = page.context.clone();
        page.prompt.clear();
        page.busy = true;
        page.suggestion = None;
        page.pending = None;
        page.status = None;
        if let Some(engine) = page.engine.as_ref() {
            engine.prompt(thread, text, context);
        }
        Task::none()
    }

    fn ai_drain(&mut self) -> Task<Message> {
        let Page::Ai(page) = &mut self.page else {
            return Task::none();
        };
        let events: Vec<AiEvent> = {
            let Some(engine) = page.engine.as_mut() else {
                return Task::none();
            };
            std::iter::from_fn(|| engine.try_event()).collect()
        };
        for event in events {
            match event {
                AiEvent::Answer { text, .. } => {
                    page.turns.push(crate::ai_page::ChatTurn {
                        role: compass_acp::Role::Assistant,
                        text,
                    });
                }
                AiEvent::Suggestion { suggestion, .. } => {
                    page.suggestion = Some(suggestion);
                }
                AiEvent::Cancelled(_) => {
                    page.busy = false;
                    page.status = Some("The request was cancelled.".to_owned());
                }
                AiEvent::Done(_) => {
                    page.busy = false;
                    page.refresh_threads();
                }
                AiEvent::Error(error) => {
                    page.busy = false;
                    page.status = Some(error);
                }
            }
        }
        Task::none()
    }

    fn ai_confirm(&mut self) -> Task<Message> {
        let Page::Ai(page) = &mut self.page else {
            return Task::none();
        };
        let Some(kind) = page.pending.take() else {
            return Task::none();
        };
        page.status = None;
        let done = |result| Message::Ai(AiMessage::ActionDone(result));
        match kind {
            SuggestionKind::InstallAndOpen { app_id, .. } => {
                let installer = self.installer.clone();
                let id = app_id.clone();
                Task::perform(
                    async move {
                        let plan = installer.install_plan(&id).map_err(|e| e.to_string())?;
                        let mut command = tokio::process::Command::from(plan.command());
                        command.kill_on_drop(true);
                        let status = tokio::time::timeout(
                            std::time::Duration::from_secs(300),
                            command.status(),
                        )
                        .await
                        .map_err(|_| "The installer timed out.".to_owned())?
                        .map_err(|error| format!("{INSTALL_FAILED} {error}"))?;
                        if !status.success() {
                            return Err(format!(
                                "{INSTALL_FAILED} the installer exited with {status}"
                            ));
                        }
                        Ok::<_, String>(())
                    },
                    move |result| {
                        Message::Ai(AiMessage::InstallDone {
                            app_id: app_id.clone(),
                            result,
                        })
                    },
                )
            }
            SuggestionKind::SetWallpaper { path } => {
                let Some(backend) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        backend
                            .set_wallpaper(path.to_string_lossy().into_owned())
                            .await
                    },
                    done,
                )
            }
            SuggestionKind::CreateCalendarEntry { file_name, ics } => {
                let Some(backend) = self.backend.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let Some(home) = compass_xdg::brand::state_home() else {
                            return Err(STORE_FAILED.to_owned());
                        };
                        let directory = home.join("compass").join("ai");
                        #[cfg(unix)]
                        {
                            use std::os::unix::fs::DirBuilderExt as _;
                            std::fs::DirBuilder::new()
                                .recursive(true)
                                .mode(0o700)
                                .create(&directory)
                                .map_err(|error| {
                                    format!("The calendar file could not be created: {error}")
                                })?;
                        }
                        #[cfg(not(unix))]
                        std::fs::create_dir_all(&directory).map_err(|error| {
                            format!("The calendar file could not be created: {error}")
                        })?;
                        let safe = std::path::Path::new(&file_name)
                            .file_name()
                            .map(|part| part.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "event.ics".to_owned());
                        let path = directory.join(safe);
                        #[cfg(unix)]
                        {
                            use std::io::Write as _;
                            use std::os::unix::fs::OpenOptionsExt as _;
                            let mut file = std::fs::OpenOptions::new()
                                .write(true)
                                .create(true)
                                .truncate(true)
                                .mode(0o600)
                                .open(&path)
                                .map_err(|error| {
                                    format!("The calendar file could not be written: {error}")
                                })?;
                            file.write_all(ics.as_bytes()).map_err(|error| {
                                format!("The calendar file could not be written: {error}")
                            })?;
                        }
                        #[cfg(not(unix))]
                        std::fs::write(&path, ics).map_err(|error| {
                            format!("The calendar file could not be written: {error}")
                        })?;
                        backend
                            .open_file(path.to_string_lossy().into_owned(), false)
                            .await
                    },
                    done,
                )
            }
            SuggestionKind::OpenApp { app_id } => match open_installed_app(self, &app_id) {
                Some(task) => task,
                None => Task::done(done(Err("That app is not installed.".to_owned()))),
            },
            SuggestionKind::FindFile { query } => self.open_search_files(query),
            SuggestionKind::OpenSettings { page } => {
                let tab = page
                    .as_deref()
                    .and_then(compass_core::settings_catalog::CorePage::from_tab)
                    .map(compass_core::settings_catalog::CorePage::id);
                self.open_settings(tab)
            }
        }
    }

    fn ai_install_done(&mut self, app_id: String, result: Result<(), String>) -> Task<Message> {
        if let Err(error) = result {
            if let Page::Ai(page) = &mut self.page {
                page.status = Some(error);
            }
            return Task::none();
        }
        if let Some(task) = open_installed_app(self, &app_id) {
            return task;
        }
        if let Page::Ai(page) = &mut self.page {
            page.status = Some(NOT_IN_CATALOG.to_owned());
        }
        Task::none()
    }

    fn ai_action_done(&mut self, result: Result<(), String>) -> Task<Message> {
        let Page::Ai(page) = &mut self.page else {
            return Task::none();
        };
        page.status = Some(match result {
            Ok(()) => "The action was completed.".to_owned(),
            Err(error) => error,
        });
        Task::none()
    }
}

/// Find the installed app in the catalog and open it. Kept separate so the
/// install command is never conflated with the catalog lookup.
pub(super) fn open_installed_app(app: &LauncherApp, app_id: &str) -> Option<Task<Message>> {
    let wanted = app_id.trim_end_matches(".desktop");
    let item = app.app_index.items().iter().find(|item| {
        !item.is_action()
            && (item.desktop_id().trim_end_matches(".desktop") == wanted || item.key() == app_id)
    })?;
    let launcher = app.launcher.clone();
    let entry = item.entry().clone();
    Some(Task::perform(
        async move { launcher.launch(&entry, &[]).await },
        |result| {
            Message::Ai(AiMessage::ActionDone(
                result.map(|_| ()).map_err(|error| error.to_string()),
            ))
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::task_messages;
    use compass_acp::{Suggestion, SuggestionKind, Thread, ThreadStore};
    use compass_core::AppIndex;
    use std::path::PathBuf;

    fn ai_app() -> LauncherApp {
        let mut app = LauncherApp::with_index(AppIndex::builder().build());
        app.ai_enabled = true;
        app
    }

    #[test]
    fn the_command_is_absent_until_the_person_opts_in() {
        let mut app = LauncherApp::with_index(AppIndex::builder().build());
        app.query = "ask ai".to_owned();
        app.search();
        assert!(!app
            .results
            .iter()
            .any(|row| matches!(row, super::super::RootRow::Command(command) if command.entrypoint == "ai")));

        app.ai_enabled = true;
        app.search();
        assert!(app
            .results
            .iter()
            .any(|row| matches!(row, super::super::RootRow::Command(command) if command.entrypoint == "ai")));
    }

    #[test]
    fn opening_the_page_without_opt_in_keeps_the_root_search() {
        let mut app = LauncherApp::with_index(AppIndex::builder().build());
        let _ = app.open_ai();
        assert!(matches!(app.page, Page::Root));
    }

    #[test]
    fn an_action_waits_for_its_own_confirmation() {
        let mut app = ai_app();
        let store = ThreadStore::with_root(std::env::temp_dir());
        app.page = Page::Ai(AiPage::new(store));
        let kind = SuggestionKind::InstallAndOpen {
            app_id: "org.example.App".to_owned(),
            path: PathBuf::from("/tmp/example"),
        };
        let suggestion = Suggestion {
            title: "Readers for book.epub".to_owned(),
            detail: "A good fit".to_owned(),
            provenance: vec!["OpenCode".to_owned()],
            kind: kind.clone(),
        };
        let Page::Ai(page) = &mut app.page else {
            panic!("AI page");
        };
        page.suggestion = Some(suggestion);
        assert!(page.pending.is_none());

        let _ = app.update(Message::Ai(AiMessage::AskConfirm(kind)));
        let Page::Ai(page) = &mut app.page else {
            panic!("AI page");
        };
        assert_eq!(
            page.pending,
            Some(SuggestionKind::InstallAndOpen {
                app_id: "org.example.App".to_owned(),
                path: PathBuf::from("/tmp/example"),
            })
        );

        let _ = app.update(Message::Ai(AiMessage::CancelConfirm));
        let Page::Ai(page) = &mut app.page else {
            panic!("AI page");
        };
        assert!(page.pending.is_none());
    }

    #[test]
    fn a_clipboard_chip_carries_only_a_bounded_excerpt() {
        let mut app = ai_app();
        let store = ThreadStore::with_root(std::env::temp_dir());
        app.page = Page::Ai(AiPage::new(store));
        let text = "x".repeat(5000);
        let _ = app.update(Message::Ai(AiMessage::ClipboardLoaded(text.clone())));
        let Page::Ai(page) = &mut app.page else {
            panic!("AI page");
        };
        let label = page.context_label().expect("a chip");
        assert!(label.len() < text.len());
    }

    #[test]
    fn the_first_prompt_waits_for_consent() {
        let mut app = ai_app();
        let store = ThreadStore::with_root(std::env::temp_dir());
        app.page = Page::Ai(AiPage::new(store));
        let _ = app.update(Message::Ai(AiMessage::PromptChanged("hello".to_owned())));
        let _ = app.update(Message::Ai(AiMessage::Submit));
        let Page::Ai(page) = &app.page else {
            panic!("AI page");
        };
        assert!(page.turns.is_empty());
        assert!(!page.busy);
        assert!(page.engine.is_none());
        assert_eq!(page.prompt, "hello");
    }

    #[test]
    fn an_unavailable_provider_is_never_started() {
        let mut app = ai_app();
        let store = ThreadStore::with_root(std::env::temp_dir());
        let mut page = AiPage::new(store);
        page.set_providers(
            "compass-no-such-agent-on-path".to_owned(),
            &compass_platform::NullHostPrograms,
        );
        page.consented = true;
        app.page = Page::Ai(page);
        let _ = app.update(Message::Ai(AiMessage::PromptChanged("hello".to_owned())));
        let _ = app.update(Message::Ai(AiMessage::Submit));
        let Page::Ai(page) = &app.page else {
            panic!("AI page");
        };
        assert!(page.engine.is_none());
        assert!(!page.busy);
        assert!(
            page.status
                .as_deref()
                .is_some_and(|status| status.contains("not installed"))
        );
        assert_eq!(page.prompt, "hello");
    }

    #[test]
    fn a_saved_thread_can_be_opened_and_its_active_copy_cleared_before_delete() {
        let store = ThreadStore::with_root(std::env::temp_dir());
        let mut saved = Thread::new("Saved chat");
        saved.session_id = Some("session-42".to_owned());
        store.save(&saved).expect("saved thread");

        let mut app = ai_app();
        app.page = Page::Ai(AiPage::new(store.clone()));
        let _ = app.update(Message::Ai(AiMessage::RefreshThreads));
        {
            let Page::Ai(page) = &app.page else {
                panic!("AI page");
            };
            assert!(page.threads.iter().any(|thread| thread.id == saved.id));
        }

        let _ = app.update(Message::Ai(AiMessage::OpenThread(saved.clone())));
        {
            let Page::Ai(page) = &app.page else {
                panic!("AI page");
            };
            assert_eq!(page.thread.session_id.as_deref(), Some("session-42"));
            assert_eq!(page.thread.id, saved.id);
        }

        let id = saved.id.clone();
        let _ = app.update(Message::Ai(AiMessage::DeleteThread(id.clone())));
        let Page::Ai(page) = &app.page else {
            panic!("AI page");
        };
        assert_ne!(page.thread.id, id);
        assert!(page.turns.is_empty());
        assert!(store.get(&id).expect("store").is_none());
    }

    fn arm(app: &mut LauncherApp, kind: SuggestionKind) {
        let Page::Ai(page) = &mut app.page else {
            panic!("AI page");
        };
        page.suggestion = Some(Suggestion {
            title: "Suggested".to_owned(),
            detail: "why".to_owned(),
            provenance: vec!["Suggested by AI".to_owned()],
            kind: kind.clone(),
        });
        let _ = app.update(Message::Ai(AiMessage::AskConfirm(kind)));
    }

    #[test]
    fn every_task_has_its_own_confirm_question() {
        let questions = [
            AiPage::confirm_question(&SuggestionKind::InstallAndOpen {
                app_id: "org.example.Reader".to_owned(),
                path: PathBuf::from("/tmp/book.epub"),
            }),
            AiPage::confirm_question(&SuggestionKind::OpenApp {
                app_id: "org.example.Reader".to_owned(),
            }),
            AiPage::confirm_question(&SuggestionKind::FindFile {
                query: "invoice".to_owned(),
            }),
            AiPage::confirm_question(&SuggestionKind::OpenSettings {
                page: Some("appearance".to_owned()),
            }),
        ];
        for (index, question) in questions.iter().enumerate() {
            assert!(!question.is_empty());
            assert!(questions[index + 1..].iter().all(|other| other != question));
        }
    }

    #[test]
    fn a_file_search_and_a_settings_page_open_only_after_the_click() {
        let mut app = ai_app();
        app.page = Page::Ai(AiPage::new(ThreadStore::with_root(std::env::temp_dir())));
        arm(
            &mut app,
            SuggestionKind::FindFile {
                query: "invoice 2026".to_owned(),
            },
        );
        assert!(matches!(app.page, Page::Ai(_)));
        let _ = app.update(Message::Ai(AiMessage::Confirm));
        let Page::Files(files) = &app.page else {
            panic!("file search page");
        };
        assert_eq!(files.query, "invoice 2026");

        app.page = Page::Ai(AiPage::new(ThreadStore::with_root(std::env::temp_dir())));
        arm(
            &mut app,
            SuggestionKind::OpenSettings {
                page: Some("appearance".to_owned()),
            },
        );
        assert!(matches!(app.page, Page::Ai(_)));
        let _ = app.update(Message::Ai(AiMessage::Confirm));
        let Page::Settings(settings) = &app.page else {
            panic!("settings page");
        };
        assert_eq!(settings.selected_key(), "appearance");
    }

    #[test]
    fn opening_a_missing_app_reports_it_without_installing() {
        let mut app = ai_app();
        app.page = Page::Ai(AiPage::new(ThreadStore::with_root(std::env::temp_dir())));
        arm(
            &mut app,
            SuggestionKind::OpenApp {
                app_id: "org.example.Missing".to_owned(),
            },
        );
        for message in task_messages(app.update(Message::Ai(AiMessage::Confirm))) {
            let _ = app.update(message);
        }
        let Page::Ai(page) = &app.page else {
            panic!("AI page");
        };
        assert_eq!(page.status.as_deref(), Some("That app is not installed."));
    }
}
