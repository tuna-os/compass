//! AI Search in the launcher (#483): ask about your documents, read the
//! generated answer, open the documents it came from.
//!
//! A child module of `app` so it can reach the launcher's state without
//! widening it; the view's state is in [`crate::ai_search_page`].

use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::text;

use super::{
    Direction, Element, LauncherApp, Length, Message, Padding, Page, PanelSection, PanelState,
    Task, chord_direction, column, container, focus_search, mouse_area, next_selection, scrollable,
};
use crate::action_panel::Action;
use crate::ai_search_page::{AiSearchPage, NEEDS_ENGINE};

const ASK: &str = "ai-search.ask";
const OPEN: &str = "ai-search.open";
const REVEAL: &str = "ai-search.reveal";
const COPY_ANSWER: &str = "ai-search.copy-answer";
const REBUILD: &str = "ai-search.rebuild";
const DELETE_INDEX: &str = "ai-search.delete-index";

impl LauncherApp {
    /// Opens AI Search. Nothing is asked, read or indexed until a question
    /// is.
    pub(super) fn open_ai_search(&mut self) -> Task<Message> {
        self.page = Page::AiSearch(AiSearchPage::default());
        focus_search()
    }

    /// Asks the typed question; with `rebuild`, after reading the folders
    /// again.
    fn ask_ai_search(&mut self, rebuild: bool) -> Task<Message> {
        self.panel = None;
        let backend = self.backend.clone();
        let Page::AiSearch(page) = &mut self.page else {
            return Task::none();
        };
        let Some((generation, question)) = page.ask() else {
            return Task::none();
        };
        let Some(backend) = backend else {
            page.apply(generation, Err(NEEDS_ENGINE.to_owned()));
            return Task::none();
        };
        Task::perform(
            async move { backend.ai_search(question, rebuild).await },
            move |result| Message::AiSearchAnswered { generation, result },
        )
    }

    /// Opens the selected source, or shows it in the file browser.
    fn open_ai_search_source(&mut self, reveal: bool) -> Task<Message> {
        self.panel = None;
        let Page::AiSearch(page) = &self.page else {
            return Task::none();
        };
        let (Some(source), Some(backend)) = (page.selected_source(), self.backend.clone()) else {
            return Task::none();
        };
        let path = source.path.clone();
        Task::perform(
            async move { backend.open_file(path, reveal).await },
            Message::AiSearchSourceOpened,
        )
    }

    fn delete_ai_search_index(&mut self) -> Task<Message> {
        self.panel = None;
        let Some(backend) = self.backend.clone() else {
            return Task::none();
        };
        Task::perform(
            async move { backend.delete_ai_search_index().await },
            Message::AiSearchIndexDeleted,
        )
    }

    /// Enter: ask a new or failed question, else open the selected source.
    fn ai_search_enter(&mut self) -> Task<Message> {
        let Page::AiSearch(page) = &self.page else {
            return Task::none();
        };
        if page.enter_asks() {
            self.ask_ai_search(false)
        } else {
            self.open_ai_search_source(false)
        }
    }

    /// The panel over the answer and the selected source.
    pub(super) fn open_ai_search_panel(&mut self) -> Option<Task<Message>> {
        let Page::AiSearch(page) = &self.page else {
            return None;
        };
        let mut actions = Vec::new();
        let asks = page.enter_asks();
        if asks {
            actions.push(Action::new("Ask").with_id(ASK).with_shortcut("enter"));
        }
        if page.selected_source().is_some() {
            let open = Action::new("Open Source").with_id(OPEN);
            actions.push(if asks {
                open
            } else {
                open.with_shortcut("enter")
            });
            actions.push(
                Action::new("Show in Files")
                    .with_id(REVEAL)
                    .with_shortcut("ctrl+enter"),
            );
        }
        if page.generated().is_some() {
            actions.push(
                Action::new("Copy Answer")
                    .with_id(COPY_ANSWER)
                    .with_shortcut("ctrl+shift+c"),
            );
        }
        let index = vec![
            Action::new("Rebuild Index")
                .with_id(REBUILD)
                .with_shortcut("ctrl+r"),
            Action::new("Delete Index").with_id(DELETE_INDEX),
        ];
        self.panel = Some(PanelState::new(vec![
            PanelSection {
                name: String::new(),
                actions,
            },
            PanelSection {
                name: "Index".to_owned(),
                actions: index,
            },
        ]));
        Some(iced::widget::operation::focus(super::PANEL_INPUT))
    }

