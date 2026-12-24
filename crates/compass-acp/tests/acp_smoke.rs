//! Full ACP turn against a fake agent, gated so CI needs no Python.
//!
//! Run with `COMPASS_AI_FAKE_AGENT=1 cargo test -p compass-acp --test acp_smoke`.

#[tokio::test]
async fn a_turn_reaches_the_agent_and_returns_a_session() {
    if std::env::var("COMPASS_AI_FAKE_AGENT").is_err() {
        return;
    }

    let provider = compass_acp::Provider::new(format!(
        "python3 {}/tests/fake_acp.py",
        env!("CARGO_MANIFEST_DIR")
    ));
    let cwd = std::env::temp_dir();
    let host = compass_platform::NullHostPrograms;
    let (answer, session) =
        compass_acp::run_turn(&provider, &host, &cwd, "instructions", "hello", None)
            .await
            .expect("the fake agent answers");

    assert!(answer.contains("wallpaper"), "{answer}");
    assert_eq!(session.as_deref(), Some("fake-session"));
}
