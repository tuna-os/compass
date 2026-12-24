//! Answers an extension's `AI.ask` and `AI.getModels` (#531) from the model
//! server the person configured, on a thread of its own so the session's pump
//! keeps reading while a model thinks.
//!
//! `compass_worker_host::ai_service` reads and keeps the call; this answers
//! it. Each piece of an answer goes to the extension as an `AI/askData` event
//! before the call resolves with the whole text, which is the order Raycast's
//! `AI.ask` promises its `data` listeners. Nothing here runs while AI is off:
//! the call is refused with [`compass_ai::AiError::Disabled`]'s sentence.

use std::sync::Arc;

use compass_ai::{AiError, ChatMessage, ChatRequest, Creativity, Settings, temperature_for};
use compass_worker_host::ai_service::{self, AiCall, AskRequest, Cancels};
use compass_worker_host::session::SessionEvents;
use compass_worker_host::tsapi::Deferral;

/// Where an answer goes: the session's events, or a recorder in a test.
pub trait Sink: Send + Sync {
    /// One piece of the answer to `request_id`.
    fn data(&self, request_id: &str, chunk: &str);
    /// Resolves the call.
    fn answer(&self, deferral: &Deferral, value: serde_json::Value);
    /// Rejects the call with a sentence.
    fn fail(&self, deferral: &Deferral, message: &str);
}

impl Sink for SessionEvents {
    fn data(&self, request_id: &str, chunk: &str) {
        if let Err(err) = self.send_event(&ai_service::ask_data(request_id, chunk)) {
            tracing::debug!(%err, "an AI answer's extension has gone");
        }
    }

    fn answer(&self, deferral: &Deferral, value: serde_json::Value) {
        if let Err(err) = Self::answer(self, deferral, value) {
            tracing::debug!(%err, "an AI answer's extension has gone");
        }
    }

    fn fail(&self, deferral: &Deferral, message: &str) {
        if let Err(err) = Self::fail(self, deferral, message) {
            tracing::debug!(%err, "an AI answer's extension has gone");
        }
    }
}

/// Answers `call` on a new thread, with the settings as they are now.
pub fn dispatch(call: AiCall, deferral: Deferral, sink: Arc<dyn Sink>, cancels: Cancels) {
    let spawned = std::thread::Builder::new()
        .name("extension ai".to_owned())
        .spawn({
            let sink = Arc::clone(&sink);
            let deferral = deferral.clone();
            move || answer(&crate::ai::settings(), call, &deferral, &*sink, &cancels)
        });
    if let Err(err) = spawned {
        sink.fail(&deferral, &format!("Could not start the AI request: {err}"));
    }
}

/// Answers `call` under `settings`, blocking until it is settled.
pub fn answer(
    settings: &Settings,
    call: AiCall,
    deferral: &Deferral,
    sink: &dyn Sink,
    cancels: &Cancels,
) {
    let result = match call {
        AiCall::Models => models(settings),
        AiCall::Ask(ask) => {
            let flag = cancels.register(&ask.request_id);
            let result = run_ask(settings, &ask, &flag, sink);
            cancels.finish(&ask.request_id);
            result
        }
    };
    match result {
        Ok(value) => sink.answer(deferral, value),
        Err(err) => sink.fail(deferral, &err.to_string()),
    }
}

fn models(settings: &Settings) -> Result<serde_json::Value, AiError> {
    let models = settings.client()?.models()?;
    Ok(models
        .into_iter()
        .map(|model| serde_json::json!({ "id": model.id, "name": model.id }))
        .collect())
}

