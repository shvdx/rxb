use std::iter::Peekable;

use pulldown_cmark::{
    BlockQuoteKind, Event, HeadingLevel, OffsetIter, Options, Parser, Tag, TagEnd,
};
use ratatui::{
    style::{Style, Stylize},
    text::Span,
};

const LEADS_MAX: usize = 32;
const BULLET: &str = "• ";

type Events<'a> = Peekable<OffsetIter<'a>>;

#[derive(Debug, PartialEq)]
pub struct Block {
    pub lead: Vec<Lead>,
    pub content: Content,
    pub gap: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Lead {
    Bar,
    Mark(String),
    Space(usize),
}

#[derive(Debug, PartialEq)]
pub enum Content {
    Heading {
        level: HeadingLevel,
        text: Vec<Span<'static>>,
    },
    Paragraph(Vec<Span<'static>>),
    Rule,
    Source(String),
}

#[derive(Default)]
struct Page {
    blocks: Vec<Block>,
    lead: Vec<Lead>,
    lists: Vec<List>,
}

struct List {
    number: Option<u64>,
    is_loose: bool,
}

pub fn blocks(source: &str) -> Vec<Block> {
    let parser = Parser::new_ext(source, options());
    let mut events = parser.into_offset_iter().peekable();
    let mut page = Page::default();

    loop {
        let text = spans(&mut events);

        if !text.is_empty() {
            page.add_tight(text);
        }

        let Some((event, range)) = events.next() else {
            break;
        };

        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let text = spans(&mut events);
                page.add(Content::Heading { level, text });
            }
            Event::Start(Tag::Paragraph) => {
                page.start_paragraph(&mut events);
                page.add(Content::Paragraph(spans(&mut events)));
            }
            Event::Start(Tag::List(number)) => page.lists.push(List {
                number,
                is_loose: false,
            }),
            Event::Start(Tag::Item) => page.start_item(),
            Event::Start(Tag::BlockQuote(kind)) => page.start_quote(kind),
            Event::Start(Tag::HtmlBlock) => {
                let html = inner_text(&mut events);
                page.add(Content::Source(html.trim_end().to_owned()));
            }
            Event::Start(_) => {
                inner_text(&mut events);
                page.add(Content::Source(source[range].trim_end().to_owned()));
            }
            Event::End(TagEnd::List(_)) => page.end_list(),
            Event::End(TagEnd::Item | TagEnd::BlockQuote(_)) => page.leave(),
            Event::TaskListMarker(is_done) => page.mark_task(is_done),
            Event::Rule => page.add(Content::Rule),
            _ => {}
        }
    }

    page.blocks
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
}

impl Page {
    fn add(&mut self, content: Content) {
        self.push(content, Some(self.depth()));
    }

    fn add_tight(&mut self, text: Vec<Span<'static>>) {
        self.push(Content::Paragraph(text), None);
    }

    fn push(&mut self, content: Content, gap: Option<usize>) {
        self.blocks.push(Block {
            lead: self.lead[..self.depth()].to_vec(),
            content,
            gap,
        });

        for lead in &mut self.lead {
            if let Lead::Mark(mark) = lead {
                *lead = Lead::Space(text::text_cols(mark));
            }
        }
    }

    fn depth(&self) -> usize {
        self.lead.len().min(LEADS_MAX)
    }

    fn start_paragraph(&mut self, events: &mut Events) {
        if let Some(list) = self.lists.last_mut() {
            list.is_loose = true;
        }

        let marker = events.next_if(|(event, _)| matches!(event, Event::TaskListMarker(_)));

        if let Some((Event::TaskListMarker(is_done), _)) = marker {
            self.mark_task(is_done);
        }
    }

    fn start_item(&mut self) {
        let list = self.lists.last_mut().expect("an item is in a list");

        let mark = match &mut list.number {
            Some(number) => {
                let mark = format!("{number}. ");
                *number = number.saturating_add(1);

                mark
            }
            None => BULLET.to_owned(),
        };

        self.lead.push(Lead::Mark(mark));
    }

