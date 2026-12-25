//! What a list view draws beside its rows' words: each row's icon and the
//! section heading above it, chosen as the Iced views choose them.

use super::row_picture::RowPicture;
use super::{LauncherApp, Page, RootIcon};
use crate::icons::Glyph;
use crate::{apps_page, fonts_page, store_page};
use compass_core::image_url::ImageMask;

/// One row's icon and heading, in the order the view's rows come.
#[derive(Debug, Clone)]
pub struct RowArt {
    /// The icon slot.
    pub icon: RootIcon,
    /// The section heading above the row, when it starts a section.
    pub heading: Option<String>,
    /// What the row says at its right edge. Where there is something, the
    /// view's own description also says it, so `subtitle` stands in for that.
    pub accessory: Option<String>,
    /// The second line, for a row with an accessory.
    pub subtitle: Option<String>,
    /// How far the icon's corners are rounded off, as a share of its side.
    pub rounding: Option<f32>,
}

/// The corner rounding `Image.mask` asks for, in the shares
/// `applyCircleMask` and `applyRoundedRectMask` use.
fn rounding(mask: ImageMask) -> Option<f32> {
    match mask {
        ImageMask::None => None,
        ImageMask::Circle => Some(0.5),
        ImageMask::RoundedRectangle => Some(0.25),
    }
}

impl RowArt {
    fn new(icon: RootIcon) -> Self {
        Self {
            icon,
            heading: None,
            accessory: None,
            subtitle: None,
            rounding: None,
        }
    }

    fn glyph(glyph: Option<Glyph>) -> Self {
        Self::new(glyph.map_or(RootIcon::Initial, RootIcon::Glyph))
    }
}

/// One run of a grid view's tiles, under its title.
#[derive(Debug, Clone)]
pub struct TileSection {
    /// The heading above the tiles.
    pub title: Option<String>,
    /// How many tiles make a row.
    pub columns: usize,
    /// The tiles, in order.
    pub tiles: Vec<Tile>,
}

/// One tile of a grid view: its art over its title.
#[derive(Debug, Clone)]
pub struct Tile {
    /// Where it comes in the view's selection order.
    pub position: usize,
    /// The name under it.
    pub title: String,
    /// What the tile draws.
    pub picture: RowPicture,
    /// The font family a text picture is drawn in, when it has its own.
    pub family: Option<&'static str>,
    /// As [`RowArt::rounding`].
    pub rounding: Option<f32>,
}

impl LauncherApp {
    /// The tiles of a view that is a grid: an extension's, or Browse Fonts.
    pub(super) fn view_grid(&self) -> Option<Vec<TileSection>> {
        match &self.page {
            Page::Fonts(page) if page.status == fonts_page::Status::Ready => {
                let (title, families) = page.shown();
                let tiles: Vec<Tile> = families
                    .iter()
                    .enumerate()
                    .map(|(position, family)| {
                        let preview = compass_core::font_browser::preview(family);
                        Tile {
                            position,
                            title: family.name.clone(),
                            family: (!preview.family.is_empty())
                                .then(|| fonts_page::static_family(&family.family)),
                            picture: RowPicture::Text(preview.glyph),
                            rounding: None,
                        }
                    })
                    .collect();
                (!tiles.is_empty()).then(|| {
                    vec![TileSection {
                        title: Some(title.to_owned()),
                        columns: compass_core::font_browser::COLUMNS,
                        tiles,
                    }]
                })
            }
            Page::Extension(page) if page.alert.is_none() => {
                let Some(compass_extension_api::View::Grid(_)) = &page.view else {
                    return None;
                };
                let sections = page.list().map_or(&[][..], |list| &list.sections[..]);
                let grid: Vec<TileSection> = page
                    .grid_groups()
                    .into_iter()
                    .map(|(section, positions)| TileSection {
                        title: sections.get(section).and_then(|s| s.title.clone()),
                        columns: page.section_columns(section),
                        tiles: positions
                            .into_iter()
                            .filter_map(|position| {
                                let &(s, i) = page.shown.get(position)?;
                                let item = sections.get(s)?.items.get(i)?;
                                let icon = page
                                    .icon(s, i)
                                    .cloned()
                                    .map_or(RootIcon::Initial, RootIcon::Extension);
                                Some(Tile {
                                    position,
                                    title: item.title.clone(),
                                    picture: self.row_picture(&icon),
                                    rounding: rounding(page.mask(s, i)),
                                    family: None,
                                })
                            })
                            .collect(),
                    })
                    .collect();
                (!grid.is_empty()).then_some(grid)
            }
            _ => None,
        }
    }

