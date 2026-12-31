//! The slice of the OpenAI API every local model server speaks: the model
//! list and chat completions.

use serde::{Deserialize, Serialize};

use crate::AiError;

/// One model the server offers (`GET /v1/models`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// The id to ask for it by.
    pub id: String,
    /// Who the server says owns it, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_by: Option<String>,
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<ModelInfo>,
}

/// Reads a `GET /v1/models` answer.
///
/// # Errors
///
/// [`AiError::Protocol`] when it is not `{"data": [{"id": …}, …]}`.
pub fn parse_models(body: &str) -> Result<Vec<ModelInfo>, AiError> {
    serde_json::from_str::<ModelList>(body)
        .map(|list| list.data)
        .map_err(|err| AiError::Protocol(format!("the model list: {err}")))
}

/// One message of a conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// `system`, `user` or `assistant`.
    pub role: String,
    /// The text.
    pub content: String,
}

impl ChatMessage {
    /// A `user` message.
    #[must_use]
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_owned(),
            content: content.into(),
        }
    }

    /// A `system` message.
    #[must_use]
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_owned(),
            content: content.into(),
        }
    }
}

/// A chat completion request; always streamed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChatRequest {
    /// The model's id.
    pub model: String,
    /// The conversation so far.
    pub messages: Vec<ChatMessage>,
    /// Sampling temperature, `0.0..=2.0`; the server's default when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    /// Always `true`: the client reads server-sent events.
    pub stream: bool,
}

impl ChatRequest {
    /// A streamed request for `model`.
    #[must_use]
    pub fn new(model: impl Into<String>, messages: Vec<ChatMessage>) -> Self {
        Self {
            model: model.into(),
            messages,
            temperature: None,
            stream: true,
        }
    }

    /// With a temperature.
    #[must_use]
    pub const fn with_temperature(mut self, temperature: Option<f64>) -> Self {
        self.temperature = temperature;
        self
    }
}

/// Raycast's `AI.Creativity`: a name or a number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Creativity {
    /// `none`, `low`, `medium`, `high`, `maximum`, as `0..=4`.
    Named(u8),
    /// A number, which Raycast clamps to `0..=2`.
    Number(f64),
}

impl Creativity {
    /// Reads the value an extension passed: a known name or a number.
    /// Anything else is `None`, which leaves the server's default.
    #[must_use]
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        if let Some(number) = value.as_f64() {
            return Some(Self::Number(number));
        }
        let level = match value.as_str()? {
            "none" => 0,
            "low" => 1,
            "medium" => 2,
            "high" => 3,
            "maximum" => 4,
            _ => return None,
        };
        Some(Self::Named(level))
    }
}

/// The temperature for a creativity: Raycast's numeric range `0..=2` is the
/// temperature itself (clamped, a NaN read as the middle), and the five names
/// are spread evenly over it, `none` = 0, `medium` = 1, `maximum` = 2.
#[must_use]
pub fn temperature_for(creativity: Creativity) -> f64 {
    match creativity {
        Creativity::Named(level) => f64::from(level.min(4)) * 0.5,
        Creativity::Number(number) if number.is_nan() => 1.0,
        Creativity::Number(number) => number.clamp(0.0, 2.0),
    }
}

/// Raycast's hosted-model ids (`AI.Model`). They name Raycast's cloud models,
/// which a local server does not have, so a request for one of them uses
/// the configured default instead.
const RAYCAST_MODEL_IDS: &[&str] = &[
    "openai-gpt-4",
    "openai-gpt-4-turbo",
    "openai-gpt-4o",
    "openai-gpt-4o-mini",
    "anthropic-claude-haiku",
    "anthropic-claude-opus",
    "anthropic-claude-sonnet",
    "mixtral-8x7b",
    "mistral-nemo",
    "mistral-large-2",
    "llama3-70b",
    "llama3.1-70b",
    "llama3.1-8b",
    "llama3.1-405b",
    "perplexity-llama-3.1-sonar-huge-128k-online",
    "perplexity-llama-3.1-sonar-large-128k-online",
    "perplexity-llama-3.1-sonar-small-128k-online",
    "openai-gpt-3.5-turbo-instruct",
    "llama2-70b",
    "perplexity-sonar-medium-online",
    "perplexity-sonar-small-online",
    "codellama-70b-instruct",
    "perplexity-llama-3-sonar-large-online",
    "perplexity-llama-3-sonar-small-online",
    "openai-gpt-3.5-turbo",
    "gpt-3.5-turbo",
    "gpt-3.5-turbo-instruct",
    "gpt-4",
    "text-davinci-003",
];

