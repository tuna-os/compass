//! Properties of the toolkit-neutral description both front ends share.

use compass_ui::semantics::{Block, BlockKind, ListPlace, markdown_blocks};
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
            expected.push(block(&plain.join(" "), None, BlockKind::Text));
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
