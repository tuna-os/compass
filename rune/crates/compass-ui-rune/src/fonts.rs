//! The fonts `<text>` in an SVG icon is drawn with.
//!
//! Rune never reads the system's fonts for SVG, so they are handed to its
//! image cache here (ADR-0025). Scanning them is slow enough to notice, so it
//! waits for the first icon that may hold text.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Once;

use compass_core::file_read::{self, MAX_ICON_BYTES};
use fontdb::{Database, Family, Query};
use rune::{ImageCache, SvgRasterOptions};

use compass_ui::PictureSource;

/// Supplies the fonts, once, if `source` may hold text. Call it before asking
/// the image cache for `source`: the cache takes the fonts set at that moment.
pub fn supply_for(source: &PictureSource) {
    static SUPPLIED: Once = Once::new();
    if !SUPPLIED.is_completed() && may_hold_text(source) {
        SUPPLIED.call_once(supply);
    }
}

fn may_hold_text(source: &PictureSource) -> bool {
    match source {
        PictureSource::File(path) => {
            has_extension(path, "svgz") || has_extension(path, "svg") && file_may_hold_text(path)
        }
        PictureSource::Bytes(bytes) => holds_text(bytes),
    }
}

/// Another program may have named `path`, and this runs on the UI thread, so
/// the read neither waits nor is unbounded. A file over the limit is not
/// looked into and counts as holding text, which costs one font scan at most.
fn file_may_hold_text(path: &Path) -> bool {
    match file_read::read(path, MAX_ICON_BYTES) {
        Ok(bytes) => holds_text(&bytes),
        Err(error) => error.kind() == ErrorKind::FileTooLarge,
    }
}

fn has_extension(path: &Path, wanted: &str) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(wanted))
}

/// Whether `bytes` has a `<text>` element, or is gzip, which hides it.
fn holds_text(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b])
        || bytes
            .windows(5)
            .any(|window| window == b"<text" || window == b":text")
}

/// Gives the image cache the system's default sans-serif, serif and monospace.
fn supply() {
    let mut database = Database::new();
    database.load_system_fonts();
    let mut options = SvgRasterOptions::new(0);
    let mut fallback = None;
    let mut taken: Vec<Vec<u8>> = Vec::new();
    for family in [Family::SansSerif, Family::Serif, Family::Monospace] {
        // Without fontconfig the generic names may be of fonts that are not
        // installed, so any face stands in for the sans-serif.
        let found = database
            .query(&Query {
                families: &[family],
                ..Query::default()
            })
            .or_else(|| {
                let any = database.faces().next().filter(|_| fallback.is_none());
                any.map(|face| face.id)
            });
        let Some(id) = found else { continue };
        let Some(bytes) = database.with_face_data(id, |data, _| data.to_vec()) else {
            continue;
        };
        if taken.contains(&bytes) {
            continue;
        }
        let name = database
            .face(id)
            .and_then(|face| face.families.first())
            .map(|(name, _)| name.clone());
        let mut with = options.clone().font_bytes(bytes.clone());
        if let Some(name) = fallback.as_ref().or(name.as_ref()) {
            with = with.fallback_family(name);
        }
        // One at a time, so that a font Rune cannot read costs only itself.
        match ImageCache::set_default_svg_fonts(&with) {
            Ok(()) => {
                options = with;
                fallback = fallback.or(name);
                taken.push(bytes);
            }
            Err(error) => tracing::warn!(?name, ?error, "a font for SVG text was refused"),
        }
    }
    if taken.is_empty() {
        tracing::warn!("no font for SVG text; text in SVG icons is not drawn");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_source_that_may_hold_text_asks_for_fonts() {
        let bytes = |bytes: &[u8]| may_hold_text(&PictureSource::Bytes(bytes.into()));
        assert!(bytes(b"<svg><text>a</text></svg>"));
        assert!(bytes(b"<s:svg><s:text>a</s:text></s:svg>"));
        assert!(bytes(&[0x1f, 0x8b, 8, 0]));
        assert!(!bytes(b"<svg><path d=\"M0 0\"/></svg>"));
        assert!(may_hold_text(&PictureSource::File(
            "/nonexistent/a.SVGZ".into()
        )));
        assert!(!may_hold_text(&PictureSource::File(
            "/nonexistent/a.png".into()
        )));
    }

    /// A directory for one test, removed when it ends.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("compass-fonts-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("the directory is made");
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// `may_hold_text` of the file at `path`, failing rather than hanging.
    fn answered(path: std::path::PathBuf) -> bool {
        let (sent, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || sent.send(may_hold_text(&PictureSource::File(path))));
        received
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the check returns")
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_a_regular_file_is_never_waited_on_for_text() {
        let scratch = Scratch::new("special");
        let pipe = scratch.0.join("pipe.svg");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        assert!(!answered(pipe));
        let endless = scratch.0.join("endless.svg");
        std::os::unix::fs::symlink("/dev/zero", &endless).expect("the link is made");
        assert!(!answered(endless));
    }

    #[test]
    fn an_svg_over_the_read_limit_asks_for_fonts_unread() {
        let scratch = Scratch::new("large");
        let large = scratch.0.join("large.svg");
        std::fs::File::create(&large)
            .and_then(|file| file.set_len(MAX_ICON_BYTES + 1))
            .expect("the file is made");
        assert!(answered(large));
    }
}