    /// Runs an AI Search panel action, if `id` is one.
    pub(super) fn ai_search_panel_action(&mut self, id: &str) -> Option<Task<Message>> {
        let Page::AiSearch(page) = &self.page else {
            return None;
        };
        match id {
            ASK => Some(self.ask_ai_search(false)),
            OPEN => Some(self.open_ai_search_source(false)),
            REVEAL => Some(self.open_ai_search_source(true)),
            COPY_ANSWER => {
                self.panel = None;
                let answer = page.generated()?.to_owned();
                Some(self.copy_with_hud(answer))
            }
            REBUILD => Some(self.rebuild_ai_search()),
            DELETE_INDEX => Some(self.delete_ai_search_index()),
            _ => None,
        }
    }

    /// Reads the folders again and asks the question shown, or the typed one.
    fn rebuild_ai_search(&mut self) -> Task<Message> {
        if let Page::AiSearch(page) = &mut self.page
            && page.query.trim().is_empty()
            && let Some(asked) = &page.asked
        {
            page.query = asked.clone();
        }
        let Page::AiSearch(page) = &self.page else {
            return Task::none();
        };
        if page.query.trim().is_empty() {
            // Nothing to ask: build the index alone, with an empty question.
            let Some(backend) = self.backend.clone() else {
                return Task::none();
            };
            self.panel = None;
            return Task::perform(
                async move { backend.ai_search(String::new(), true).await },
                |result| Message::AiSearchIndexRebuilt(result.map(|_| ())),
            );
        }
        self.ask_ai_search(true)
    }

