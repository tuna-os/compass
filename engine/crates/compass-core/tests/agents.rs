//! The default coding agent (compass#532): which agent is chosen, the
//! command line each CLI is given, and that nothing is offered until one is
//! chosen. The prompt-quoting properties are in `properties.rs`.

use compass_core::agents::{self, AGENTS, argv, by_id, resolve};
use compass_core::commands::CommandKind;
use compass_core::{AppIndex, Config, RootHit};

fn agent_rows(index: &AppIndex, query: &str) -> Vec<CommandKind> {
    index
        .search_root_all(query, None)
        .into_iter()
        .filter_map(|hit| match hit {
            RootHit::Command { command, .. }
                if matches!(command.kind, CommandKind::AskAgent | CommandKind::OpenAgent) =>
            {
                Some(command.kind)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_agent_commands_are_hidden_until_an_agent_is_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let mut index = AppIndex::builder().dir(dir.path()).build();
    for query in ["agent", "ask agent", "open agent", ""] {
        assert!(agent_rows(&index, query).is_empty(), "{query:?}");
    }
    index.set_agent(by_id("claude"));
    let rows = agent_rows(&index, "agent");
    assert!(rows.contains(&CommandKind::AskAgent));
    assert!(rows.contains(&CommandKind::OpenAgent));
    index.set_agent(None);
    assert!(agent_rows(&index, "agent").is_empty());
}

#[test]
fn the_desktop_setting_wins_when_the_desktop_answered() {
    let claude = by_id("claude");
    let codex = by_id("codex");
    // Not on a desktop that owns the setting: Compass's own.
    assert_eq!(resolve(None, Some("codex")), codex);
    assert_eq!(resolve(None, None), None);
    assert_eq!(resolve(None, Some("")), None);
    // The desktop answered: its value, whatever Compass's own says.
    assert_eq!(resolve(Some("claude"), Some("codex")), claude);
    assert_eq!(resolve(Some("claude"), None), claude);
    // An empty answer is "off", not "ask Compass".
    assert_eq!(resolve(Some(""), Some("codex")), None);
    // An id nobody knows is no agent, from either source.
    assert_eq!(resolve(Some("emacs"), Some("codex")), None);
    assert_eq!(resolve(None, Some("emacs")), None);
    // Ids are matched exactly after trimming.
    assert_eq!(resolve(Some(" claude\n"), None), claude);
    assert_eq!(resolve(None, Some("Claude")), None);
}

#[test]
fn the_registry_uses_the_shared_ids() {
    let ids: Vec<&str> = AGENTS.iter().map(|agent| agent.id).collect();
    assert_eq!(
        ids,
        [
            "agents",
            "claude-desktop",
            "codex-desktop",
            "antigravity",
            "omp",
            "claude",
            "codex",
            "gemini",
            "opencode",
            "copilot",
            "agy",
            "crush",
            "grok",
            "pi"
        ]
    );
}

#[test]
fn each_cli_is_given_its_prompt_its_own_way() {
    let line = |id: &str, prompt: Option<&str>| argv(by_id(id).unwrap(), prompt).unwrap();
    assert_eq!(line("claude", None), ["claude"]);
    assert_eq!(
        line("claude", Some("fix the tests")),
        ["claude", "fix the tests"]
    );
    assert_eq!(line("claude", Some("update")), ["claude", " update"]);
    assert_eq!(line("claude", Some("-p hi")), ["claude", " -p hi"]);
    assert_eq!(line("gemini", Some("42")), ["gemini", " 42"]);
    assert_eq!(
        line("codex", Some("--version")),
        ["codex", "--", "--version"]
    );
    assert_eq!(line("codex", Some("resume")), ["codex", "--", "resume"]);
    assert_eq!(line("pi", Some("@notes.md")), ["pi", "--", " @notes.md"]);
    assert_eq!(line("crush", None), ["crush"]);
    assert_eq!(line("crush", Some("-x")), ["crush", "run", "--", "-x"]);
    assert_eq!(
        line("opencode", Some("--help me")),
        ["opencode", "--prompt=--help me"]
    );
    assert_eq!(line("copilot", Some("hi")), ["copilot", "--interactive=hi"]);
    assert_eq!(line("agy", Some("-h")), ["agy", "--prompt-interactive=-h"]);
    assert!(matches!(
        by_id("crush").unwrap().launch,
        agents::Launch::Cli { one_shot: true, .. }
    ));
}

#[test]
fn only_the_agents_app_is_given_a_prompt_and_the_others_are_opened() {
    let agents_app = by_id("agents").unwrap();
    assert_eq!(
        argv(agents_app, Some("-x")).unwrap(),
        ["flatpak", "run", "org.tunaos.Agents", "--prompt=-x"]
    );
    assert_eq!(argv(agents_app, None), None, "no prompt: open its entry");
    assert!(agents_app.takes_prompt());
    for id in ["claude-desktop", "codex-desktop", "antigravity"] {
        let agent = by_id(id).unwrap();
        assert!(!agent.takes_prompt(), "{id}");
        assert_eq!(argv(agent, Some("hi")), None, "{id}");
    }
    assert_eq!(
        agents::paste_hint(by_id("claude-desktop").unwrap()),
        "Prompt copied \u{2014} paste it into Claude"
    );
    assert_eq!(
        by_id("codex-desktop").unwrap().program(),
        "com.openai.ChatGPT"
    );
}

#[test]
fn the_titles_name_the_agent() {
    let claude = by_id("claude").unwrap();
    assert_eq!(agents::ask_title(claude), "Ask Claude Code");
    assert_eq!(agents::open_title(claude), "Open Claude Code");
    assert_eq!(
        agents::fallback_title(claude, " why is CI red "),
        "Ask Claude Code about \u{201c}why is CI red\u{201d}"
    );
}

#[test]
fn the_setting_is_unset_by_default_and_takes_only_known_ids() {
    use compass_core::settings_catalog::apply;
    use serde_json::json;
    let mut config = Config::default();
    assert_eq!(config.ai().default_agent(), None);
    apply(&mut config, "ai.default_agent", json!("claude")).unwrap();
    assert_eq!(config.ai().default_agent(), Some("claude"));
    assert!(apply(&mut config, "ai.default_agent", json!("emacs")).is_err());
    apply(&mut config, "ai.default_agent", json!("")).unwrap();
    assert_eq!(config.ai().default_agent(), None);
    apply(&mut config, "ai.default_agent", serde_json::Value::Null).unwrap();
    assert_eq!(config, Config::default());
}

#[test]
fn the_setting_offers_every_agent_and_none() {
    let choices = compass_core::settings_catalog::AGENT_CHOICES;
    assert_eq!(choices[0], ("", "None"));
    let offered: Vec<_> = choices[1..].iter().map(|(id, _)| *id).collect();
    let registry: Vec<_> = agents::AGENTS.iter().map(|agent| agent.id).collect();
    assert_eq!(offered, registry);
}
