//! Drawing the AI page: the prompt pill, provider picker, consent notice,
//! context chip, turns, answer card and saved conversations.

use iced::widget::{button, text_input};

use super::{Element, LauncherApp, Length, Message, column, container, row, scrollable, text};
use crate::ai_page::{AI_PROMPT, AiMessage, AiPage};
use crate::design::Palette;

impl LauncherApp {
    pub(super) fn ai_body<'a>(&'a self, page: &'a AiPage) -> Element<'a, Message> {
        let palette = self.palette();
        let font = self.font();

        let pill = button(text("AI").font(font).size(13))
            .on_press(Message::Ai(AiMessage::Leave))
            .padding([4, 10])
            .style(move |_: &iced::Theme, _: iced::widget::button::Status| {
                iced::widget::button::Style {
                    background: Some(palette.accent.to_iced().into()),
                    border: iced::Border {
                        radius: 12.0.into(),
                        ..iced::Border::default()
                    },
                    text_color: palette.surface.to_iced(),
                    ..iced::widget::button::Style::default()
                }
            });

        let prompt = text_input("Ask Compass to do something…", &page.prompt)
            .id(AI_PROMPT)
            .on_input(|value| Message::Ai(AiMessage::PromptChanged(value)))
            .on_submit(Message::Ai(AiMessage::Submit))
            .font(font)
            .padding(10)
            .width(Length::Fill);

        let send = if page.busy {
            button(text("Cancel").font(font).size(13))
                .on_press(Message::Ai(AiMessage::CancelTurn))
                .padding([8, 14])
        } else {
            button(text("Send").font(font).size(13))
                .on_press(Message::Ai(AiMessage::Submit))
                .padding([8, 14])
        };

        let input = container(
            row![pill, prompt, send]
                .spacing(10)
                .align_y(iced::Alignment::Center),
        )
        .padding(10)
        .width(Length::Fill)
        .style(move |_: &iced::Theme| iced::widget::container::Style {
            background: Some(palette.surface.to_iced().into()),
            border: iced::Border {
                radius: 14.0.into(),
                ..iced::Border::default()
            },
            ..iced::widget::container::Style::default()
        });

        let mut chips = row![
            chip(
                "Clipboard",
                palette,
                font,
                Message::Ai(AiMessage::UseClipboard)
            ),
            chip("Files", palette, font, Message::Ai(AiMessage::UseFile)),
        ]
        .spacing(8);
        if page.context.is_some() {
            chips = chips.push(chip(
                "Clear context",
                palette,
                font,
                Message::Ai(AiMessage::ClearContext),
            ));
        }

        let mut body = column![input, chips].spacing(10).width(Length::Fill);

        body = body.push(agent_row(page, &*self.host_programs, palette, font));
        if !page.consented {
            body = body.push(consent_notice(palette, font));
        }

        if let Some(label) = page.context_label() {
            body = body.push(
                container(text(format!("Context: {label}")).font(font).size(12))
                    .padding([4, 8])
                    .style(move |_: &iced::Theme| iced::widget::container::Style {
                        border: iced::Border {
                            color: palette.accent.to_iced(),
                            width: 1.0,
                            radius: 10.0.into(),
                        },
                        ..iced::widget::container::Style::default()
                    }),
            );
        }

        for turn in &page.turns {
            let bubble = container(text(&turn.text).font(font).size(14))
                .padding([8, 12])
                .max_width(520)
                .style(move |_: &iced::Theme| iced::widget::container::Style {
                    background: Some(palette.surface.to_iced().into()),
                    border: iced::Border {
                        radius: 12.0.into(),
                        ..iced::Border::default()
                    },
                    ..iced::widget::container::Style::default()
                });
            body = body.push(bubble);
        }

        if let Some(suggestion) = &page.suggestion {
            body = body.push(result_card(page, suggestion, palette, font));
        }

        if let Some(status) = &page.status {
            body = body.push(
                text(status)
                    .font(font)
                    .size(12)
                    .color(palette.muted.to_iced()),
            );
        }

        body = body.push(thread_browser(page, palette, font));

        scrollable(body.padding(12)).height(Length::Fill).into()
    }
}

fn agent_row<'a>(
    page: &'a AiPage,
    host: &dyn compass_platform::HostPrograms,
    palette: Palette,
    font: iced::Font,
) -> Element<'a, Message> {
    let mut agents = row![
        text("Agent")
            .font(font)
            .size(12)
            .color(palette.muted.to_iced())
    ]
    .spacing(6)
    .align_y(iced::Alignment::Center);
    for provider in &page.providers {
        let label = if provider.is_available(host) {
            provider.name().to_owned()
        } else {
            format!("{} (unavailable)", provider.name())
        };
        agents = agents.push(soft_button(
            label,
            Message::Ai(AiMessage::SelectProvider(provider.clone())),
            *provider == page.provider,
            palette,
            font,
        ));
    }
    agents.into()
}

