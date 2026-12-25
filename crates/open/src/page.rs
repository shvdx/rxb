use pulldown_cmark::{BlockQuoteKind, CodeBlockKind, HeadingLevel};
use ratatui::{style::Stylize, text::Span};

use crate::{code, markdown::clean, table::Table};

pub const CODE_INDENT: usize = 2;
pub const CODE_COLORED_MAX: usize = 256 * 1024;
pub const LEADS_MAX: usize = 32;
const BULLET: &str = "• ";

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
    Code {
        language: String,
        lines: Vec<Vec<Span<'static>>>,
    },
    Table(Table),
    Rule,
    Source(String),
}

#[derive(Default)]
pub struct Page {
    pub blocks: Vec<Block>,
    lead: Vec<Lead>,
    lists: Vec<List>,
    code_size: usize,
}

struct List {
    number: Option<u64>,
    is_loose: bool,
}

impl Page {
    pub fn add(&mut self, content: Content) {
        self.push(content, Some(self.depth()));
    }

    pub fn add_tight(&mut self, text: Vec<Span<'static>>) {
        self.push(Content::Paragraph(text), None);
    }

    pub fn add_code(&mut self, kind: &CodeBlockKind, source: &str) {
        let info = match kind {
            CodeBlockKind::Fenced(info) => info.as_ref(),
            CodeBlockKind::Indented => "",
        };
        let language = info.split([' ', '\t', ',', '{']).next().unwrap_or_default();

        self.code_size += source.len();
        let painted_as = if self.code_size <= CODE_COLORED_MAX {
            language
        } else {
            ""
        };

        let content = Content::Code {
            language: clean(language),
            lines: code::painted(painted_as, source),
        };
        let gap = Some(self.depth());

        self.lead.push(Lead::Space(CODE_INDENT));
        self.push(content, gap);
        self.lead.pop();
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

    pub fn start_list(&mut self, number: Option<u64>) {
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

    pub fn start_item(&mut self) {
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

    pub fn mark_task(&mut self, is_done: bool) {
        let Some(Lead::Mark(mark)) = self.lead.last_mut() else {
            return;
        };

        if mark == BULLET {
            mark.clear();
        }

        mark.push_str(if is_done { "☑ " } else { "☐ " });
    }

    pub fn start_quote(&mut self, kind: Option<BlockQuoteKind>) {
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

    pub fn leave(&mut self) {
        if matches!(self.lead.last(), Some(Lead::Mark(_))) {
            self.add_tight(Vec::new());
        }

        self.lead.pop();

        let depth = self.depth();

        if let Some(gap) = self.blocks.last_mut().and_then(|block| block.gap.as_mut()) {
            *gap = depth.min(*gap);
        }
    }

    pub fn end_list(&mut self) {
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
