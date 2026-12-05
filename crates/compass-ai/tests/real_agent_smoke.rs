//! Real-agent smoke check, gated so CI and ordinary test runs cost nothing.
//!
//! Run with `COMPASS_AI_REAL_AGENT=1 cargo test -p compass-ai --test real_agent_smoke -- --nocapture`.
//! It uses the machine's own `opencode auth` login and may spend tokens.

#[tokio::test]
async fn opencode_answers_one_turn() {
    if std::env::var("COMPASS_AI_REAL_AGENT").is_err() {
        return;
    }

    let provider = compass_ai::Provider::opencode();
    assert!(provider.is_available(), "opencode is not on PATH");
    let cwd = std::env::temp_dir().join("compass-ai-real-smoke");
    std::fs::create_dir_all(&cwd).unwrap();

    let result = compass_ai::run_turn(
        &provider,
        &cwd,
        "Reply with one JSON object and no other text. Shape: {\"kind\":\"wallpaper\",\"title\":\"Set wallpaper\",\"detail\":\"fits\"}",
        "A photo with a warm orange sky. Suggest a wallpaper action.",
        None,
    )
    .await;

    match result {
        Ok((answer, session)) => {
            println!("agent answer: {answer}");
            assert!(answer.contains("wallpaper"), "unexpected answer: {answer}");
            assert!(session.is_some(), "the agent gave no session id");
        }
        Err(error) => panic!("real opencode turn failed: {error}"),
    }
}
