//! The default coding agent in the root search (compass#532): Ask Agent,
//! Open Agent and the "Ask `<agent>` about …" fallback under the results.
//!
//! Which agent, and whether there is one, is the engine's answer
//! (`Request::DefaultAgent`); until it names one nothing here is offered.
//! Running it asks the person first, unless they chose Always Allow before:
//! Enter is Allow Once, Ctrl+Enter Always Allow and Escape Deny, as for a
//! command a link would run.

use super::{LauncherApp, Message, Page, Task, focus_search};
use crate::backend::{AgentConsent, AgentRun, PreferenceInput, PreferenceInputKind};
use crate::message::AgentPending;
use crate::preferences_page::{FieldValue, PreferencesPage, Purpose};
use compass_core::agents;
use compass_core::commands::{BUILTIN_COMMANDS, BuiltinCommand, CommandKind};

/// Said when an agent command is reached with no agent chosen, as from a
/// link: the rows themselves are hidden then.
pub(super) const NO_AGENT: &str =
    "No coding agent is chosen. Choose one in Settings, Advanced, under Default agent.";

/// The Ask Agent command, which the fallback row stands for.
pub(super) fn ask_command() -> Option<&'static BuiltinCommand> {
    BUILTIN_COMMANDS
        .iter()
        .find(|command| command.kind == CommandKind::AskAgent)
}

impl LauncherApp {
    /// Asks the engine which agent is the default.
    pub(super) fn refresh_agent_task(&self) -> Task<Message> {
        let Some(backend) = self.backend.clone() else {
            return Task::none();
        };
        Task::perform(
            async move { backend.default_agent().await },
            Message::AgentLoaded,
        )
    }

    /// The title a row for an agent command shows: the agent's name in place
    /// of "Agent".
    pub(super) fn agent_command_title(&self, command: &BuiltinCommand) -> Option<String> {
        let agent = self.agent?;
        match command.kind {
            CommandKind::AskAgent => Some(agents::ask_title(agent)),
            CommandKind::OpenAgent => Some(agents::open_title(agent)),
            _ => None,
        }
    }

    /// The fallback row's title for the query.
    pub(super) fn agent_fallback_title(&self) -> Option<String> {
        Some(agents::fallback_title(self.agent?, &self.query))
    }

    /// Ask Agent's prompt form: one field, holding `initial`, which Enter
    /// sends.
    pub(super) fn open_agent_prompt(&mut self, initial: Option<String>) -> Task<Message> {
        let Some(agent) = self.agent else {
            self.error = Some(NO_AGENT.to_owned());
            return Task::none();
        };
        let Some(command) = ask_command() else {
            return Task::none();
        };
        let field = PreferenceInput {
            name: "prompt".to_owned(),
            title: "Prompt".to_owned(),
            description: String::new(),
            placeholder: format!("What should {} do?", agent.name),
            required: true,
            kind: PreferenceInputKind::Text,
            value: initial.map(serde_json::Value::String),
        };
        self.page = Page::Preferences(Box::new(PreferencesPage::new(
            Purpose::AgentPrompt,
            command.id(),
            agents::ask_title(agent),
            vec![field],
        )));
        Task::none()
    }

    /// Sends Ask Agent's prompt. `None` when the form showing is another.
    pub(super) fn submit_agent_prompt(&mut self) -> Option<Task<Message>> {
        let Page::Preferences(form) = &self.page else {
            return None;
        };
        if form.purpose != Purpose::AgentPrompt {
            return None;
        }
        let prompt = match form.values.first() {
            Some(FieldValue::Text(text)) => agents::normalise_prompt(text),
            _ => None,
        };
        if prompt.is_none() {
            if let Page::Preferences(form) = &mut self.page {
                form.notice = Some("Type a prompt first".to_owned());
            }
            return Some(Task::none());
        }
        Some(self.run_agent(prompt, AgentConsent::Remembered))
    }

