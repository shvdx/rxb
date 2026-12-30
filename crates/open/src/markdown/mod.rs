use std::{iter::Peekable, ops::Range};

use pulldown_cmark::{
    CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd, TextMergeWithOffset,
};
use ratatui::style::Style;

pub mod code;
pub mod facts;
pub mod frame;
mod html;
mod html_blocks;
pub mod inline;
pub mod laid;
mod letters;
mod notes;
pub mod parts;
pub mod table;

use crate::{
    link::{Target, target_of},
    markdown::{
        facts::Facts,
        html::tokens,
        html_blocks::add_html,
        inline::{Inline, link_style},
        notes::{NoteEvents, Notes, anchor},
        table::{Table, pictures_in, text_of},
    },
    page::{Block, Content, Element, Origin, Page},
};

type Events<'a> = Peekable<Box<dyn Iterator<Item = (Event<'a>, Range<usize>)> + 'a>>;

pub fn blocks(source: &str) -> Vec<Block> {
    blocks_of(source, events_of(source))
}

pub fn blocks_with_breaks(source: &str) -> Vec<Block> {
    let events = events_of(source).map(|(event, range)| match event {
        Event::SoftBreak => (Event::HardBreak, range),
        event => (event, range),
    });

    blocks_of(source, events)
}

fn events_of(source: &str) -> impl Iterator<Item = (Event<'_>, Range<usize>)> {
    let parser = Parser::new_ext(source, options());

    TextMergeWithOffset::new(parser.into_offset_iter())
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

fn blocks_of<'a>(
    source: &str,
    events: impl Iterator<Item = (Event<'a>, Range<usize>)> + 'a,
) -> Vec<Block> {
    let mut page = Page::of(source);
    let mut notes = Notes::default();

    add_events(&mut page, source, &mut boxed(events), &mut notes);
    page.end_all();

    if !notes.is_empty() {
        add_notes(&mut page, source, &mut notes);
    }

    page.finish()
}

fn boxed<'a>(events: impl Iterator<Item = (Event<'a>, Range<usize>)> + 'a) -> Events<'a> {
    let events: Box<dyn Iterator<Item = (Event<'a>, Range<usize>)> + 'a> = Box::new(events);

    events.peekable()
}

fn add_notes<'a>(page: &mut Page, source: &str, notes: &mut Notes<'a>) {
    notes.number_the_rest();

    page.add(Content::Rule);
    page.start_list(Some(1), Origin::Markdown);

    for nth in 0.. {
        let Some((anchor, events)) = notes.take(nth) else {
            break;
        };

        page.start_item(Origin::Markdown);
        page.add_anchor(anchor);

        add_events(page, source, &mut boxed(events.into_iter()), notes);
        page.end(Element::Item, Origin::Markdown);
    }

    page.end(Element::List, Origin::Markdown);
}

fn add_events<'a>(page: &mut Page, source: &str, events: &mut Events<'a>, notes: &mut Notes<'a>) {
    loop {
        if let Some((_, range)) = events.peek() {
            page.go_to(range.start);
        }

        page.add_inline(&mut inline(events, notes), None, true);

        let Some((event, range)) = events.next() else {
            break;
        };

        page.go_to(range.start);

        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                page.add_inline(&mut inline(events, notes), Some(level), false);
            }
            Event::Start(Tag::Paragraph) => {
                page.loosen_list();

                if let Some(is_done) = task_marker(events) {
                    page.mark_task(is_done);
                }

                page.add_inline(&mut inline(events, notes), None, false);
            }
            Event::Start(Tag::List(number)) => page.start_list(number, Origin::Markdown),
            Event::Start(Tag::Item) => page.start_item(Origin::Markdown),
            Event::Start(Tag::BlockQuote(kind)) => page.start_quote(kind, Origin::Markdown),
            Event::Start(Tag::CodeBlock(kind)) => {
                let info = match &kind {
                    CodeBlockKind::Fenced(info) => info.as_ref(),
                    CodeBlockKind::Indented => "",
                };

                page.add_code(info, &inner_text(events));
            }
            Event::Start(Tag::Table(aligns)) => {
                let rows = table_rows(events, notes);

                match pictures_in(&rows, true) {
                    Some(pictures) => page.add_strips(pictures),
                    None => page.add(Content::Table(Table {
                        aligns,
                        rows: text_of(&rows),
                        has_head: true,
                        source: source[range].trim_end().to_owned(),
                    })),
                }
            }
            Event::Start(Tag::FootnoteDefinition(name)) => notes.keep(name, note_events(events)),
            Event::Start(Tag::HtmlBlock) => add_html(page, &inner_text(events)),
            Event::Start(tag) => {
                inner_text(events);
                page.add(unread(&tag, source[range].trim_end()));
            }
            Event::End(TagEnd::List(_)) => page.end(Element::List, Origin::Markdown),
            Event::End(TagEnd::Item) => page.end(Element::Item, Origin::Markdown),
            Event::End(TagEnd::BlockQuote(_)) => page.end(Element::Quote, Origin::Markdown),
            Event::TaskListMarker(is_done) => page.mark_task(is_done),
            Event::Rule => page.add(Content::Rule),
            _ => {}
        }
    }
}

