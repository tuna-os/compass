//! Every call that starts a process is listed here, with the function that
//! builds its command line.
//!
//! The list is the gate from tuna-os/mariner#233: a new `Command::new`, a
//! `spawn` in the extension runtime, or any other process start fails the test
//! until it is named here. A named builder must accept hostile values — file
//! names and fields beginning with `-` or `@` — after the end of options, or
//! refuse them. The checks live next to the builders: they feed
//! [`compass_core::process_start::HOSTILE_VALUES`] to the wallpaper commands
//! (`crates/compass-core/tests/wallpaper.rs`), the host command broker, the
//! Flatpak host wrapper and the `getcap` probe.

use std::fs;
use std::path::{Path, PathBuf};

/// One listed process-start call and the reason it is safe.
struct Site {
    path: &'static str,
    call: &'static str,
    builder: Option<&'static str>,
    why: &'static str,
}

const SITES: &[Site] = &[
    // path, call text, builder that owns the command line, reason the value is safe.
    Site {
        path: "crates/compass-client/src/main.rs",
        call: "Command::new(&sibling).args(&args).exec();",
        builder: None,
        why: "hands the user's own command line, unchanged, to the compass beside this binary",
    },
    Site {
        path: "crates/compass-core/src/process_start.rs",
        call: "Command::new(\"program\");",
        builder: None,
        why: "test-only call with a fixed program",
    },
    Site {
        path: "crates/compass-platform-linux/src/launch.rs",
        call: "Command::new(program)",
        builder: Some("host_command"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass-platform-linux/src/launch.rs",
        call: "Command::new(\"flatpak-spawn\");",
        builder: Some("flatpak_command_after_options"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass-platform-linux/src/launch.rs",
        call: "Command::new(&exec[0]);",
        builder: Some("launch_direct"),
        why: "the first word of the desktop file is the program, not an option",
    },
    Site {
        path: "crates/compass-sandbox/src/bin/exec.rs",
        call: "Command::new(program).args(program_args).exec();",
        builder: Some("main"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass-sandbox/src/lib.rs",
        call: "Command::new(launcher);",
        builder: Some("command"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass-testkit/src/crypto_parity.rs",
        call: "Command::new(path)",
        builder: None,
        why: "testkit compares against the reference binary; its name comes from the test",
    },
    Site {
        path: "crates/compass-testkit/src/head_to_head.rs",
        call: "Command::new(\"sleep\")",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-testkit/src/parity.rs",
        call: "Command::new(binary);",
        builder: None,
        why: "testkit compares against the reference binary; its name comes from the test",
    },
    Site {
        path: "crates/compass-testkit/src/parity.rs",
        call: "Command::new(&self.binary);",
        builder: None,
        why: "testkit compares against the reference binary; its name comes from the test",
    },
    Site {
        path: "crates/compass-testkit/src/scorer_parity.rs",
        call: "Command::new(probe)",
        builder: None,
        why: "testkit compares against the reference binary; its name comes from the test",
    },
    Site {
        path: "crates/compass-worker-host/src/extension_manager.rs",
        call: "Command::new(\"cat\")).expect(\"cat is spawnable\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/extension_manager.rs",
        call: "Command::new(\"cat\")).expect(\"cat is spawnable\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/lib.rs",
        call: "Command::new(\"cat\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/lib.rs",
        call: "Command::new(\"cat\")).expect(\"cat is spawnable\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/lib.rs",
        call: "Command::new(\"cat\")).expect(\"cat is spawnable\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/lib.rs",
        call: "Command::new(\"compass-no-such-worker-binary\");",
        builder: None,
        why: "test-only call with a fixed program",
    },
    Site {
        path: "crates/compass-worker-host/src/lib.rs",
        call: "Command::new(\"sleep\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/lib.rs",
        call: "Command::new(\"true\")).expect(\"true is spawnable\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/lib.rs",
        call: "Command::new(\"true\")).expect(\"true is spawnable\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/session.rs",
        call: "Command::new(\"sh\");",
        builder: None,
        why: "test-only call with a fixed program",
    },
    Site {
        path: "crates/compass-worker-host/src/session.rs",
        call: "Command::new(\"cat\");",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass-worker-host/src/supervisor.rs",
        call: "Command::new(\"cat\")))",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass/src/activation.rs",
        call: "Command::new(exe);",
        builder: Some("command"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass/src/cli_commands.rs",
        call: "Command::new(std::env::current_exe()?);",
        builder: None,
        why: "the engine starts its own binary by absolute path",
    },
    Site {
        path: "crates/compass/src/conformance.rs",
        call: "Command::new(std::env::current_exe()?)",
        builder: None,
        why: "the engine starts its own binary by absolute path",
    },
    Site {
        path: "crates/compass/src/conformance.rs",
        call: "Command::new(\"kill\")",
        builder: None,
        why: "fixed program and fixed option names; no outside text in an option slot",
    },
    Site {
        path: "crates/compass/src/clipboard_service/tuna/tests.rs",
        call: "Command::new(\"dbus-daemon\")",
        builder: None,
        why: "test-only call with a fixed program: the private bus for the fake Tuna history",
    },
    Site {
        path: "crates/compass/src/doctor/mod.rs",
        call: "Command::new(\"getcap\");",
        builder: Some("getcap_command_after_options"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass/src/extension_runner.rs",
        call: "Command::new(&runtime.node);",
        builder: Some("start"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass/src/extension_runner/session.rs",
        call: "Command::new(\"kill\")",
        builder: None,
        why: "fixed program and fixed option names; no outside text in an option slot",
    },
    Site {
        path: "crates/compass/src/extension_runner/views.rs",
        call: "Command::new(\"kill\")",
        builder: None,
        why: "fixed program and fixed option names; no outside text in an option slot",
    },
    Site {
        path: "crates/compass/src/host_commands.rs",
        call: "Command::new(\"env\")",
        builder: Some("command"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass/src/indexer_client.rs",
        call: "Command::new(&program)",
        builder: Some("start_process"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass/src/input_server.rs",
        call: "Command::new(program)",
        builder: Some("run_once"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass/src/lib.rs",
        call: "Command::new(std::env::current_exe()?);",
        builder: None,
        why: "the engine starts its own binary by absolute path",
    },
    Site {
        path: "crates/compass/src/renderer.rs",
        call: "Command::new(exe);",
        builder: Some("restart"),
        why: "the launcher restarts itself with the command line it was given",
    },
    Site {
        path: "crates/compass/src/renderer.rs",
        call: "Command::new(exe);",
        builder: Some("probe_command"),
        why: "the engine starts its own binary with fixed options",
    },
    Site {
        path: "crates/compass/src/renderer.rs",
        call: "Command::new(\"sh\");",
        builder: None,
        why: "test-only call with a fixed program",
    },
    Site {
        path: "crates/compass/src/serve/app_runtime.rs",
        call: "Command::new(\"sleep\")",
        builder: None,
        why: "test fixture starts a fixed program, not text from outside the app",
    },
    Site {
        path: "crates/compass/src/supervise.rs",
        call: "Command::new(exe);",
        builder: Some("launcher"),
        why: "the builder named here is the gate for this call site",
    },
    Site {
        path: "crates/compass/src/tray_host.rs",
        call: "Command::new(\"gsettings\")",
        builder: None,
        why: "fixed program and fixed option names; no outside text in an option slot",
    },
    Site {
        path: "crates/compass/src/desktop_settings.rs",
        call: "Command::new(\"dbus-daemon\")",
        builder: None,
        why: "test fixture starts a private dbus-daemon with fixed options and a temp socket address",
    },
    Site {
        path: "crates/compass/src/typography.rs",
        call: "Command::new(\"gsettings\")",
        builder: None,
        why: "fixed program and fixed option names; no outside text in an option slot",
    },
    Site {
        path: "src/typescript/api/src/utils/vicinae.ts",
        call: "execFile(file, args, { timeout: timeoutMs }, (error, stdout, stderr) => {",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/scripts/dev.mjs",
        call: "spawnSync(\"compass\", [\"compass://internal/restart-extension-runtime\"]);",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/scripts/test.mjs",
        call: "spawnSync(process.execPath, [\"--test\", ...files], { stdio: \"inherit\" })",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/child-process.ts",
        call: "spawn(plan.file, {",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/child-process.ts",
        call: "spawn(plan.file, plan.args, withoutShell(options));",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/child-process.ts",
        call: "spawnSync(plan.file, {",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/child-process.ts",
        call: "spawnSync(plan.file, plan.args, withoutShell(options));",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/child-process.ts",
        call: "execSync(command, options);",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/child-process.ts",
        call: "execSync(",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/child-process.ts",
        call: "execSync(plan.file, options);",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/child-process.ts",
        call: "execFileSync(plan.file, plan.args, withoutShell(options));",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
    Site {
        path: "src/typescript/extension-manager/src/linux-shim/sync-rpc.ts",
        call: "execSync(\"brew --prefix\")`.",
        builder: None,
        why: "the value is the program to run or a shell command line, not an option of the program",
    },
];

/// How this repository starts a process, in Rust and in the extension runtime.
const RUST_STARTS: &[&str] = &[
    "Command::new(",
    "Subprocess::new(",
    "glib::spawn_",
    ".spawnv(",
];
const TS_STARTS: &[&str] = &[
    "spawnSync(",
    "spawn(",
    "execFileSync(",
    "execFile(",
    "execSync(",
    "exec(",
    "Gio.Subprocess.new(",
    "GLib.spawn_",
];
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    "proto",
    "target",
    ".git",
    "test",
    "tests",
];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn collect_files(dir: &Path, rust: bool, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read the source tree") {
        let entry = entry.expect("read a source-tree entry");
        let path = entry.path();
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if !SKIP_DIRS.contains(&name) {
                collect_files(&path, rust, files);
            }
        } else {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            let wanted = if rust {
                name.ends_with(".rs")
            } else {
                name.ends_with(".ts")
                    || name.ends_with(".js")
                    || name.ends_with(".mjs")
                    || name.ends_with(".cjs")
            };
            if wanted && !name.contains(".test.") {
                files.push(path);
            }
        }
    }
}

/// Source files a new process start could be written in.
fn source_files() -> Vec<(String, String)> {
    let root = workspace_root();
    let mut files = Vec::new();
    collect_files(&root.join("crates"), true, &mut files);
    collect_files(&root.join("src/typescript"), false, &mut files);
    files
        .into_iter()
        .map(|path| {
            let relative = path.strip_prefix(&root).expect("a file in the workspace");
            let source = fs::read_to_string(&path).expect("read a source file");
            (relative.to_string_lossy().replace('\\', "/"), source)
        })
        .collect()
}

/// The call text, from the start pattern to the end of its line, as the list
/// spells it. Whitespace is collapsed so wrapping a call does not hide it.
fn calls_in(path: &str, source: &str) -> Vec<(String, String)> {
    let starts = if path.ends_with(".rs") {
        RUST_STARTS
    } else {
        TS_STARTS
    };
    let mut calls = Vec::new();
    for line in source.lines() {
        for pattern in starts {
            for (at, _) in line.match_indices(*pattern) {
                let call = line[at..].split_whitespace().collect::<Vec<_>>().join(" ");
                calls.push((path.to_owned(), call));
            }
        }
    }
    calls
}

#[test]
fn every_process_start_is_listed() {
    let mut found = Vec::new();
    for (path, source) in source_files() {
        found.extend(calls_in(&path, &source));
    }
    found.sort();

    let mut listed: Vec<_> = SITES
        .iter()
        .map(|site| (site.path.to_owned(), site.call.to_owned()))
        .collect();
    listed.sort();

    assert_eq!(found, listed, "a new process start needs an entry in SITES");
}

#[test]
fn every_listed_call_names_its_builder_or_says_why_it_is_safe() {
    let sources = source_files();
    let all = sources
        .iter()
        .map(|(_, source)| source.as_str())
        .collect::<String>();

    for site in SITES {
        match site.builder {
            Some(builder) => assert!(
                all.contains(&format!("fn {builder}(")),
                "{}: {} names a builder that does not exist: {builder}",
                site.path,
                site.call
            ),
            None => assert!(
                !site.why.is_empty(),
                "{}: {} has neither a builder nor a reason",
                site.path,
                site.call
            ),
        }
    }
}

#[test]
fn text_that_could_be_an_option_is_after_the_separator() {
    use compass_core::process_start::{HOSTILE_VALUES, is_option_like, push_after_options};

    for value in HOSTILE_VALUES {
        assert!(is_option_like(value));
        let mut args = vec!["program".to_owned()];
        push_after_options(&mut args, value);
        assert_eq!(
            args,
            vec!["program".to_owned(), "--".to_owned(), (*value).to_owned()]
        );
    }
}
