//! The speaker notes as the presenter view shows them: Markdown, unless the notes file turns it off.

use std::ops::Range;

use gpui::{
    AnyElement, Div, Entity, HighlightStyle, InteractiveText, IntoElement, ParentElement, Pixels,
    SharedString, StrikethroughStyle, Styled, StyledText, UnderlineStyle, div,
    prelude::FluentBuilder as _, px,
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::controls::tip;
use crate::links::browsable;
use crate::look;
use crate::stage::Stage;

/// The notes `note`, `text_size` large, as Markdown unless `plain`. A click on a web or mail
/// link asks `stage` to open it.
pub fn view(note: &str, plain: bool, text_size: Pixels, stage: &Entity<Stage>) -> AnyElement {
    if plain {
        return div()
            .child(SharedString::from(note.to_owned()))
            .into_any_element();
    }
    let indent = text_size * 1.5;
    let mut previous_item = false;
    let blocks = blocks(note).into_iter().enumerate().map(|(index, block)| {
        let item = matches!(block.kind, Kind::Item(_));
        // Items in a row sit close, like the lines of a list.
        let gap = if index == 0 || (item && previous_item) {
            px(0.0)
        } else {
            text_size * 0.5
        };
        previous_item = item;
        block_view(index, block, text_size, indent, stage).mt(gap)
    });
    div().children(blocks).into_any_element()
}

/// Block `index` of the notes, as an element.
fn block_view(
    index: usize,
    block: Block,
    text_size: Pixels,
    indent: Pixels,
    stage: &Entity<Stage>,
) -> Div {
    let shown = div()
        .pl(indent * block.depth as f32)
        .when(block.quoted, |shown| {
            shown.border_l_2().border_color(look::seam())
        });
    let text = || text_view(index, &block, stage);
    match &block.kind {
        Kind::Rule => shown.child(div().h(px(1.0)).bg(look::seam())),
        Kind::Heading(level) => {
            let scale = match level {
                1 => 1.5,
                2 => 1.3,
                3 => 1.15,
                _ => 1.0,
            };
            shown
                .text_size(text_size * scale)
                .line_height(text_size * scale * look::LINE_HEIGHT)
                .text_color(look::strong())
                .child(text())
        }
        Kind::Item(marker) => shown
            .flex()
            .flex_row()
            .child(div().w(indent).flex_none().child(marker.clone()))
            .child(div().flex_1().child(text())),
        Kind::Code => shown.child(div().px(px(4.0)).bg(look::control()).child(text())),
        Kind::Paragraph => shown.child(text()),
    }
}

/// The text of `block`, block `index` of the notes, with its styles and links.
/// A web or mail link opens through `stage`, and every link names its target in a tooltip.
fn text_view(index: usize, block: &Block, stage: &Entity<Stage>) -> InteractiveText {
    let styled = StyledText::new(block.text.clone()).with_highlights(
        block
            .runs
            .iter()
            .map(|(range, marks)| (range.clone(), marks.style())),
    );
    let opened: Vec<(Range<usize>, String)> = block
        .links
        .iter()
        .filter_map(|(range, target)| Some((range.clone(), browsable(target)?)))
        .collect();
    let ranges = opened.iter().map(|(range, _)| range.clone()).collect();
    let stage = stage.clone();
    let links = block.links.clone();
    InteractiveText::new(("note", index), styled)
        .on_click(ranges, move |clicked, _, cx| {
            let url = opened[clicked].1.clone();
            stage.update(cx, |stage, cx| stage.open(url, cx));
        })
        .tooltip(move |offset, window, cx| {
            let (_, target) = links.iter().find(|(range, _)| range.contains(&offset))?;
            let text = match browsable(target) {
                Some(url) => url,
                None => format!("{target}, not opened: ppm opens only web and mail links"),
            };
            Some(tip(text)(window, cx))
        })
}

/// A block of the notes, such as a paragraph or a list item: one run of styled text.
#[derive(Debug, Default, PartialEq)]
struct Block {
    kind: Kind,
    /// How many lists and quotes hold the block.
    depth: usize,
    /// Whether a quote holds the block.
    quoted: bool,
    text: String,
    /// The styled stretches of `text`, by byte range, in order and apart.
    runs: Vec<(Range<usize>, Marks)>,
    /// The links in `text`, by byte range, with their targets.
    links: Vec<(Range<usize>, String)>,
}

/// What kind of block it is.
#[derive(Debug, Default, PartialEq)]
enum Kind {
    #[default]
    Paragraph,
    /// A heading of level 1 to 6.
    Heading(u8),
    /// A list item, with its bullet or number.
    Item(String),
    /// Preformatted code.
    Code,
    /// A line across.
    Rule,
}

/// How a stretch of text inside a block is marked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Marks {
    strong: bool,
    emphasis: bool,
    strikethrough: bool,
    code: bool,
    link: bool,
}

