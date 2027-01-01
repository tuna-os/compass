//! Properties of the toolkit-neutral description both front ends share.

use compass_ui::semantics::{
    Block, BlockKind, Body, Document, ListPlace, Semantics, Span, markdown_blocks,
    markdown_document,
};
use proptest::prelude::*;

/// A construct of Markdown, built so that what it should be read as is known.
#[derive(Debug, Clone)]
enum Construct {
    Paragraph(Vec<(String, u8)>),
    Heading(usize, String),
    /// Items, each with the items nested under it; numbered from `start`.
    List {
        start: Option<u64>,
        items: Vec<(String, Vec<String>)>,
    },
    /// Lines as (indentation, word, blank lines before it).
    Code(Vec<(usize, String, usize)>),
    /// Items that each begin with something other than their own text.
    Opening(Vec<Opening>),
}

/// What an item begins with.
#[derive(Debug, Clone)]
enum Opening {
    /// A code block, then perhaps a paragraph.
    Code(String, Option<String>),
    /// A nested list.
    List(String),
    Nothing,
}

fn opening() -> impl Strategy<Value = Opening> {
    prop_oneof![
        (word(), prop::option::of(word())).prop_map(|(code, after)| Opening::Code(code, after)),
        word().prop_map(Opening::List),
        Just(Opening::Nothing),
    ]
}

fn word() -> impl Strategy<Value = String> {
    "[a-z]{1,8}"
}

fn construct() -> impl Strategy<Value = Construct> {
    let items = prop::collection::vec((word(), prop::collection::vec(word(), 0..3)), 1..4);
    prop_oneof![
        prop::collection::vec((word(), 0..4u8), 1..4).prop_map(Construct::Paragraph),
        (1..=6usize, word()).prop_map(|(level, text)| Construct::Heading(level, text)),
        (prop::option::of(1..50u64), items)
            .prop_map(|(start, items)| Construct::List { start, items }),
        prop::collection::vec((0..6usize, word(), 0..3usize), 1..5).prop_map(Construct::Code),
        prop::collection::vec(opening(), 1..4).prop_map(Construct::Opening),
    ]
}

fn block(text: &str, heading: Option<usize>, kind: BlockKind) -> Block {
    Block {
        text: text.to_owned(),
        heading,
        kind,
        spans: Vec::new(),
    }
}

/// What one character is drawn as: emphasis, strong, struck, code, link.
type Look = (bool, bool, bool, bool, Option<String>);

/// Each character of a block with what it is drawn as.
fn looks(block: &Block) -> Vec<(char, Look)> {
    if block.spans.is_empty() {
        return block.text.chars().map(|c| (c, Look::default())).collect();
    }
    block
        .spans
        .iter()
        .flat_map(|span| {
            let look = (
                span.emphasis,
                span.strong,
                span.strikethrough,
                span.code,
                span.link.clone(),
            );
            span.text.chars().map(move |c| (c, look.clone()))
        })
        .collect()
}

/// Inline Markdown, nested.
#[derive(Debug, Clone)]
enum Inline {
    Word(String),
    Code(String),
    Emphasis(Vec<Inline>),
    Strong(Vec<Inline>),
    Struck(Vec<Inline>),
    Link(String, Vec<Inline>),
}

fn inline() -> impl Strategy<Value = Inline> {
    let leaf = prop_oneof![word().prop_map(Inline::Word), word().prop_map(Inline::Code)];
    leaf.prop_recursive(3, 12, 3, |inner| {
        let some = prop::collection::vec(inner, 1..3);
        prop_oneof![
            some.clone().prop_map(Inline::Emphasis),
            some.clone().prop_map(Inline::Strong),
            some.clone().prop_map(Inline::Struck),
            (word(), some).prop_map(|(page, inner)| Inline::Link(page, inner)),
        ]
    })
}

