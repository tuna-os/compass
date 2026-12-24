//! State for the AI conversation: prompt, context chip, saved threads,
//! provider choice and answer.
//!
//! The engine never sees file contents. A [`ContextChip`] is the only thing
//! that leaves Compass, and every action waits for its own confirmation.

use compass_acp::{
    AiEngine, ContextChip, Provider, Role, Suggestion, SuggestionKind, Thread, ThreadId,
    ThreadStore,
};
use compass_core::commands::{BuiltinCommand, CommandKind};
use compass_platform::HostPrograms;
use std::sync::Arc;

/// The root-search row that opens the assistant; dispatched by its command kind.
pub const AI_COMMAND: BuiltinCommand = BuiltinCommand {
    kind: CommandKind::AiChat,
    entrypoint: "ai",
    title: "Ask AI",
    subtitle: "Get help with a desktop task",
    keywords: &["assistant", "prompt", "chat"],
    icon: "accessories-dictionary-symbolic",
};

/// Widget id for the prompt field, so opening the page can focus it.
pub const AI_PROMPT: &str = "compass-ai-prompt";

/// What the person can do in the AI page.
#[derive(Debug, Clone)]
pub enum AiMessage {
    /// The prompt input changed.
    PromptChanged(String),
    /// Send the current prompt.
    Submit,
    /// Stop the running agent turn.
    CancelTurn,
    /// Drain events from the engine worker.
    Tick,
    /// A clipboard excerpt arrived, ready to become a chip.
    ClipboardLoaded(String),
    /// Remove the context chip.
    ClearContext,
    /// Attach the clipboard as context.
    UseClipboard,
    /// Attach the last selected file as context.
    UseFile,
    /// Ask for confirmation of one action.
    AskConfirm(SuggestionKind),
    /// Cancel the pending confirmation.
    CancelConfirm,
    /// Run the pending action.
    Confirm,
    /// Dismiss the answer card.
    DismissResult,
    /// The install-and-open task finished.
    InstallDone {
        /// The app id from the suggestion.
        app_id: String,
        /// Whether the install command succeeded.
        result: Result<(), String>,
    },
    /// An action task finished.
    ActionDone(Result<(), String>),
    /// Leave AI mode and return to root search.
    Leave,
    /// Focus the prompt input.
    Focus,
    /// Reload the saved conversations in the browser.
    RefreshThreads,
    /// Load one saved conversation as the active thread.
    OpenThread(Thread),
    /// Delete one saved conversation.
    DeleteThread(ThreadId),
    /// Choose the agent used from the next turn on.
    SelectProvider(Provider),
    /// Accept the notice and allow the first prompt.
    Consent,
}

/// One message shown in the conversation.
#[derive(Debug, Clone)]
pub struct ChatTurn {
    /// Who wrote it.
    pub role: Role,
    /// The text shown to the person.
    pub text: String,
}

/// The AI page's state, owned by `Page::Ai`.
#[derive(Debug)]
pub struct AiPage {
    /// The text in the prompt input.
    pub prompt: String,
    /// What to send with the next turn, if anything.
    pub context: Option<ContextChip>,
    /// The conversation the engine resumes.
    pub thread: Thread,
    /// Where the engine stores conversations.
    pub store: ThreadStore,
    /// Created on the first turn and dropped when the provider changes.
    pub engine: Option<AiEngine>,
    /// An event tick is still outstanding, or a turn is in flight.
    pub busy: bool,
    /// The parsed answer card.
    pub suggestion: Option<Suggestion>,
    /// Messages shown in the chat.
    pub turns: Vec<ChatTurn>,
    /// The action awaiting its own confirmation.
    pub pending: Option<SuggestionKind>,
    /// A status line: an error or the outcome of a confirmed action.
    pub status: Option<String>,
    /// Saved conversations shown in the browser.
    pub threads: Vec<Thread>,
    /// The configured command plus every detected agent.
    pub providers: Vec<Provider>,
    /// The agent used for the next turn.
    pub provider: Provider,
    /// Whether the first-turn notice was accepted.
    pub consented: bool,
}

impl AiPage {
    /// Start with a fresh thread and no engine; the engine is created on the
    /// first turn, once the provider is chosen and consent is given.
    pub fn new(store: ThreadStore) -> Self {
        Self {
            prompt: String::new(),
            context: None,
            thread: Thread::new("AI conversation"),
            store,
            engine: None,
            busy: false,
            suggestion: None,
            turns: Vec::new(),
            pending: None,
            status: None,
            threads: Vec::new(),
            providers: Vec::new(),
            provider: Provider::opencode(),
            consented: false,
        }
    }

    /// Offer the configured command and every detected agent, with the
    /// configured one selected. Duplicate commands are listed once.
    pub fn set_providers(&mut self, configured: String, host: &dyn HostPrograms) {
        let selected = Provider::new(configured);
        let mut providers = vec![selected.clone()];
        for provider in Provider::detect_all(host) {
            if provider != selected && !providers.contains(&provider) {
                providers.push(provider);
            }
        }
        self.provider = selected;
        self.providers = providers;
    }

