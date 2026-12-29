//! Stamps that say whether a list the launcher holds is still what the engine
//! would answer, so a summon re-lists only what moved
//! ([`compass_ipc::Request::CatalogGeneration`]).
//!
//! The script lists are stamped from the file metadata under their
//! directories, without opening a file. A stat cannot miss a change the way a
//! watch can (a full inotify queue, a directory created after start, a
//! symlink's target edited), and costs far less than the scan and parse it
//! saves. A stamp says only "same" or "different" within one engine run.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use compass_core::script_scan::MAX_DEPTH;

/// A stamp of `paths` and everything under them, as deep as the script scan
/// goes. A path that is not there counts too, so its arrival moves the stamp.
#[must_use]
pub fn of_paths<'a>(paths: impl IntoIterator<Item = &'a Path>) -> u64 {
    let mut hasher = DefaultHasher::new();
    for path in paths {
        visit(path, 0, &mut hasher);
    }
    hasher.finish()
}

fn visit(path: &Path, depth: u8, hasher: &mut DefaultHasher) {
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
    if !meta.is_dir() || depth >= MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    let mut children: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    children.sort();
    for child in children {
        visit(&child, depth + 1, hasher);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_holds_until_something_under_the_paths_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("scripts");
        let stamp = || of_paths([root.as_path()]);
        let mut seen = vec![stamp()];
        let mut moved = |what: &str| {
            let now = stamp();
            assert!(!seen.contains(&now), "{what} did not move the stamp");
            assert_eq!(now, stamp(), "{what}: an unchanged tree moved it");
            seen.push(now);
        };

        std::fs::create_dir_all(root.join("clock")).unwrap();
        moved("the directory arriving");
        let script = root.join("clock/main.rhai");
        std::fs::write(&script, "a").unwrap();
        moved("a new file");
        std::fs::write(&script, "ab").unwrap();
        moved("an edit");
        std::fs::remove_file(&script).unwrap();
        moved("a removal");
    }
}