/// Writes `inlines`, a space apart, as Markdown and as the characters they
/// should be drawn as inside `look`. A mark already open is not opened again:
/// Markdown reads `__a__` as strong, and a link holds no link.
fn write_inline(
    inlines: &[Inline],
    look: &Look,
    markdown: &mut String,
    expected: &mut Vec<(char, Look)>,
) {
    for (position, inline) in inlines.iter().enumerate() {
        if position > 0 {
            markdown.push(' ');
            expected.push((' ', look.clone()));
        }
        let mut inside = look.clone();
        let (open, close, inner) = match inline {
            Inline::Word(word) => {
                markdown.push_str(word);
                expected.extend(word.chars().map(|c| (c, look.clone())));
                continue;
            }
            Inline::Code(word) => {
                markdown.push_str(&format!("`{word}`"));
                inside.3 = true;
                expected.extend(word.chars().map(|c| (c, inside.clone())));
                continue;
            }
            Inline::Emphasis(inner) if !look.0 => {
                inside.0 = true;
                ("_", "_".to_owned(), inner)
            }
            Inline::Strong(inner) if !look.1 => {
                inside.1 = true;
                ("**", "**".to_owned(), inner)
            }
            Inline::Struck(inner) if !look.2 => {
                inside.2 = true;
                ("~~", "~~".to_owned(), inner)
            }
            Inline::Link(page, inner) if look.4.is_none() => {
                let url = format!("https://example.com/{page}");
                inside.4 = Some(url.clone());
                ("[", format!("]({url})"), inner)
            }
            Inline::Emphasis(inner)
            | Inline::Strong(inner)
            | Inline::Struck(inner)
            | Inline::Link(_, inner) => ("", String::new(), inner),
        };
        markdown.push_str(open);
        write_inline(inner, &inside, markdown, expected);
        markdown.push_str(&close);
    }
}

fn place(marker: &str, depth: usize) -> ListPlace {
    ListPlace {
        marker: marker.to_owned(),
        depth,
    }
}

fn item(text: &str, marker: String, depth: usize) -> Block {
    block(text, None, BlockKind::ListItem(ListPlace { marker, depth }))
}

fn code(text: &str, drawn: String, starts: bool, item: Option<ListPlace>) -> Block {
    let kind = BlockKind::Code {
        drawn,
        starts,
        item,
    };
    block(text, None, kind)
}

/// The spans of a paragraph of words, each in one style: none when no word is
/// styled, and otherwise the plain text between styled words in one piece.
fn spans(words: &[(String, u8)]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut plain = String::new();
    for (position, (word, style)) in words.iter().enumerate() {
        if position > 0 {
            plain.push(' ');
        }
        if !(1..=3).contains(style) {
            plain.push_str(word);
            continue;
        }
        if !plain.is_empty() {
            spans.push(Span {
                text: std::mem::take(&mut plain),
                ..Span::default()
            });
        }
        spans.push(Span {
            text: word.clone(),
            strong: *style == 1,
            emphasis: *style == 2,
            code: *style == 3,
            ..Span::default()
        });
    }
    if !spans.is_empty() && !plain.is_empty() {
        spans.push(Span {
            text: plain,
            ..Span::default()
        });
    }
    spans
}

/// Writes `construct` as Markdown and as the blocks it should be read as.
fn write(construct: &Construct, markdown: &mut String, expected: &mut Vec<Block>) {
    match construct {
        Construct::Paragraph(words) => {
            let marked: Vec<String> = words
                .iter()
                .map(|(word, style)| match style {
                    1 => format!("**{word}**"),
                    2 => format!("*{word}*"),
                    3 => format!("`{word}`"),
                    _ => word.clone(),
                })
                .collect();
            markdown.push_str(&marked.join(" "));
            markdown.push('\n');
            let plain: Vec<&str> = words.iter().map(|(word, _)| word.as_str()).collect();
            let mut read = block(&plain.join(" "), None, BlockKind::Text);
            read.spans = spans(words);
            expected.push(read);
        }
        Construct::Heading(level, text) => {
            markdown.push_str(&format!("{} {text}\n", "#".repeat(*level)));
            expected.push(block(text, Some(*level), BlockKind::Text));
        }
        Construct::List { start, items } => {
            for (position, (text, nested)) in items.iter().enumerate() {
                let marker = start.map_or_else(
                    || "•".to_owned(),
                    |start| format!("{}.", start + position as u64),
                );
                let written = if start.is_some() { &marker } else { "-" };
                markdown.push_str(&format!("{written} {text}\n"));
                expected.push(item(text, marker.clone(), 0));
                for text in nested {
                    let indent = " ".repeat(written.len() + 1);
                    markdown.push_str(&format!("{indent}- {text}\n"));
                    expected.push(item(text, "•".to_owned(), 1));
                }
            }
        }
        Construct::Code(lines) => {
            markdown.push_str("```\n");
            for (position, (indent, word, blanks)) in lines.iter().enumerate() {
                markdown.push_str(&"\n".repeat(*blanks));
                let drawn = format!("{}{word}", " ".repeat(*indent));
                markdown.push_str(&format!("{drawn}\n"));
                // Blank lines are drawn between two lines, never read.
                let gap = if position == 0 { 0 } else { *blanks };
                let drawn = format!("{}{drawn}", "\n".repeat(gap));
                expected.push(code(word, drawn, position == 0, None));
            }
            markdown.push_str("```\n");
        }
        Construct::Opening(items) => {
            for opening in items {
                match opening {
                    Opening::Code(text, after) => {
                        markdown.push_str(&format!("- ```\n  {text}\n  ```\n"));
                        let at = Some(place("•", 0));
                        expected.push(code(text, text.clone(), true, at));
                        if let Some(after) = after {
                            markdown.push_str(&format!("\n  {after}\n"));
                            expected.push(item(after, String::new(), 0));
                        }
                    }
                    Opening::List(text) => {
                        markdown.push_str(&format!("- - {text}\n"));
                        expected.push(item("", "•".to_owned(), 0));
                        expected.push(item(text, "•".to_owned(), 1));
                    }
                    Opening::Nothing => {
                        markdown.push_str("-\n");
                        expected.push(item("", "•".to_owned(), 0));
                    }
                }
            }
        }
    }
}

