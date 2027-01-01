//! What the root list shows, apart from any toolkit (ADR-0025), so that the
//! front ends draw the same rows.

use super::icons::shortcut_url;
use super::{Fallback, LauncherApp, Page, RootRow};
use crate::Message;
use crate::extension_page::RowIcon;
use crate::icons::Glyph;
use crate::watch_link::WatchLink;
use iced::futures::stream::{BoxStream, StreamExt, unfold};

/// The icon slot of a row.
#[derive(Debug, Clone)]
pub enum RootIcon {
    /// The first letter of the title: there is no art, or icons are off.
    Initial,
    /// A glyph or a themed file.
    Glyph(Glyph),
    /// A Rhai script's manifest icon.
    Extension(RowIcon),
}

/// One row of the root list.
#[derive(Debug, Clone)]
pub struct RootListRow {
    /// Its index in the list, for [`crate::Message::ResultClicked`].
    pub position: usize,
    /// The section heading above it, when it starts a section.
    pub heading: Option<String>,
    /// The icon slot.
    pub icon: RootIcon,
    /// The first line.
    pub title: String,
    /// The second line, when the preset shows one.
    pub subtitle: Option<String>,
    /// Muted text at the right edge.
    pub accessory: Option<String>,
    /// Whether Enter acts on it.
    pub selected: bool,
}

/// The root page's status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootFooter {
    /// The clock, when `compass.json` asks for one.
    pub title: Option<String>,
    /// What Enter does to the selected row.
    pub primary: Option<&'static str>,
}

/// What the card shows under the search field on the root page.
#[derive(Debug, Clone)]
pub enum RootBody {
    /// A line of explanation where the list would be.
    Notice(String),
    /// The list.
    Rows(Vec<RootListRow>),
}

impl LauncherApp {
    /// The root page, or `None` when the card shows anything else: another
    /// view, or a question waiting for an answer.
    #[must_use]
    pub fn root_body(&self) -> Option<RootBody> {
        if self.question().is_some() || !matches!(self.page, Page::Root) {
            return None;
        }
        Some(if let Some(error) = &self.error {
            RootBody::Notice(error.clone())
        } else if self.results.is_empty() {
            RootBody::Notice(if self.query.is_empty() {
                "Type to search".to_owned()
            } else {
                "No results".to_owned()
            })
        } else {
            RootBody::Rows(
                (0..self.results.len())
                    .filter_map(|position| self.root_list_row(position))
                    .collect(),
            )
        })
    }

    /// Whether the card carries the root page's status bar.
    pub(super) fn shows_root_footer(&self) -> bool {
        matches!(self.page, Page::Root) && self.confirm.is_none() && self.power_confirm.is_none()
    }

    /// The root page's status bar, when the card carries one.
    #[must_use]
    pub fn root_footer(&self) -> Option<RootFooter> {
        if let Some(footer) = self.dmenu_footer() {
            return Some(footer);
        }
        self.shows_root_footer().then(|| RootFooter {
            title: self.clock_text.clone(),
            primary: self.root_primary_action(),
        })
    }

    /// Whether a [`Message::ClockTick`] each second would show on screen.
    #[must_use]
    pub fn wants_clock(&self) -> bool {
        self.clock.is_some() && matches!(self.page, Page::Root)
    }

