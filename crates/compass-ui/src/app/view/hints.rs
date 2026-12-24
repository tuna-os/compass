//! The first-run hint row under the root's results.

use super::super::hints::Hint;
use super::{Alignment, LauncherApp, Message, Padding, Theme, row, text};
use crate::adwaita;

/// Room the root's hint row takes out of the result list.
const HINT_HEIGHT: f32 = 30.0;

/// Whether the root's footer is showing, and the hint to put under its rows.
pub(super) fn root_state(app: &LauncherApp) -> (bool, Option<Hint>) {
    let root_footer = matches!(app.page, super::super::Page::Root)
        && app.confirm.is_none()
        && app.power_confirm.is_none();
    let hint = if root_footer && app.query.is_empty() {
        app.next_hint()
    } else {
        None
    };
    (root_footer, hint)
}

/// Height reserved for `hint`, so the result list does not jump when it appears.
#[must_use]
pub(super) fn room(hint: bool) -> f32 {
    if hint { HINT_HEIGHT } else { 0.0 }
}

/// Add the dismissible hint under the root's rows.
pub(super) fn with_hint<'a>(
    app: &'a LauncherApp,
    mut card_content: iced::widget::Column<'a, Message>,
    hint: Option<Hint>,
) -> iced::widget::Column<'a, Message> {
    if let Some(hint) = hint {
        let palette = app.palette();
        card_content = card_content.push(
            row![
                text(hint.text())
                    .font(app.font())
                    .size(12)
                    .color(palette.muted.to_iced()),
                iced::widget::button(text("Dismiss").font(app.font()).size(12))
                    .on_press(Message::HintDismissed)
                    .style(move |_: &Theme, status| adwaita::flat_button(palette, status)),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .padding(Padding::new(4.0).left(10).right(10))
            .into(),
        );
    }
    card_content
}
