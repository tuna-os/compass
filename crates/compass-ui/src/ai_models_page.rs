//! AI Models (#531): the local model server's status, the models it lists,
//! and which one is the default.
//!
//! Omarchy's local-models panel, without its download: Compass includes and
//! downloads no model, so this only shows what the person's own server
//! (llama.cpp, Ollama, Lemonade, LM Studio) has loaded. The backend asks the
//! server; this keeps the list, its filter and the selection.

use compass_search::{MIN_QUALITY, Query, WeightedField, score_weighted};

/// What AI Models shows: the local model server and its models.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiModels {
    /// Where the server is, as shown.
    pub endpoint: String,
    /// The default model, as the settings have it.
    pub default_model: Option<String>,
    /// The default agent's name, when one is chosen.
    pub default_agent: Option<String>,
    /// The models it lists, in its order.
    pub models: Vec<String>,
}

/// What AI Models says without an engine.
pub(crate) const NEEDS_ENGINE: &str = "AI Models needs the Compass engine";

/// What the view is showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The server is being asked.
    Loading,
    /// It answered.
    Ready,
    /// AI is off, or the endpoint cannot be used or reached, and why.
    Failed(String),
}

/// The view's state.
#[derive(Debug, Clone)]
pub struct AiModelsPage {
    /// The filter text.
    pub query: String,
    /// Where the server is, as shown, once it answered.
    pub endpoint: Option<String>,
    /// The default model, as the settings have it.
    pub default_model: Option<String>,
    /// The default agent's name, when one is chosen.
    pub default_agent: Option<String>,
    /// The models, in the server's order.
    pub all: Vec<String>,
    /// Positions in `all` that match `query`, best first.
    pub shown: Vec<usize>,
    /// Position in `shown`.
    pub selected: usize,
    /// What the view is showing.
    pub status: Status,
    /// What the last action said.
    pub notice: Option<String>,
}

impl Default for AiModelsPage {
    fn default() -> Self {
        Self {
            query: String::new(),
            endpoint: None,
            default_model: None,
            default_agent: None,
            all: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            status: Status::Loading,
            notice: None,
        }
    }
}

/// The search field's placeholder.
pub const PLACEHOLDER: &str = "Search models...";

/// What the view says when the server lists nothing.
pub const EMPTY: &str = "The AI endpoint has no models. Load one in your model server first.";

/// The subtitle of the default model's row.
pub const DEFAULT_SUBTITLE: &str = "Default model";

/// The subtitle of every other row.
pub const OTHER_SUBTITLE: &str = "Press Enter to make it the default";

impl AiModelsPage {
    /// Takes the backend's answer.
    pub fn apply(&mut self, result: Result<AiModels, String>) {
        match result {
            Ok(models) => {
                self.endpoint = Some(models.endpoint);
                self.default_model = models.default_model;
                self.default_agent = models.default_agent;
                self.all = models.models;
                self.status = Status::Ready;
            }
            Err(reason) => {
                self.endpoint = None;
                self.all.clear();
                self.status = Status::Failed(reason);
            }
        }
        self.refilter();
    }

    /// Recomputes `shown` for the current query, back at the top.
    pub fn refilter(&mut self) {
        self.selected = 0;
        let query = Query::new(&self.query);
        if query.is_empty() {
            self.shown = (0..self.all.len()).collect();
            return;
        }
        let mut scored: Vec<(u32, usize)> = self
            .all
            .iter()
            .enumerate()
            .filter_map(|(index, model)| {
                let found = score_weighted(&[WeightedField::new(model, 1.0)], &query);
                (found.quality >= MIN_QUALITY && found.score > 0).then_some((found.score, index))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        self.shown = scored.into_iter().map(|(_, index)| index).collect();
    }

    /// The selected model's id, if any.
    #[must_use]
    pub fn selected_model(&self) -> Option<&str> {
        self.all
            .get(*self.shown.get(self.selected)?)
            .map(String::as_str)
    }

    /// Whether `model` is the default.
    #[must_use]
    pub fn is_default(&self, model: &str) -> bool {
        self.default_model.as_deref() == Some(model)
    }

    /// A row's subtitle.
    #[must_use]
    pub fn subtitle(&self, model: &str) -> &'static str {
        if self.is_default(model) {
            DEFAULT_SUBTITLE
        } else {
            OTHER_SUBTITLE
        }
    }

    /// Records that `model` is now the default.
    pub fn made_default(&mut self, model: String) {
        self.notice = Some(format!("{model} is now the default model"));
        self.default_model = Some(model);
    }

    /// What the view says in place of the list; `None` while it shows models.
    #[must_use]
    pub fn empty_notice(&self) -> Option<&str> {
        match &self.status {
            Status::Loading => Some("Asking the AI endpoint…"),
            Status::Failed(reason) => Some(reason),
            Status::Ready if self.all.is_empty() => Some(EMPTY),
            Status::Ready if self.shown.is_empty() => Some("No models match"),
            Status::Ready => None,
        }
    }

    /// The status line under the list: the last action, else where the
    /// models come from.
    #[must_use]
    pub fn status_line(&self) -> Option<String> {
        if let Some(notice) = &self.notice {
            return Some(notice.clone());
        }
        let endpoint = self.endpoint.as_ref()?;
        let count = self.all.len();
        Some(match (count, &self.default_agent) {
            (1, None) => format!("Connected to {endpoint}, 1 model"),
            (_, None) => format!("Connected to {endpoint}, {count} models"),
            (1, Some(agent)) => {
                format!("Connected to {endpoint}, 1 model. Default agent: {agent}")
            }
            (_, Some(agent)) => {
                format!("Connected to {endpoint}, {count} models. Default agent: {agent}")
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> AiModelsPage {
        let mut page = AiModelsPage::default();
        page.apply(Ok(AiModels {
            endpoint: "http://localhost:11434/v1".into(),
            default_model: Some("gemma3:4b".into()),
            default_agent: None,
            models: vec!["qwen3:8b".into(), "gemma3:4b".into()],
        }));
        page
    }

    #[test]
    fn the_default_model_is_marked_and_the_rest_offered() {
        let page = ready();
        assert_eq!(page.subtitle("gemma3:4b"), DEFAULT_SUBTITLE);
        assert_eq!(page.subtitle("qwen3:8b"), OTHER_SUBTITLE);
        assert_eq!(page.selected_model(), Some("qwen3:8b"));
        assert_eq!(
            page.status_line().as_deref(),
            Some("Connected to http://localhost:11434/v1, 2 models")
        );
    }

    #[test]
    fn the_default_agent_is_named_when_chosen() {
        let mut page = AiModelsPage::default();
        page.apply(Ok(AiModels {
            endpoint: "unix:/run/llama.sock".into(),
            default_model: None,
            default_agent: Some("Claude Code".into()),
            models: vec!["qwen3:8b".into()],
        }));
        assert_eq!(
            page.status_line().as_deref(),
            Some("Connected to unix:/run/llama.sock, 1 model. Default agent: Claude Code")
        );
    }

    #[test]
    fn a_refusal_is_shown_in_place_of_the_list() {
        let mut page = ready();
        page.apply(Err("AI is turned off.".into()));
        assert_eq!(page.empty_notice(), Some("AI is turned off."));
        assert_eq!(page.selected_model(), None);
        assert_eq!(page.status_line(), None);
    }

    #[test]
    fn the_filter_is_fuzzy() {
        let mut page = ready();
        page.query = "gema".into();
        page.refilter();
        assert_eq!(page.selected_model(), Some("gemma3:4b"));
    }
}