    /// The host's live settings (appearance, text size, interface and
    /// `compass.json`) as the messages they become, for a front end that runs
    /// no Iced subscriptions. Each can be taken once.
    #[must_use]
    pub fn live_updates(&self) -> Vec<BoxStream<'static, Message>> {
        [
            feed(
                self.view.appearance_link.as_ref(),
                Message::AppearanceChanged,
            ),
            feed(
                self.view.typography_link.as_ref(),
                Message::TypographyChanged,
            ),
            feed(self.view.interface_link.as_ref(), Message::InterfaceChanged),
            feed(self.config_link.as_ref(), Message::ConfigReloaded),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The text in the search field.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The row at `position`, or `None` when what it names is gone.
    fn root_list_row(&self, position: usize) -> Option<RootListRow> {
        let row = *self.results.get(position)?;
        let selected = position == self.selected;
        let glyph = |glyph: Option<Glyph>| glyph.map_or(RootIcon::Initial, RootIcon::Glyph);
        let subtitle = |text: &str| self.subtitles.then(|| text.to_owned());
        let mut heading = self.root_heading_at(position).map(str::to_owned);
        let mut accessory = None;
        let (icon, title, subtitle) = match row {
            RootRow::App(index) => {
                let item = self.app_index.items().get(index)?;
                (
                    glyph(self.row_art(item).cloned().map(Glyph::Art)),
                    item.name().to_owned(),
                    self.subtitles
                        .then(|| item.comment().map(str::to_owned))
                        .flatten(),
                )
            }
            RootRow::Command(command) => (
                glyph(self.command_glyph(command)),
                self.agent_command_title(command)
                    .unwrap_or_else(|| command.title.to_owned()),
                subtitle(command.subtitle),
            ),
            RootRow::Update => {
                let offer = self.update.as_ref()?;
                accessory = Some(super::release_check::ACCESSORY.to_owned());
                (
                    glyph(
                        self.icons
                            .then(|| crate::icons::update_glyph(self.palette().accent)),
                    ),
                    super::release_check::title(offer),
                    Some(super::release_check::subtitle(offer)),
                )
            }
            RootRow::Calculator => {
                let answer = self.calculator.as_ref()?;
                (
                    RootIcon::Glyph(Glyph::Text("=".to_owned())),
                    answer.answer.clone(),
                    Some(answer.question.clone()),
                )
            }
            RootRow::Extension(index) => {
                let command = self.app_index.extensions().get(index)?;
                (
                    glyph(self.url_glyph(self.extension_url(command).as_ref())),
                    command.title.clone(),
                    subtitle(
                        self.extension_subtitles
                            .get(&command.id)
                            .unwrap_or(&command.extension_title),
                    ),
                )
            }
            RootRow::Script(index) => {
                let script = self.app_index.scripts().get(index)?;
                (
                    glyph(self.url_glyph(self.script_icons.get(&script.id))),
                    script.title.clone(),
                    subtitle(&script.subtitle),
                )
            }
            RootRow::RhaiScript(index) => {
                let script = self.app_index.rhai_scripts().get(index)?;
                (
                    self.rhai_icons
                        .get(&script.id)
                        .cloned()
                        .map_or(RootIcon::Initial, RootIcon::Extension),
                    script.title.clone(),
                    subtitle(script.subtitle()),
                )
            }
            RootRow::Fallback(fallback) => {
                let title = self.fallback_title(fallback)?;
                if position == 0
                    || !matches!(self.results.get(position - 1), Some(RootRow::Fallback(_)))
                {
                    heading = Some(compass_core::root_items::fallback_heading(&self.query));
                }
                let (icon, kind) = match fallback {
                    Fallback::Command(command) => {
                        (glyph(self.command_glyph(command)), command.subtitle)
                    }
                    Fallback::Extension(_) => (RootIcon::Initial, "Command"),
                    Fallback::Shortcut(_) => (RootIcon::Initial, "Shortcut"),
                };
                (icon, title, subtitle(kind))
            }
            RootRow::Shortcut(index) => {
                let shortcut = self.app_index.shortcuts().get(index)?;
                (
                    glyph(self.url_glyph(Some(&shortcut_url(&shortcut.icon)))),
                    crate::shortcuts_page::display_name(shortcut).to_owned(),
                    subtitle("Shortcut"),
                )
            }
            RootRow::SearchProvider(group_index, hit_index) => {
                let (group, hit) = self.search_provider_hit(group_index, hit_index)?;
                let starts_group = position == 0
                    || !matches!(
                        self.results.get(position - 1),
                        Some(RootRow::SearchProvider(previous, _)) if *previous == group_index
                    );
                if starts_group {
                    heading = Some(self.provider_display_name(group));
                }
                (
                    glyph(
                        self.search_provider_art(group, hit)
                            .cloned()
                            .map(Glyph::Art),
                    ),
                    hit.name.clone(),
                    self.subtitles.then(|| hit.description.clone()).flatten(),
                )
            }
        };
        Some(RootListRow {
            position,
            heading,
            icon,
            title,
            subtitle,
            accessory,
            selected,
        })
    }
}

impl LauncherApp {
    /// The colours the card is drawn in, following the theme and the desktop.
    #[must_use]
    pub fn card_palette(&self) -> crate::design::Palette {
        self.palette()
    }

    /// How opaque the card's fill is: less than 1 when it is tinted, which is
    /// when a front end asks for blur behind it.
    #[must_use]
    pub const fn card_alpha(&self) -> f32 {
        if self.tint {
            crate::design::TINT_ALPHA
        } else {
            1.0
        }
    }

    /// The card's sizes, at the desktop's text scale.
    #[must_use]
    pub fn card_geometry(&self) -> crate::design::Geometry {
        self.geometry.scaled_text(self.font_scale)
    }

    /// The search field's placeholder on the root page.
    #[must_use]
    pub fn root_placeholder(&self) -> &str {
        self.search_field().0
    }
}

/// What `link` delivers, each as `message` of it.
fn feed<T: Send + 'static>(
    link: Option<&WatchLink<T>>,
    message: fn(T) -> Message,
) -> Option<BoxStream<'static, Message>> {
    let updates = link?.take_updates()?;
    Some(
        unfold(updates, move |mut updates| async move {
            let next = updates.recv().await?;
            Some((message(next), updates))
        })
        .boxed(),
    )
}
