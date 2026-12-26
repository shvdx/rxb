use std::{borrow::Cow, collections::HashMap, iter, ops::Range, slice, sync::Arc};

use pulldown_cmark::HeadingLevel;
use ratatui::{
    style::{Style, Stylize},
    text::{Line, Span},
};

use crate::{
    folds::Folds,
    img::{
        album::Album,
        kitty::Cells,
        picture::Room,
        shelf::{diagram_parts, in_frame, shelf_parts, strip_parts},
    },
    link::{LinkCells, Target},
    markdown::{
        code,
        frame::{Edge, Frame},
        inline::{MUTED, Text},
        laid::{Laid, laid},
        table::spans_cols,
    },
    page::{Block, CODE_INDENT, Code, Content, DIAGRAM_LANGUAGE, Lead},
};

const BAR: &str = "▎ ";
const OPEN: &str = "▼ ";
const CLOSED: &str = "▶ ";
const FOLD_COLS: usize = 2;

const DIAGRAM_COLS_MIN: usize = 20;
const DIAGRAM_FRAME_ROWS: usize = 2;
const CODE_COLS_MIN: usize = 10;

#[derive(Debug, Default)]
pub struct Row {
    pub block: usize,
    pub joint: Joint,

    pub lead: usize,
    pub line: Line<'static>,
    pub pictures: Vec<Cells>,
    pub links: Vec<LinkCells>,

