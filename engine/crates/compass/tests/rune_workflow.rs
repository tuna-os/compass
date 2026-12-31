//! `.github/workflows/rune.yaml` is the only job that builds the Rune workspace
//! (ADR-0025). It has to run for every change that can break that build, and it
//! must not run a third party's code from a tag that can move.

use std::path::{Component, Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn workflow() -> String {
    std::fs::read_to_string(root().join(".github/workflows/rune.yaml")).expect("rune.yaml")
}

/// The `pull_request.paths` entries.
fn filters(workflow: &str) -> Vec<&str> {
    workflow
        .lines()
        .skip_while(|line| line.trim() != "paths:")
        .skip(1)
        .take_while(|line| line.starts_with("      "))
        .filter_map(|line| line.trim().strip_prefix("- "))
        .collect()
}

fn covered(filters: &[&str], file: &str) -> bool {
    filters
        .iter()
        .any(|filter| match filter.strip_suffix("**") {
            Some(directory) => file.starts_with(directory),
            None => *filter == file,
        })
}

fn rust_files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).expect("a source directory") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            // Test code of the root's crates is not built by the Rune job.
            if !path.ends_with("tests") {
                rust_files(&path, found);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// `path` with its `..` resolved, without following links.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => assert!(out.pop(), "{path:?} leaves the repository"),
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The string literals that follow each `opening` in `source`.
fn literals_after<'a>(source: &'a str, opening: &'a str) -> impl Iterator<Item = &'a str> {
    source.split(opening).skip(1).filter_map(|rest| {
        let literal = rest.trim_start().strip_prefix('"')?;
        Some(literal.split_once('"')?.0)
    })
}

/// The files outside `crates/` and `vendor/` that the crates compile in.
fn outside_inputs() -> Vec<String> {
    let root = root();
    let mut found = Vec::new();
    for krate in std::fs::read_dir(root.join("crates")).expect("crates/") {
        let krate = Path::new("crates").join(krate.expect("a crate").file_name());
        let mut sources = Vec::new();
        rust_files(&root.join(&krate).join("src"), &mut sources);
        for file in sources {
            let text = std::fs::read_to_string(&file).expect("a source file");
            let built = text.split("#[cfg(test)]\nmod ").next().unwrap_or_default();
            let parent = file.parent().expect("a file has a directory");
            let parent = parent.strip_prefix(&root).expect("under the root");
            for opening in ["include_str!(", "include_bytes!("] {
                found.extend(literals_after(built, opening).map(|l| normal(&parent.join(l))));
            }
        }
        // A build script names its inputs relative to the repository root.
        if let Ok(script) = std::fs::read_to_string(root.join(&krate).join("build.rs")) {
            found.extend(
                literals_after(&script, ".join(")
                    .map(PathBuf::from)
                    .filter(|path| root.join(path).is_file()),
            );
        }
    }
    found
        .iter()
        .filter(|path| !path.starts_with("crates") && !path.starts_with("vendor"))
        .map(|path| path.to_str().expect("a UTF-8 path").to_owned())
        .collect()
}

#[test]
fn the_rune_job_runs_when_a_file_it_builds_from_changes() {
    let workflow = workflow();
    let filters = filters(&workflow);

    let mut inputs = outside_inputs();
    // Control: one from a source file and one from a build script.
    for known in ["extra/compass.svg", "src/typescript/api/src/api/icon.ts"] {
        assert!(inputs.iter().any(|i| i == known), "the scan lost {known}");
    }
    // Read from above rune/ by Cargo, Clippy and rustfmt.
    inputs.extend(["Cargo.toml", "clippy.toml", ".rustfmt.toml"].map(str::to_owned));

    let missed: Vec<_> = inputs.iter().filter(|i| !covered(&filters, i)).collect();
    assert!(
        missed.is_empty(),
        "rune.yaml's paths miss {missed:?} (filters: {filters:?})"
    );
}

#[test]
fn the_rune_job_pins_third_party_actions_to_a_commit() {
    let workflow = workflow();
    let third_party: Vec<_> = workflow
        .lines()
        .filter_map(|line| line.split_once("uses: "))
        .map(|(_, action)| action.split_whitespace().next().unwrap_or_default())
        // GitHub's own are pinned by actions.lock, as in the other workflows.
        .filter(|action| !action.starts_with("actions/"))
        .collect();
    assert!(!third_party.is_empty(), "the scan found no action");
    for action in third_party {
        let pinned = action.split_once('@').is_some_and(|(_, commit)| {
            commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit())
        });
        assert!(pinned, "{action} is not pinned to a full commit SHA");
    }
}