    /// Escape from the prompt form: back to the root.
    pub(super) fn back_from_agent_prompt(&mut self) -> Option<Task<Message>> {
        let Page::Preferences(form) = &self.page else {
            return None;
        };
        if form.purpose != Purpose::AgentPrompt {
            return None;
        }
        self.page = Page::Root;
        Some(focus_search())
    }

    /// Opens the agent with `prompt`, as far as `consent` allows.
    pub(super) fn run_agent(
        &mut self,
        prompt: Option<String>,
        consent: AgentConsent,
    ) -> Task<Message> {
        let Some(backend) = self.backend.clone() else {
            return Task::none();
        };
        Task::perform(
            {
                let prompt = prompt.clone();
                async move { backend.run_agent(prompt, consent).await }
            },
            move |result| Message::AgentRan(prompt.clone(), result),
        )
    }

    /// Tab at the root: into Ask Agent's prompt, empty from its own row and
    /// holding the query from the "Ask `<agent>` about …" row. `None` when
    /// neither is selected.
    pub(super) fn tab_into_agent(&mut self) -> Option<Task<Message>> {
        if !matches!(self.page, Page::Root) || self.panel.is_some() || self.agent.is_none() {
            return None;
        }
        match self.selected_row()? {
            super::RootRow::Command(command) if command.kind == CommandKind::AskAgent => {
                Some(self.open_command(command))
            }
            super::RootRow::Fallback(super::Fallback::Command(command))
                if command.kind == CommandKind::AskAgent =>
            {
                let query = self.query.trim().to_owned();
                Some(self.open_agent_prompt((!query.is_empty()).then_some(query)))
            }
            _ => None,
        }
    }

