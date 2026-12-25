//! What a row's icon slot shows, down to files and colours, for a front end
//! that draws it without Iced (ADR-0025). The Iced view draws the same
//! [`RootIcon`] in `icons.rs`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{LauncherApp, RootIcon};
use crate::design::Rgb;
use crate::extension_page::RowIcon;
use crate::icons::{Glyph, IconArt};

/// Where an image comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PictureSource {
    /// A file the renderer opens: an icon theme's, or an application's.
    File(PathBuf),
    /// The bytes of a file another program controls, read once. The renderer
    /// must not open the path again.
    Bytes(Arc<[u8]>),
}

/// A single-colour symbol, on a tile or bare.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    /// The symbol: only its alpha matters.
    pub image: PictureSource,
    /// Its colour; `None` is the row's text colour, or white on a tile.
    pub fill: Option<Rgb>,
    /// The tile behind it, top colour then bottom.
    pub tile: Option<(Rgb, Rgb)>,
    /// A second symbol, drawn small and white in an accent disc in the corner.
    pub badge: Option<PictureSource>,
}

/// What the icon slot shows.
#[derive(Debug, Clone, PartialEq)]
pub enum RowPicture {
    /// The first letter of the title: there is nothing else to draw.
    Initial,
    /// A character or two.
    Text(String),
    /// An image in its own colours.
    Image(PictureSource),
    /// A symbol.
    Symbol(Symbol),
    /// A flat colour.
    Swatch(Rgb),
}

/// The source of `art`, or `None` when its bytes cannot be had back.
fn source(art: &IconArt) -> Option<PictureSource> {
    match art {
        IconArt::Raster(path) | IconArt::Vector(path) => Some(PictureSource::File(path.clone())),
        IconArt::RasterBytes(_, handle) => {
            crate::icons::image_bytes(handle).map(|bytes| PictureSource::Bytes(bytes.into()))
        }
        IconArt::VectorBytes(_, handle) => {
            crate::icons::svg_bytes(handle).map(|bytes| PictureSource::Bytes(bytes.into()))
        }
    }
}

impl LauncherApp {
    /// What `icon` shows.
    #[must_use]
    pub fn row_picture(&self, icon: &RootIcon) -> RowPicture {
        let drawn = match icon {
            RootIcon::Initial => None,
            RootIcon::Glyph(glyph) => self.glyph_picture(glyph),
            RootIcon::Extension(RowIcon::Text(text)) => Some(RowPicture::Text(text.clone())),
            RootIcon::Extension(RowIcon::Swatch(colour)) => Some(RowPicture::Swatch(rgb(*colour))),
            RootIcon::Extension(RowIcon::Art {
                art,
                monochrome,
                tint,
            }) => source(art).map(|image| {
                if *monochrome {
                    RowPicture::Symbol(Symbol {
                        image,
                        fill: tint.map(rgb),
                        tile: None,
                        badge: None,
                    })
                } else {
                    RowPicture::Image(image)
                }
            }),
        };
        drawn.unwrap_or(RowPicture::Initial)
    }

    /// The builtin icon `name`, for a symbol drawn outside a row.
    #[must_use]
    pub fn builtin_picture(&self, name: &str) -> Option<PictureSource> {
        self.builtin_file(name).map(PictureSource::File)
    }

    fn glyph_picture(&self, glyph: &Glyph) -> Option<RowPicture> {
        match glyph {
            Glyph::Text(text) => Some(RowPicture::Text(text.clone())),
            Glyph::Art(art) => source(art).map(RowPicture::Image),
            Glyph::Builtin {
                name,
                fill,
                tile,
                badge,
            } => Some(RowPicture::Symbol(Symbol {
                image: PictureSource::File(self.builtin_file(name)?),
                fill: *fill,
                tile: tile.map(crate::icons::tile_gradient),
                badge: badge
                    .and_then(|badge| self.builtin_file(badge))
                    .map(PictureSource::File),
            })),
        }
    }

    /// The file of the builtin icon `name`: the icon theme's symbolic
    /// stand-in when it has one, else the builtin.
    pub(super) fn builtin_file(&self, name: &str) -> Option<PathBuf> {
        match self.symbolic_icons.get(name) {
            Some(themed) => Some(themed.clone()),
            None => self
                .builtin_icons
                .as_deref()
                .map(Path::to_path_buf)
                .zip(compass_core::builtin_icon::file_name(name))
                .map(|(directory, file)| directory.join(file)),
        }
    }
}

fn rgb(colour: iced::Color) -> Rgb {
    let [r, g, b, _] = colour.into_rgba8();
    Rgb::new(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppFlags;
    use compass_core::AppIndex;

    fn app(builtin_icons: Option<PathBuf>) -> LauncherApp {
        let mut app = LauncherApp::with_index(AppIndex::builder().build());
        app.apply(AppFlags {
            builtin_icons,
            ..AppFlags::default()
        });
        // Whatever theme the machine running the test has stays out of it.
        app.symbolic_icons.clear();
        app
    }

    #[test]
    fn a_builtin_on_a_tile_names_its_file_and_its_badges() {
        let app = app(Some(PathBuf::from("/icons")));
        let tile = Rgb::new(1, 2, 3);
        let icon = RootIcon::Glyph(Glyph::Builtin {
            name: "download".to_owned(),
            fill: None,
            tile: Some(tile),
            badge: Some("plus"),
        });

        assert_eq!(
            app.row_picture(&icon),
            RowPicture::Symbol(Symbol {
                image: PictureSource::File(PathBuf::from("/icons/download.svg")),
                fill: None,
                tile: Some(crate::icons::tile_gradient(tile)),
                badge: Some(PictureSource::File(PathBuf::from("/icons/plus.svg"))),
            })
        );
    }

    #[test]
    fn a_builtin_with_no_icon_set_falls_back_to_the_initial() {
        let icon = RootIcon::Glyph(Glyph::builtin("download"));
        assert_eq!(app(None).row_picture(&icon), RowPicture::Initial);
    }

    #[test]
    fn art_read_from_another_programs_file_is_handed_on_as_bytes() {
        let directory = tempfile::tempdir().expect("a directory");
        let path = directory.path().join("icon.svg");
        std::fs::write(&path, b"<svg/>").expect("written");
        let art = crate::icons::load(&path).expect("loaded");
        std::fs::remove_file(&path).expect("removed");

        assert_eq!(
            app(None).row_picture(&RootIcon::Glyph(Glyph::Art(art))),
            RowPicture::Image(PictureSource::Bytes(Arc::from(&b"<svg/>"[..])))
        );
    }
}