impl Marks {
    /// How the marked text looks. Strong text is brighter, as in egui. ProggyForever has no
    /// italic, so emphasis is underlined, as on a typewriter.
    fn style(self) -> HighlightStyle {
        let line = UnderlineStyle {
            thickness: px(1.0),
            ..Default::default()
        };
        let color = if self.link {
            Some(look::link().into())
        } else if self.strong {
            Some(look::strong().into())
        } else {
            None
        };
        HighlightStyle {
            color,
            background_color: self.code.then(|| look::control().into()),
            underline: (self.link || self.emphasis).then_some(line),
            strikethrough: self.strikethrough.then(|| StrikethroughStyle {
                thickness: px(1.0),
                ..Default::default()
            }),
            ..Default::default()
        }
    }
}

impl Block {
    /// Adds `text`, marked `marks`, and part of a link to `link` if it is in one.
    fn push(&mut self, text: &str, marks: Marks, link: Option<&str>) {
        let range = self.text.len()..self.text.len() + text.len();
        self.text.push_str(text);
        if marks != Marks::default() {
            match self.runs.last_mut() {
                Some((last, same)) if last.end == range.start && *same == marks => {
                    last.end = range.end;
                }
                _ => self.runs.push((range.clone(), marks)),
            }
        }
        if let Some(link) = link {
            match self.links.last_mut() {
                Some((last, same)) if last.end == range.start && same == link => {
                    last.end = range.end;
                }
                _ => self.links.push((range, link.to_owned())),
            }
        }
    }
}

/// Reads Markdown into blocks, flattened: nested lists and quotes become indented blocks.
#[derive(Default)]
struct Reader {
    blocks: Vec<Block>,
    current: Option<Block>,
    /// The lists open, innermost last: the next number of a numbered list, or `None` for bullets.
    lists: Vec<Option<u64>>,
    quotes: usize,
    marks: Marks,
    link: Option<String>,
}

impl Reader {
    /// Ends the block being read, keeping it if it holds anything.
    fn finish(&mut self) {
        if let Some(mut block) = self.current.take() {
            if block.kind == Kind::Code {
                block.text.truncate(block.text.trim_end_matches('\n').len());
            }
            if !block.text.is_empty() || block.kind == Kind::Rule {
                self.blocks.push(block);
            }
        }
    }

    /// Starts a block of `kind`, `depth` deep.
    fn start(&mut self, kind: Kind, depth: usize) {
        self.finish();
        self.current = Some(Block {
            kind,
            depth,
            quoted: self.quotes > 0,
            ..Block::default()
        });
    }

    /// How deep a paragraph sits: under every open list and quote.
    fn depth(&self) -> usize {
        self.lists.len() + self.quotes
    }

    /// Adds `text` to the block being read, or to a new paragraph.
    fn push(&mut self, text: &str) {
        if self.current.is_none() {
            self.start(Kind::Paragraph, self.depth());
        }
        if let Some(block) = &mut self.current {
            block.push(text, self.marks, self.link.as_deref());
        }
    }

