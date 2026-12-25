use std::ops::Range;

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use ratatui::{style::Style, text::Span};

#[derive(Debug, PartialEq)]
pub enum Block {
    Heading {
        level: HeadingLevel,
        text: Vec<Span<'static>>,
    },
    Paragraph(Vec<Span<'static>>),
    Rule,
    Source(String),
}

pub fn blocks(source: &str) -> Vec<Block> {
    let mut events = Parser::new_ext(source, options()).into_offset_iter();
    let mut out = Vec::new();

    while let Some((event, range)) = events.next() {
        let block = match event {
            Event::Start(Tag::Heading { level, .. }) => Block::Heading {
                level,
                text: spans(&mut events),
            },
            Event::Start(Tag::Paragraph) => Block::Paragraph(spans(&mut events)),
            Event::Start(_) => {
                spans(&mut events);
                Block::Source(source[range].trim_end().to_owned())
            }
            Event::Rule => Block::Rule,
            _ => Block::Source(source[range].trim_end().to_owned()),
        };

        out.push(block);
    }

    out
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

fn spans<'a>(events: &mut impl Iterator<Item = (Event<'a>, Range<usize>)>) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut styles = vec![Style::new()];

    while let Some(&style) = styles.last() {
        let Some((event, _)) = events.next() else {
            break;
        };

        match event {
            Event::Start(tag) => styles.push(styled(&tag, style)),
            Event::End(_) => {
                styles.pop();
            }
            Event::Text(text) | Event::InlineHtml(text) | Event::Html(text) => {
                out.push(Span::styled(clean(&text), style));
            }
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                out.push(Span::styled(clean(&text), style.yellow()));
            }
            Event::FootnoteReference(name) => {
                out.push(Span::styled(clean(&format!("[^{name}]")), style));
            }
            Event::SoftBreak => out.push(Span::styled(" ", style)),
            Event::HardBreak => out.push(Span::styled("\n", style)),
            Event::Rule | Event::TaskListMarker(_) => {}
        }
    }

    out
}

fn styled(tag: &Tag, style: Style) -> Style {
    match tag {
        Tag::Strong => style.bold(),
        Tag::Emphasis => style.italic(),
        Tag::Strikethrough => style.crossed_out(),
        Tag::Link { .. } => style.blue(),
        _ => style,
    }
}

fn clean(text: &str) -> String {
    text::printable(&text.replace('\n', " "), 0).into_owned()
}

#[cfg(test)]
mod tests {
    use ratatui::style::Stylize;

    use super::*;

    #[test]
    fn a_file_becomes_blocks_and_nothing_is_lost() {
        let source = "# `rxb`\n\nOne **two\nthree** [four](u)  \nfive\n\n---\n\n\
                      - a\n  - b\n\n```sh\nls\n```\n\n<p>\n  <br>\n</p>\n\n| a |\n|---|\n| b |\n";

        let expected = [
            Block::Heading {
                level: HeadingLevel::H1,
                text: vec!["rxb".yellow()],
            },
            Block::Paragraph(vec![
                "One ".into(),
                "two".bold(),
                " ".bold(),
                "three".bold(),
                " ".into(),
                "four".blue(),
                "\n".into(),
                "five".into(),
            ]),
            Block::Rule,
            Block::Source("- a\n  - b".into()),
            Block::Source("```sh\nls\n```".into()),
            Block::Source("<p>\n  <br>\n</p>".into()),
            Block::Source("| a |\n|---|\n| b |".into()),
        ];

        assert_eq!(blocks(source), expected);
    }

    #[test]
    fn escape_codes_never_reach_the_screen() {
        let blocks = blocks("a\x1b[31mb`c\nd\x07`");
        let [Block::Paragraph(text)] = blocks.as_slice() else {
            panic!("one paragraph, not {blocks:?}");
        };

        let shown: String = text.iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(shown, "a[31mbc d");
    }
}