    /// Handles the agent's messages.
    pub(super) fn agent_message(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::AgentLoaded(Ok(id)) => {
                let agent = id.as_deref().and_then(agents::by_id);
                if agent == self.agent {
                    return Task::none();
                }
                self.agent = agent;
                self.app_index.set_agent(agent);
                if matches!(self.page, Page::Root) {
                    return self.search_task();
                }
                Task::none()
            }
            Message::AgentLoaded(Err(reason)) => {
                tracing::debug!(%reason, "no default agent");
                Task::none()
            }
            Message::AgentRan(_, Ok(AgentRun::Started)) => {
                if matches!(&self.page, Page::Preferences(form) if form.purpose == Purpose::AgentPrompt)
                {
                    self.page = Page::Root;
                }
                self.query.clear();
                self.results.clear();
                self.conceal()
            }
            Message::AgentRan(prompt, Ok(AgentRun::ConsentNeeded { name, program })) => {
                self.agent_confirm = Some(AgentPending {
                    prompt,
                    name,
                    program,
                });
                Task::none()
            }
            Message::AgentRan(_, Err(reason)) => {
                match &mut self.page {
                    Page::Preferences(form) if form.purpose == Purpose::AgentPrompt => {
                        form.notice = Some(reason);
                    }
                    _ => self.error = Some(reason),
                }
                Task::none()
            }
            Message::AgentConfirmAnswered { remember } => {
                let Some(pending) = self.agent_confirm.take() else {
                    return Task::none();
                };
                let consent = if remember {
                    AgentConsent::Always
                } else {
                    AgentConsent::Once
                };
                self.run_agent(pending.prompt, consent)
            }
            _ => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::test_support::{TestBackend, ctrl_enter, extension_app, pressed, settle};
    use super::super::{Fallback, RootRow};
    use super::*;
    use crate::backend::AgentConsent;
    use iced::keyboard::key::Named;

    fn agent_app(dir: &std::path::Path, agent: Option<&str>) -> (LauncherApp, Arc<TestBackend>) {
        let backend = Arc::new(TestBackend {
            agent: agent.map(str::to_owned),
            ..TestBackend::default()
        });
        let mut app = extension_app(dir, backend.clone());
        let task = app.refresh_agent_task();
        settle(&mut app, task);
        app.backend = None;
        app.query = "why is CI red".to_owned();
        app.search();
        app.backend = Some(backend.clone());
        (app, backend)
    }

    fn agent_fallback(app: &LauncherApp) -> Option<usize> {
        app.results.iter().position(|row| {
            matches!(row, RootRow::Fallback(Fallback::Command(command))
                if command.kind == CommandKind::AskAgent)
        })
    }

    #[test]
    fn with_no_agent_chosen_nothing_is_offered() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, _) = agent_app(dir.path(), None);
        assert_eq!(agent_fallback(&app), None);
        app.query = "agent".to_owned();
        app.search();
        assert!(
            !app.results
                .iter()
                .any(|row| matches!(row, RootRow::Command(command)
                    if matches!(command.kind, CommandKind::AskAgent | CommandKind::OpenAgent))),
            "{:?}",
            app.results
        );
    }

    #[test]
    fn the_agent_fallback_comes_last_and_asks_before_running_with_the_query() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, backend) = agent_app(dir.path(), Some("claude"));
        let at = agent_fallback(&app).expect("the agent fallback");
        assert_eq!(at, app.results.len() - 1, "after everything else");
        let RootRow::Fallback(fallback) = app.results[at] else {
            unreachable!()
        };
        assert_eq!(
            app.fallback_title(fallback).as_deref(),
            Some("Ask Claude Code about \u{201c}why is CI red\u{201d}")
        );

        app.selected = at;
        let task = app.update(Message::LaunchSelected);
        settle(&mut app, task);
        assert!(
            backend.agent_runs.lock().unwrap().is_empty(),
            "it asks first"
        );
        assert!(app.agent_confirm.is_some());

        // Deny runs nothing.
        let task = app.update(pressed(Named::Escape));
        settle(&mut app, task);
        assert!(app.agent_confirm.is_none());
        assert!(backend.agent_runs.lock().unwrap().is_empty());

        // Allow Once runs it with the query, and keeps nothing.
        let task = app.update(Message::LaunchSelected);
        settle(&mut app, task);
        let task = app.update(pressed(Named::Enter));
        settle(&mut app, task);
        assert_eq!(
            backend.agent_runs.lock().unwrap().as_slice(),
            [(Some("why is CI red".to_owned()), AgentConsent::Once)]
        );
        assert!(!*backend.agent_granted.lock().unwrap());
    }

    #[test]
    fn always_allow_is_kept_and_open_agent_runs_without_a_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, backend) = agent_app(dir.path(), Some("claude"));
        let task = app.run_agent(None, AgentConsent::Remembered);
        settle(&mut app, task);
        let task = app.update(ctrl_enter());
        settle(&mut app, task);
        assert!(*backend.agent_granted.lock().unwrap());
        let task = app.run_agent(None, AgentConsent::Remembered);
        settle(&mut app, task);
        assert!(app.agent_confirm.is_none(), "no second question");
        assert_eq!(
            backend.agent_runs.lock().unwrap().as_slice(),
            [
                (None, AgentConsent::Always),
                (None, AgentConsent::Remembered)
            ]
        );
    }

    #[test]
    fn tab_on_the_fallback_edits_the_query_in_the_prompt_form() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, backend) = agent_app(dir.path(), Some("claude"));
        *backend.agent_granted.lock().unwrap() = true;
        app.selected = agent_fallback(&app).unwrap();
        let task = app.update(pressed(Named::Tab));
        settle(&mut app, task);
        let Page::Preferences(form) = &app.page else {
            panic!("the prompt form");
        };
        assert_eq!(form.purpose, Purpose::AgentPrompt);
        assert_eq!(form.title, "Ask Claude Code");
        assert_eq!(
            form.values.first(),
            Some(&FieldValue::Text("why is CI red".to_owned()))
        );
        let task = app.update(Message::PreferencesSubmit);
        settle(&mut app, task);
        assert_eq!(
            backend.agent_runs.lock().unwrap().as_slice(),
            [(Some("why is CI red".to_owned()), AgentConsent::Remembered)]
        );
        assert!(matches!(app.page, Page::Root));
    }
}
