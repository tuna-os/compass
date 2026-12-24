//! The default coding agent: Ask Agent, Open Agent and the "Ask `<agent>`"
//! fallback (compass#532).
//!
//! Compass opens the person's coding agent, with what they typed as its
//! prompt: a desktop app, or a CLI in a terminal. Nothing here is on until an agent is chosen: with no
//! default agent ([`resolve`] answers `None`) the commands are not offered
//! and no fallback row is added.
//!
//! # The registry
//!
//! [`AGENTS`] uses the ids a desktop's own default-agent setting uses
//! ([`resolve`]), so one choice serves both. Each CLI parses its command line differently,
//! and a prompt is text the person typed, so it must never be read as an
//! option, a file reference or a subcommand. [`PromptStyle`] records how each
//! CLI is given a prompt, and the choice per CLI is documented on [`AGENTS`].

/// How a CLI is given its first prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptStyle {
    /// `program [before…] -- prompt`: the CLI's parser stops reading options
    /// and subcommands at `--`. A prompt starting with `@` is still padded
    /// ([`pad`]), as Pi reads `@name` after `--` as a file to attach.
    AfterSeparator {
        /// Arguments before the separator, e.g. a subcommand.
        before: &'static [&'static str],
    },
    /// `program --flag=prompt`: the value is bound to the flag inside one
    /// argument, so nothing in it is parsed. For a CLI whose positional
    /// argument is not a prompt.
    FlagValue(&'static str),
    /// `program prompt`, the prompt padded with one leading space when it
    /// could otherwise parse as an option, a file reference or a subcommand
    /// ([`needs_padding`]). For a CLI whose parser does not stop at `--` (or
    /// is not known to), such as commander.js, which still dispatches a
    /// subcommand named after `--`.
    Padded,
}

/// How an agent is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Launch {
    /// A desktop application (a Flatpak), offered only when installed.
    App {
        /// Its application id, which is also its desktop file's name.
        app_id: &'static str,
        /// The option it takes a first prompt in, bound with `=`. `None`
        /// for an app that cannot take one: it is opened, and the prompt is
        /// copied for the person to paste ([`paste_hint`]).
        prompt_flag: Option<&'static str>,
    },
    /// A command-line agent run in a terminal, offered only when it is on
    /// the host's `PATH`.
    Cli {
        /// The executable looked up on the host's `PATH`.
        program: &'static str,
        /// How it is given a prompt.
        prompt: PromptStyle,
        /// Whether a prompt runs once and exits rather than opening a
        /// session, so the terminal is held open to keep the answer.
        one_shot: bool,
    },
}

/// One coding agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Agent {
    /// The id shared with a desktop's default-agent setting, e.g. `claude`.
    pub id: &'static str,
    /// The product's name, e.g. `Claude Code`.
    pub name: &'static str,
    /// How it is opened.
    pub launch: Launch,
}

impl Agent {
    /// What the host-program permission is asked and kept for: the CLI's
    /// program, or the app's id.
    #[must_use]
    pub const fn program(&self) -> &'static str {
        match self.launch {
            Launch::App { app_id, .. } => app_id,
            Launch::Cli { program, .. } => program,
        }
    }

    /// Whether a prompt reaches the agent itself rather than the clipboard.
    #[must_use]
    pub const fn takes_prompt(&self) -> bool {
        !matches!(
            self.launch,
            Launch::App {
                prompt_flag: None,
                ..
            }
        )
    }
}

const fn cli(
    id: &'static str,
    name: &'static str,
    program: &'static str,
    prompt: PromptStyle,
) -> Agent {
    Agent {
        id,
        name,
        launch: Launch::Cli {
            program,
            prompt,
            one_shot: false,
        },
    }
}

const fn app(
    id: &'static str,
    name: &'static str,
    app_id: &'static str,
    prompt_flag: Option<&'static str>,
) -> Agent {
    Agent {
        id,
        name,
        launch: Launch::App {
            app_id,
            prompt_flag,
        },
    }
}