    fn mark_task(&mut self, is_done: bool) {
        let Some(Lead::Mark(mark)) = self.lead.last_mut() else {
            return;
        };

        if mark == BULLET {
            mark.clear();
        }

        mark.push_str(if is_done { "☑ " } else { "☐ " });
    }

    fn start_quote(&mut self, kind: Option<BlockQuoteKind>) {
        self.lead.push(Lead::Bar);

        let label = match kind {
            Some(BlockQuoteKind::Note) => "Note".blue(),
            Some(BlockQuoteKind::Tip) => "Tip".green(),
            Some(BlockQuoteKind::Important) => "Important".magenta(),
            Some(BlockQuoteKind::Warning) => "Warning".yellow(),
            Some(BlockQuoteKind::Caution) => "Caution".red(),
            None => return,
        };

        self.add_tight(vec![label.bold()]);
    }

    fn leave(&mut self) {
        if matches!(self.lead.last(), Some(Lead::Mark(_))) {
            self.add_tight(Vec::new());
        }

        self.lead.pop();

        let depth = self.depth();

        if let Some(gap) = self.blocks.last_mut().and_then(|block| block.gap.as_mut()) {
            *gap = depth.min(*gap);
        }
    }

    fn end_list(&mut self) {
        self.lists.pop();

        let depth = self.depth();
        let is_apart = self.lists.last().is_none_or(|list| list.is_loose);

        if let Some(block) = self.blocks.last_mut()
            && is_apart
        {
            block.gap.get_or_insert(depth);
        }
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
            Event::Text(text) | Event::Html(text) => out.push_str(&text),
            _ => {}
        }
    }

    out
}

fn spans(events: &mut Events) -> Vec<Span<'static>> {
    let mut out = Vec::new();
    let mut styles = vec![Style::new()];

    while let Some((event, _)) = events.next_if(|(event, _)| is_inline(event)) {
        let style = *styles.last().expect("inline tags are balanced");

        match event {
            Event::Start(tag) => styles.push(styled(&tag, style)),
            Event::End(_) => {
                styles.pop();
            }
            Event::Text(text) | Event::InlineHtml(text) => {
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
            Event::Html(_) | Event::Rule | Event::TaskListMarker(_) => {}
        }
    }

    out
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
    use super::*;

    fn apart(content: Content) -> Block {
        Block {
            lead: Vec::new(),
            content,
            gap: Some(0),
        }
    }

    #[test]
    fn a_file_becomes_blocks_and_nothing_is_lost() {
        let source = "# `rxb`\n\nOne **two\nthree** [four](u)  \nfive\n\n---\n\n\
                      ```sh\nls\n```\n\n<p>\n  <br>\n</p>\n\n| a |\n|---|\n| b |\n";

        let expected = [
            Content::Heading {
                level: HeadingLevel::H1,
                text: vec!["rxb".yellow()],
            },
            Content::Paragraph(vec![
                "One ".into(),
                "two".bold(),
                " ".bold(),
                "three".bold(),
                " ".into(),
                "four".blue(),
                "\n".into(),
                "five".into(),
            ]),
            Content::Rule,
            Content::Source("```sh\nls\n```".into()),
            Content::Source("<p>\n  <br>\n</p>".into()),
            Content::Source("| a |\n|---|\n| b |".into()),
        ];

        assert_eq!(blocks(source), expected.map(apart));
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

        let shown: String = text.iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(shown, "a[31mbc d");
    }

    #[test]
    fn deep_nesting_stops_at_the_limit() {
        let deep = blocks(&format!("{} a\n\nb", ">".repeat(5000)));

        assert_eq!(deep.len(), 2);
        assert_eq!(deep[0].lead.len(), LEADS_MAX);
        assert_eq!(deep[1].lead.len(), 0);
    }
}
