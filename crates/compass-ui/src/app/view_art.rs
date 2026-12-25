//! What a list view draws beside its rows' words: each row's icon and the
//! section heading above it, chosen as the Iced views choose them.

use super::{LauncherApp, Page, RootIcon};
use crate::icons::Glyph;

/// One row's icon and heading, in the order the view's rows come.
#[derive(Debug, Clone)]
pub struct RowArt {
    /// The icon slot.
    pub icon: RootIcon,
    /// The section heading above the row, when it starts a section.
    pub heading: Option<String>,
}

impl RowArt {
    fn new(icon: RootIcon) -> Self {
        Self {
            icon,
            heading: None,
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
                })
                .collect(),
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_emoji_row_has_its_glyph_and_each_category_one_heading() {
        let mut app = LauncherApp::with_index(compass_core::AppIndex::builder().build());
        app.page = Page::Emoji(Box::new(crate::emoji_page::EmojiPage::new()));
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
}