/// Every agent Compass can open, by id: the desktop apps, then the CLIs.
///
/// The apps: `agents` (a front end to Oh My Pi, the recommended choice) takes `--prompt=`; Claude, ChatGPT and Antigravity cannot be given
/// a prompt, so it is copied to the clipboard.
///
/// How each CLI takes a prompt, and why:
///
/// - `omp`: Pi's fork, compiled; its handling of `--` is not verified: padded.
/// - `claude`: positional `[prompt]`, parsed by commander.js, which
///   dispatches `claude update` as a subcommand even after `--`: padded.
/// - `codex`: positional `[PROMPT]`, parsed by clap, which matches neither
///   options nor subcommands after `--`: separator.
/// - `gemini`: positional `[query..]`, parsed by yargs, with subcommands
///   (`mcp`, `extensions`) and number coercion: padded.
/// - `opencode`: its positional is a directory to start in, so the prompt
///   goes in `--prompt=`.
/// - `copilot`: `-i, --interactive <prompt>` starts a session running the
///   prompt: `--interactive=`.
/// - `agy`: `--prompt-interactive` runs an initial prompt and continues the
///   session (Go's flag syntax takes `--name=value`): `--prompt-interactive=`.
/// - `crush`: the interactive session takes no prompt; `crush run [prompt…]`
///   answers one, parsed by cobra, which stops at `--`. One-shot, so the
///   terminal stays open.
/// - `grok`: not verified; padded, which is safe for any parser that does not
///   trim its arguments.
/// - `pi`: `pi [options] [--] [@files…] [messages…]`; after `--` subcommands
///   are not matched, but `@name` is still a file, so a leading `@` is padded.
pub const AGENTS: &[Agent] = &[
    app("agents", "Agents", "org.tunaos.Agents", Some("--prompt")),
    app(
        "claude-desktop",
        "Claude",
        "com.anthropic.ClaudeDesktop",
        None,
    ),
    app("codex-desktop", "ChatGPT", "com.openai.ChatGPT", None),
    app("antigravity", "Antigravity", "com.google.Antigravity", None),
    cli("omp", "Oh My Pi", "omp", PromptStyle::Padded),
    cli("claude", "Claude Code", "claude", PromptStyle::Padded),
    cli(
        "codex",
        "Codex",
        "codex",
        PromptStyle::AfterSeparator { before: &[] },
    ),
    cli("gemini", "Gemini CLI", "gemini", PromptStyle::Padded),
    cli(
        "opencode",
        "OpenCode",
        "opencode",
        PromptStyle::FlagValue("--prompt"),
    ),
    cli(
        "copilot",
        "GitHub Copilot CLI",
        "copilot",
        PromptStyle::FlagValue("--interactive"),
    ),
    cli(
        "agy",
        "Antigravity CLI",
        "agy",
        PromptStyle::FlagValue("--prompt-interactive"),
    ),
    Agent {
        id: "crush",
        name: "Crush",
        launch: Launch::Cli {
            program: "crush",
            prompt: PromptStyle::AfterSeparator { before: &["run"] },
            one_shot: true,
        },
    },
    cli("grok", "Grok", "grok", PromptStyle::Padded),
    cli(
        "pi",
        "Pi",
        "pi",
        PromptStyle::AfterSeparator { before: &[] },
    ),
];

/// The agent an id names. Ids are matched exactly, after trimming.
#[must_use]
pub fn by_id(id: &str) -> Option<&'static Agent> {
    let id = id.trim();
    AGENTS.iter().find(|agent| agent.id == id)
}

/// The default agent: the desktop's setting when the desktop answered,
/// otherwise Compass's own `ai.default_agent`.
///
/// `desktop` is `Some` only when a desktop that owns the setting
/// (`compass_platform::DesktopAgentSetting`) was read. Its answer is final, an empty
/// value included: a person who turned the agent off in the desktop's
/// settings has turned it off in Compass too. An id no agent has is no agent.
#[must_use]
pub fn resolve(desktop: Option<&str>, own: Option<&str>) -> Option<&'static Agent> {
    match desktop {
        Some(value) => by_id(value),
        None => own.and_then(by_id),
    }
}