/// Whether `id` is one of Raycast's hosted-model ids rather than a local one.
#[must_use]
pub fn is_raycast_model_id(id: &str) -> bool {
    RAYCAST_MODEL_IDS.contains(&id)
}

/// What one streamed `data:` payload carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chunk {
    /// Text to append (possibly empty: a role-only or finish chunk).
    Delta(String),
    /// The `[DONE]` sentinel.
    Done,
}

/// Reads one `data:` payload of a streamed chat completion.
///
/// # Errors
///
/// [`AiError::Status`]-like [`AiError::Protocol`] when the payload is an
/// `{"error": …}` object or is not JSON.
pub fn parse_chunk(data: &str) -> Result<Chunk, AiError> {
    let data = data.trim();
    if data == "[DONE]" {
        return Ok(Chunk::Done);
    }
    let value: serde_json::Value = serde_json::from_str(data)
        .map_err(|err| AiError::Protocol(format!("a streamed chunk: {err}")))?;
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| error.to_string(), ToOwned::to_owned);
        return Err(AiError::Protocol(message));
    }
    let text = value
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("delta"))
        .and_then(|delta| delta.get("content"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    Ok(Chunk::Delta(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_list_reads_ids_and_owners() {
        let models = parse_models(
            r#"{"object":"list","data":[{"id":"qwen3:8b","object":"model","owned_by":"library"},{"id":"gemma"}]}"#,
        )
        .unwrap();
        assert_eq!(models[0].id, "qwen3:8b");
        assert_eq!(models[0].owned_by.as_deref(), Some("library"));
        assert_eq!(models[1].owned_by, None);
        assert!(parse_models("[]").is_err());
    }

    #[test]
    fn creativity_names_spread_over_the_temperature_range() {
        let named =
            |name: &str| temperature_for(Creativity::from_json(&serde_json::json!(name)).unwrap());
        assert!((named("none") - 0.0).abs() < f64::EPSILON);
        assert!((named("medium") - 1.0).abs() < f64::EPSILON);
        assert!((named("maximum") - 2.0).abs() < f64::EPSILON);
        assert_eq!(Creativity::from_json(&serde_json::json!("wild")), None);
        assert!(
            (temperature_for(Creativity::from_json(&serde_json::json!(7)).unwrap()) - 2.0).abs()
                < f64::EPSILON
        );
    }

    #[test]
    fn a_streamed_chunk_is_its_delta_text_or_the_end() {
        assert_eq!(
            parse_chunk(r#"{"choices":[{"delta":{"content":"Hi"}}]}"#).unwrap(),
            Chunk::Delta("Hi".into())
        );
        assert_eq!(
            parse_chunk(r#"{"choices":[{"delta":{"role":"assistant"}}]}"#).unwrap(),
            Chunk::Delta(String::new())
        );
        assert_eq!(parse_chunk(" [DONE]").unwrap(), Chunk::Done);
        assert!(parse_chunk(r#"{"error":{"message":"model not loaded"}}"#).is_err());
    }

    #[test]
    fn raycast_cloud_ids_are_not_local_models() {
        assert!(is_raycast_model_id("openai-gpt-4o-mini"));
        assert!(!is_raycast_model_id("llama3.1:8b"));
    }
}
