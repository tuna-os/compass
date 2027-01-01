//! Draws a row's icon, and keeps the images it decoded.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use compass_ui::design::{Geometry, Palette, Rgb};
use compass_ui::icons::{TILE_SHADOW_ALPHA, TILE_SHADOW_OFFSET};
use compass_ui::{ArtImage, DocumentArt, PictureSource, RowPicture, Symbol};
use rune::{Color, El, Image, ImageCache, SurfaceFit, col, el, row, text};

use crate::fonts;
use crate::tasks::Post;
use crate::window::color;

/// How many pixels an icon is decoded at for each point it covers, so it
/// stays sharp on a scaled output.
const SCALE: f32 = 2.0;

/// The longest side a document's image is decoded at, in points.
const DOCUMENT_SIDE: f32 = 1024.0;

/// A height no image that fills the pane reaches. In a column that scrolls, an
/// image whose height has no bound is laid out with no size at all.
const UNBOUNDED: f32 = 100_000.0;

/// The images on hand. Dropping a handle frees its pixels, so what has been
/// drawn is kept: there are as many as the machine has icons.
pub struct Pictures {
    cache: ImageCache,
    held: RefCell<HashMap<(PictureSource, u32), Image>>,
    /// The one preview on screen: another replaces it, so that browsing a
    /// folder of photographs does not keep them all.
    previewed: RefCell<Option<(PictureSource, Image)>>,
    /// The images of the text on screen, let go with it.
    documented: RefCell<HashMap<PictureSource, Image>>,
}

impl Pictures {
    /// An empty set. `post` redraws the window once an image is decoded.
    pub fn new(post: Post) -> Self {
        Self {
            cache: ImageCache::new(Arc::new(move || post(Vec::new()))),
            held: RefCell::default(),
            previewed: RefCell::default(),
            documented: RefCell::default(),
        }
    }