/// A typed query as a prompt: control characters become spaces and the ends
/// are trimmed. `None` when nothing is left.
#[must_use]
pub fn normalise_prompt(text: &str) -> Option<String> {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Whether a positional prompt could be read as something other than text:
/// an option (`-`), a file reference (`@`), or a single word, which may be
/// a subcommand's name or a number a parser coerces.
#[must_use]
pub fn needs_padding(prompt: &str) -> bool {
    prompt.starts_with('-') || prompt.starts_with('@') || !prompt.contains(char::is_whitespace)
}

/// `prompt` with one leading space, which no parser reads as an option,
/// a file or a subcommand, and which a model reading the prompt ignores.
#[must_use]
pub fn pad(prompt: &str) -> String {
    format!(" {prompt}")
}

/// The command line that runs a CLI agent `program` given prompts in
/// `style`, with `prompt` (already [normalised](normalise_prompt)) as its
/// first prompt when there is one.
#[must_use]
pub fn cli_argv(program: &str, style: PromptStyle, prompt: Option<&str>) -> Vec<String> {
    let mut argv = vec![program.to_owned()];
    let Some(prompt) = prompt else {
        return argv;
    };
    match style {
        PromptStyle::AfterSeparator { before } => {
            argv.extend(before.iter().map(|&arg| arg.to_owned()));
            argv.push("--".to_owned());
            argv.push(if prompt.starts_with('@') {
                pad(prompt)
            } else {
                prompt.to_owned()
            });
        }
        PromptStyle::FlagValue(flag) => argv.push(format!("{flag}={prompt}")),
        PromptStyle::Padded => argv.push(if needs_padding(prompt) {
            pad(prompt)
        } else {
            prompt.to_owned()
        }),
    }
    argv
}

/// The command line that opens `agent` with `prompt` as its first prompt:
/// a CLI's own ([`cli_argv`]), or `flatpak run <app> --flag=prompt` for an
/// app that takes one. `None` for an app opened without a prompt (no prompt,
/// or one it cannot take), which is launched from its desktop entry instead.
#[must_use]
pub fn argv(agent: &Agent, prompt: Option<&str>) -> Option<Vec<String>> {
    match agent.launch {
        Launch::Cli {
            program,
            prompt: style,
            ..
        } => Some(cli_argv(program, style, prompt)),
        Launch::App {
            app_id,
            prompt_flag: Some(flag),
        } => prompt.map(|prompt| {
            vec![
                "flatpak".to_owned(),
                "run".to_owned(),
                app_id.to_owned(),
                format!("{flag}={prompt}"),
            ]
        }),
        Launch::App {
            prompt_flag: None, ..
        } => None,
    }
}

/// What is said once a prompt was copied for an app that cannot take one.
#[must_use]
pub fn paste_hint(agent: &Agent) -> String {
    format!("Prompt copied \u{2014} paste it into {}", agent.name)
}

/// The Ask Agent row's title, e.g. `Ask Claude Code`.
#[must_use]
pub fn ask_title(agent: &Agent) -> String {
    format!("Ask {}", agent.name)
}

/// The Open Agent row's title, e.g. `Open Claude Code`.
#[must_use]
pub fn open_title(agent: &Agent) -> String {
    format!("Open {}", agent.name)
}

/// The fallback row's title for `query`, e.g. `Ask Claude Code about "x"`.
#[must_use]
pub fn fallback_title(agent: &Agent, query: &str) -> String {
    format!("Ask {} about \u{201c}{}\u{201d}", agent.name, query.trim())
}

/// The id Script Permissions lists the agent's "Always Allow" under, in
/// the host-program grants.
pub const GRANT_ID: &str = "compass.agent";

/// The title Script Permissions shows for [`GRANT_ID`].
pub const GRANT_TITLE: &str = "Coding agent";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_programs_are_plain_names() {
        for (i, agent) in AGENTS.iter().enumerate() {
            assert!(AGENTS[i + 1..].iter().all(|other| other.id != agent.id));
            assert!(!agent.program().starts_with('-') && !agent.program().contains('/'));
            assert_eq!(by_id(agent.id), Some(agent));
        }
    }
}
