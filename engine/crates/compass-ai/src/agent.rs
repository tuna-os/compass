//! The person's default coding agent, shared with Tuna Desktop.
//!
//! On Tuna the shell owns the choice: GSettings `org.tuna.shell`
//! `default-agent`, a string id from the registry below, `""` for none. Where
//! that schema is installed it wins, even when empty, so turning agents off
//! in Tuna's settings turns them off here too. Elsewhere Compass's own
//! `ai.default_agent` setting is used. No agent is the default: an empty or
//! unknown id means agent features stay off.
//!
//! The ids are the registry Tuna Desktop uses, so both read the same key the
//! same way.

/// An agent from the shared registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Agent {
    /// Agents (TunaOS), the omp desktop front end: `org.tunaos.Agents`.
    Agents,
    /// Claude, the desktop app: `com.anthropic.ClaudeDesktop`.
    ClaudeDesktop,
    /// ChatGPT / Codex, the desktop app: `com.openai.ChatGPT`.
    CodexDesktop,
    /// Antigravity, the desktop app: `com.google.Antigravity`.
    Antigravity,
    /// Oh My Pi, `omp`.
    Omp,
    /// Claude Code, `claude`.
    Claude,
    /// Codex, `codex`.
    Codex,
    /// Gemini CLI, `gemini`.
    Gemini,
    /// OpenCode, `opencode`.
    OpenCode,
    /// GitHub Copilot CLI, `copilot`.
    Copilot,
    /// Antigravity CLI, `agy`.
    Agy,
    /// Crush, `crush`.
    Crush,
    /// Grok, `grok`.
    Grok,
    /// Pi, `pi`.
    Pi,
}

/// How an agent is started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// A desktop app, by its application id.
    App(&'static str),
    /// A command-line agent run in a terminal, by its program name.
    Cli(&'static str),
}

impl Agent {
    /// Every agent, in the order a picker lists them.
    pub const ALL: [Self; 14] = [
        Self::Agents,
        Self::ClaudeDesktop,
        Self::CodexDesktop,
        Self::Antigravity,
        Self::Omp,
        Self::Claude,
        Self::Codex,
        Self::Gemini,
        Self::OpenCode,
        Self::Copilot,
        Self::Agy,
        Self::Crush,
        Self::Grok,
        Self::Pi,
    ];

    /// The registry id, as `default-agent` stores it.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::ClaudeDesktop => "claude-desktop",
            Self::CodexDesktop => "codex-desktop",
            Self::Antigravity => "antigravity",
            Self::Omp => "omp",
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::OpenCode => "opencode",
            Self::Copilot => "copilot",
            Self::Agy => "agy",
            Self::Crush => "crush",
            Self::Grok => "grok",
            Self::Pi => "pi",
        }
    }

    /// The name a person knows it by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Agents => "Agents",
            Self::ClaudeDesktop => "Claude",
            Self::CodexDesktop => "ChatGPT",
            Self::Antigravity => "Antigravity",
            Self::Omp => "Oh My Pi",
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Gemini => "Gemini CLI",
            Self::OpenCode => "OpenCode",
            Self::Copilot => "GitHub Copilot CLI",
            Self::Agy => "Antigravity CLI",
            Self::Crush => "Crush",
            Self::Grok => "Grok",
            Self::Pi => "Pi",
        }
    }

    /// How it is started.
    #[must_use]
    pub const fn launch(self) -> Launch {
        match self {
            Self::Agents => Launch::App("org.tunaos.Agents"),
            Self::ClaudeDesktop => Launch::App("com.anthropic.ClaudeDesktop"),
            Self::CodexDesktop => Launch::App("com.openai.ChatGPT"),
            Self::Antigravity => Launch::App("com.google.Antigravity"),
            cli => Launch::Cli(cli.id()),
        }
    }

    /// The agent with this id; `None` for an empty or unknown one.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        let id = id.trim();
        Self::ALL.into_iter().find(|agent| agent.id() == id)
    }
}

/// The GSettings schema Tuna Desktop owns the choice in.
pub const TUNA_SCHEMA: &str = "org.tuna.shell";

/// The key in [`TUNA_SCHEMA`].
pub const TUNA_KEY: &str = "default-agent";

/// The default agent. `tuna` is what `org.tuna.shell default-agent` holds,
/// `None` when that schema is not installed; `own` is Compass's
/// `ai.default_agent`. Tuna's value wins whenever it exists, even empty.
#[must_use]
pub fn default_agent(tuna: Option<&str>, own: Option<&str>) -> Option<Agent> {
    tuna.or(own).and_then(Agent::from_id)
}

/// The string in a `gsettings get` answer (`'claude'`, `''`), `None` when
/// the answer is not a string.
#[must_use]
pub fn parse_gsettings_string(output: &str) -> Option<String> {
    let text = output.trim();
    let inner = text
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
        .or_else(|| {
            text.strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
        })?;
    Some(inner.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_id_round_trips_and_is_distinct() {
        for agent in Agent::ALL {
            assert_eq!(Agent::from_id(agent.id()), Some(agent));
        }
        let mut ids: Vec<_> = Agent::ALL.iter().map(|agent| agent.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), Agent::ALL.len());
    }

    #[test]
    fn no_agent_is_the_default() {
        assert_eq!(default_agent(None, None), None);
        assert_eq!(default_agent(Some(""), None), None);
        assert_eq!(Agent::from_id("bash"), None);
    }

    #[test]
    fn tuna_wins_where_it_is_installed_even_when_empty() {
        assert_eq!(
            default_agent(Some("codex"), Some("claude")),
            Some(Agent::Codex)
        );
        assert_eq!(default_agent(Some(""), Some("claude")), None);
        assert_eq!(default_agent(None, Some("claude")), Some(Agent::Claude));
    }

    #[test]
    fn gsettings_strings_are_unquoted() {
        assert_eq!(parse_gsettings_string("'omp'\n").as_deref(), Some("omp"));
        assert_eq!(parse_gsettings_string("''\n").as_deref(), Some(""));
        assert_eq!(parse_gsettings_string("@as []"), None);
    }

    #[test]
    fn only_the_four_apps_are_apps() {
        let apps = Agent::ALL
            .iter()
            .filter(|agent| matches!(agent.launch(), Launch::App(_)))
            .count();
        assert_eq!(apps, 4);
        assert_eq!(Agent::Gemini.launch(), Launch::Cli("gemini"));
    }
}