    fn read(&mut self, event: Event) {
        match event {
            Event::Start(Tag::Paragraph) => {
                // A list item's first paragraph is the item's own text.
                let fresh_item = self.current.as_ref().is_some_and(|block| {
                    matches!(block.kind, Kind::Item(_)) && block.text.is_empty()
                });
                if !fresh_item {
                    self.start(Kind::Paragraph, self.depth());
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                self.start(Kind::Heading(level as u8), self.quotes);
            }
            Event::Start(Tag::CodeBlock(_)) => self.start(Kind::Code, self.depth()),
            Event::Start(Tag::BlockQuote(_)) => {
                self.finish();
                self.quotes += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                self.finish();
                self.quotes -= 1;
            }
            Event::Start(Tag::List(first)) => {
                self.finish();
                self.lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                self.finish();
                self.lists.pop();
            }
            Event::Start(Tag::Item) => {
                let marker = match self.lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}.", *number - 1)
                    }
                    _ => String::from("•"),
                };
                let depth = self.depth().saturating_sub(1);
                self.start(Kind::Item(marker), depth);
            }
            Event::End(
                TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock | TagEnd::Item,
            ) => self.finish(),
            Event::Start(Tag::Strong) => self.marks.strong = true,
            Event::End(TagEnd::Strong) => self.marks.strong = false,
            Event::Start(Tag::Emphasis) => self.marks.emphasis = true,
            Event::End(TagEnd::Emphasis) => self.marks.emphasis = false,
            Event::Start(Tag::Strikethrough) => self.marks.strikethrough = true,
            Event::End(TagEnd::Strikethrough) => self.marks.strikethrough = false,
            Event::Start(Tag::Link { dest_url, .. }) => {
                self.marks.link = true;
                self.link = Some(dest_url.into_string());
            }
            Event::End(TagEnd::Link) => {
                self.marks.link = false;
                self.link = None;
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => self.push(&text),
            Event::Code(code) => {
                self.marks.code = true;
                self.push(&code);
                self.marks.code = false;
            }
            Event::SoftBreak => self.push(" "),
            Event::HardBreak => self.push("\n"),
            Event::Rule => {
                self.start(Kind::Rule, self.depth());
                self.finish();
            }
            Event::TaskListMarker(done) => self.push(if done { "[x] " } else { "[ ] " }),
            Event::FootnoteReference(name) => self.push(&format!("[{name}]")),
            _ => {}
        }
    }
}

/// The blocks of the Markdown `note`.
fn blocks(note: &str) -> Vec<Block> {
    let mut reader = Reader::default();
    let options = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for event in Parser::new_ext(note, options) {
        reader.read(event);
    }
    reader.finish();
    reader.blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kind, depth and text of each block of `note`.
    fn outline(note: &str) -> Vec<(Kind, usize, String)> {
        blocks(note)
            .into_iter()
            .map(|block| (block.kind, block.depth, block.text))
            .collect()
    }

    #[test]
    fn strong_and_emphasis_mark_their_words() {
        let [block] = blocks("Say **this** and *that* `x`.").try_into().unwrap();
        assert_eq!(block.text, "Say this and that x.");
        let strong = Marks {
            strong: true,
            ..Marks::default()
        };
        let emphasis = Marks {
            emphasis: true,
            ..Marks::default()
        };
        let code = Marks {
            code: true,
            ..Marks::default()
        };
        assert_eq!(
            block.runs,
            [(4..8, strong), (13..17, emphasis), (18..19, code)]
        );
    }

    #[test]
    fn nested_marks_become_runs_apart() {
        let [block] = blocks("[go **now**](https://typst.app)")
            .try_into()
            .unwrap();
        let link = Marks {
            link: true,
            ..Marks::default()
        };
        let strong_link = Marks {
            strong: true,
            ..link
        };
        assert_eq!(block.runs, [(0..3, link), (3..6, strong_link)]);
        assert_eq!(block.links, [(0..6, String::from("https://typst.app"))]);
    }

    #[test]
    fn lists_nest_and_count() {
        assert_eq!(
            outline("- one\n  - inner\n- two\n\n3. third\n4. fourth"),
            [
                (Kind::Item("•".into()), 0, "one".into()),
                (Kind::Item("•".into()), 1, "inner".into()),
                (Kind::Item("•".into()), 0, "two".into()),
                (Kind::Item("3.".into()), 0, "third".into()),
                (Kind::Item("4.".into()), 0, "fourth".into()),
            ]
        );
    }

    #[test]
    fn a_loose_item_keeps_its_first_paragraph_and_indents_the_next() {
        assert_eq!(
            outline("- first\n\n  more\n"),
            [
                (Kind::Item("•".into()), 0, "first".into()),
                (Kind::Paragraph, 1, "more".into()),
            ]
        );
    }

    #[test]
    fn headings_code_rules_and_breaks() {
        assert_eq!(
            outline("# Title\nline one\nline two\n\n---\n\n```\nlet x;\n```"),
            [
                (Kind::Heading(1), 0, "Title".into()),
                (Kind::Paragraph, 0, "line one line two".into()),
                (Kind::Rule, 0, String::new()),
                (Kind::Code, 0, "let x;".into()),
            ]
        );
    }

    #[test]
    fn a_quote_indents_and_marks_its_blocks() {
        let blocks = blocks("> quoted\n\nafter");
        assert!(blocks[0].quoted);
        assert_eq!(blocks[0].depth, 1);
        assert!(!blocks[1].quoted);
    }
}