fn note_events<'a>(events: &mut Events<'a>) -> NoteEvents<'a> {
    let is_end = |event: &Event| matches!(event, Event::End(TagEnd::FootnoteDefinition));

    events.take_while(|(event, _)| !is_end(event)).collect()
}

fn unread(tag: &Tag, source: &str) -> Content {
    let facts = match tag {
        Tag::MetadataBlock(_) => Facts::read(source),
        _ => None,
    };

    facts.map_or_else(|| Content::Source(source.to_owned()), Content::Facts)
}

fn task_marker(events: &mut Events) -> Option<bool> {
    let marker = events.next_if(|(event, _)| matches!(event, Event::TaskListMarker(_)));

    match marker {
        Some((Event::TaskListMarker(is_done), _)) => Some(is_done),
        _ => None,
    }
}

fn inner_text(events: &mut Events) -> String {
    let mut out = String::new();
    let mut depth = 1;

    while depth > 0 {
        let Some((event, _)) = events.next() else {
            break;
        };

        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            Event::Text(text) | Event::Code(text) | Event::Html(text) => out.push_str(&text),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            _ => {}
        }
    }

    out
}

fn table_rows<'a>(events: &mut Events<'a>, notes: &mut Notes<'a>) -> Vec<Vec<Inline>> {
    let mut rows: Vec<Vec<Inline>> = Vec::new();

    while let Some((event, _)) = events.next() {
        match event {
            Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
            Event::Start(Tag::TableCell) => {
                let row = rows.last_mut().expect("a cell is in a row");
                row.push(inline(events, notes));
            }
            Event::End(TagEnd::Table) => break,
            _ => {}
        }
    }

    rows
}

fn inline<'a>(events: &mut Events<'a>, notes: &mut Notes<'a>) -> Inline {
    let mut inline = Inline::default();

    while let Some((event, _)) = events.next_if(|(event, _)| is_inline(event)) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                inline.image(&inner_text(events), &dest_url, None);
            }
            Event::Start(tag) => inline.open(styled(&tag, inline.style()), link_of(&tag)),
            Event::End(_) => inline.close(),
            Event::Text(text) => inline.add_text(&text),
            Event::InlineHtml(html) => {
                for token in tokens(&html) {
                    inline.token(&token);
                }
            }
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                inline.code(&text);
            }
            Event::FootnoteReference(name) => inline.note(notes.number(&name), anchor(&name)),
            Event::SoftBreak => inline.add_text(" "),
            Event::HardBreak => inline.break_line(),
            Event::Html(_) | Event::Rule | Event::TaskListMarker(_) => {}
        }
    }

    inline
}

fn is_inline(event: &Event) -> bool {
    match event {
        Event::Start(tag) => is_inline_tag(tag.to_end()),
        Event::End(tag) => is_inline_tag(*tag),
        Event::Html(_) | Event::Rule | Event::TaskListMarker(_) => false,
        _ => true,
    }
}

fn is_inline_tag(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::Link
            | TagEnd::Image
    )
}

fn link_of(tag: &Tag) -> Option<Target> {
    match tag {
        Tag::Link {
            link_type: LinkType::Email,
            dest_url,
            ..
        } => target_of(&format!("mailto:{dest_url}")),
        Tag::Link { dest_url, .. } => target_of(dest_url),
        _ => None,
    }
}

