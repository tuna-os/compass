//! AI Models in the launcher (#531): the local model server's status, its
//! models, and choosing the default one.
//!
//! A child module of `app` so it can reach the launcher's state without
//! widening it; the list's state is in [`crate::ai_models_page`].

use iced::keyboard::{Key, Modifiers, key::Named};

use super::{
    Direction, Element, LauncherApp, Length, Message, Padding, Page, PanelSection, PanelState,
    Task, chord_direction, column, container, focus_search, mouse_area, next_selection, scrollable,
};
use crate::action_panel::Action;
use crate::ai_models_page::{self, AiModelsPage};

const MAKE_DEFAULT: &str = "ai-models.make-default";
const REFRESH: &str = "ai-models.refresh";

/// The setting the default model is kept in.
const DEFAULT_MODEL_KEY: &str = "ai.default_model";

impl LauncherApp {
    /// Opens AI Models and asks the server.
    pub(super) fn open_ai_models(&mut self) -> Task<Message> {
        self.page = Page::AiModels(AiModelsPage::default());
        Task::batch([self.load_ai_models(), focus_search()])
    }

    fn load_ai_models(&mut self) -> Task<Message> {
        let Some(backend) = self.backend.clone() else {
            if let Page::AiModels(page) = &mut self.page {
                page.apply(Err("AI Models needs the Compass engine".to_owned()));
            }
            return Task::none();
        };
        Task::perform(
            async move { backend.ai_models().await },
            Message::AiModelsLoaded,
        )
    }

    /// Makes the selected model the default.
    fn make_selected_default(&mut self) -> Task<Message> {
        self.panel = None;
        let Page::AiModels(page) = &self.page else {
            return Task::none();
        };
        let (Some(model), Some(backend)) = (page.selected_model(), self.backend.clone()) else {
            return Task::none();
        };
        let model = model.to_owned();
        Task::batch([
            Task::perform(
                async move {
                    backend
                        .set_setting(
                            DEFAULT_MODEL_KEY.to_owned(),
                            serde_json::Value::String(model.clone()),
                        )
                        .await
                        .map(|()| model)
                },
                Message::AiDefaultModelSet,
            ),
            focus_search(),
        ])
    }

    /// The panel over the selected model.
    pub(super) fn open_ai_models_panel(&mut self) -> Option<Task<Message>> {
        let Page::AiModels(page) = &self.page else {
            return None;
        };
        let mut actions = Vec::new();
        if page.selected_model().is_some() {
            actions.push(
                Action::new("Use as Default Model")
                    .with_id(MAKE_DEFAULT)
                    .with_shortcut("enter"),
            );
        }
        actions.push(
            Action::new("Refresh")
                .with_id(REFRESH)
                .with_shortcut("ctrl+r"),
        );
        self.panel = Some(PanelState::new(vec![PanelSection {
            name: String::new(),
            actions,
        }]));
        Some(iced::widget::operation::focus(super::PANEL_INPUT))
    }

    /// Runs an AI Models panel action, if `id` is one.
    pub(super) fn ai_models_panel_action(&mut self, id: &str) -> Option<Task<Message>> {
        if !matches!(self.page, Page::AiModels(_)) {
            return None;
        }
        match id {
            MAKE_DEFAULT => Some(self.make_selected_default()),
            REFRESH => {
                self.panel = None;
                Some(self.refresh_ai_models())
            }
            _ => None,
        }
    }

    fn refresh_ai_models(&mut self) -> Task<Message> {
        if let Page::AiModels(page) = &mut self.page {
            page.status = ai_models_page::Status::Loading;
            page.notice = None;
        }
        self.load_ai_models()
    }

