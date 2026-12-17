//! AI Search (#483): a question about the person's own documents, answered
//! by their local model, with the documents it read.
//!
//! The engine finds the passages and asks the model (`compass_ai::search`);
//! this keeps the question, the answer and the sources, and what Enter does.
//! A question is asked on Enter, not as it is typed: every keystroke would
//! otherwise be a model request.
//!
//! The answer is labelled as generated, and each source is a row that opens
//! its document. When the model cannot be asked the sources are still shown,
//! with a line that says why there is no answer.

/// One document passage an answer was built on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiSearchSource {
    /// The document's path.
    pub path: String,
    /// Its file name.
    pub title: String,
    /// The passage that matched.
    pub passage: String,
}

/// What the engine answers to a question.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiSearchAnswer {
    /// The generated answer, `None` when the model could not be asked.
    pub answer: Option<String>,
    /// The model that wrote it.
    pub model: Option<String>,
    /// Why there is no answer, or nothing to show.
    pub notice: Option<String>,
    /// The passages, numbered from 1 in this order, as the answer cites them.
    pub sources: Vec<AiSearchSource>,
}

/// What AI Search says without an engine.
pub(crate) const NEEDS_ENGINE: &str = "AI Search needs the Compass engine";

/// The search field's placeholder.
pub const PLACEHOLDER: &str = "Ask about your documents...";

/// What the view says before the first question.
pub const PROMPT: &str = "Type a question and press Enter. AI Search reads only the folders you picked, and your model runs on this computer.";

/// The label over a generated answer.
pub const GENERATED: &str = "Generated answer";

/// What the view is showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Nothing asked yet.
    Idle,
    /// A question is being answered.
    Asking,
    /// The engine answered.
    Ready(AiSearchAnswer),
    /// AI is off, no folders are picked, or the index failed, and why.
    Failed(String),
}

/// The view's state.
#[derive(Debug, Clone)]
pub struct AiSearchPage {
    /// The question as typed.
    pub query: String,
    /// The question the shown answer is for.
    pub asked: Option<String>,
    /// Counts questions, so a late answer to an earlier one is dropped.
    pub generation: u64,
    /// What the view is showing.
    pub status: Status,
    /// The selected source.
    pub selected: usize,
    /// The last action's result.
    pub notice: Option<String>,
}

impl Default for AiSearchPage {
    fn default() -> Self {
        Self {
            query: String::new(),
            asked: None,
            generation: 0,
            status: Status::Idle,
            selected: 0,
            notice: None,
        }
    }
}

impl AiSearchPage {
    /// Whether Enter asks the typed question, rather than opening a source:
    /// the question is new, or asking it failed, so nothing is shown for it.
    #[must_use]
    pub fn enter_asks(&self) -> bool {
        let typed = self.query.trim();
        !typed.is_empty()
            && (self.asked.as_deref() != Some(typed) || matches!(self.status, Status::Failed(_)))
    }

    /// Starts asking the typed question; the generation the answer has to
    /// carry. `None` when there is no question.
    pub fn ask(&mut self) -> Option<(u64, String)> {
        let question = self.query.trim().to_owned();
        if question.is_empty() {
            return None;
        }
        self.generation += 1;
        self.asked = Some(question.clone());
        self.status = Status::Asking;
        self.selected = 0;
        self.notice = None;
        Some((self.generation, question))
    }

    /// Takes the engine's answer to question `generation`; an older one is
    /// dropped.
    pub fn apply(&mut self, generation: u64, result: Result<AiSearchAnswer, String>) {
        if generation != self.generation {
            return;
        }
        self.selected = 0;
        self.status = match result {
            Ok(answer) => Status::Ready(answer),
            Err(reason) => Status::Failed(reason),
        };
    }

    /// What the engine answered, once it has.
    #[must_use]
    pub fn answer(&self) -> Option<&AiSearchAnswer> {
        match &self.status {
            Status::Ready(answer) => Some(answer),
            _ => None,
        }
    }

    /// The sources shown, in citation order.
    #[must_use]
    pub fn sources(&self) -> &[AiSearchSource] {
        self.answer().map_or(&[], |answer| &answer.sources)
    }

    /// The selected source, if any.
    #[must_use]
    pub fn selected_source(&self) -> Option<&AiSearchSource> {
        self.sources().get(self.selected)
    }

    /// The generated answer's text, if there is one.
    #[must_use]
    pub fn generated(&self) -> Option<&str> {
        self.answer()?.answer.as_deref()
    }