proptest! {
    /// Each block's kind is the construct it came from, and its text is that
    /// construct's: nothing is lost and no markup is gained.
    #[test]
    fn markdown_blocks_keep_each_constructs_kind_and_text(
        constructs in prop::collection::vec(construct(), 1..6),
    ) {
        let mut markdown = String::new();
        let mut expected = Vec::new();
        for construct in &constructs {
            write(construct, &mut markdown, &mut expected);
            // A paragraph between two constructs, so two lists stay two.
            markdown.push_str("\nbetween\n\n");
            expected.push(block("between", None, BlockKind::Text));
        }
        prop_assert_eq!(markdown_blocks(&markdown), expected, "{:?}", markdown);
    }
}

#[test]
fn a_task_and_a_loose_item_are_marked_once() {
    assert_eq!(
        markdown_blocks("- [x] done\n- [ ] open\n\n- first\n\n  second\n"),
        [
            item("done", "☑".to_owned(), 0),
            item("open", "☐".to_owned(), 0),
            item("first", "•".to_owned(), 0),
            item("second", String::new(), 0),
        ]
    );
}

/// An item's marker goes with whatever the item starts with, its later code
/// stays inside it, and two code blocks stay two.
#[test]
fn code_in_a_list_keeps_its_place_and_its_block() {
    assert_eq!(
        markdown_blocks("1. Install:\n\n   ```\n   a\n   ```\n2. ```\n   b\n   ```\n\n   then\n"),
        [
            item("Install:", "1.".to_owned(), 0),
            code("a", "a".to_owned(), true, Some(place("", 0))),
            code("b", "b".to_owned(), true, Some(place("2.", 0))),
            item("then", String::new(), 0),
        ]
    );
    assert_eq!(
        markdown_blocks("```\na\n```\n```\nb\n```\n"),
        [
            code("a", "a".to_owned(), true, None),
            code("b", "b".to_owned(), true, None),
        ]
    );
}

proptest! {
    /// A block's spans concatenate to its text, and each character is drawn
    /// as the marks it is nested in, whatever paragraph, heading or list item
    /// they are in.
    #[test]
    fn a_blocks_spans_concatenate_to_its_text_for_nested_styles_and_links(
        inlines in prop::collection::vec(inline(), 1..4),
        opening in prop_oneof![Just(""), Just("## "), Just("- ")],
    ) {
        let mut markdown = opening.to_owned();
        let mut expected = Vec::new();
        write_inline(&inlines, &Look::default(), &mut markdown, &mut expected);
        let blocks = markdown_blocks(&markdown);
        prop_assert_eq!(blocks.len(), 1, "{:?}", markdown);
        let block = &blocks[0];
        let text: String = expected.iter().map(|(c, _)| *c).collect();
        prop_assert_eq!(&block.text, &text, "{:?}", markdown);
        if !block.spans.is_empty() {
            let joined: String = block.spans.iter().map(|span| span.text.as_str()).collect();
            prop_assert_eq!(&joined, &block.text, "{:?}", markdown);
        }
        prop_assert_eq!(looks(block), expected, "{:?}", markdown);
    }

    /// Whatever is written, spans never disagree with the text.
    #[test]
    fn any_markdowns_spans_concatenate_to_its_blocks_text(
        markdown in "([a-z é\u{a0}\n]|\\*\\*|\\*|_|~~|`|\\[|\\]\\(u\\)|# |- |\\| |<br>|!){0,60}",
    ) {
        for block in markdown_blocks(&markdown) {
            if !block.spans.is_empty() {
                let joined: String = block.spans.iter().map(|span| span.text.as_str()).collect();
                prop_assert_eq!(joined, block.text, "{:?}", markdown);
            }
        }
    }
}