    /// The view's keys.
    pub(super) fn ai_models_page_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if modifiers.control() && matches!(key.as_ref(), Key::Character("r")) {
            return self.refresh_ai_models();
        }
        let Page::AiModels(page) = &mut self.page else {
            return Task::none();
        };
        let direction = match key.as_ref() {
            Key::Named(Named::ArrowDown) => Some(Direction::Down),
            Key::Named(Named::ArrowUp) => Some(Direction::Up),
            Key::Named(Named::Escape) => return self.update(Message::Back),
            Key::Named(Named::Enter) => return self.make_selected_default(),
            _ => chord_direction(self.keybinding, key.as_ref(), modifiers),
        };
        if let Some(direction) = direction {
            page.selected = next_selection(
                page.shown.len(),
                page.selected,
                direction,
                self.wrap_navigation,
            );
            return crate::scroll::reveal_root_selection();
        }
        Task::none()
    }

    /// Handles the view's messages.
    pub(super) fn ai_models_message(&mut self, message: Message) -> Task<Message> {
        let Page::AiModels(page) = &mut self.page else {
            return Task::none();
        };
        match message {
            Message::AiModelsLoaded(result) => page.apply(result),
            Message::AiModelsQueryChanged(query) => {
                page.query = query;
                page.refilter();
            }
            Message::AiModelSelected(position) => {
                if position < page.shown.len() {
                    page.selected = position;
                }
            }
            Message::AiDefaultModelSet(Ok(model)) => page.made_default(model),
            Message::AiDefaultModelSet(Err(reason)) => page.notice = Some(reason),
            _ => {}
        }
        crate::scroll::reveal_root_selection()
    }

    /// The view's body.
    pub(super) fn ai_models_body<'a>(&'a self, page: &'a AiModelsPage) -> Element<'a, Message> {
        if let Some(empty) = page.empty_notice() {
            return match &page.notice {
                Some(notice) => column![self.notice(empty), self.notice(notice)].into(),
                None => self.notice(empty),
            };
        }
        let mut list = column![].spacing(f32::from(self.geometry.row_spacing));
        for (position, &index) in page.shown.iter().enumerate() {
            let model = &page.all[index];
            let selected = position == page.selected;
            let item = self.list_row(
                self.initial_badge(model, selected),
                model.clone(),
                self.subtitles.then(|| page.subtitle(model).to_owned()),
                selected,
            );
            let item: Element<Message> = mouse_area(item)
                .on_press(Message::AiModelSelected(position))
                .into();
            let item: Element<Message> = if selected {
                container(item).id(crate::scroll::ROOT_SELECTION).into()
            } else {
                item
            };
            list = list.push(item);
        }
        let rows = scrollable(container(list).padding(Padding::new(6.0).top(8)))
            .id(crate::scroll::ROOT_RESULTS)
            .height(Length::Shrink);
        match page.status_line() {
            Some(line) => column![rows, self.notice(&line)].into(),
            None => rows.into(),
        }
    }

    /// The view, for assistive technology.
    pub(super) fn ai_models_semantics(&self, page: &AiModelsPage) -> super::a11y::PageSemantics {
        let items = page
            .shown
            .iter()
            .filter_map(|&index| page.all.get(index))
            .map(|model| super::a11y::item(model.clone(), Some(page.subtitle(model).to_owned())))
            .collect();
        let status = page.status_line();
        super::a11y::PageSemantics::list("Models", items, page.selected, page.empty_notice())
            .with_status(status.as_deref(), &page.query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::{TestBackend, index, open_builtin, pressed, settle};
    use crate::backend::AiModels;
    use std::sync::Arc;

    #[test]
    fn ai_models_lists_the_servers_models_and_sets_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Arc::new(TestBackend {
            records_settings: true,
            ..TestBackend::default()
        });
        *backend.ai_models.lock().unwrap() = Some(Ok(AiModels {
            endpoint: "http://localhost:11434/v1".into(),
            default_model: None,
            default_agent: None,
            models: vec!["qwen3:8b".into(), "gemma3:4b".into()],
        }));
        let mut app = LauncherApp::with_index(index(dir.path()));
        app.backend = Some(backend.clone());
        open_builtin(&mut app, "ai models", "commands:ai-models");
        let Page::AiModels(page) = &app.page else {
            panic!("not AI Models: {}", app.state_line());
        };
        assert_eq!(page.shown.len(), 2);
        {
            let mut ui = iced_test::simulator(app.view());
            assert!(ui.find("qwen3:8b").is_ok());
        }
        let _ = app.update(Message::AiModelsQueryChanged("gemma".into()));
        let task = app.update(pressed(iced::keyboard::key::Named::Enter));
        settle(&mut app, task);
        let Page::AiModels(page) = &app.page else {
            panic!("left AI Models");
        };
        assert_eq!(page.default_model.as_deref(), Some("gemma3:4b"));
        assert_eq!(
            backend.settings_set.lock().unwrap().last(),
            Some(&(
                "ai.default_model".to_owned(),
                serde_json::json!("gemma3:4b")
            ))
        );
    }

    #[test]
    fn ai_models_says_why_when_ai_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let backend = Arc::new(TestBackend::default());
        *backend.ai_models.lock().unwrap() = Some(Err("AI is turned off.".into()));
        let mut app = LauncherApp::with_index(index(dir.path()));
        app.backend = Some(backend);
        open_builtin(&mut app, "ai models", "commands:ai-models");
        let Page::AiModels(page) = &app.page else {
            panic!("not AI Models: {}", app.state_line());
        };
        assert_eq!(page.empty_notice(), Some("AI is turned off."));
        assert_eq!(
            app.semantics().status.as_deref(),
            Some("AI is turned off."),
            "the reason reaches assistive technology"
        );
    }
}
