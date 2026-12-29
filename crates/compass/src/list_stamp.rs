//! Stamps that say whether a list the launcher holds is still what the engine
//! would answer, so a summon re-lists only what moved
//! ([`compass_ipc::Request::CatalogGeneration`]).
//!
//! Each script list is stamped from the metadata of the files its own scan
//! reads, by that scan's skip rules, so a `.git` directory costs nothing. No
//! file is opened but a Rhai manifest, which names its entry file. A stat
//! cannot miss a change the way a watch can (a full inotify queue, a
//! directory created after start, a symlink's target edited). A stamp says
//! only "same" or "different" within one engine run.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use compass_core::script_scan::{self, DirEntryInfo, MAX_DEPTH};

/// The script commands' stamp: what [`script_scan::scan`] reads under
/// `directories`, and `files`, the others the list is made from.
#[must_use]
pub fn of_script_commands(directories: &[PathBuf], files: &[PathBuf]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for directory in directories {
        directory.hash(&mut hasher);
        directory.is_dir().hash(&mut hasher);
        walk(directory, 0, &mut hasher);
    }
    for file in files {
        // Stamping one the walk covers would move the stamp when a list
        // first names it, though nothing changed.
        if !directories.iter().any(|root| walked(root, file)) {
            stat(file, &mut hasher);
        }
    }
    hasher.finish()
}

/// The Rhai scripts' stamp: what [`compass_script::discovery::scan`] reads.
#[must_use]
pub fn of_rhai_scripts(search_paths: &[PathBuf]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for file in compass_script::discovery::files_read(search_paths) {
        stat(&file, &mut hasher);
    }
    hasher.finish()
}

/// Whether the scan passes over a file (not a directory) by its name alone.
/// An SVG is never a script, but may be one's icon.
fn is_unread(path: &Path) -> bool {
    script_scan::has_forbidden_extension(path)
        && path.extension().is_none_or(|extension| extension != "svg")
}

fn walk(directory: &Path, depth: u8, hasher: &mut DefaultHasher) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let entry = DirEntryInfo {
            name: script_scan::last_path_component(&path),
            is_dir: path.is_dir(),
            path,
        };
        if script_scan::is_skipped_name(&entry.name) || script_scan::is_rhai_script(&entry) {
            continue;
        }
        if entry.is_dir {
            // Not its times, which also move for the entries passed over.
            entry.path.hash(hasher);
            if depth + 1 < MAX_DEPTH {
                walk(&entry.path, depth + 1, hasher);
            }
        } else if !is_unread(&entry.path) {
            stat(&entry.path, hasher);
        }
    }
}

/// Whether [`walk`] from `root` covers `file` by its path.
fn walked(root: &Path, file: &Path) -> bool {
    let Ok(below) = file.strip_prefix(root) else {
        return false;
    };
    let names_read = below.components().all(|component| match component {
        Component::Normal(name) => !script_scan::is_skipped_name(&name.to_string_lossy()),
        _ => false,
    });
    let depth = below.components().count();
    names_read
        && !is_unread(file)
        && depth <= usize::from(MAX_DEPTH)
        // Not in a Rhai script's folder.
        && file
            .ancestors()
            .skip(1)
            .take(depth.saturating_sub(1))
            .all(|folder| !folder.join("script.toml").is_file())
}

/// A file that is not there counts too, so its arrival moves the stamp.
fn stat(path: &Path, hasher: &mut DefaultHasher) {
    path.hash(hasher);
    let Ok(meta) = std::fs::metadata(path) else {
        false.hash(hasher);
        return;
    };
    // The change time catches `chmod +x`, which leaves the rest alone.
    (
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
        meta.size(),
        meta.ino(),
    )
        .hash(hasher);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes `text` to `path` and says whether that moved `stamp`.
    fn moves(stamp: &dyn Fn() -> u64, path: &Path, text: &str) -> bool {
        let before = stamp();
        assert_eq!(before, stamp(), "an unchanged tree moved the stamp");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        stamp() != before
    }

    #[test]
    fn the_command_stamp_moves_for_what_the_command_scan_reads_and_no_more() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("scripts");
        let outside = dir.path().join("icon.png");
        let inside = root.join("icon.svg");
        let hidden = root.join(".icons/a.png");
        let files = [outside.clone(), inside.clone(), hidden.clone()];
        let stamp = || of_script_commands(std::slice::from_ref(&root), &files);
        std::fs::create_dir_all(root.join("clock")).unwrap();
        std::fs::write(root.join("clock/script.toml"), "title = \"Clock\"").unwrap();

        let script = root.join("tools/hello.sh");
        assert!(moves(&stamp, &script, "a"), "a new script");
        assert!(moves(&stamp, &script, "ab"), "an edit");
        assert!(moves(&stamp, &inside, "<svg/>"), "an icon beside it");
        assert!(moves(&stamp, &outside, "png"), "an icon outside");
        assert!(moves(&stamp, &hidden, "png"), "a hidden icon");

        for unread in [
            ".git/index",
            "tools/.git/objects/ab",
            ".hello.sh.swp",
            "x.template.sh",
            "README.md",
            "clock/script.toml",
            "clock/main.rhai",
        ] {
            assert!(
                !moves(&stamp, &root.join(unread), "title = \"c\""),
                "{unread}"
            );
        }

        for unwalked in ["clock/icon.png", "a/b/c/d/e/icon.png"] {
            let icon = root.join(unwalked);
            let stamp =
                || of_script_commands(std::slice::from_ref(&root), std::slice::from_ref(&icon));
            assert!(moves(&stamp, &icon, "png"), "{unwalked}");
        }

        let before = stamp();
        std::fs::remove_file(&script).unwrap();
        assert_ne!(stamp(), before, "a removal");
    }

    #[test]
    fn the_rhai_stamp_moves_for_what_discovery_reads_and_no_more() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("scripts");
        let stamp = || of_rhai_scripts(std::slice::from_ref(&root));
        let manifest = root.join("clock/script.toml");

        assert!(
            moves(&stamp, &manifest, "title = \"Clock\""),
            "a new script"
        );
        assert!(
            moves(&stamp, &root.join("clock/main.rhai"), "a"),
            "its entry"
        );
        let entry = "title = \"Clock\"\nentry = \".src/deep/a.rhai\"";
        assert!(moves(&stamp, &manifest, entry), "its manifest");
        assert!(moves(&stamp, &root.join("clock/.src/deep/a.rhai"), "a"));

        for unread in [
            "hello.sh",
            "tools/uptime.sh",
            "clock/.git/index",
            "clock/notes",
            ".draft/script.toml",
        ] {
            assert!(
                !moves(&stamp, &root.join(unread), "title = \"c\""),
                "{unread}"
            );
        }
    }
}
