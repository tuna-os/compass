//! Cancellation check, gated like the fake-agent smoke test.

use compass_acp::{AiEngine, AiEvent, Provider, Thread, ThreadStore};
use std::time::{Duration, Instant};

#[test]
fn cancelling_a_stalled_turn_returns_an_event() {
    if std::env::var("COMPASS_AI_FAKE_AGENT").is_err() {
        return;
    }

    let root = std::env::temp_dir().join(format!("compass-ai-cancel-{}", Thread::new("x").id.0));
    std::fs::create_dir_all(&root).unwrap();
    let provider = Provider::new(format!(
        "python3 {}/tests/fake_acp.py",
        env!("CARGO_MANIFEST_DIR")
    ));
    let host = std::sync::Arc::new(compass_platform::NullHostPrograms);
    let mut engine = AiEngine::new(provider, host, ThreadStore::with_root(root.clone())).unwrap();
    let thread = Thread::new("A stalled turn");
    let id = thread.id.clone();

    engine.prompt(thread, "STALL".to_owned(), None);
    std::thread::sleep(Duration::from_millis(300));
    engine.cancel(id.clone());

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Some(event) = engine.try_event()
            && matches!(event, AiEvent::Cancelled(cancelled) if cancelled == id)
        {
            engine.shutdown();
            std::fs::remove_dir_all(root).unwrap();
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("no cancellation event arrived");
}
