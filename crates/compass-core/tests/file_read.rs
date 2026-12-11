//! The reader that takes a path from another program.

use std::io::Write as _;
use std::path::Path;

use compass_core::file_read::{MAX_ICON_BYTES, is_readable_file, read};

fn write(path: &Path, bytes: &[u8]) {
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(bytes).unwrap();
}

#[test]
fn an_ordinary_file_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("icon.svg");
    write(&file, b"<svg/>");
    assert_eq!(read(&file, MAX_ICON_BYTES).unwrap(), b"<svg/>");
    assert!(is_readable_file(&file, MAX_ICON_BYTES));
}

#[test]
fn a_directory_named_like_an_icon_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let masquerade = dir.path().join("icon.png");
    std::fs::create_dir(&masquerade).unwrap();
    assert!(!is_readable_file(&masquerade, MAX_ICON_BYTES));
    assert!(read(&masquerade, MAX_ICON_BYTES).is_err());
}

#[test]
fn a_file_over_the_limit_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let huge = dir.path().join("huge.svg");
    let file = std::fs::File::create(&huge).unwrap();
    file.set_len(MAX_ICON_BYTES + 1).unwrap();
    assert!(!is_readable_file(&huge, MAX_ICON_BYTES));
    assert_eq!(
        read(&huge, MAX_ICON_BYTES).unwrap_err().kind(),
        std::io::ErrorKind::FileTooLarge
    );
}

#[test]
fn a_file_at_the_limit_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let full = dir.path().join("full.svg");
    let file = std::fs::File::create(&full).unwrap();
    file.set_len(MAX_ICON_BYTES).unwrap();
    assert!(is_readable_file(&full, MAX_ICON_BYTES));
    assert_eq!(
        read(&full, MAX_ICON_BYTES).unwrap().len() as u64,
        MAX_ICON_BYTES
    );
}

#[test]
fn a_named_pipe_is_refused_instead_of_waited_for() {
    use rustix::fs::{CWD, Mode, mkfifoat};

    let dir = tempfile::tempdir().unwrap();
    let pipe = dir.path().join("icon.svg");
    mkfifoat(CWD, &pipe, Mode::from_raw_mode(0o600)).unwrap();
    assert!(!is_readable_file(&pipe, MAX_ICON_BYTES));
    assert!(read(&pipe, MAX_ICON_BYTES).is_err());
}

#[test]
fn a_symlink_to_an_ordinary_file_is_an_ordinary_file() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.svg");
    let link = dir.path().join("link.svg");
    write(&real, b"<svg/>");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(read(&link, MAX_ICON_BYTES).unwrap(), b"<svg/>");
}