fn styled(tag: &Tag, style: Style) -> Style {
    match tag {
        Tag::Strong => style.bold(),
        Tag::Emphasis => style.italic(),
        Tag::Strikethrough => style.crossed_out(),
        Tag::Link { .. } => link_style(style),
        _ => style,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pulldown_cmark::{Alignment, HeadingLevel};
    use ratatui::style::Stylize;

    use super::*;
    use crate::{
        link::heading_named,
        markdown::inline::Text,
        page::{CODE_COLORED_MAX, CODE_INDENT, LEADS_MAX, Lead},
        rows::text_rows,
    };

    fn apart((line, content): (u32, Content)) -> Block {
        Block {
            anchors: Vec::new(),
            lead: Vec::new(),
            content,
            gap: Some(0),
            is_centered: false,
            line,
        }
    }

    #[test]
    fn a_file_becomes_blocks_and_nothing_is_lost() {
        let source = "# `rxb`\n\nOne **two\nthree** [four](u)  \nfive\n\n---\n\n\
                      | a |\n|:-:|\n| b |\n";

        let expected = [
            Content::Heading {
                level: HeadingLevel::H1,
                text: vec!["rxb".yellow()].into(),
            },
            Content::Paragraph(Text {
                spans: vec![
                    "One ".into(),
                    "two".bold(),
                    " ".bold(),
                    "three".bold(),
                    " ".into(),
                    "four".blue().underlined(),
                    "\n".into(),
                    "five".into(),
                ],
                links: vec![(5, Arc::new(target_of("u").expect("a file")))],
                ..Text::default()
            }),
            Content::Rule,
            Content::Table(Table {
                aligns: vec![Alignment::Center],
                rows: ["a", "b"].map(|cell| vec![vec![cell.into()].into()]).into(),
                has_head: true,
                source: "| a |\n|:-:|\n| b |".into(),
            }),
        ];

        let lines = [1, 3, 7, 9].into_iter();
        let expected: Vec<Block> = lines.zip(expected).map(apart).collect();
        assert_eq!(blocks(source), expected);
    }

    #[test]
    fn footnotes_are_numbered_and_stand_at_the_end() {
        let source = "a[^x][^2] b[^x]\n\n[^2]: two `c`\n[^x]: one[^in]\n\n    more\n\n\
                      [^in]: inner\n[^unused]: rest\n\nend[^gone]";
        let blocks = blocks(source);
        let rows: Vec<String> = text_rows(&blocks, 20)
            .iter()
            .map(|row| row.line.to_string().replace('\u{a0}', "_"))
            .collect();

        let expected = [
            "a¹_² b¹",
            "",
            "end[^gone]",
            "",
            "────────────────────",
            "",
            "1. one³",
            "   ",
            "   more",
            "",
            "2. two c",
            "",
            "3. inner",
            "",
            "4. rest",
        ];
        assert_eq!(rows, expected);

        let first = &text_rows(&blocks, 20)[0].links[0];
        let Target::Heading(anchor) = first.target.as_ref() else {
            panic!("a link in this file, not {first:?}");
        };
        let note = heading_named(&blocks, anchor).expect("a note");

        assert_eq!(blocks[note].lead, [Lead::Mark("1. ".to_owned())]);
    }

    #[test]
    fn escape_codes_never_reach_the_screen() {
        let blocks = blocks("a\x1b[31mb`c\nd\x07`");
        let [
            Block {
                content: Content::Paragraph(text),
                ..
            },
        ] = blocks.as_slice()
        else {
            panic!("one paragraph, not {blocks:?}");
        };

        let shown: String = text
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        assert_eq!(shown, "a[31mbc d");
    }

    #[test]
    fn code_has_its_language_and_an_indent() {
        let language_of = |source: &str| {
            let blocks = blocks(source);
            let [block] = blocks.as_slice() else {
                panic!("one block, not {blocks:?}");
            };
            let Content::Code(code) = &block.content else {
                panic!("code, not {block:?}");
            };

            assert_eq!(block.lead, [Lead::Space(CODE_INDENT)]);
            assert_eq!(code.source.lines().count(), 2);

            code.language.clone()
        };

        assert_eq!(language_of("```rust,ignore\na\nb\n```"), "rust");
        assert_eq!(language_of("~~~ js {1}\na\nb"), "js");
        assert_eq!(language_of("```\na\n\n```"), "");
        assert_eq!(language_of("    a\n    b"), "");
    }

    #[test]
    fn only_so_much_code_is_colored() {
        let small = "```rs\nlet a = 1;\n```";
        let large = "a\n".repeat(CODE_COLORED_MAX / 2);
        let blocks = blocks(&format!("{small}\n```none\n{large}```\n{small}"));

        let is_plain = |block: &Block| match &block.content {
            Content::Code(code) => code.colored.get().is_some(),
            _ => panic!("code, not {block:?}"),
        };

        assert!(!is_plain(&blocks[0]));
        assert!(is_plain(&blocks[2]));
    }

    #[test]
    fn deep_nesting_stops_at_the_limit() {
        let deep = blocks(&format!("{} a\n\nb", ">".repeat(5000)));

        assert_eq!(deep.len(), 2);
        assert_eq!(deep[0].lead.len(), LEADS_MAX);
        assert_eq!(deep[1].lead.len(), 0);
    }
}
