//! Syntax colours for a code block, for a front end that does not draw it
//! with Iced's Markdown widget (ADR-0025).
//!
//! The highlighter and theme are the widget's own, so the colours are the
//! Iced launcher's. One difference: the state is carried from each line to
//! the next here, so a comment or a string over several lines is coloured as
//! one; the widget starts each line afresh.

use iced::highlighter::{Settings, Stream, Theme};

use crate::design::Rgb;

/// What Iced's Markdown widget fills a code block with (`container::dark`),
/// in light and dark palettes alike. The theme's colours are made for it.
pub const FILL: Rgb = Rgb::new(0x11, 0x11, 0x11);
/// The text on [`FILL`] that the theme gives no colour.
pub const TEXT: Rgb = Rgb::new(0xff, 0xff, 0xff);

/// A stretch of a line in one colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Its text.
    pub text: String,
    /// The theme's colour for it; [`TEXT`] when it has none.
    pub color: Option<Rgb>,
}

/// Each of a code block's `lines` cut into runs, in `language` as its fence
/// names it. No run of a language the highlighter does not know has a colour.
#[must_use]
pub fn highlight(lines: &[&str], language: &str) -> Vec<Vec<Run>> {
    let mut stream = Stream::new(&Settings {
        theme: Theme::Base16Ocean,
        token: language.split(',').next().unwrap_or_default().to_owned(),
    });
    lines
        .iter()
        .map(|line| {
            let mut runs: Vec<Run> = Vec::new();
            for (range, highlight) in stream.highlight_line(line) {
                let color = highlight.color().map(|color| {
                    let [r, g, b, _] = color.into_rgba8();
                    Rgb::new(r, g, b)
                });
                let text = &line[range];
                match runs.last_mut() {
                    Some(last) if last.color == color => last.text.push_str(text),
                    _ => runs.push(Run {
                        text: text.to_owned(),
                        color,
                    }),
                }
            }
            stream.commit();
            runs
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(lines: &[Vec<Run>]) -> std::collections::BTreeSet<[u8; 3]> {
        lines
            .iter()
            .flatten()
            .filter_map(|run| run.color.map(|c| [c.r, c.g, c.b]))
            .collect()
    }

    #[test]
    fn a_rust_block_gets_more_than_two_colours_and_an_unknown_language_none() {
        let code = ["fn main() { let answer = 42; }"];
        let rust = highlight(&code, "rust");
        assert!(colors(&rust).len() > 2, "{rust:?}");
        for unknown in ["", "no-such-language"] {
            let plain = highlight(&code, unknown);
            assert!(colors(&plain).is_empty(), "{unknown}: {plain:?}");
        }
    }

    #[test]
    fn a_comment_over_several_lines_is_coloured_as_a_comment_on_each() {
        let lines = highlight(&["/* one", "let two = 2;", "*/"], "rust");
        assert_eq!(lines[1].len(), 1, "{lines:?}");
        assert_eq!(lines[1][0].color, lines[0][0].color);
    }
}