    /// The art of the `count` rows of the view on screen. A view with no
    /// icons of its own gets initials.
    pub(super) fn view_art(&self, count: usize) -> Vec<RowArt> {
        let mut art = self.page_art();
        art.resize_with(count, || RowArt::new(RootIcon::Initial));
        art
    }

    fn page_art(&self) -> Vec<RowArt> {
        match &self.page {
            Page::Windows(page) => page
                .shown
                .iter()
                .filter_map(|&index| page.all.get(index))
                .map(|window| {
                    RowArt::glyph(self.icons.then(|| {
                        self.window_app(window)
                            .and_then(|item| self.row_art(item))
                            .cloned()
                            .map_or_else(|| Glyph::builtin("app-window"), Glyph::Art)
                    }))
                })
                .collect(),
            Page::Clipboard(page) => page
                .rows
                .iter()
                .map(|entry| {
                    RowArt::glyph(self.icons.then(|| {
                        super::icons::clipboard_url(entry)
                            .and_then(|url| self.url_glyphs.get(&url.to_url())?.clone())
                            .unwrap_or_else(|| crate::icons::clipboard_glyph(entry.kind))
                    }))
                })
                .collect(),
            Page::Files(page) => {
                let mut art: Vec<RowArt> = page
                    .rows
                    .iter()
                    .map(|file| {
                        RowArt::glyph(
                            self.icons
                                .then(|| self.file_glyphs.cached(&file.path))
                                .flatten()
                                .cloned(),
                        )
                    })
                    .collect();
                if let Some(first) = art.first_mut() {
                    first.heading = Some(page.heading.clone());
                }
                art
            }
            Page::Emoji(page) => {
                let glyphs = compass_core::glyph::glyphs();
                page.shown
                    .iter()
                    .enumerate()
                    .filter_map(|(position, &index)| Some((position, glyphs.get(index)?)))
                    .map(|(position, glyph)| RowArt {
                        icon: RootIcon::Glyph(Glyph::Text(page.display(glyph).to_string())),
                        heading: page.heading_at(position).map(str::to_owned),
                        ..RowArt::new(RootIcon::Initial)
                    })
                    .collect()
            }
            Page::Extension(page) => {
                let Some(compass_extension_api::View::List(list)) = &page.view else {
                    return Vec::new();
                };
                let mut last_section = None;
                page.shown
                    .iter()
                    .map(|&(section, item)| {
                        let heading = (last_section != Some(section))
                            .then(|| list.sections.get(section)?.title.clone())
                            .flatten()
                            .filter(|title| !title.is_empty());
                        last_section = Some(section);
                        RowArt {
                            icon: page
                                .icon(section, item)
                                .cloned()
                                .map_or(RootIcon::Initial, RootIcon::Extension),
                            heading,
                            rounding: rounding(page.mask(section, item)),
                            ..RowArt::new(RootIcon::Initial)
                        }
                    })
                    .collect()
            }
            Page::Fallbacks(page) => page
                .rows
                .iter()
                .enumerate()
                .filter_map(|(position, row)| Some((position, page.candidates.get(row.candidate)?)))
                .map(|(position, candidate)| RowArt {
                    icon: compass_core::commands::fallback(&candidate.id)
                        .and_then(|command| self.command_glyph(command))
                        .map_or(RootIcon::Initial, RootIcon::Glyph),
                    heading: page.heading_at(position).map(str::to_owned),
                    ..RowArt::new(RootIcon::Initial)
                })
                .collect(),
            Page::Apps(page) => self.apps_art(page),
            Page::Dmenu(page) => {
                let mut art: Vec<RowArt> = page
                    .shown
                    .iter()
                    .map(|_| RowArt::new(RootIcon::Initial))
                    .collect();
                if let Some(first) = art.first_mut() {
                    first.heading = page.heading();
                }
                art
            }
            Page::Store(page) => self.store_art(page),
            Page::Icons(page) => {
                let names = compass_core::builtin_icon::names();
                page.shown
                    .iter()
                    .filter_map(|&index| names.get(index))
                    .map(|name| RowArt::glyph(Some(Glyph::builtin(*name))))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn apps_art(&self, page: &apps_page::AppsPage) -> Vec<RowArt> {
        let mut art: Vec<RowArt> = page
            .shown
            .iter()
            .filter_map(|&index| page.rows.get(index))
            .map(|row| {
                let mut art = RowArt::glyph(
                    row.item
                        .as_ref()
                        .and_then(|item| self.row_art(item))
                        .cloned()
                        .map(Glyph::Art),
                );
                art.accessory = if row.is_default {
                    Some("✓ Default".to_owned())
                } else {
                    apps_page::accessory(row)
                };
                art.subtitle = self
                    .subtitles
                    .then(|| row.app.description.clone())
                    .filter(|description| !description.is_empty());
                art
            })
            .collect();
        if let Some(first) = art.first_mut() {
            first.heading = Some(page.heading());
        }
        art
    }

    fn store_art(&self, page: &store_page::StorePage) -> Vec<RowArt> {
        let dark = self.store_prefers_dark();
        let mut art: Vec<RowArt> = page
            .rows
            .iter()
            .map(|entry| {
                let icon = store_page::icon_url(entry, dark)
                    .and_then(|url| page.images.art.get(url))
                    .cloned()
                    .map_or(RootIcon::Initial, RootIcon::Extension);
                let mut art = RowArt::new(icon);
                art.accessory = Some(store_page::accessory(entry)).filter(|said| !said.is_empty());
                art.subtitle =
                    Some(entry.description.clone()).filter(|description| !description.is_empty());
                art
            })
            .collect();
        if let Some(first) = art.first_mut() {
            first.heading = Some(page.heading.clone());
        }
        art
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_emoji_row_has_its_glyph_and_each_category_one_heading() {
        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        app.page = Page::Emoji(crate::emoji_page::EmojiPage::new());
        let count = match &app.page {
            Page::Emoji(page) => page.shown.len(),
            _ => unreachable!(),
        };
        let art = app.view_art(count);
        assert_eq!(art.len(), count);
        assert!(matches!(art[0].icon, RootIcon::Glyph(Glyph::Text(_))));
        assert!(art[0].heading.is_some());
        assert!(art[1].heading.is_none());
    }

    #[test]
    fn a_mask_rounds_the_icon_as_much_as_it_clips_it() {
        assert_eq!(rounding(ImageMask::None), None);
        assert_eq!(rounding(ImageMask::Circle), Some(0.5));
        assert_eq!(rounding(ImageMask::RoundedRectangle), Some(0.25));
    }

    #[test]
    fn a_store_row_says_what_it_is_at_its_right_edge() {
        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        let mut page = store_page::StorePage::new(crate::backend::Store::Raycast);
        page.rows = vec![crate::backend::StoreRow {
            title: "One".into(),
            description: "Does one thing".into(),
            installed: true,
            ..Default::default()
        }];
        app.page = Page::Store(page);
        let art = app.view_art(1);
        assert_eq!(art[0].subtitle.as_deref(), Some("Does one thing"));
        assert_eq!(
            art[0].accessory.as_deref(),
            Some(store_page::accessory(match &app.page {
                Page::Store(page) => &page.rows[0],
                _ => unreachable!(),
            }))
            .as_deref()
        );
    }

    #[test]
    fn browse_fonts_is_a_grid_of_each_family_in_itself() {
        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        let mut page = fonts_page::FontsPage {
            status: fonts_page::Status::Ready,
            ..Default::default()
        };
        page.apply(Ok(crate::backend::FontList {
            fonts: vec![crate::backend::FontListEntry {
                name: "Example Sans".into(),
                family: "Example Sans".into(),
                ..Default::default()
            }],
            categories: Vec::new(),
        }));
        app.page = Page::Fonts(page);
        let grid = app.view_grid().expect("a grid");
        assert_eq!(grid[0].columns, compass_core::font_browser::COLUMNS);
        assert_eq!(grid[0].tiles[0].title, "Example Sans");
        assert!(matches!(grid[0].tiles[0].picture, RowPicture::Text(_)));
    }
}
