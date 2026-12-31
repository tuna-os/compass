//! Which desktop the session is has one answer, and `compass_xdg::xdg_dirs` gives it.
//!
//! Four copies of the rule once disagreed about a Flatpak session where only
//! `$XDG_SESSION_DESKTOP` is set (#97, #457): it was GNOME to the app index and not to the tray,
//! `mimeapps` or the icon theme. The first half here drives the readers in this crate through a
//! real environment; the second half scans the workspace, so that the next feature cannot bring
//! a rule of its own.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The variables the rule reads.
const VARIABLES: [&str; 3] = [
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_DESKTOP",
    "DESKTOP_SESSION",
];

/// Set in the child [`run_in_session`] starts, and nowhere else.
const CHILD: &str = "COMPASS_TEST_DESKTOP_RULE_CHILD";

/// Runs the test `name` again in a process whose session variables are exactly `session`.
///
/// The workspace forbids `unsafe`, so a test cannot set its own environment.
fn run_in_session(name: &str, session: &[(&str, &str)]) {
    let mut command = Command::new(std::env::current_exe().expect("this test's binary"));
    command.args(["--exact", name, "--nocapture"]);
    for variable in VARIABLES {
        command.env_remove(variable);
    }
    let output = command
        .env_remove("GTK_THEME")
        .env(CHILD, "1")
        .envs(session.iter().copied())
        .output()
        .expect("the test binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{name} with {session:?}:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_session_named_only_by_xdg_session_desktop_is_gnome_to_every_reader() {
    const NAME: &str = "a_session_named_only_by_xdg_session_desktop_is_gnome_to_every_reader";
    if std::env::var_os(CHILD).is_none() {
        run_in_session(NAME, &[("XDG_SESSION_DESKTOP", "gnome")]);
        return;
    }

    assert_eq!(compass_xdg::current_desktops(), ["GNOME", "gnome"]);
    assert_eq!(compass_xdg::default_theme(), "Adwaita");

    let lists = compass_xdg::mimeapps::search_paths();
    let gnome: Vec<&PathBuf> = lists
        .iter()
        .filter(|path| path.ends_with("gnome-mimeapps.list"))
        .collect();
    assert!(!gnome.is_empty(), "{lists:?}");
    let unique: std::collections::BTreeSet<_> = gnome.iter().collect();
    assert_eq!(
        gnome.len(),
        unique.len(),
        "the name's two casings are one file: {gnome:?}"
    );
}

#[test]
fn the_specified_variable_still_wins_over_the_session() {
    const NAME: &str = "the_specified_variable_still_wins_over_the_session";
    if std::env::var_os(CHILD).is_none() {
        run_in_session(
            NAME,
            &[
                ("XDG_CURRENT_DESKTOP", "KDE"),
                ("XDG_SESSION_DESKTOP", "gnome"),
            ],
        );
        return;
    }

    assert_eq!(compass_xdg::current_desktops(), ["KDE"]);
    assert_eq!(compass_xdg::default_theme(), "breeze");
}

// ---------------------------------------------------------------------------
// The scan
// ---------------------------------------------------------------------------

/// Where the variables may be read: the crate that owns the rule, and the doctor, which reports
/// what each variable holds.
const MAY_READ: &[&str] = &["compass-xdg", "compass/src/doctor"];

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/compass-xdg sits in crates/")
        .to_path_buf()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.expect("readable entry").path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

/// The session variables `source` names other than to set them.
///
/// Any string literal that is exactly a variable's name counts, however it reaches the
/// environment (`var("…")`, a constant, an array that is looped over), except the two shapes that
/// supply a value: a `("NAME", value)` pair and `Command`'s `.env("NAME", …)`/`.env_remove`.
fn session_variables_read(source: &str) -> Vec<&'static str> {
    let code: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| [line, "\n"])
        .collect();
    VARIABLES
        .into_iter()
        .filter(|variable| {
            code.match_indices(&format!("\"{variable}\""))
                .any(|(at, _)| !supplies_a_value(code[..at].trim_end()))
        })
        .collect()
}

/// Whether a literal that follows `before` is the key of a value being supplied.
fn supplies_a_value(before: &str) -> bool {
    let Some(caller) = before.strip_suffix('(') else {
        return false;
    };
    let is_pair = !caller.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '!' | '>'));
    is_pair || caller.ends_with(".env") || caller.ends_with(".env_remove")
}

#[test]
fn only_the_owner_and_the_doctor_read_the_session_variables() {
    let crates = crates_dir();
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    assert!(
        files.len() > 100,
        "found only {} source files, so the scan is not finding the workspace",
        files.len()
    );

    let mut violations = Vec::new();
    for file in files {
        let relative = file.strip_prefix(&crates).expect("under crates/");
        if MAY_READ.iter().any(|allowed| relative.starts_with(allowed)) {
            continue;
        }
        let source = std::fs::read_to_string(&file).expect("source is readable");
        for variable in session_variables_read(&source) {
            violations.push(format!("{}: {variable}", relative.display()));
        }
    }
    violations.sort();
    assert!(
        violations.is_empty(),
        "these read the session's desktop from the environment themselves:\n  {}\n\n\
         Use `compass_xdg::xdg_dirs::current_desktops`, or `current_desktops_with` when the \
         environment is injected. A copy of the rule is how a session came to be GNOME for some \
         features and not for others (#457).",
        violations.join("\n  ")
    );
}

#[test]
fn control_the_scan_sees_reads_and_passes_over_values() {
    for read in [
        r#"std::env::var("XDG_CURRENT_DESKTOP")"#,
        "std::env::var_os(\n    \"XDG_CURRENT_DESKTOP\",\n)",
        r#"["XDG_CURRENT_DESKTOP", "OTHER"].into_iter()"#,
        r#"const NAME: &str = "XDG_CURRENT_DESKTOP";"#,
        r#"option_env!("XDG_CURRENT_DESKTOP")"#,
    ] {
        assert_eq!(
            session_variables_read(read),
            ["XDG_CURRENT_DESKTOP"],
            "{read}"
        );
    }
    for value in [
        r#"env(&[("XDG_CURRENT_DESKTOP", "KDE")])"#,
        r#"command.env("XDG_CURRENT_DESKTOP", desktop)"#,
        r#"command.env_remove("XDG_CURRENT_DESKTOP")"#,
        r#"// std::env::var("XDG_CURRENT_DESKTOP")"#,
        r#"warn!("XDG_CURRENT_DESKTOP is unset")"#,
    ] {
        assert!(session_variables_read(value).is_empty(), "{value}");
    }
}