    /// The view's keys.
    pub(super) fn ai_search_page_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if modifiers.control() && matches!(key.as_ref(), Key::Character("r")) {
            return self.rebuild_ai_search();
        }
        if modifiers.control()
            && modifiers.shift()
            && matches!(key.as_ref(), Key::Character("c" | "C"))
        {
            let answer = match &self.page {
                Page::AiSearch(page) => page.generated().map(ToOwned::to_owned),
                _ => None,
            };
            return answer.map_or_else(Task::none, |answer| self.copy_with_hud(answer));
        }
        if modifiers.control() && matches!(key.as_ref(), Key::Named(Named::Enter)) {
            return self.open_ai_search_source(true);
        }
        let Page::AiSearch(page) = &mut self.page else {
            return Task::none();
        };
        let direction = match key.as_ref() {
            Key::Named(Named::ArrowDown) => Some(Direction::Down),
            Key::Named(Named::ArrowUp) => Some(Direction::Up),
            Key::Named(Named::Escape) => return self.update(Message::Back),
            Key::Named(Named::Enter) => return self.ai_search_enter(),
            _ => chord_direction(self.keybinding, key.as_ref(), modifiers),
        };
        if let Some(direction) = direction {
            page.selected = next_selection(
                page.sources().len(),
                page.selected,
                direction,
                self.wrap_navigation,
            );
            return crate::scroll::reveal_root_selection();
        }
        Task::none()
    }

    /// Handles the view's messages.
    pub(super) fn ai_search_message(&mut self, message: Message) -> Task<Message> {
        let Page::AiSearch(page) = &mut self.page else {
            return Task::none();
        };
        match message {
            Message::AiSearchQueryChanged(query) => {
                page.query = query;
                page.notice = None;
            }
            Message::AiSearchAnswered { generation, result } => page.apply(generation, result),
            Message::AiSearchSelected(position) => {
                if position < page.sources().len() {
                    page.selected = position;
                }
            }
            Message::AiSearchSourceOpened(Ok(())) => return self.conceal(),
            Message::AiSearchSourceOpened(Err(reason)) => page.notice = Some(reason),
            Message::AiSearchIndexDeleted(result) => {
                page.notice = Some(result.map_or_else(
                    |reason| reason,
                    |()| {
                        "AI Search index deleted. It is built again the next time you ask."
                            .to_owned()
                    },
                ));
            }
            Message::AiSearchIndexRebuilt(result) => {
                page.notice = Some(
                    result.map_or_else(|reason| reason, |()| "AI Search index rebuilt.".to_owned()),
                );
            }
            _ => {}
        }
        crate::scroll::reveal_root_selection()
    }

    /// The labelled answer, over the sources.
    fn ai_search_answer<'a>(&'a self, page: &'a AiSearchPage) -> Option<Element<'a, Message>> {
        let answer = page.generated()?;
        let label = page.generated_label()?;
        let palette = self.palette();
        let geometry = self.geometry.scaled_text(self.font_scale);
        Some(
            container(
                column![
                    text(label)
                        .font(self.font())
                        .size(f32::from(geometry.subtitle_size))
                        .color(palette.muted.to_iced()),
                    text(answer.to_owned())
                        .font(self.font())
                        .size(f32::from(geometry.title_size))
                        .color(palette.text.to_iced()),
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding(Padding::new(12.0).left(16).right(16))
            .into(),
        )
    }

    /// The view's body.
    pub(super) fn ai_search_body<'a>(&'a self, page: &'a AiSearchPage) -> Element<'a, Message> {
        if let Some(empty) = page.empty_notice() {
            return match &page.notice {
                Some(notice) => column![self.notice(empty), self.notice(notice)].into(),
                None => self.notice(empty),
            };
        }
        let mut list = column![].spacing(f32::from(self.geometry.row_spacing));
        for (position, source) in page.sources().iter().enumerate() {
            let selected = position == page.selected;
            let title = AiSearchPage::source_title(position, source);
            let item = self.list_row(
                self.initial_badge(&source.title, selected),
                title,
                self.subtitles.then(|| source.path.clone()),
                selected,
            );
            let item: Element<Message> = mouse_area(item)
                .on_press(Message::AiSearchSelected(position))
                .into();
            let item: Element<Message> = if selected {
                container(item).id(crate::scroll::ROOT_SELECTION).into()
            } else {
                item
            };
            list = list.push(item);
        }
        let mut body = column![];
        if let Some(answer) = self.ai_search_answer(page) {
            body = body.push(answer);
        }
        body = body.push(container(list).padding(Padding::new(6.0).top(8)));
        let content = scrollable(body)
            .id(crate::scroll::ROOT_RESULTS)
            .height(Length::Shrink);
        match page.status_line() {
            Some(line) => column![content, self.notice(&line)].into(),
            None => content.into(),
        }
    }

    /// The view, for assistive technology: the sources as the list, and the
    /// labelled answer, or why there is none, as the status.
    pub(super) fn ai_search_semantics(&self, page: &AiSearchPage) -> super::a11y::PageSemantics {
        let items = page
            .sources()
            .iter()
            .enumerate()
            .map(|(position, source)| {
                super::a11y::item(
                    AiSearchPage::source_title(position, source),
                    Some(source.path.clone()),
                )
            })
            .collect();
        let status = match (page.generated_label(), page.generated()) {
            (Some(label), Some(answer)) => Some(format!("{label} {answer}")),
            _ => page.status_line(),
        };
        super::a11y::PageSemantics::list("Sources", items, page.selected, page.empty_notice())
            .with_status(status.as_deref(), &page.query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_search_page::{AiSearchAnswer, AiSearchSource, PROMPT};
    use crate::app::test_support::{TestBackend, index, open_builtin, pressed, settle};
    use std::sync::Arc;

    fn answered() -> AiSearchAnswer {
        AiSearchAnswer {
            answer: Some("The tomatoes go in by the shed in May [1].".into()),
            model: Some("qwen3:8b".into()),
            notice: None,
            sources: vec![AiSearchSource {
                path: "/home/me/Notes/garden.md".into(),
                title: "garden.md".into(),
                passage: "The tomatoes go in the raised bed by the shed in May.".into(),
            }],
        }
    }

    fn ai_search_app(answer: Result<AiSearchAnswer, String>) -> (LauncherApp, Arc<TestBackend>) {
        let dir = tempfile::tempdir().unwrap();
        let backend = Arc::new(TestBackend::default());
        *backend.ai_search.lock().unwrap() = Some(answer);
        let mut app = LauncherApp::with_index(index(dir.path()));
        app.backend = Some(backend.clone());
        open_builtin(&mut app, "ai search", "commands:ai-search");
        (app, backend)
    }

    #[test]
    fn nothing_is_asked_until_enter_then_the_answer_is_labelled_with_its_source() {
        let (mut app, backend) = ai_search_app(Ok(answered()));
        let Page::AiSearch(page) = &app.page else {
            panic!("not AI Search: {}", app.state_line());
        };
        assert_eq!(page.empty_notice(), Some(PROMPT));
        let _ = app.update(Message::AiSearchQueryChanged(
            "when do tomatoes go in".into(),
        ));
        assert!(
            backend.ai_search_asks.lock().unwrap().is_empty(),
            "typing asks nothing"
        );
        let task = app.update(pressed(Named::Enter));
        settle(&mut app, task);
        assert_eq!(
            *backend.ai_search_asks.lock().unwrap(),
            [("when do tomatoes go in".to_owned(), false)]
        );
        {
            let mut ui = iced_test::simulator(app.view());
            assert!(ui.find("[1] garden.md").is_ok(), "the source is a row");
            assert!(
                ui.find("Generated answer by qwen3:8b. It can be wrong: check the sources.")
                    .is_ok(),
                "the answer is labelled as generated"
            );
        }
        let status = app.semantics().status.unwrap_or_default();
        assert!(
            status.starts_with("Generated answer by qwen3:8b"),
            "{status}"
        );
        let task = app.update(pressed(Named::Enter));
        settle(&mut app, task);
        assert_eq!(
            *backend.opened.lock().unwrap(),
            [("/home/me/Notes/garden.md".to_owned(), false)],
            "Enter on the same question opens its source"
        );
    }

    #[test]
    fn ai_search_says_why_when_ai_is_off() {
        let (mut app, _backend) = ai_search_app(Err("AI is turned off.".into()));
        let _ = app.update(Message::AiSearchQueryChanged("tomatoes".into()));
        let task = app.update(pressed(Named::Enter));
        settle(&mut app, task);
        let Page::AiSearch(page) = &app.page else {
            panic!("left AI Search");
        };
        assert_eq!(page.empty_notice(), Some("AI is turned off."));
    }

    #[test]
    fn enter_asks_a_failed_question_again_and_the_panel_offers_it() {
        let offers_ask = |app: &mut LauncherApp| {
            let _ = app.open_ai_search_panel();
            let panel = app.panel.take().expect("the panel opened");
            panel
                .sections
                .iter()
                .flat_map(|section| &section.actions)
                .any(|action| action.id.as_deref() == Some(ASK))
        };
        let (mut app, backend) = ai_search_app(Err("AI is turned off.".into()));
        let _ = app.update(Message::AiSearchQueryChanged("tomatoes".into()));
        let task = app.update(pressed(Named::Enter));
        settle(&mut app, task);
        assert!(offers_ask(&mut app), "Ask is offered after a failure");

        *backend.ai_search.lock().unwrap() = Some(Ok(answered()));
        let task = app.update(pressed(Named::Enter));
        settle(&mut app, task);
        let ask = ("tomatoes".to_owned(), false);
        assert_eq!(
            *backend.ai_search_asks.lock().unwrap(),
            [ask.clone(), ask],
            "Enter asks again, without rebuilding the index"
        );
        let Page::AiSearch(page) = &app.page else {
            panic!("left AI Search");
        };
        assert_eq!(page.sources().len(), 1, "the second answer is shown");
        assert!(!offers_ask(&mut app), "Enter now opens the source");
    }

    #[test]
    fn with_no_model_the_sources_still_show_and_say_why() {
        let (mut app, _backend) = ai_search_app(Ok(AiSearchAnswer {
            answer: None,
            model: None,
            notice: Some("No generated answer. Could not reach the AI endpoint.".into()),
            ..answered()
        }));
        let _ = app.update(Message::AiSearchQueryChanged("tomatoes".into()));
        let task = app.update(pressed(Named::Enter));
        settle(&mut app, task);
        let mut ui = iced_test::simulator(app.view());
        assert!(ui.find("[1] garden.md").is_ok());
        assert!(
            ui.find("No generated answer. Could not reach the AI endpoint.")
                .is_ok()
        );
    }
}