    /// The line over a generated answer: that it is generated, and by what.
    #[must_use]
    pub fn generated_label(&self) -> Option<String> {
        self.generated()?;
        Some(
            match self.answer().and_then(|answer| answer.model.as_deref()) {
                Some(model) => {
                    format!("{GENERATED} by {model}. It can be wrong: check the sources.")
                }
                None => format!("{GENERATED}. It can be wrong: check the sources."),
            },
        )
    }

    /// A source row's title: its citation number and file name.
    #[must_use]
    pub fn source_title(position: usize, source: &AiSearchSource) -> String {
        format!("[{}] {}", position + 1, source.title)
    }

    /// What the view says in place of the answer; `None` while it shows one.
    #[must_use]
    pub fn empty_notice(&self) -> Option<&str> {
        match &self.status {
            Status::Idle => Some(PROMPT),
            Status::Asking => Some("Searching your documents…"),
            Status::Failed(reason) => Some(reason),
            Status::Ready(answer) if answer.answer.is_none() && answer.sources.is_empty() => {
                Some(answer.notice.as_deref().unwrap_or("Nothing matches."))
            }
            Status::Ready(_) => None,
        }
    }

    /// The status line under the sources: the last action, else why there
    /// is no generated answer.
    #[must_use]
    pub fn status_line(&self) -> Option<String> {
        if let Some(notice) = &self.notice {
            return Some(notice.clone());
        }
        let answer = self.answer()?;
        if answer.sources.is_empty() {
            return None;
        }
        answer.notice.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(title: &str) -> AiSearchSource {
        AiSearchSource {
            path: format!("/home/me/{title}"),
            title: title.to_owned(),
            passage: "text".to_owned(),
        }
    }

    #[test]
    fn a_late_answer_to_an_earlier_question_is_dropped() {
        let mut page = AiSearchPage {
            query: "tomatoes".into(),
            ..AiSearchPage::default()
        };
        let (first, _) = page.ask().unwrap();
        page.query = "bread".into();
        let (second, question) = page.ask().unwrap();
        assert_eq!(question, "bread");
        page.apply(
            first,
            Ok(AiSearchAnswer {
                sources: vec![source("garden.md")],
                ..AiSearchAnswer::default()
            }),
        );
        assert_eq!(page.status, Status::Asking);
        page.apply(
            second,
            Ok(AiSearchAnswer {
                sources: vec![source("bread.txt")],
                ..AiSearchAnswer::default()
            }),
        );
        assert_eq!(page.selected_source().unwrap().title, "bread.txt");
    }

    #[test]
    fn enter_asks_a_new_question_and_otherwise_opens_the_source() {
        let mut page = AiSearchPage::default();
        assert!(!page.enter_asks(), "nothing typed");
        page.query = "  tomatoes ".into();
        assert!(page.enter_asks());
        let (generation, _) = page.ask().unwrap();
        page.apply(generation, Ok(AiSearchAnswer::default()));
        assert!(!page.enter_asks(), "the same question is answered");
        page.query = "bread".into();
        assert!(page.enter_asks());
    }

    #[test]
    fn enter_asks_again_after_the_question_failed() {
        let mut page = AiSearchPage {
            query: "tomatoes".into(),
            ..AiSearchPage::default()
        };
        let (generation, _) = page.ask().unwrap();
        page.apply(generation, Err("AI is turned off".into()));
        assert_eq!(
            page.selected_source(),
            None,
            "a failure shows no source to open"
        );
        assert!(
            page.enter_asks(),
            "Enter must ask the same question again once nothing is shown for it"
        );
    }

    #[test]
    fn a_generated_answer_is_labelled_and_a_missing_one_says_why() {
        let mut page = AiSearchPage {
            query: "q".into(),
            ..AiSearchPage::default()
        };
        let (generation, _) = page.ask().unwrap();
        page.apply(
            generation,
            Ok(AiSearchAnswer {
                answer: Some("In May [1].".into()),
                model: Some("qwen3:8b".into()),
                notice: None,
                sources: vec![source("garden.md")],
            }),
        );
        assert!(
            page.generated_label()
                .unwrap()
                .starts_with("Generated answer by qwen3:8b")
        );
        assert_eq!(page.empty_notice(), None);
        assert_eq!(
            AiSearchPage::source_title(0, &page.sources()[0]),
            "[1] garden.md"
        );

        let (generation, _) = page.ask().unwrap();
        page.apply(
            generation,
            Ok(AiSearchAnswer {
                notice: Some("No generated answer. The server is down.".into()),
                sources: vec![source("garden.md")],
                ..AiSearchAnswer::default()
            }),
        );
        assert_eq!(page.generated_label(), None);
        assert_eq!(
            page.status_line().as_deref(),
            Some("No generated answer. The server is down.")
        );
    }
}