/// A piece of a line, and the image it is when it is one.
#[derive(Debug, Clone)]
enum Piece {
    Word(String),
    Image { alt: String, linked: bool },
}

fn piece() -> impl Strategy<Value = Piece> {
    prop_oneof![
        word().prop_map(Piece::Word),
        (prop::option::of(word()), any::<bool>()).prop_map(|(alt, linked)| Piece::Image {
            alt: alt.unwrap_or_default(),
            linked,
        }),
    ]
}

/// The tree a screen reader is given for a document of `markdown`.
fn spoken(blocks: Vec<Block>, images: Vec<compass_ui::semantics::DocumentImage>) -> String {
    let semantics = Semantics {
        window: "Compass".to_owned(),
        search: None,
        body: Body::Document(Document {
            label: "Readme".to_owned(),
            blocks,
            metadata: Vec::new(),
            images,
        }),
        status: None,
        panel: None,
        detail: None,
    };
    format!("{:?}", semantics.tree_update(accesskit::NodeId(0)))
}

proptest! {
    /// Image data never changes block text or accessibility output: a
    /// Markdown text reads the same as one with each image written as its
    /// alternative text, and each image is kept, in order, where that text is.
    #[test]
    fn image_data_never_changes_block_text_or_accessibility_output(
        lines in prop::collection::vec(
            (prop::sample::select(vec!["", "# ", "- ", "1. ", "> "]),
             prop::collection::vec(piece(), 1..5)),
            1..6,
        ),
    ) {
        let (mut markdown, mut plain) = (String::new(), String::new());
        let mut expected = Vec::new();
        for (prefix, pieces) in &lines {
            let (mut with, mut without) = (Vec::new(), Vec::new());
            for piece in pieces {
                match piece {
                    Piece::Word(word) => {
                        with.push(word.clone());
                        without.push(word.clone());
                    }
                    Piece::Image { alt, linked } => {
                        let url = format!("https://example.com/{}.png", expected.len());
                        let link = linked.then(|| "https://example.com/to".to_owned());
                        let image = format!("![{alt}]({url})");
                        with.push(match &link {
                            Some(link) => format!("[{image}]({link})"),
                            None => image,
                        });
                        // An empty tag says nothing, and still makes the
                        // paragraph an image with no words makes.
                        let words = if alt.is_empty() { "<span></span>" } else { alt };
                        without.push(match &link {
                            Some(link) => format!("[{words}]({link})"),
                            None => words.to_owned(),
                        });
                        expected.push((url, alt.clone(), link));
                    }
                }
            }
            markdown.push_str(&format!("{prefix}{}\n\n", with.join(" ")));
            plain.push_str(&format!("{prefix}{}\n\n", without.join(" ")));
        }

        let (blocks, images) = markdown_document(&markdown);
        prop_assert_eq!(&blocks, &markdown_blocks(&markdown));
        let read = |blocks: &[Block]| -> Vec<_> {
            blocks.iter().map(|b| (b.text.clone(), b.heading, b.kind.clone())).collect()
        };
        prop_assert_eq!(read(&blocks), read(&markdown_blocks(&plain)), "{:?}", markdown);
        prop_assert_eq!(
            spoken(blocks.clone(), images.clone()),
            spoken(markdown_blocks(&plain), Vec::new())
        );

        let kept: Vec<_> = images
            .iter()
            .map(|image| {
                let alt = blocks.get(image.block).map_or("", |b| &b.text[image.at.clone()]);
                (image.url.clone(), alt.to_owned(), image.link.clone())
            })
            .collect();
        prop_assert_eq!(kept, expected, "{:?}", markdown);
        prop_assert!(images.iter().all(|image| image.block <= blocks.len()));
    }
}