    fn image(&self, source: &PictureSource, points: f32) -> Image {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let key = (source.clone(), points.round() as u32);
        self.held
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| self.load(source, points))
            .clone()
    }

    fn load(&self, source: &PictureSource, points: f32) -> Image {
        fonts::supply_for(source);
        match source {
            PictureSource::File(path) => self.cache.file(path, points, SCALE),
            PictureSource::Bytes(bytes) => self.cache.load_scaled(Arc::clone(bytes), points, SCALE),
        }
    }

    /// `source` as large as fits a box `height` tall across the pane.
    pub fn preview(&self, source: &PictureSource, height: f32) -> El {
        let mut previewed = self.previewed.borrow_mut();
        // Comparing two `Arc`s of the same bytes does not read them.
        if previewed.as_ref().is_none_or(|(shown, _)| shown != source) {
            *previewed = Some((source.clone(), self.load(source, height * 1.5)));
        }
        let drawn = el().w_full().h(height);
        match previewed.as_ref() {
            Some((_, image)) => drawn.pixels_fit(image.pixels(), SurfaceFit::Fit),
            None => drawn,
        }
    }

    /// Lets go of the images `art` no longer has.
    pub fn keep_documented(&self, art: &DocumentArt) {
        self.documented.borrow_mut().retain(|source, _| {
            art.images
                .values()
                .chain(&art.screenshots)
                .any(|image| image.source == *source)
        });
    }

    /// An image of a text, as wide as the pane or, unless it may `fill` it, as
    /// wide as it is when that is less. `None` until it is decoded, and when it
    /// cannot be.
    pub fn document_image(&self, art: &ArtImage, fill: bool) -> Option<El> {
        let mut documented = self.documented.borrow_mut();
        let image = documented.entry(art.source.clone()).or_insert_with(|| {
            fonts::supply_for(&art.source);
            // Resized rather than scaled: only this reports the source's own
            // size after decoding it smaller.
            let side = [DOCUMENT_SIDE; 2];
            match &art.source {
                PictureSource::File(path) => {
                    self.cache.file_resized(path, side, SCALE, SurfaceFit::Fit)
                }
                PictureSource::Bytes(bytes) => {
                    self.cache
                        .load_resized(Arc::clone(bytes), side, SCALE, SurfaceFit::Fit)
                }
            }
        });
        let [width, height] = image.intrinsic_size()?;
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        let drawn = el()
            .aspect_fit(width / height)
            .pixels_fit(image.pixels(), SurfaceFit::Fit);
        Some(if fill || art.scalable {
            drawn.max_h(UNBOUNDED)
        } else {
            drawn.max_w(width).max_h(height)
        })
    }

    /// `source` in a square of `side`, in `ink` rather than its own colours
    /// when there is one.
    fn square(&self, source: &PictureSource, side: f32, ink: Option<Color>) -> El {
        let image = self.image(source, side);
        let drawn = el()
            .w(side)
            .h(side)
            .pixels_fit(image.pixels(), SurfaceFit::Fit);
        match ink {
            Some(ink) => drawn.pixels_tint(ink),
            None => drawn,
        }
    }

    /// The icon file `path` in a square of `side`, in `ink`.
    pub fn tinted(&self, path: &Path, side: f32, ink: Color) -> El {
        self.square(&PictureSource::File(path.to_path_buf()), side, Some(ink))
    }

    /// The icon slot of `entry`.
    pub fn icon(
        &self,
        picture: &RowPicture,
        title: &str,
        selected: bool,
        palette: &Palette,
        geometry: &Geometry,
    ) -> El {
        let side = f32::from(geometry.icon_size);
        let ink = if selected {
            palette.selection_text
        } else {
            palette.text
        };
        let slot = el().w(side).h(side).center();
        let letters = |letters: String| {
            text(letters)
                .font(crate::window::face(side * 0.5, 400.0).lh(side * 0.65))
                .color(color(ink))
                .max_lines(1)
        };
        match picture {
            RowPicture::Image(source) => self.square(source, side, None),
            RowPicture::Symbol(symbol) => self.symbol(symbol, side, ink, palette),
            RowPicture::Swatch(fill) => slot.radius(side * 0.25).fill(color(*fill)),
            RowPicture::Text(glyph) => slot.child(letters(glyph.clone())),
            RowPicture::Initial => {
                let first = title
                    .chars()
                    .next()
                    .map_or_else(String::new, |first| first.to_uppercase().to_string());
                slot.radius(side * 0.25)
                    .fill(Color {
                        a: 0.18,
                        ..color(palette.accent)
                    })
                    .child(letters(first))
            }
        }
    }

    fn symbol(&self, symbol: &Symbol, side: f32, ink: Rgb, palette: &Palette) -> El {
        let white = Rgb::new(255, 255, 255);
        let Some((top, bottom)) = symbol.tile else {
            let fill = color(symbol.fill.unwrap_or(ink));
            return el().w(side).h(side).center().child(self.square(
                &symbol.image,
                side * 0.8,
                Some(fill),
            ));
        };
        // The glyph is inset by 19% of the tile, as in the Iced launcher. A
        // badge takes the bottom-right corner, over the tile. Only the
        // badgeless tile has the glyph's shadow.
        let fill = color(symbol.fill.unwrap_or(white));
        let tile = col()
            .w(side)
            .h(side)
            .radius(side * 0.25)
            .gradient(color(top), color(bottom))
            .border(
                (side / 32.0).max(1.0),
                Color {
                    a: 0.12,
                    ..color(white)
                },
            );
        let Some(badge) = &symbol.badge else {
            // Both are out of flow, so the glyph, added last, paints over its
            // shadow.
            let inner = side * 0.62;
            let left = (side - inner) / 2.0;
            let (shadow, drop) = tile_shadow(side);
            return tile
                .child(
                    self.square(&symbol.image, inner, Some(shadow))
                        .absolute(left, left + drop),
                )
                .child(
                    self.square(&symbol.image, inner, Some(fill))
                        .absolute(left, left),
                );
        };
        let diameter = side * 0.4;
        let disc = el()
            .w(diameter)
            .h(diameter)
            .center()
            .radius(diameter / 2.0)
            .fill(color(palette.accent))
            // Set off from the tile as GNOME does, with a ring of the card's
            // colour.
            .border((side / 20.0).max(1.0), color(palette.card()))
            .child(self.square(badge, diameter * 0.75, Some(color(white))));
        // Rows, not layers: the glyph sits a little high, leaving the
        // bottom-right corner to the badge.
        tile.child(el().h(side * 0.08))
            .child(row().w_full().h(side * 0.5).center().child(self.square(
                &symbol.image,
                side * 0.5,
                Some(fill),
            )))
            .child(
                row()
                    .w_full()
                    .h(diameter)
                    .px(side * 0.03)
                    .child(el().grow(1.0))
                    .child(disc),
            )
    }
}

/// The colour of the shadow under a tile's glyph, and how far below the glyph
/// it sits, for a tile `side` wide: upstream's `applyBackdrop`.
fn tile_shadow(side: f32) -> (Color, f32) {
    (
        Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: f32::from(TILE_SHADOW_ALPHA) / 255.0,
        },
        side * TILE_SHADOW_OFFSET,
    )
}

#[cfg(test)]
mod tests {
    use compass_ui::design::{Appearance, palette};

    use super::*;

    fn symbol(badge: bool) -> Symbol {
        let glyph = PictureSource::File("/nonexistent/glyph.svg".into());
        Symbol {
            image: glyph.clone(),
            fill: Some(Rgb::new(250, 250, 250)),
            tile: Some((Rgb::new(10, 20, 30), Rgb::new(40, 50, 60))),
            badge: badge.then_some(glyph),
        }
    }

    fn pictures() -> Pictures {
        Pictures::new(Arc::new(|_| {}))
    }

    /// The left and top offsets an out-of-flow child was placed at.
    fn placed_at(child: &El) -> (f32, f32) {
        let inset = child.style.inset();
        assert!(!inset.left.is_auto() && !inset.top.is_auto());
        (inset.left.value(), inset.top.value())
    }

