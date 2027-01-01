//! The engine's commands as a Switchblade command pack.
//!
//! The fork's app is Switchblade with this engine behind it (`docs/fork/PLAN.md`
//! at the repository root). Until the app has its own screens for them, a pack
//! in `providers.d/` lists the engine's commands in the app's search, and each
//! one runs `compass cmd launch`, which the Compass launcher window answers.

use std::collections::HashSet;
use std::fmt::Write as _;

use compass_ipc::CommandInfo;

/// The longest command name Switchblade accepts.
const NAME_MAX: usize = 64;

/// Commands the app has screens of its own for.
const IN_THE_APP: [&str; 2] = ["commands:clipboard-history", "commands:switch-windows"];

/// The command pack for `commands`, with `program` as the `compass` to run.
///
/// Applications are left out: the app lists those itself, as it does clipboard
/// history and window switching.
#[must_use]
pub fn render(commands: &[CommandInfo], program: &str) -> String {
    let mut pack = String::from("schema = 1\nslug = \"compass\"\ntitle = \"Compass\"\n");
    let mut taken = HashSet::new();
    for command in commands {
        if command.id.starts_with("applications:") || IN_THE_APP.contains(&command.id.as_str()) {
            continue;
        }
        let title = if command.name.trim().is_empty() {
            &command.id
        } else {
            &command.name
        };
        let _ = write!(
            pack,
            "\n[[commands]]\nname = {}\ntitle = {}\nargv = [{}, \"cmd\", \"launch\", {}]\n",
            quoted(&unique_name(&command.id, &mut taken)),
            quoted(title),
            quoted(program),
            quoted(&command.id),
        );
    }
    pack
}

/// `id` in the letters Switchblade allows, `[a-z0-9][a-z0-9_-]*`, and unused.
fn unique_name(id: &str, taken: &mut HashSet<String>) -> String {
    let mut stem: String = id
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c @ ('a'..='z' | '0'..='9' | '_' | '-') => c,
            _ => '-',
        })
        .skip_while(|c| matches!(c, '-' | '_'))
        .take(NAME_MAX)
        .collect();
    if stem.is_empty() {
        stem.push_str("command");
    }
    let mut name = stem.clone();
    let mut number = 1;
    while !taken.insert(name.clone()) {
        number += 1;
        let suffix = format!("-{number}");
        let keep = stem.len().min(NAME_MAX - suffix.len());
        name = format!("{}{suffix}", &stem[..keep]);
    }
    name
}

/// `text` as a TOML basic string.
fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(id: &str, name: &str) -> CommandInfo {
        CommandInfo {
            id: id.into(),
            name: name.into(),
        }
    }

    #[test]
    fn a_command_launches_through_the_engine_and_what_the_app_has_is_left_out() {
        let pack = render(
            &[
                command("applications:firefox", "Firefox"),
                command("commands:clipboard-history", "Clipboard History"),
                command("commands:switch-windows", "Switch Windows"),
                command("commands:browse-fonts", "Browse Fonts"),
            ],
            "/usr/bin/compass",
        );
        assert!(!pack.contains("firefox"));
        assert!(!pack.contains("Clipboard History"));
        assert!(!pack.contains("Switch Windows"));
        assert!(pack.contains("name = \"commands-browse-fonts\"\n"));
        assert!(pack.contains("title = \"Browse Fonts\"\n"));
        assert!(pack.contains(
            "argv = [\"/usr/bin/compass\", \"cmd\", \"launch\", \"commands:browse-fonts\"]\n"
        ));
    }

    #[test]
    fn names_stay_valid_and_distinct() {
        let mut taken = HashSet::new();
        assert_eq!(unique_name("@a/B:c", &mut taken), "a-b-c");
        assert_eq!(unique_name("a:b:c", &mut taken), "a-b-c-2");
        assert_eq!(unique_name("::", &mut taken), "command");
        let long = "x".repeat(100);
        assert_eq!(unique_name(&long, &mut taken).len(), NAME_MAX);
        let again = unique_name(&long, &mut taken);
        assert_eq!(again.len(), NAME_MAX);
        assert!(again.ends_with("-2"));
    }

    #[test]
    fn text_cannot_leave_its_string() {
        assert_eq!(quoted("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u0001\"");
    }
}