    pub strip: Option<Strip>,
    pub wide: Option<usize>,
    pub frame: Option<Frame>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Strip {
    pub start: usize,
    pub start_max: usize,

    pub previous: usize,
    pub next: usize,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Joint {
    #[default]
    NewLine,
    Space,
    None,
}

#[derive(Debug, Default)]
pub struct Part {
    pub joint: Joint,
    pub line: Line<'static>,
    pub pictures: Vec<Cells>,
    pub links: Vec<LinkCells>,

    pub strip: Option<Strip>,
    pub wide: Option<usize>,
    pub frame: Option<Frame>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Place {
    block: usize,
    offset: usize,
    count: usize,
}

pub fn rows(
    blocks: &[Block],
    wanted: Range<usize>,
    room: Room,
    album: &mut Album,
    strips: &HashMap<usize, usize>,
    folds: &Folds,
) -> Vec<Row> {
    let mut out = Vec::new();
    let mut index = wanted.start;

    while index < wanted.end {
        let start = strips.get(&index).copied().unwrap_or(0);
        out.extend(block_rows(blocks, index, room, album, start, folds));

        index = folds.next_shown(index);
    }

    out
}

pub fn block_rows(
    blocks: &[Block],
    index: usize,
    room: Room,
    album: &mut Album,
    strip_start: usize,
    folds: &Folds,
) -> Vec<Row> {
    let cols = room.cols;
    assert!(cols > 0);

    let block = &blocks[index];
    let all_leads = leads(block, folds.is_open(index));
    let hidden = hidden_leads(&all_leads, cols);
    let lead = &all_leads[hidden..];

    let lead_cols: usize = lead.iter().map(cols_of).sum();
    let has_marks = lead.iter().any(|lead| !matches!(lead, Lead::Space(_)));

    let cols = cols - lead_cols;
    let room = Room {
        cols,
        wide_cols: if has_marks { cols } else { room.wide_cols },
        ..room
    };

    let has_indent = lead.last() == Some(&Lead::Space(CODE_INDENT));
    let has_frame = has_indent && cols >= CODE_COLS_MIN;

    let parts = match &block.content {
        Content::Code(code) => code_parts(code, cols, has_frame),
        Content::Diagram(source) => {
            let shown = shown_diagram(source, index, strip_start, room, album);

            shown.unwrap_or_else(|reason| {
                let mut parts = reason.map_or_else(Vec::new, |reason| wrap(&[reason], cols));
                parts.extend(plain_code(DIAGRAM_LANGUAGE, source, cols, has_frame));

                parts
            })
        }
        content => content_parts(content, strip_start, room, album),
    };
    assert!(!parts.is_empty());

    let is_plain = lead.iter().all(|lead| matches!(lead, Lead::Bar));
    let shifts = if block.is_centered && is_plain {
        centering(&block.content, &parts, cols)
    } else {
        vec![0; parts.len()]
    };

    let rows = parts.into_iter().zip(shifts).enumerate();
    let mut out: Vec<Row> = rows
        .map(|(nth, (part, shift))| row(index, lead, nth == 0, shift, part))
        .collect();

    let next = folds.next_shown(index);

    if let Some(depth) = blocks[next - 1].gap
        && next < blocks.len()
    {
        out.push(gap_row(index, &block.lead[hidden.min(depth)..depth]));
    }

    out
}

fn gap_row(block: usize, lead: &[Lead]) -> Row {
    Row {
        block,
        lead: lead.len(),
        line: with_lead(lead, false, Line::default()),
        ..Row::default()
    }
}

fn centering(content: &Content, parts: &[Part], cols: usize) -> Vec<usize> {
    let is_shelf = matches!(content, Content::Pictures(_));
    let are_together = |a: &Part, b: &Part| is_shelf && a.cols() > 0 && b.cols() > 0;

    parts
        .chunk_by(are_together)
        .flat_map(|chunk| {
            let is_free = chunk.iter().all(|part| part.wide.is_none());
            let widest = chunk.iter().map(Part::cols).max().unwrap_or(0);
            let shift = cols.saturating_sub(widest) / 2;

            iter::repeat_n(if is_free { shift } else { 0 }, chunk.len())
        })
        .collect()
}

fn leads(block: &Block, is_open: bool) -> Cow<'_, [Lead]> {
    if !matches!(block.content, Content::Summary { .. }) {
        return Cow::Borrowed(&block.lead);
    }

    let mut leads = block.lead.clone();
    leads.push(Lead::Fold(is_open));

    Cow::Owned(leads)
}

fn row(block: usize, lead: &[Lead], is_first: bool, shift: usize, part: Part) -> Row {
    let lead = if part.wide.is_some() { &[] } else { lead };
    let lead_cols = lead.iter().map(cols_of).sum::<usize>() + shift;

    let mut line = with_lead(lead, is_first, Line::default());

    if shift > 0 {
        line.push_span(" ".repeat(shift));
    }

    let lead = line.spans.len();
    line.spans.extend(part.line.spans);

    let moved = |cells: Cells| Cells {
        at: cells.at + lead_cols,
        ..cells
    };

    let links = part.links.iter();

    Row {
        block,
        joint: part.joint,

        lead,
        line,

        pictures: part.pictures.into_iter().map(moved).collect(),
        links: links.map(|link| link.moved(lead_cols)).collect(),

        strip: part.strip,
        wide: part.wide,
        frame: part.frame.map(|frame| Frame {
            at: lead_cols - CODE_INDENT,
            ..frame
        }),
    }
}

fn cols_used(line: &Line, pictures: &[Cells]) -> usize {
    let end = pictures.iter().map(Cells::end).max().unwrap_or(0);

    line.width().max(end)
}

impl Row {
    pub fn cols(&self) -> usize {
        cols_used(&self.line, &self.pictures)
    }

    pub fn content(&self) -> &[Span<'static>] {
        &self.line.spans[self.lead..]
    }
}

impl Part {
    pub fn new_line(line: Line<'static>) -> Part {
        Part {
            line,
            ..Part::default()
        }
    }

    fn cols(&self) -> usize {
        cols_used(&self.line, &self.pictures)
    }
}

fn hidden_leads(leads: &[Lead], cols: usize) -> usize {
    let mut used = 0;

    for (index, lead) in leads.iter().enumerate().rev() {
        used += cols_of(lead);

        if used > cols / 2 {
            return index + 1;
        }
    }

    0
}

fn cols_of(lead: &Lead) -> usize {
    match lead {
        Lead::Bar => text::text_cols(BAR),
        Lead::Mark(mark) => text::text_cols(mark),
        Lead::Fold(_) => FOLD_COLS,
        Lead::Space(count) => *count,
    }
}

fn with_lead(leads: &[Lead], is_first: bool, line: Line<'static>) -> Line<'static> {
    let mut spans: Vec<Span> = leads
        .iter()
        .map(|lead| match lead {
            Lead::Bar => Span::styled(BAR, theme::rule()),
            Lead::Mark(mark) if is_first => Span::styled(mark.clone(), theme::muted()),
            Lead::Fold(is_open) if is_first => Span::raw(if *is_open { OPEN } else { CLOSED }),
            Lead::Mark(_) | Lead::Fold(_) | Lead::Space(_) => Span::raw(" ".repeat(cols_of(lead))),
        })
        .collect();

    spans.extend(line.spans);

    Line::from(spans)
}

fn content_parts(
    content: &Content,
    strip_start: usize,
    room: Room,
    album: &mut Album,
) -> Vec<Part> {
    let cols = room.cols;

    match content {
        Content::Heading { level, text } => heading(*level, text, room, album),
        Content::Paragraph(text) | Content::Summary { text, .. } => text_parts(text, room, album),
        Content::Table(table) => table
            .parts(room, album)
            .unwrap_or_else(|| source_parts(&table.source, cols)),
        Content::Facts(facts) => facts
            .parts(room, album)
            .unwrap_or_else(|| source_parts(&facts.source, cols)),
        Content::Pictures(pictures) => shelf_parts(pictures, room, album),
        Content::Strip(pictures) => strip_parts(pictures, strip_start, room, album),
        Content::Rule => vec![rule(cols, theme::rule())],
        Content::Source(source) => source_parts(source, cols),
        Content::Code(_) | Content::Diagram(_) => unreachable!("these have a frame"),
    }
}

fn shown_diagram(
    source: &str,
    block: usize,
    strip_start: usize,
    room: Room,
    album: &Album,
) -> Result<Vec<Part>, Option<Span<'static>>> {
    if !album.is_on || room.cols < DIAGRAM_COLS_MIN {
        return Err(None);
    }

    let inner = Room {
        rows: room.rows.saturating_sub(DIAGRAM_FRAME_ROWS).max(1),
        ..in_frame(room)
    };

    match album.show_diagram(block, inner) {
        Some(Ok(shown)) => Ok(diagram_parts(shown, strip_start, room)),
        Some(Err(reason)) => {
            let reason = format!("can't draw this diagram, {reason}");
            let reason = text::printable(&reason, 0).into_owned();

            Err(Some(Span::raw(reason).red()))
        }
        None => Ok(source
            .lines()
            .chain([""])
            .map(|_| Part::default())
            .collect()),
    }
}

fn text_parts(text: &Text, room: Room, album: &mut Album) -> Vec<Part> {
    if text.pictures.is_empty() {
        return wrap_laid(&laid(text, room, album), room.cols);
    }

    let mut out = Vec::new();
    let mut start = 0;

    let add_text = |out: &mut Vec<Part>, album: &mut Album, range| {
        let text = text.part(range);

        if !text.spans.is_empty() {
            out.extend(wrap_laid(&laid(&text, room, album), room.cols));
        }
    };

    for (at, picture) in &text.pictures {
        if album.is_tall(picture, room) {
            add_text(&mut out, album, start..*at);
            out.extend(shelf_parts(slice::from_ref(picture), room, album));

            start = at + 1;
        }
    }

    add_text(&mut out, album, start..text.spans.len());

    out
}

fn heading(level: HeadingLevel, text: &Text, room: Room, album: &mut Album) -> Vec<Part> {
    let style = match level {
        HeadingLevel::H1 | HeadingLevel::H2 => Style::new().bold().magenta(),
        HeadingLevel::H3 => Style::new().bold().blue(),
        HeadingLevel::H4 => Style::new().bold(),
        HeadingLevel::H5 | HeadingLevel::H6 => theme::muted().bold(),
    };

    let spans = text.spans.iter().map(|span| {
        let own = Style {
            fg: None,
            ..span.style
        };

        Span::styled(span.content.clone(), style.patch(own))
    });

    let text = Text {
        spans: spans.collect(),
        ..text.clone()
    };
    let mut parts = text_parts(&text, room, album);

    match level {
        HeadingLevel::H1 => parts.push(rule(room.cols, theme::muted())),
        HeadingLevel::H2 => parts.push(rule(room.cols, theme::rule())),
        _ => {}
    }

    parts
}

fn code_parts(code: &Code, cols: usize, has_frame: bool) -> Vec<Part> {
    match code.colored.get() {
        Some(lines) => code_lines(&code.language, lines, cols, has_frame),
        None => plain_code(&code.language, &code.source, cols, has_frame),
    }
}

fn plain_code(language: &str, source: &str, cols: usize, has_frame: bool) -> Vec<Part> {
    code_lines(language, &code::painted("", source), cols, has_frame)
}

fn code_lines(
    language: &str,
    lines: &[Vec<Span<'static>>],
    cols: usize,
    has_frame: bool,
) -> Vec<Part> {
    let text_cols = if has_frame { cols - CODE_INDENT } else { cols };
    let label = Span::styled(text::clip(language, text_cols).to_owned(), theme::muted());

    let code = lines.iter().flat_map(|line| {
        let source: String = line.iter().map(|span| span.content.as_ref()).collect();

        cut(&line[..].into(), &source, &text::breaks(&source, text_cols))
    });

    if !has_frame {
        let label = (!language.is_empty()).then(|| Part::new_line(label.into()));

        return label.into_iter().chain(code).collect();
    }

    let framed = |edge, part| Part {
        frame: Some(Frame {
            edge,
            at: 0,
            cols: cols + CODE_INDENT,
        }),
        ..part
    };

    let top = if language.is_empty() {
        Line::default()
    } else {
        label.into()
    };
    let mut parts = vec![framed(Edge::Top, Part::new_line(top))];

    parts.extend(code.map(|part| framed(Edge::Side, part)));
    parts.push(framed(Edge::Bottom, Part::default()));

    parts
}

fn rule(cols: usize, style: Style) -> Part {
    let line = Span::styled("─".repeat(cols), style);

    Part::new_line(Line::from(line))
}

fn source_parts(source: &str, cols: usize) -> Vec<Part> {
    source
        .split('\n')
        .flat_map(|line| {
            let line = text::printable(line, 0).into_owned();
            let breaks = text::breaks(&line, cols);

            cut(&[Span::raw(line.clone())][..].into(), &line, &breaks)
        })
        .collect()
}

pub fn wrap(spans: &[Span<'static>], cols: usize) -> Vec<Part> {
    wrap_laid(&spans.into(), cols)
}

pub fn wrap_laid(laid: &Laid, cols: usize) -> Vec<Part> {
    let spans = laid.spans.iter();
    let text: String = spans.map(|span| span.content.as_ref()).collect();

    cut(laid, &text, &word_rows(&text, cols))
}

fn word_rows(text: &str, cols: usize) -> Vec<Range<usize>> {
    assert!(cols > 0);

    let mut out = Vec::new();
    let mut line_start = 0;

    for line in text.split('\n') {
        let mut row = line_start..line_start;
        let mut used = 0;
        let mut word_start = line_start;

        for word in line.split(' ') {
            let word_end = word_start + word.len();
            let more = text::text_cols(&text[row.end..word_end]);

            if used + more <= cols {
                row.end = word_end;
                used += more;
            } else if !word.is_empty() {
                if !row.is_empty() {
                    out.push(row);
                }

                let mut parts = text::breaks(word, cols);
                let last = parts.pop().expect("a word has at least one part");

                out.extend(
                    parts
                        .into_iter()
                        .map(|part| word_start + part.start..word_start + part.end),
                );

                used = text::text_cols(&word[last.clone()]);
                row = word_start + last.start..word_end;
            }

            word_start = word_end + 1;
        }

        out.push(row);
        line_start += line.len() + 1;
    }

    out
}

fn cut(laid: &Laid, text: &str, rows: &[Range<usize>]) -> Vec<Part> {
    let mut spans = laid.spans.iter().enumerate().peekable();
    let mut span_start = 0;
    let mut joint = Joint::NewLine;
    let mut out = Vec::with_capacity(rows.len());

    for (nth, row) in rows.iter().enumerate() {
        let mut line = Vec::new();
        let mut pictures = Vec::new();
        let mut links = Vec::new();

        while let Some((at, span)) = spans.peek() {
            let span_end = span_start + span.content.len();
            let shown = row.start.max(span_start)..row.end.min(span_end);

            if !shown.is_empty() {
                let shown = shown.start - span_start..shown.end - span_start;
                pictures.extend(laid.cells(*at, &shown, &line));

                let part = &span.content[shown];
                let style = match span.style.fg {
                    Some(MUTED) => theme::muted(),
                    _ => span.style,
                };

                if let Some(target) = laid.link(*at) {
                    let start = spans_cols(&line);
                    let cols = start..start + text::text_cols(part);

                    add_link(&mut links, cols, target);
                }

                line.push(Span::styled(part.to_owned(), style));
            }

            if span_end > row.end {
                break;
            }

            span_start = span_end;
            spans.next();
        }

        out.push(Part {
            joint,
            line: Line::from(line),
            pictures,
            links,
            ..Part::default()
        });

        if let Some(next) = rows.get(nth + 1) {
            joint = joint_of(&text[row.end..next.start]);
        }
    }

    out
}

fn add_link(links: &mut Vec<LinkCells>, cols: Range<usize>, target: &Arc<Target>) {
    match links.last_mut() {
        Some(last) if last.cols.end == cols.start && Arc::ptr_eq(&last.target, target) => {
            last.cols.end = cols.end;
        }
        _ => links.push(LinkCells {
            cols,
            target: Arc::clone(target),
        }),
    }
}

fn joint_of(between: &str) -> Joint {
    if between.contains('\n') {
        Joint::NewLine
    } else if between.is_empty() {
        Joint::None
    } else {
        Joint::Space
    }
}

impl Place {
    pub fn at(top: usize, rows: &[Row]) -> Place {
        let Some(row) = rows.get(top) else {
            return Place::default();
        };

        let range = rows_of(rows, row.block);

        Place {
            block: row.block,
            offset: top - range.start,
            count: range.len(),
        }
    }

    pub fn top(self, rows: &[Row]) -> usize {
        let range = rows_of(rows, self.block);
        let offset = self.offset * range.len();

        range.start + offset.checked_div(self.count).unwrap_or(0)
    }
}

pub fn rows_of(rows: &[Row], block: usize) -> Range<usize> {
    let start = rows.partition_point(|row| row.block < block);
    let end = rows.partition_point(|row| row.block <= block);

    start..end
}

#[cfg(test)]
pub fn text_rows(blocks: &[Block], cols: usize) -> Vec<Row> {
    let room = Room {
        cols,
        wide_cols: cols,
        rows: 40,
        cell_ratio: 0.5,
    };

    all_rows(blocks, room, &mut Album::new(false))
}

#[cfg(test)]
pub fn all_rows(blocks: &[Block], room: Room, album: &mut Album) -> Vec<Row> {
    let folds = Folds::new(blocks);

    rows(
        blocks,
        0..blocks.len(),
        room,
        album,
        &HashMap::new(),
        &folds,
    )
}

#[cfg(test)]
mod tests {
    use ratatui::style::Stylize;

    use super::*;
    use crate::{diagram::Pen, load::measure, markdown::blocks};

    fn shown(source: &str, cols: usize) -> Vec<String> {
        text_rows(&blocks(source), cols)
            .iter()
            .map(|row| row.line.to_string())
            .collect()
    }

    #[test]
    fn words_wrap_and_long_ones_are_split() {
        assert_eq!(shown("one two three", 7), ["one two", "three"]);
        assert_eq!(shown("a abcdefghij b", 4), ["a", "abcd", "efgh", "ij b"]);
        assert_eq!(shown("one  \ntwo", 9), ["one", "two"]);
        assert_eq!(shown("❤️❤️❤️ 漢字", 4), ["❤️❤️", "❤️", "漢字"]);
        assert_eq!(shown("漢字", 1), ["漢", "字"]);
        assert_eq!(shown("a&#32;&#32;&#32;&#32;&#32;b", 3), ["a  ", "b"]);
    }

    #[test]
    fn styles_stay_on_their_words() {
        let rows = text_rows(&blocks("one **two three** `four`"), 7);
        let lines: Vec<Line> = rows.into_iter().map(|row| row.line).collect();

        let expected = [
            Line::from(vec!["one ".into(), "two".bold()]),
            Line::from("three".bold()),
            Line::from("four".yellow()),
        ];

        assert_eq!(lines, expected);
    }

    #[test]
    fn blocks_are_apart_and_source_keeps_its_lines() {
        assert_eq!(
            shown("---\na:\n  b\n---\n\n# c\n\n***", 4),
            ["---", "a:", "  b", "---", "", "c", "────", "", "────"]
        );
    }

    #[test]
    fn list_items_line_up_and_only_loose_ones_are_apart() {
        let tight = "9. one two three\n10. b\n    - [x] c d\n    - [ ] e\n    -\n\nend";
        let expected = [
            "9. one two",
            "   three",
            "10. b",
            "    ☑ c d",
            "    ☐ e",
            "    • ",
            "",
            "end",
        ];
        assert_eq!(shown(tight, 12), expected);

        let loose = "- a\n\n  b\n  - c\n\n- [x] d\n\nend";
        let expected = ["• a", "  ", "  b", "  ", "  • c", "", "☑ d", "", "end"];
        assert_eq!(shown(loose, 9), expected);
    }

    #[test]
    fn quotes_have_a_bar_that_ends_with_them() {
        let source = "> one two\n>\n> - a\n> > b\n\n> [!TIP]\n> c";
        let expected = [
            "▎ one",
            "▎ two",
            "▎ ",
            "▎ • a",
            "▎ ",
            "▎ ▎ b",
            "",
            "▎ Tip",
            "▎ c",
        ];

        assert_eq!(shown(source, 8), expected);
    }

    #[test]
    fn code_wraps_under_its_language() {
        assert_eq!(
            shown("- a\n\n  ```sh\n  ls -la b\n\n  c\n  ```\n\nend", 10),
            [
                "• a",
                "  ",
                "    sh",
                "    ls -la",
                "     b",
                "    ",
                "    c",
                "",
                "end"
            ]
        );
    }

    #[test]
    fn code_has_a_frame_where_there_is_room() {
        let rows = text_rows(&blocks("> ```sh\n> echo 12345678\n> ```\n\nend"), 16);
        let found: Vec<(String, Option<Edge>)> = rows
            .iter()
            .map(|row| (row.line.to_string(), row.frame.map(|frame| frame.edge)))
            .collect();

        let expected = [
            ("▎   sh", Some(Edge::Top)),
            ("▎   echo 12345", Some(Edge::Side)),
            ("▎   678", Some(Edge::Side)),
            ("▎   ", Some(Edge::Bottom)),
            ("", None),
            ("end", None),
        ];
        let expected = expected.map(|(line, edge)| (line.to_owned(), edge));

        assert_eq!(found, expected);

        let frame = rows[0].frame.expect("a frame");
        assert_eq!((frame.at, frame.cols), (2, 14));
        assert_eq!(rows[2].joint, Joint::None);

        let narrow = text_rows(&blocks("```sh\nls\n```"), 11);
        assert!(narrow.iter().all(|row| row.frame.is_none()));
    }

    #[test]
    fn diagrams_are_code_where_pictures_are_not_shown() {
        let expected = ["  mermaid", "  pie", "  \"a\": 1", "  "];

        assert_eq!(shown("```mermaid\npie\n\"a\": 1\n```", 40), expected);
    }

    #[test]
    fn a_broken_diagram_has_its_reason_above_its_code() {
        let blocks = blocks("```Mermaid\npie\n x y\n```");
        let mut album = Album::new(true);
        album.keep_diagram(0, Err("line 2: nothing".to_owned()));
        let room = Room {
            cols: 80,
            wide_cols: 80,
            rows: 40,
            cell_ratio: 0.5,
        };

        let rows = all_rows(&blocks, room, &mut album);
        let lines: Vec<String> = rows.iter().map(|row| row.line.to_string()).collect();

        assert_eq!(lines[0], "  can't draw this diagram, line 2: nothing");
        assert_eq!(lines[1..], ["  mermaid", "  pie", "   x y", "  "]);
    }

    #[test]
    fn a_wide_diagram_uses_the_pane_but_never_hides_a_bar() {
        let diagram = "```mermaid\nflowchart LR\nA --> B --> C --> D --> E\n```";
        let drawn = Pen::new(theme::tints()).draw("flowchart LR\nA --> B --> C --> D --> E");
        let mut album = Album::new(true);
        album.keep_diagram(0, drawn);
        let room = Room {
            cols: 40,
            wide_cols: 150,
            rows: 40,
            cell_ratio: 0.5,
        };
        let mut first = |source: &str| all_rows(&blocks(source), room, &mut album);

        let alone = first(diagram).swap_remove(1);
        assert_eq!(alone.wide, Some(alone.line.width()));
        assert!(alone.line.width() > 40);
        assert_eq!(alone.lead, 0);

        let quoted = first(&format!("> {}", diagram.replace('\n', "\n> "))).swap_remove(1);
        assert_eq!(quoted.wide, None);
        assert_eq!(quoted.line.width(), 40);
        assert!(quoted.line.to_string().starts_with(BAR));
    }

    #[test]
    fn a_narrow_pane_keeps_room_for_the_text() {
        assert_eq!(shown("> > > abc", 4), ["▎ ab", "▎ c"]);
        assert_eq!(shown("- a\n  - [x] b", 7), ["• a", "☑ b"]);
        assert_eq!(shown("- abc", 1), ["a", "b", "c"]);
    }

    #[test]
    fn pictures_share_rows_and_keep_their_captions() {
        let folder = tempfile::tempdir().expect("a temporary folder");
        for (name, height) in [("a.png", 48), ("b.png", 16)] {
            image::DynamicImage::new_rgb8(40, height)
                .save(folder.path().join(name))
                .expect("a saved picture");
        }

        let blocks = blocks("| one | two |\n|---|---|\n| ![](a.png) | ![](b.png) |");
        measure(&blocks, folder.path());
        let mut album = Album::new(true);
        let mut rows_in = |cols| {
            let room = Room {
                cols,
                wide_cols: cols,
                rows: 40,
                cell_ratio: 0.5,
            };

            all_rows(&blocks, room, &mut album)
        };

        let wide = rows_in(17);
        let counts: Vec<usize> = wide.iter().map(|row| row.pictures.len()).collect();
        assert_eq!(counts, [0, 2, 1, 1, 0, 0]);

        assert!(wide.iter().all(|row| row.line.width() == 17));
        assert!(wide[2].line.to_string().ends_with("│ two   │"));
        assert_eq!(wide[4].line.to_string(), "│ one   │       │");
        assert!(wide.iter().all(|row| row.strip.is_none()));

        let narrow = rows_in(16);
        assert!(narrow.iter().all(|row| row.strip.is_some()));
        assert_eq!(narrow.len(), wide.len() + 1);
    }

    #[test]
    fn a_new_width_keeps_the_place() {
        let blocks = blocks("one two three four\n\nfive six seven eight\n\nnine");
        let (wide, narrow) = (text_rows(&blocks, 40), text_rows(&blocks, 5));

        let five = Place::at(2, &wide);
        assert_eq!(narrow[five.top(&narrow)].line, "five".into());
        assert_eq!(Place::at(0, &[]).top(&narrow), 0);

        for top in 0..narrow.len() {
            let place = Place::at(top, &narrow);

            assert_eq!(wide[place.top(&wide)].block, narrow[top].block);
            assert_eq!(place.top(&narrow), top);
        }
    }
}