fn consent_notice(palette: Palette, font: iced::Font) -> Element<'static, Message> {
    container(
        column![
            text("The agent runs with its own permissions and may run commands on its own.")
                .font(font)
                .size(12),
            text("Selected file names and clipboard text are sent to the agent and its model provider.")
                .font(font)
                .size(12),
            soft_button(
                "Continue".to_owned(),
                Message::Ai(AiMessage::Consent),
                true,
                palette,
                font,
            ),
        ]
        .spacing(6),
    )
    .padding(10)
    .style(move |_: &iced::Theme| iced::widget::container::Style {
        border: iced::Border {
            color: palette.accent.to_iced(),
            width: 1.0,
            radius: 10.0.into(),
        },
        ..iced::widget::container::Style::default()
    })
    .into()
}

fn thread_browser<'a>(
    page: &'a AiPage,
    palette: Palette,
    font: iced::Font,
) -> Element<'a, Message> {
    let mut browser = column![
        text("Conversations")
            .font(font)
            .size(12)
            .color(palette.muted.to_iced())
    ]
    .spacing(6);
    if page.threads.is_empty() {
        browser = browser.push(
            text("No saved conversations yet.")
                .font(font)
                .size(12)
                .color(palette.muted.to_iced()),
        );
    }
    for thread in &page.threads {
        let active = thread.id == page.thread.id;
        let label = if active {
            format!("{} (active)", thread.title)
        } else {
            thread.title.clone()
        };
        browser = browser.push(
            row![
                soft_button(
                    label,
                    Message::Ai(AiMessage::OpenThread(thread.clone())),
                    active,
                    palette,
                    font,
                ),
                soft_button(
                    "Delete".to_owned(),
                    Message::Ai(AiMessage::DeleteThread(thread.id.clone())),
                    false,
                    palette,
                    font,
                ),
            ]
            .spacing(6),
        );
    }
    browser.into()
}

fn soft_button<'a>(
    label: String,
    message: Message,
    selected: bool,
    palette: Palette,
    font: iced::Font,
) -> Element<'a, Message> {
    let border = if selected {
        palette.accent.to_iced()
    } else {
        palette.muted.to_iced()
    };
    button(text(label).font(font).size(12))
        .on_press(message)
        .padding([6, 10])
        .style(move |_: &iced::Theme, _: iced::widget::button::Status| {
            iced::widget::button::Style {
                background: Some(palette.surface.to_iced().into()),
                border: iced::Border {
                    color: border,
                    width: 1.0,
                    radius: 12.0.into(),
                },
                text_color: palette.text.to_iced(),
                ..iced::widget::button::Style::default()
            }
        })
        .into()
}

fn chip(
    label: &'static str,
    palette: Palette,
    font: iced::Font,
    message: Message,
) -> Element<'static, Message> {
    button(text(label).font(font).size(12))
        .on_press(message)
        .padding([6, 10])
        .style(move |_: &iced::Theme, _: iced::widget::button::Status| {
            iced::widget::button::Style {
                background: Some(palette.surface.to_iced().into()),
                border: iced::Border {
                    color: palette.muted.to_iced(),
                    width: 1.0,
                    radius: 12.0.into(),
                },
                text_color: palette.text.to_iced(),
                ..iced::widget::button::Style::default()
            }
        })
        .into()
}

fn result_card<'a>(
    page: &'a AiPage,
    suggestion: &'a compass_acp::Suggestion,
    palette: Palette,
    font: iced::Font,
) -> Element<'a, Message> {
    let badge = container(text("Suggested by AI").font(font).size(11))
        .padding([2, 6])
        .style(move |_: &iced::Theme| iced::widget::container::Style {
            background: Some(palette.accent.to_iced().into()),
            border: iced::Border {
                radius: 8.0.into(),
                ..iced::Border::default()
            },
            text_color: Some(palette.surface.to_iced()),
            ..iced::widget::container::Style::default()
        });

    let mut card = column![
        badge,
        text(&suggestion.title).font(font).size(15),
        text(&suggestion.detail).font(font).size(13),
    ]
    .spacing(6);
    for line in &suggestion.provenance {
        card = card.push(
            text(line)
                .font(font)
                .size(11)
                .color(palette.muted.to_iced()),
        );
    }

    let kind = &suggestion.kind;
    if let Some(pending) = &page.pending {
        card = card.push(text(AiPage::confirm_question(pending)).font(font).size(13));
        card = card.push(
            row![
                button(text("Confirm").font(font).size(13))
                    .on_press(Message::Ai(AiMessage::Confirm))
                    .padding([8, 14]),
                button(text("Cancel").font(font).size(13))
                    .on_press(Message::Ai(AiMessage::CancelConfirm))
                    .padding([8, 14]),
            ]
            .spacing(8),
        );
    } else {
        card = card.push(
            button(text(AiPage::action_label(kind)).font(font).size(13))
                .on_press(Message::Ai(AiMessage::AskConfirm(kind.clone())))
                .padding([8, 14]),
        );
    }

    container(card)
        .padding(14)
        .width(Length::Fill)
        .style(move |_: &iced::Theme| iced::widget::container::Style {
            background: Some(palette.surface.to_iced().into()),
            border: iced::Border {
                color: palette.muted.to_iced(),
                width: 1.0,
                radius: 12.0.into(),
            },
            ..iced::widget::container::Style::default()
        })
        .into()
}