    /// Reload the saved conversations shown in the browser.
    pub fn refresh_threads(&mut self) {
        self.threads = self.store.list().unwrap_or_default();
    }

    /// Show a saved conversation, including the session the agent resumes.
    pub fn open_thread(&mut self, thread: Thread) {
        self.turns = thread
            .turns
            .iter()
            .map(|turn| ChatTurn {
                role: turn.role,
                text: turn.text.clone(),
            })
            .collect();
        self.thread = thread;
        self.suggestion = None;
        self.pending = None;
        self.status = None;
    }

    /// Start a fresh conversation, dropping any turn in flight.
    pub fn clear_thread(&mut self) {
        if let Some(engine) = self.engine.take() {
            engine.shutdown();
        }
        self.thread = Thread::new("AI conversation");
        self.turns.clear();
        self.suggestion = None;
        self.pending = None;
        self.busy = false;
        self.status = None;
    }

    /// Use another agent from the next turn; an open engine is discarded.
    pub fn select_provider(&mut self, provider: Provider) {
        if self.provider == provider {
            return;
        }
        if let Some(engine) = self.engine.take() {
            engine.shutdown();
        }
        self.provider = provider;
        self.status = None;
    }

    /// Create the engine on the first turn, never before and never for a
    /// command that is not on the host.
    pub fn ensure_engine(&mut self, host: Arc<dyn HostPrograms>) -> Result<(), String> {
        if self.engine.is_some() {
            return Ok(());
        }
        if !self.provider.is_available(&*host) {
            return Err(format!(
                "{} is not installed or is not on PATH.",
                self.provider.name()
            ));
        }
        match AiEngine::new(self.provider.clone(), host, self.store.clone()) {
            Ok(engine) => {
                self.engine = Some(engine);
                Ok(())
            }
            Err(error) => Err(format!("The AI assistant could not start: {error}")),
        }
    }

    /// Ask the engine to abandon the current turn.
    pub fn cancel_turn(&self) {
        if let Some(engine) = &self.engine {
            engine.cancel(self.thread.id.clone());
        }
    }

    /// Reload the saved thread so the next turn can resume an ACP session.
    pub fn refresh_thread(&mut self) {
        let id = self.thread.id.clone();
        if let Ok(Some(saved)) = self.store.get(&id) {
            self.thread = saved;
        }
    }

    /// Remember a user turn immediately, before the agent answers.
    pub fn show_user(&mut self, text: String) {
        self.turns.push(ChatTurn {
            role: Role::User,
            text,
        });
    }

    /// The label of the chip above the prompt, if there is one.
    pub fn context_label(&self) -> Option<String> {
        self.context.as_ref().map(|chip| chip.label())
    }

    /// The action button's sentence, kept whole for translation.
    pub fn action_label(kind: &SuggestionKind) -> &'static str {
        match kind {
            SuggestionKind::InstallAndOpen { .. } => "Install and open this app",
            SuggestionKind::SetWallpaper { .. } => "Set this wallpaper",
            SuggestionKind::CreateCalendarEntry { .. } => "Create this calendar entry",
            SuggestionKind::OpenApp { .. } => "Open this app",
            SuggestionKind::FindFile { .. } => "Search for this file",
            SuggestionKind::OpenSettings { .. } => "Open Settings",
        }
    }

    /// The question shown in the inline confirmation.
    pub fn confirm_question(kind: &SuggestionKind) -> String {
        match kind {
            SuggestionKind::InstallAndOpen { app_id, .. } => {
                format!("Install {app_id} and open it?")
            }
            SuggestionKind::SetWallpaper { .. } => "Set this image as the wallpaper?".to_owned(),
            SuggestionKind::CreateCalendarEntry { file_name, .. } => {
                format!("Create the calendar entry {file_name}?")
            }
            SuggestionKind::OpenApp { app_id } => format!("Open {app_id}?"),
            SuggestionKind::FindFile { query } => format!("Open the file search for {query}?"),
            SuggestionKind::OpenSettings { page } => match page {
                Some(page) => format!("Open Settings at {page}?"),
                None => "Open Settings?".to_owned(),
            },
        }
    }
}

impl Clone for AiPage {
    fn clone(&self) -> Self {
        Self {
            prompt: self.prompt.clone(),
            context: self.context.clone(),
            thread: self.thread.clone(),
            store: self.store.clone(),
            engine: None,
            busy: self.busy,
            suggestion: self.suggestion.clone(),
            turns: self.turns.clone(),
            pending: self.pending.clone(),
            status: self.status.clone(),
            threads: self.threads.clone(),
            providers: self.providers.clone(),
            provider: self.provider.clone(),
            consented: self.consented,
        }
    }
}

impl Drop for AiPage {
    fn drop(&mut self) {
        if let Some(engine) = self.engine.take() {
            engine.shutdown();
        }
    }
}