fn run_ask(
    settings: &Settings,
    ask: &AskRequest,
    cancel: &std::sync::atomic::AtomicBool,
    sink: &dyn Sink,
) -> Result<serde_json::Value, AiError> {
    let client = settings.client()?;
    let model = client.pick_model(ask.model.as_deref(), settings.default_model())?;
    let temperature = ask
        .creativity
        .as_ref()
        .and_then(Creativity::from_json)
        .map(temperature_for);
    let request = ChatRequest::new(model, vec![ChatMessage::user(ask.prompt.clone())])
        .with_temperature(temperature);
    tracing::debug!(model = %request.model, "an extension asked the local model");
    let text = client.chat(&request, cancel, |delta| sink.data(&ask.request_id, delta))?;
    Ok(serde_json::Value::String(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorded {
        data: Mutex<Vec<String>>,
        settled: Mutex<Vec<Result<serde_json::Value, String>>>,
    }

    impl Sink for Recorded {
        fn data(&self, _request_id: &str, chunk: &str) {
            self.data.lock().unwrap().push(chunk.to_owned());
        }
        fn answer(&self, _deferral: &Deferral, value: serde_json::Value) {
            self.settled.lock().unwrap().push(Ok(value));
        }
        fn fail(&self, _deferral: &Deferral, message: &str) {
            self.settled.lock().unwrap().push(Err(message.to_owned()));
        }
    }

    fn deferral() -> Deferral {
        Deferral {
            id: 1,
            method: "AI/ask".to_owned(),
        }
    }

    fn ask() -> AiCall {
        AiCall::Ask(AskRequest {
            request_id: "r1".into(),
            prompt: "hello".into(),
            model: None,
            creativity: Some(serde_json::json!("low")),
        })
    }

    #[test]
    fn an_ask_while_ai_is_off_is_refused_with_a_clear_sentence() {
        let sink = Recorded::default();
        answer(
            &Settings::default(),
            ask(),
            &deferral(),
            &sink,
            &Cancels::default(),
        );
        let settled = sink.settled.lock().unwrap();
        let Some(Err(message)) = settled.first() else {
            panic!("expected a refusal, got {settled:?}");
        };
        assert!(message.contains("AI is turned off"), "{message}");
        assert!(sink.data.lock().unwrap().is_empty());
    }

    #[test]
    fn an_ask_to_a_remote_endpoint_without_the_opt_in_sends_nothing() {
        let sink = Recorded::default();
        let settings = Settings {
            enabled: true,
            endpoint: Some("http://203.0.113.9:8080".into()),
            ..Settings::default()
        };
        answer(
            &settings,
            AiCall::Models,
            &deferral(),
            &sink,
            &Cancels::default(),
        );
        let settled = sink.settled.lock().unwrap();
        assert!(
            matches!(settled.first(), Some(Err(message)) if message.contains("off this computer")),
            "{settled:?}"
        );
    }

    #[test]
    fn an_ask_streams_its_pieces_then_resolves_with_the_whole_answer() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let seen = Arc::new(Mutex::new(String::new()));
        let thread = std::thread::spawn({
            let seen = Arc::clone(&seen);
            move || {
                let mut request = server.recv().unwrap();
                let mut body = String::new();
                request.as_reader().read_to_string(&mut body).unwrap();
                *seen.lock().unwrap() = body;
                let mut out = String::new();
                for piece in ["Local ", "answer"] {
                    let chunk = serde_json::json!({"choices": [{"delta": {"content": piece}}]});
                    out.push_str(&format!("data: {chunk}\n\n"));
                }
                out.push_str("data: [DONE]\n\n");
                request
                    .respond(tiny_http::Response::from_string(out))
                    .unwrap();
            }
        });
        let settings = Settings {
            enabled: true,
            endpoint: Some(format!("http://127.0.0.1:{port}")),
            default_model: Some("qwen3:8b".into()),
            ..Settings::default()
        };
        let sink = Recorded::default();
        answer(&settings, ask(), &deferral(), &sink, &Cancels::default());
        thread.join().unwrap();
        assert_eq!(*sink.data.lock().unwrap(), ["Local ", "answer"]);
        assert_eq!(
            sink.settled.lock().unwrap().first(),
            Some(&Ok(serde_json::json!("Local answer")))
        );
        let sent: serde_json::Value = serde_json::from_str(&seen.lock().unwrap()).unwrap();
        assert_eq!(sent["model"], "qwen3:8b");
        assert_eq!(
            sent["temperature"], 0.5,
            "creativity low is temperature 0.5"
        );
    }
}
