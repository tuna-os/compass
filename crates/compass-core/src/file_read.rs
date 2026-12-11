//! Reading a file another program names.
//!
//! A path that arrived over D-Bus, from an extension or from a command line
//! is not trusted to be an ordinary file, and it is not trusted to be small.
//! Opening a named pipe for reading blocks until a writer appears; reading a
//! large file whole takes as much memory as the file has. [`read`] opens
//! without blocking, refuses anything that is not an ordinary file and stops
//! at the caller's limit.

use std::fs::File;
use std::io::{self, Read as _};
use std::path::Path;

/// The most bytes an icon may have.
///
/// Icon themes hold small SVGs and PNGs; a megabyte is far above any real one
/// and far below what would matter to the launcher's memory.
pub const MAX_ICON_BYTES: u64 = 1024 * 1024;

/// The whole of `path`, when it is an ordinary file of at most `limit` bytes.
///
/// The open does not wait for a writer and the file type is checked before a
/// byte is read. A file that grows past `limit` while it is read is refused
/// too, so the returned vector is never larger than `limit`.
pub fn read(path: impl AsRef<Path>, limit: u64) -> io::Result<Vec<u8>> {
    let file = open_regular(path.as_ref(), limit)?;
    let mut bytes = Vec::new();
    let read = file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if u64::try_from(read).unwrap_or(u64::MAX) > limit {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Whether `path` is an ordinary file of at most `limit` bytes.
///
/// This answers the type-and-size question without reading the contents.
/// Callers that go on to read should use [`read`], so a file swapped between
/// the check and the read is still bounded.
#[must_use]
pub fn is_readable_file(path: impl AsRef<Path>, limit: u64) -> bool {
    open_regular(path.as_ref(), limit).is_ok()
}

fn too_large() -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        "the file is larger than the read limit",
    )
}

fn not_regular() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "the path is not an ordinary file",
    )
}

#[cfg(unix)]
fn open_regular(path: &Path, limit: u64) -> io::Result<File> {
    use rustix::fs::{FileType, Mode, OFlags, fstat, open};

    // O_NONBLOCK: opening a named pipe read-only returns at once instead of
    // waiting for a writer. It has no effect on the reads of a regular file.
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
    let fd = open(path, flags, Mode::empty())?;
    let stat = fstat(&fd)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(not_regular());
    }
    if u64::try_from(stat.st_size).unwrap_or(u64::MAX) > limit {
        return Err(too_large());
    }
    Ok(File::from(fd))
}

#[cfg(not(unix))]
fn open_regular(path: &Path, limit: u64) -> io::Result<File> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(not_regular());
    }
    if metadata.len() > limit {
        return Err(too_large());
    }
    std::fs::OpenOptions::new().read(true).open(path)
}