    #[test]
    fn a_tiles_glyph_has_a_translucent_black_shadow_a_little_below_it() {
        let (shadow, drop) = tile_shadow(40.0);
        assert_eq!((shadow.r, shadow.g, shadow.b), (0.0, 0.0, 0.0));
        assert!((shadow.a - f32::from(TILE_SHADOW_ALPHA) / 255.0).abs() < 1e-6);
        assert!(shadow.a > 0.0 && shadow.a < 1.0);
        assert!((drop - 40.0 * TILE_SHADOW_OFFSET).abs() < 1e-6);
    }

    #[test]
    fn a_badgeless_tile_draws_the_shadow_then_the_glyph_over_it() {
        let side = 40.0;
        let tile = pictures().symbol(
            &symbol(false),
            side,
            Rgb::new(255, 255, 255),
            &palette(Appearance::Dark),
        );
        assert_eq!(tile.children.len(), 2, "the shadow and the glyph");
        let (shadow, glyph) = (&tile.children[0], &tile.children[1]);

        let tint = |image: &El| image.vis.cold.pixels_tint.expect("the image is tinted");
        let shadow_tint = tint(shadow);
        assert_eq!(
            (shadow_tint.r, shadow_tint.g, shadow_tint.b),
            (0.0, 0.0, 0.0)
        );
        assert!((shadow_tint.a - f32::from(TILE_SHADOW_ALPHA) / 255.0).abs() < 1e-6);
        let glyph_tint = tint(glyph);
        assert!((glyph_tint.r - 250.0 / 255.0).abs() < 1e-6);
        assert!((glyph_tint.a - 1.0).abs() < 1e-6);

        let (shadow_left, shadow_top) = placed_at(shadow);
        let (glyph_left, glyph_top) = placed_at(glyph);
        assert!((glyph_left - side * 0.19).abs() < 1e-4, "inset by 19%");
        assert!((glyph_top - side * 0.19).abs() < 1e-4);
        assert!((shadow_left - glyph_left).abs() < 1e-6, "no sideways drift");
        assert!((shadow_top - glyph_top - side * TILE_SHADOW_OFFSET).abs() < 1e-4);
    }

    #[test]
    fn a_badged_tile_keeps_its_glyph_in_flow_without_a_shadow() {
        let tile = pictures().symbol(
            &symbol(true),
            40.0,
            Rgb::new(255, 255, 255),
            &palette(Appearance::Dark),
        );
        assert_eq!(tile.children.len(), 3, "spacer, glyph row and badge row");
    }

    /// Whether anything of `source`, as the launcher loads it, is drawn.
    fn inked(pictures: &Pictures, source: &PictureSource) -> bool {
        let image = pictures.image(source, 32.0);
        image.wait().expect("the SVG decodes");
        let (_, _, rgba) = image.pixels().to_rgba().expect("decoded pixels");
        rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0)
    }

    #[test]
    fn a_text_only_svg_icon_is_not_blank_plain_or_tinted() {
        const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><text x="2" y="24" font-size="24" fill="#000">Ab</text></svg>"##;
        let path = std::env::temp_dir().join(format!("compass-text-{}.svg", std::process::id()));
        std::fs::write(&path, SVG).expect("the icon is written");
        let pictures = pictures();

        // The tint is applied to the decoded image as it is painted, so what
        // `tinted` draws is the image it holds for the file.
        let _ = pictures.tinted(&path, 32.0, color(Rgb::new(255, 0, 0)));
        let tinted = inked(&pictures, &PictureSource::File(path.clone()));
        let plain = inked(&pictures, &PictureSource::Bytes(SVG.into()));
        std::fs::remove_file(&path).expect("the icon is removed");
        assert!(tinted, "the tinted icon is blank");
        assert!(plain, "the plain icon is blank");
    }

    /// The rightmost column drawn on when `text` is set in the `monospace`
    /// generic.
    fn monospace_end(pictures: &Pictures, text: &str) -> usize {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="32"><text x="2" y="22" font-family="monospace" font-size="12" fill="#000">{text}</text></svg>"##
        );
        let image = pictures.image(&PictureSource::Bytes(svg.into_bytes().into()), 64.0);
        image.wait().expect("the SVG decodes");
        let (width, _, rgba) = image.pixels().to_rgba().expect("decoded pixels");
        let width = width as usize;
        let drawn = rgba.as_chunks::<4>().0.iter().enumerate();
        drawn
            .filter(|(_, pixel)| pixel[3] != 0)
            .map(|(at, _)| at % width)
            .max()
            .expect("the text is drawn")
    }

    #[test]
    fn monospace_svg_text_is_monospaced() {
        let pictures = pictures();
        // The full stop ends both in the same place only if each letter before
        // it is as wide as the other.
        let narrow = monospace_end(&pictures, "iiiii.");
        let wide = monospace_end(&pictures, "WWWWW.");
        assert!(narrow.abs_diff(wide) <= 1, "{narrow} and {wide}");
    }
}
