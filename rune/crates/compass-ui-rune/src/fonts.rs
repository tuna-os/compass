//! The fonts the text in an SVG icon is drawn with.
//!
//! Rune never reads the system's fonts for SVG, so they are handed to its
//! image cache here (ADR-0025). Finding and reading them is slow enough to
//! notice, so it waits for the first icon that may hold text.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::Once;

use compass_core::file_read::{self, MAX_ICON_BYTES};
use fontconfig::Fontconfig;
use fontdb::{Database, FaceInfo, ID, Stretch, Style};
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

/// What shows that a source may draw text: the two elements Rune lays out as
/// text, under any namespace prefix, and an entity declaration, which may
/// expand into either.
const TEXT_MARKS: [&[u8]; 5] = [
    b"<text",
    b":text",
    b"<foreignObject",
    b":foreignObject",
    b"<!ENTITY",
];

/// The media type of an SVG embedded in an `<image>`, whose text is encoded.
const EMBEDDED_SVG: &[u8] = b"image/svg";

/// Extensions of the images that are not looked into. Rune tells an SVG by its
/// content, so a file under any other name may be one.
const RASTER_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

fn may_hold_text(source: &PictureSource) -> bool {
    match source {
        PictureSource::File(path) => {
            has_extension(path, "svgz")
                || !RASTER_EXTENSIONS
                    .iter()
                    .any(|raster| has_extension(path, raster))
                    && file_may_hold_text(path)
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

/// Whether `bytes` has one of [`TEXT_MARKS`] or an embedded SVG, or is gzip,
/// which hides them.
fn holds_text(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b])
        || (0..bytes.len()).any(|at| {
            let rest = &bytes[at..];
            TEXT_MARKS.iter().any(|mark| rest.starts_with(mark))
                || rest
                    .get(..EMBEDDED_SVG.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(EMBEDDED_SVG))
        })
}

/// A font to hand to the image cache.
struct Face {
    family: String,
    bytes: Vec<u8>,
    monospaced: bool,
}

impl Face {
    fn read(database: &Database, id: ID) -> Option<Self> {
        let info = database.face(id)?;
        Some(Self {
            family: info.families.first()?.0.clone(),
            bytes: database.with_face_data(id, |data, _| data.to_vec())?,
            monospaced: info.monospaced,
        })
    }

    /// The face fontconfig picks for the generic family `generic`.
    fn matched(fontconfig: &Fontconfig, generic: &str) -> Option<Self> {
        let font = fontconfig.find(generic, None).ok()?;
        let mut database = Database::new();
        database.load_font_file(&font.path).ok()?;
        // The high half of fontconfig's index names a variable font's instance.
        let index = font
            .index
            .and_then(|index| u32::try_from(index & 0xffff).ok());
        let id = database
            .faces()
            .find(|face| Some(face.index) == index)
            .or_else(|| database.faces().next())?
            .id;
        Self::read(&database, id)
    }
}

/// The face to use when fontconfig names none: upright, with Latin letters as
/// `latin` tells it, and nearest to regular.
fn last_resort(database: &Database, monospaced: bool, latin: impl Fn(ID) -> bool) -> Option<ID> {
    let mut faces: Vec<&FaceInfo> = database
        .faces()
        .filter(|face| face.style == Style::Normal && face.monospaced == monospaced)
        .collect();
    faces.sort_by_key(|face| (face.weight.0.abs_diff(400), face.stretch != Stretch::Normal));
    faces.into_iter().map(|face| face.id).find(|&id| latin(id))
}

fn has_latin(database: &Database, id: ID) -> bool {
    database
        .with_face_data(id, |data, index| {
            ttf_parser::Face::parse(data, index)
                .is_ok_and(|face| ['a', 'A'].iter().all(|&c| face.glyph_index(c).is_some()))
        })
        .unwrap_or(false)
}

/// The fonts the image cache has taken so far.
struct Taken {
    options: SvgRasterOptions,
    fallback: Option<String>,
    fonts: Vec<Vec<u8>>,
}

impl Taken {
    /// Adds `face`, one at a time so that a font Rune cannot read costs only
    /// itself. The first taken is the fallback.
    fn add(&mut self, face: Face) -> bool {
        if self.fonts.contains(&face.bytes) {
            return true;
        }
        let fallback = self.fallback.as_ref().unwrap_or(&face.family);
        let with = self
            .options
            .clone()
            .font_bytes(face.bytes.clone())
            .fallback_family(fallback);
        match ImageCache::set_default_svg_fonts(&with) {
            Ok(()) => {
                self.options = with;
                self.fallback.get_or_insert(face.family);
                self.fonts.push(face.bytes);
                true
            }
            Err(error) => {
                tracing::warn!(
                    family = face.family,
                    ?error,
                    "a font for SVG text was refused"
                );
                false
            }
        }
    }
}

/// Gives the image cache the system's default sans-serif, serif and monospace,
/// as fontconfig matches them.
fn supply() {
    let fontconfig = Fontconfig::new();
    // Scanned only if fontconfig leaves a gap, since it is slow.
    let mut scanned: Option<Database> = None;
    let mut taken = Taken {
        options: SvgRasterOptions::new(0),
        fallback: None,
        fonts: Vec::new(),
    };
    // The sans-serif goes first, to be the fallback. Rune draws the `serif`
    // generic in the fallback too, so that font only serves an icon that names
    // it, and has no last resort.
    for (generic, last) in [
        ("sans-serif", Some(false)),
        ("serif", None),
        ("monospace", Some(true)),
    ] {
        let matched = fontconfig
            .as_ref()
            .and_then(|fontconfig| Face::matched(fontconfig, generic))
            // Rune draws `monospace` only in a face that says it is one.
            .filter(|face| last != Some(true) || face.monospaced);
        if matched.is_some_and(|face| taken.add(face)) {
            continue;
        }
        let Some(monospaced) = last else { continue };
        let database = scanned.get_or_insert_with(|| {
            let mut database = Database::new();
            database.load_system_fonts();
            database
        });
        let found = last_resort(database, monospaced, |id| has_latin(database, id));
        if let Some(face) = found.and_then(|id| Face::read(database, id)) {
            taken.add(face);
        }
    }
    if taken.fonts.is_empty() {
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
        assert!(bytes(b"<svg><foreignObject>a</foreignObject></svg>"));
        assert!(bytes(
            b"<s:svg><s:foreignObject>a</s:foreignObject></s:svg>"
        ));
        assert!(bytes(
            b"<svg><image href=\"data:Image/SVG+xml;base64,PHN2Zy8+\"/></svg>"
        ));
        assert!(bytes(
            b"<!DOCTYPE svg [<!ENTITY a \"&#60;text>a&#60;/text>\">]><svg>&a;</svg>"
        ));
        assert!(bytes(&[0x1f, 0x8b, 8, 0]));
        assert!(!bytes(b"<svg><path d=\"M0 0\"/></svg>"));
        assert!(may_hold_text(&PictureSource::File(
            "/nonexistent/a.SVGZ".into()
        )));
        assert!(!may_hold_text(&PictureSource::File(
            "/nonexistent/a.png".into()
        )));
    }

    #[test]
    fn the_last_resort_is_a_regular_latin_face_of_the_wanted_spacing() {
        let mut database = Database::new();
        let mut push = |family: &str, style, weight, monospaced| {
            database.push_face_info(FaceInfo {
                id: ID::dummy(),
                source: fontdb::Source::Binary(std::sync::Arc::new(Vec::new())),
                index: 0,
                families: vec![(family.into(), fontdb::Language::English_UnitedStates)],
                post_script_name: family.into(),
                style,
                weight: fontdb::Weight(weight),
                stretch: Stretch::Normal,
                monospaced,
            })
        };
        let symbols = push("Symbols", Style::Normal, 400, false);
        push("Italic", Style::Italic, 400, false);
        push("Bold", Style::Normal, 700, false);
        let mono = push("Mono", Style::Normal, 400, true);
        let regular = push("Regular", Style::Normal, 400, false);
        let latin = |id| id != symbols;
        assert_eq!(last_resort(&database, false, latin), Some(regular));
        assert_eq!(last_resort(&database, true, latin), Some(mono));
        assert_eq!(last_resort(&database, false, |_| false), None);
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

    #[test]
    fn an_svg_under_another_name_is_still_looked_into() {
        let scratch = Scratch::new("unnamed");
        let unnamed = scratch.0.join("icon");
        std::fs::write(&unnamed, b"<svg><text>a</text></svg>").expect("the file is made");
        assert!(answered(unnamed));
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
