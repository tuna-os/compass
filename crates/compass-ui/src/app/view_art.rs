//! What a list view draws beside its rows' words: each row's icon and the
//! section heading above it, chosen as the Iced views choose them.

use super::{LauncherApp, Page, RootIcon};
use crate::icons::Glyph;
use crate::{apps_page, store_page};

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
}

impl RowArt {
    fn new(icon: RootIcon) -> Self {
        Self {
            icon,
            heading: None,
            accessory: None,
            subtitle: None,
        }
    }

    fn glyph(glyph: Option<Glyph>) -> Self {
        Self::new(glyph.map_or(RootIcon::Initial, RootIcon::Glyph))
    }
}

impl LauncherApp {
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
}
