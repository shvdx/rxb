use std::{borrow::Cow, collections::HashMap, iter, ops::Range, sync::Arc};

use ratatui::text::{Line, Span};

use crate::{
    diagram::layout::shown_diagram,
    folds::Folds,
    img::{album::Album, kitty::Cells, picture::Room, shelf::cut_cols},
    link::{LinkCells, Target},
    markdown::{
        frame::Frame,
        inline::MUTED,
        laid::Laid,
        parts::{code_parts, content_parts, text_lines},
        table::spans_cols,
    },
    moves::Moves,
    page::{Block, CODE_INDENT, Code, Content, DIAGRAM_LANGUAGE, Lead},
};

pub const BAR: &str = "▎ ";
pub const OPEN: &str = "▼ ";
pub const CLOSED: &str = "▶ ";
const FOLD_COLS: usize = 2;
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
    pub seen: Option<Range<usize>>,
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
    pub seen: Option<Range<usize>>,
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
    assert!(room.cols > 0);

    let block = &blocks[index];
    let all_leads = leads(block, folds.is_open(index));
    let hidden = hidden_leads(&all_leads, room.cols);
    let lead = &all_leads[hidden..];

    let is_plain = lead.iter().all(|lead| matches!(lead, Lead::Bar));
    let cols = room_beside(lead, room).cols;

    let (lead, parts) = block_parts(&block.content, index, lead, room, strip_start, album);
    assert!(!parts.is_empty());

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

fn room_beside(lead: &[Lead], room: Room) -> Room {
    let lead_cols: usize = lead.iter().map(cols_of).sum();
    let has_marks = lead.iter().any(|lead| !matches!(lead, Lead::Space(_)));

    let cols = room.cols - lead_cols;

    Room {
        cols,
        wide_cols: if has_marks { cols } else { room.wide_cols },
        ..room
    }
}

fn block_parts<'a>(
    content: &Content,
    index: usize,
    lead: &'a [Lead],
    pane: Room,
    strip_start: usize,
    album: &mut Album,
) -> (&'a [Lead], Vec<Part>) {
    let room = room_beside(lead, pane);

    let outside = lead.strip_suffix(&[Lead::Space(CODE_INDENT)]);
    let has_frame = outside.is_some() && room.cols >= CODE_COLS_MIN;

    match content {
        Content::Code(code) => (lead, code_parts(code, room, has_frame, strip_start)),
        Content::Text(code) => (lead, text_lines(code, room.cols)),
        Content::Diagram(source) => {
            let outside = outside.unwrap_or(lead);
            let outside_room = room_beside(outside, pane);

            match shown_diagram(source, index, strip_start, outside_room, album) {
                Ok(parts) => (outside, parts),
                Err(reason) => {
                    let code = Code::plain(DIAGRAM_LANGUAGE, source);
                    let mut parts = reason.map_or_else(Vec::new, |it| wrap(&[it], room.cols));
                    parts.extend(code_parts(&code, room, has_frame, strip_start));

                    (lead, parts)
                }
            }
        }
        content => (lead, content_parts(content, strip_start, room, album)),
    }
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
        seen: part.seen,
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

impl Strip {
    pub fn by_half(start: usize, start_max: usize, cols: usize) -> Strip {
        let start = start.min(start_max);
        let step = cols / 2;

        Strip {
            start,
            start_max,

            previous: start.saturating_sub(step),
            next: (start + step).min(start_max),
        }
    }
}

impl Row {
    pub fn cols(&self) -> usize {
        cols_used(&self.line, &self.pictures)
    }

    pub fn content(&self) -> &[Span<'static>] {
        &self.line.spans[self.lead..]
    }

    pub fn starts_line(&self) -> bool {
        self.joint == Joint::NewLine
    }

    pub fn text(&self) -> String {
        let spans = self.content().iter();

        spans.map(|span| span.content.as_ref()).collect()
    }

    pub fn seen_of(&self, line: Line<'static>) -> Line<'static> {
        let Some(seen) = &self.seen else {
            return line;
        };

        let (lead, content) = line.spans.split_at(self.lead);
        let mut out = lead.to_vec();
        out.extend(cut_cols(content, seen));

        Line::from(out)
    }

    pub fn hidden_cols(&self) -> usize {
        self.seen.as_ref().map_or(0, |seen| seen.start)
    }

    pub fn lead_cols(&self) -> usize {
        spans_cols(&self.line.spans[..self.lead])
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

pub fn wrap(spans: &[Span<'static>], cols: usize) -> Vec<Part> {
    wrap_laid(&spans.into(), cols)
}

pub fn wrap_laid(laid: &Laid, cols: usize) -> Vec<Part> {
    let spans = laid.spans.iter();
    let text: String = spans.map(|span| span.content.as_ref()).collect();

    cut(laid, &text, &word_rows(&text, cols))
}

pub fn word_rows(text: &str, cols: usize) -> Vec<Range<usize>> {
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

pub fn cut(laid: &Laid, text: &str, rows: &[Range<usize>]) -> Vec<Part> {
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

    pub fn moved(self, moves: &Moves) -> Place {
        Place {
            block: moves.nearest(self.block),
            ..self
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
        wraps_code: false,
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
    use crate::{img::decode::measure, markdown::blocks};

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
                wraps_code: false,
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
