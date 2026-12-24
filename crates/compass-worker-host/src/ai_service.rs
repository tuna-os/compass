//! The `AI` half of the extension API: Raycast's `AI.ask` and `AI.getModels`,
//! answered by a model server the person runs on this computer (#531).
//!
//! Both talk to that server, which takes seconds, so both defer: this
//! service only reads the call and keeps it ([`AiService::take`]), and the
//! engine answers it from another thread (`crates/compass/src/extension_ai.rs`),
//! sending each piece of an answer as an `AI/askData` event first. `AI/cancel`
//! is answered at once: it sets the flag the running request checks between
//! reads.
//!
//! Whether AI is on, and where the server is, is not this crate's business;
//! the engine refuses a call while it is off.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use crate::tsapi::{self, Call};

/// Answered at once.
pub const METHODS: &[&str] = &["AI/cancel"];

/// Answered later, by the engine.
pub const DEFERRED_METHODS: &[&str] = &["AI/ask", "AI/getModels"];

/// The event each piece of an answer is sent as.
pub const ASK_DATA_EVENT: &str = "AI/askData";

/// `AIAskRequest`, as the SDK sends it.
#[derive(Debug, Clone, PartialEq)]
pub struct AskRequest {
    /// The SDK's id for this request, which its `askData` events and a
    /// cancel name.
    pub request_id: String,
    /// The prompt.
    pub prompt: String,
    /// The model the extension asked for, if any.
    pub model: Option<String>,
    /// `AI.Creativity`, as sent: a name or a number.
    pub creativity: Option<serde_json::Value>,
}

impl AskRequest {
    /// Reads `params.request`; `None` when it has no id or no prompt.
    #[must_use]
    pub fn from_call(call: &Call) -> Option<Self> {
        let request = call.params.get("request")?;
        let text = |key: &str| {
            request
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned)
        };
        Some(Self {
            request_id: text("requestId")?,
            prompt: text("prompt")?,
            model: text("model"),
            creativity: request
                .get("creativity")
                .filter(|value| !value.is_null())
                .cloned(),
        })
    }
}

/// A deferred call, waiting for the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum AiCall {
    /// `AI/ask`.
    Ask(AskRequest),
    /// `AI/getModels`.
    Models,
}

/// The cancel flags of the asks in flight, by request id.
#[derive(Debug, Clone, Default)]
pub struct Cancels(Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>);

impl Cancels {
    /// The flag for `request_id`, made now.
    #[must_use]
    pub fn register(&self, request_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(request_id.to_owned(), Arc::clone(&flag));
        flag
    }

    /// Sets the flag for `request_id`; `false` when nothing is running under it.
    pub fn cancel(&self, request_id: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(request_id)
            .inspect(|flag| flag.store(true, Ordering::Relaxed))
            .is_some()
    }

    /// Forgets `request_id`, once its ask is settled.
    pub fn finish(&self, request_id: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(request_id);
    }

    /// Sets every flag: the session is ending.
    pub fn cancel_all(&self) {
        for flag in self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// Serves `AI`.
#[derive(Debug, Default)]
pub struct AiService {
    pending: Mutex<HashMap<u64, AiCall>>,
    cancels: Cancels,
}

impl AiService {
    /// A service with nothing waiting.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The deferred call `deferral` stands for, handed to whoever answers it.
    #[must_use]
    pub fn take(&self, deferral: &tsapi::Deferral) -> Option<AiCall> {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&deferral.id)
    }

    /// The cancel flags, shared with whoever runs the asks.
    #[must_use]
    pub fn cancels(&self) -> Cancels {
        self.cancels.clone()
    }
}

impl tsapi::Service for AiService {
    fn handle(&self, call: &Call) -> Option<String> {
        let id = call.id?;
        match call.method.as_str() {
            "AI/cancel" => {
                if let Some(request_id) = call
                    .params
                    .get("requestId")
                    .and_then(serde_json::Value::as_str)
                {
                    self.cancels.cancel(request_id);
                }
                Some(tsapi::reply(id, serde_json::Value::Null))
            }
            "AI/ask" if AskRequest::from_call(call).is_none() => Some(tsapi::reply_error(
                id,
                "AI.ask needs a prompt (and the SDK a request id)",
            )),
            _ => None,
        }
    }

    fn defer(&self, call: &Call) -> Option<tsapi::Deferral> {
        let pending = match call.method.as_str() {
            "AI/ask" => AiCall::Ask(AskRequest::from_call(call)?),
            "AI/getModels" => AiCall::Models,
            _ => return None,
        };
        let deferral = tsapi::Deferral::for_call(call)?;
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(deferral.id, pending);
        Some(deferral)
    }
}

/// The `AI/askData` event payload carrying `chunk` for `request_id`.
#[must_use]
pub fn ask_data(request_id: &str, chunk: &str) -> String {
    tsapi::event(
        ASK_DATA_EVENT,
        serde_json::json!({ "requestId": request_id, "chunk": chunk }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Routed, Router};

    fn call(id: u64, method: &str, params: serde_json::Value) -> String {
        serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
            .to_string()
    }

    #[test]
    fn an_ask_defers_and_is_taken_once_with_what_was_asked() {
        let service = AiService::new();
        let router = Router::new().with(&service);
        let routed = router.route(&call(
            7,
            "AI/ask",
            serde_json::json!({"request": {"requestId": "r1", "prompt": "hi", "model": "qwen3:8b", "creativity": "low"}}),
        ));
        let Routed::Deferred(deferral) = routed else {
            panic!("expected a deferral, got {routed:?}");
        };
        let Some(AiCall::Ask(ask)) = service.take(&deferral) else {
            panic!("nothing kept");
        };
        assert_eq!(ask.request_id, "r1");
        assert_eq!(ask.model.as_deref(), Some("qwen3:8b"));
        assert_eq!(ask.creativity, Some(serde_json::json!("low")));
        assert_eq!(service.take(&deferral), None);
    }

    #[test]
    fn an_ask_without_a_prompt_is_refused_at_once() {
        let service = AiService::new();
        let router = Router::new().with(&service);
        let routed = router.route(&call(
            1,
            "AI/ask",
            serde_json::json!({"request": {"requestId": "r"}}),
        ));
        assert!(
            routed
                .reply()
                .is_some_and(|reply| reply.contains("needs a prompt"))
        );
    }

    #[test]
    fn cancel_sets_the_flag_of_the_running_ask_only() {
        let service = AiService::new();
        let flag = service.cancels().register("r1");
        let other = service.cancels().register("r2");
        let router = Router::new().with(&service);
        let routed = router.route(&call(
            2,
            "AI/cancel",
            serde_json::json!({"requestId": "r1"}),
        ));
        assert!(routed.reply().is_some());
        assert!(flag.load(Ordering::Relaxed));
        assert!(!other.load(Ordering::Relaxed));
    }

    #[test]
    fn get_models_defers() {
        let service = AiService::new();
        let router = Router::new().with(&service);
        let Routed::Deferred(deferral) =
            router.route(&call(3, "AI/getModels", serde_json::json!({})))
        else {
            panic!("expected a deferral");
        };
        assert_eq!(service.take(&deferral), Some(AiCall::Models));
    }
}
