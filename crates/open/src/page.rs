use std::{iter, mem, sync::OnceLock};

use pulldown_cmark::{BlockQuoteKind, HeadingLevel};
use ratatui::{style::Stylize, text::Span};

use crate::{
    img::picture::Picture,
    markdown::{
        code,
        facts::Facts,
        inline::{Inline, Part, Text, clean},
        table::Table,
    },
};

pub const DIAGRAM_LANGUAGE: &str = "mermaid";

pub const CODE_INDENT: usize = 2;
pub const CODE_COLORED_MAX: usize = 256 * 1024;
pub const LEADS_MAX: usize = 32;
const HTML_OPEN_MAX: usize = 256;

const BULLET: &str = "• ";
const NO_SUMMARY: &str = "Details";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Column,
    Picture,
    Text,
}

#[derive(Debug, PartialEq)]
pub struct Block {
    pub line: u32,
    pub anchors: Vec<String>,

    pub lead: Vec<Lead>,
    pub content: Content,
    pub gap: Option<usize>,
    pub is_centered: bool,
}

impl Block {
    pub fn alone(content: Content) -> Block {
        Block {
            line: 1,
            anchors: Vec::new(),

            lead: Vec::new(),
            content,
            gap: None,
            is_centered: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Lead {
    Bar,
    Mark(String),
    Fold(bool),
    Space(usize),
}

#[derive(Debug, PartialEq)]
pub enum Content {
    Heading {
        level: HeadingLevel,
        text: Text,
    },
    Paragraph(Text),
    Summary {
        text: Text,
        end: usize,
        is_open: bool,
    },
    Code(Code),
    Text(Code),
    Diagram(String),
    Table(Table),
    Facts(Facts),
    Pictures(Vec<Picture>),
    Strip(Vec<Picture>),
    Rule,
    Source(String),
}

impl Content {
    pub fn pictures(&self) -> Vec<&Picture> {
        match self {
            Content::Heading { text, .. }
            | Content::Paragraph(text)
            | Content::Summary { text, .. } => pictures_in(text).collect(),
            Content::Table(table) => table.rows.iter().flatten().flat_map(pictures_in).collect(),
            Content::Pictures(pictures) | Content::Strip(pictures) => pictures.iter().collect(),
            _ => Vec::new(),
        }
    }
}

fn pictures_in(text: &Text) -> impl Iterator<Item = &Picture> {
    text.pictures.iter().map(|(_, picture)| picture)
}

#[derive(Debug)]
pub struct Code {
    pub language: String,
    pub source: String,
    pub colored: OnceLock<Vec<Vec<Span<'static>>>>,
}

impl Code {
    pub fn plain(language: &str, source: &str) -> Code {
        Code {
            language: language.to_owned(),
            source: source.to_owned(),
            colored: OnceLock::new(),
        }
    }

    pub fn color(&self) {
        self.colored
            .get_or_init(|| code::painted(&self.language, &self.source));
    }
}

impl PartialEq for Code {
    fn eq(&self, other: &Code) -> bool {
        self.language == other.language && self.source == other.source
    }
}

#[derive(Default)]
pub struct Page {
    pub line: u32,
    line_starts: Vec<usize>,

    blocks: Vec<Block>,
    anchors: Vec<String>,
    lead: Vec<Lead>,

    lists: Vec<List>,
    details: Vec<usize>,
    centered: Vec<bool>,
    pub center_next: Option<bool>,

    open: Vec<Open>,

    code_size: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Element {
    List,
    Item,
    Quote,
    Details,
    Div,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Markdown,
    Html,
}

struct Open {
    element: Element,
    origin: Origin,
}

struct List {
    number: Option<u64>,
    is_loose: bool,
}

impl Page {
    pub fn of(source: &str) -> Page {
        let ends = source.match_indices('\n').map(|(at, _)| at + 1);

        Page {
            line: 1,
            line_starts: iter::once(0).chain(ends).collect(),
            ..Page::default()
        }
    }

    pub fn go_to(&mut self, byte: usize) {
        let line = self.line_starts.partition_point(|&start| start <= byte);

        self.line = u32::try_from(line).expect("a file has a size limit");
    }

    pub fn add(&mut self, content: Content) {
        self.push(content, Some(self.depth()));
    }

    pub fn add_tight(&mut self, text: Vec<Span<'static>>) {
        self.push(Content::Paragraph(text.into()), None);
    }

    pub fn add_strips(&mut self, rows: Vec<Vec<Picture>>) {
        for row in rows {
            self.add(Content::Strip(row));
        }
    }

    pub fn add_anchor(&mut self, name: String) {
        self.anchors.push(name);
    }

    pub fn add_inline(&mut self, inline: &mut Inline, level: Option<HeadingLevel>, is_tight: bool) {
        self.anchors.append(&mut inline.take_anchors());

        let parts = inline.take_parts();
        let count = parts.len();

        for (nth, part) in parts.into_iter().enumerate() {
            let is_last = nth + 1 == count;
            let gap = (is_last && !is_tight).then_some(self.depth());

            let content = match (part, level) {
                (Part::Pictures(pictures), _) => Content::Pictures(pictures),
                (Part::Text(text), Some(level)) => Content::Heading { level, text },
                (Part::Text(text), None) => Content::Paragraph(text),
            };

            self.push(content, gap);
        }
    }

    pub fn add_code(&mut self, info: &str, source: &str) {
        let language = info.split([' ', '\t', ',', '{']).next().unwrap_or_default();

        self.code_size += source.len();
        let has_colors = !language.is_empty() && self.code_size <= CODE_COLORED_MAX;

        let content = if language.eq_ignore_ascii_case(DIAGRAM_LANGUAGE) {
            Content::Diagram(source.to_owned())
        } else {
            Content::Code(Code {
                language: clean(language),
                source: source.to_owned(),
                colored: if has_colors {
                    OnceLock::new()
                } else {
                    code::painted("", source).into()
                },
            })
        };
        let gap = Some(self.depth());

        self.lead.push(Lead::Space(CODE_INDENT));
        self.push(content, gap);
        self.lead.pop();
    }

    fn push(&mut self, content: Content, gap: Option<usize>) {
        self.blocks.push(Block {
            anchors: mem::take(&mut self.anchors),
            lead: self.lead[..self.depth()].to_vec(),
            content,
            gap,
            is_centered: self.center_next.unwrap_or(self.is_in_center()),
            line: self.line,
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

    fn opens(&mut self, element: Element, origin: Origin) -> bool {
        if origin == Origin::Html && self.open.len() >= HTML_OPEN_MAX {
            return false;
        }

        self.open.push(Open { element, origin });

        true
    }

    pub fn start_list(&mut self, number: Option<u64>, origin: Origin) {
        if !self.opens(Element::List, origin) {
            return;
        }

        self.lists.push(List {
            number,
            is_loose: false,
        });
    }

    pub fn loosen_list(&mut self) {
        if let Some(list) = self.lists.last_mut() {
            list.is_loose = true;
        }
    }

    pub fn start_item(&mut self, origin: Origin) {
        if !self.opens(Element::Item, origin) {
            return;
        }

        let number = self.lists.last_mut().and_then(|list| list.number.as_mut());

        let mark = match number {
            Some(number) => {
                let mark = format!("{number}. ");
                *number = number.saturating_add(1);

                mark
            }
            None => BULLET.to_owned(),
        };

        self.lead.push(Lead::Mark(mark));
    }

    pub fn mark_task(&mut self, is_done: bool) {
        let Some(Lead::Mark(mark)) = self.lead.last_mut() else {
            return;
        };

        if mark == BULLET {
            mark.clear();
        }

        mark.push_str(if is_done { "☑ " } else { "☐ " });
    }

    pub fn start_quote(&mut self, kind: Option<BlockQuoteKind>, origin: Origin) {
        if !self.opens(Element::Quote, origin) {
            return;
        }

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

    pub fn start_div(&mut self, is_centered: Option<bool>) {
        if self.opens(Element::Div, Origin::Html) {
            let is_centered = is_centered.unwrap_or(self.is_in_center());
            self.centered.push(is_centered);
        }
    }

    fn is_in_center(&self) -> bool {
        self.centered.last().is_some_and(|is_centered| *is_centered)
    }

    pub fn start_details(&mut self, is_open: bool) {
        if !self.opens(Element::Details, Origin::Html) {
            return;
        }

        self.details.push(self.blocks.len());
        self.add(Content::Summary {
            text: vec![NO_SUMMARY.bold()].into(),
            end: usize::MAX,
            is_open,
        });
    }

    pub fn add_summary(&mut self, summary: Text) {
        if summary.spans.is_empty() {
            return;
        }

        let started = self.details.last() == self.blocks.len().checked_sub(1).as_ref();

        match self.blocks.last_mut().map(|block| &mut block.content) {
            Some(Content::Summary { text, .. }) if started => *text = summary,
            _ => self.add(Content::Paragraph(summary)),
        }
    }

    fn end_details(&mut self) {
        let blocks_end = self.blocks.len();
        let summary = self.details.pop().map(|summary| &mut self.blocks[summary]);

        if let Some(Block {
            content: Content::Summary { end, .. },
            ..
        }) = summary
        {
            *end = blocks_end;
        }
    }

    pub fn end(&mut self, element: Element, origin: Origin) {
        let ended = self
            .open
            .iter()
            .rev()
            .take_while(|open| origin == Origin::Markdown || open.origin == Origin::Html)
            .position(|open| open.element == element && open.origin == origin);

        for _ in 0..ended.map_or(0, |above| above + 1) {
            self.end_last();
        }
    }

    pub fn end_open_item(&mut self) {
        let is_open = self
            .open
            .iter()
            .rev()
            .take_while(|open| open.origin == Origin::Html && open.element != Element::List)
            .any(|open| open.element == Element::Item);

        if is_open {
            self.end(Element::Item, Origin::Html);
        }
    }

    pub fn is_in_html_item(&self) -> bool {
        let mut open = self.open.iter().rev();

        open.find(|open| open.element != Element::Div)
            .is_some_and(|open| open.element == Element::Item && open.origin == Origin::Html)
    }

    pub fn end_all(&mut self) {
        while !self.open.is_empty() {
            self.end_last();
        }
    }

    pub fn finish(mut self) -> Vec<Block> {
        self.end_all();

        self.blocks
    }

    fn end_last(&mut self) {
        match self.open.pop().map(|open| open.element) {
            Some(Element::List) => self.end_list(),
            Some(Element::Item | Element::Quote) => self.leave(),
            Some(Element::Details) => self.end_details(),
            Some(Element::Div) => _ = self.centered.pop(),
            None => {}
        }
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
