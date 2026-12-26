use std::ops::Range;

use pulldown_cmark::HeadingLevel;
use ratatui::{
    style::Style,
    text::{Line, Span},
};

use crate::{
    album::Album,
    inline::MUTED,
    kitty::Shown,
    page::{Block, Content, Lead},
    picture::{Picture, Room},
};

const BAR: &str = "▎ ";
const PICTURE_GAP: usize = 2;

#[derive(Debug)]
pub struct Row {
    pub block: usize,
    pub joint: Joint,

    pub lead: usize,
    pub line: Line<'static>,
    pub pictures: Vec<Shown>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joint {
    NewLine,
    Space,
    None,
}

#[derive(Debug)]
pub struct Part {
    pub joint: Joint,
    pub line: Line<'static>,
    pub pictures: Vec<Shown>,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Place {
    block: usize,
    offset: usize,
    count: usize,
}

pub fn rows(blocks: &[Block], room: Room, album: &mut Album) -> Vec<Row> {
    let cols = room.cols;
    assert!(cols > 0);

    let mut out = Vec::new();

    for (index, block) in blocks.iter().enumerate() {
        let hidden = hidden_leads(&block.lead, cols);
        let lead = &block.lead[hidden..];

        let lead_cols: usize = lead.iter().map(cols_of).sum();
        let room = Room {
            cols: cols - lead_cols,
            ..room
        };
        let parts = content_parts(&block.content, room, album);

        assert!(!parts.is_empty());

        out.extend(parts.into_iter().enumerate().map(|(nth, part)| Row {
            block: index,
            joint: part.joint,

            lead: lead.len(),
            line: with_lead(lead, nth == 0, part.line),
            pictures: part.pictures,
        }));

        if let Some(depth) = block.gap
            && index + 1 < blocks.len()
        {
            let lead = &block.lead[hidden.min(depth)..depth];

            out.push(Row {
                block: index,
                joint: Joint::NewLine,

                lead: lead.len(),
                line: with_lead(lead, false, Line::default()),
                pictures: Vec::new(),
            });
        }
    }

    out
}

impl Row {
    pub fn content(&self) -> &[Span<'static>] {
        &self.line.spans[self.lead..]
    }
}

impl Part {
    fn new_line(line: Line<'static>) -> Part {
        Part {
            joint: Joint::NewLine,
            line,
            pictures: Vec::new(),
        }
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
        Lead::Space(count) => *count,
    }
}

fn with_lead(leads: &[Lead], is_first: bool, line: Line<'static>) -> Line<'static> {
    let mut spans: Vec<Span> = leads
        .iter()
        .map(|lead| match lead {
            Lead::Bar => Span::styled(BAR, theme::rule()),
            Lead::Mark(mark) if is_first => Span::styled(mark.clone(), theme::muted()),
            Lead::Mark(_) | Lead::Space(_) => Span::raw(" ".repeat(cols_of(lead))),
        })
        .collect();

    spans.extend(line.spans);

    Line::from(spans)
}

fn content_parts(content: &Content, room: Room, album: &mut Album) -> Vec<Part> {
    let cols = room.cols;

    match content {
        Content::Heading { level, text } => heading(*level, text, cols),
        Content::Paragraph(text) => wrap(text, cols),
        Content::Code { language, lines } => code(language, lines, cols),
        Content::Table(table) => match table.lines(cols) {
            Some(lines) => lines.into_iter().map(Part::new_line).collect(),
            None => source_parts(&table.source, cols),
        },
        Content::Pictures(pictures) => shelf_parts(pictures, room, album),
        Content::Rule => vec![rule(cols)],
        Content::Source(source) => source_parts(source, cols),
    }
}

fn heading(level: HeadingLevel, text: &[Span<'static>], cols: usize) -> Vec<Part> {
    let style = match level {
        HeadingLevel::H1 | HeadingLevel::H2 => Style::new().bold().magenta(),
        _ => Style::new().bold(),
    };

    let text: Vec<Span> = text
        .iter()
        .map(|span| {
            let own = Style {
                fg: None,
                ..span.style
            };

            Span::styled(span.content.clone(), style.patch(own))
        })
        .collect();

    let mut parts = wrap(&text, cols);

    if level == HeadingLevel::H1 {
        parts.push(rule(cols));
    }

    parts
}

fn code(language: &str, lines: &[Vec<Span<'static>>], cols: usize) -> Vec<Part> {
    let mut out = Vec::new();

    if !language.is_empty() {
        out.extend(wrap(
            &[Span::styled(language.to_owned(), theme::muted())],
            cols,
        ));
    }

    for line in lines {
        let source: String = line.iter().map(|span| span.content.as_ref()).collect();
        out.extend(cut(line, &source, &text::breaks(&source, cols)));
    }

    out
}

fn shelf_parts(pictures: &[Picture], room: Room, album: &mut Album) -> Vec<Part> {
    let mut out = Vec::new();
    let mut shelf: Vec<Framed> = Vec::new();
    let mut used = 0;

    for picture in pictures {
        let framed = framed(picture, room, album);

        if !shelf.is_empty() && used + PICTURE_GAP + framed.cols > room.cols {
            out.extend(side_by_side(&shelf));
            out.push(Part::new_line(Line::default()));

            shelf.clear();
        }

        used = if shelf.is_empty() {
            framed.cols
        } else {
            used + PICTURE_GAP + framed.cols
        };
        shelf.push(framed);
    }

    out.extend(side_by_side(&shelf));

    out
}

struct Framed {
    cols: usize,
    shown: Option<Shown>,
    lines: Vec<Line<'static>>,
}

fn framed(picture: &Picture, room: Room, album: &mut Album) -> Framed {
    let shown = album.show(picture, room);

    let (cols, mut lines) = match shown {
        Some(shown) => (shown.cols.into(), shown.lines()),
        None => {
            let label = Span::styled(picture.label.clone(), Style::new().fg(MUTED));
            let cols = text::text_cols(&label.content).clamp(1, room.cols);

            (cols, lines_of(&[label], cols))
        }
    };

    if !picture.caption.is_empty() {
        lines.extend(lines_of(&picture.caption, cols));
    }

    Framed { cols, shown, lines }
}

fn lines_of(spans: &[Span<'static>], cols: usize) -> Vec<Line<'static>> {
    wrap(spans, cols)
        .into_iter()
        .map(|part| part.line)
        .collect()
}

fn side_by_side(shelf: &[Framed]) -> Vec<Part> {
    let height = shelf.iter().map(|framed| framed.lines.len()).max();

    (0..height.unwrap_or(0))
        .map(|nth| {
            let mut spans = Vec::new();
            let mut pictures = Vec::new();
            let mut blank = 0;

            for framed in shelf {
                let line = framed.lines.get(nth).map_or(&[][..], |line| &line.spans);
                let used: usize = line.iter().map(|span| text::text_cols(&span.content)).sum();

                if used > 0 {
                    spans.push(Span::raw(" ".repeat(blank)));
                    spans.extend_from_slice(line);
                    blank = 0;
                }

                blank += framed.cols.saturating_sub(used) + PICTURE_GAP;

                pictures.extend(framed.shown.filter(|shown| nth < shown.rows.into()));
            }

            Part {
                pictures,
                ..Part::new_line(Line::from(spans))
            }
        })
        .collect()
}

fn rule(cols: usize) -> Part {
    let line = Span::styled("─".repeat(cols), theme::rule());

    Part::new_line(Line::from(line))
}

fn source_parts(source: &str, cols: usize) -> Vec<Part> {
    source
        .split('\n')
        .flat_map(|line| {
            let line = text::printable(line, 0).into_owned();
            let breaks = text::breaks(&line, cols);

            cut(&[Span::raw(line.clone())], &line, &breaks)
        })
        .collect()
}

pub fn wrap(spans: &[Span<'static>], cols: usize) -> Vec<Part> {
    let text: String = spans.iter().map(|span| span.content.as_ref()).collect();

    cut(spans, &text, &word_rows(&text, cols))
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

fn cut(spans: &[Span<'static>], text: &str, rows: &[Range<usize>]) -> Vec<Part> {
    let mut spans = spans.iter().peekable();
    let mut span_start = 0;
    let mut joint = Joint::NewLine;
    let mut out = Vec::with_capacity(rows.len());

    for (nth, row) in rows.iter().enumerate() {
        let mut line = Vec::new();

        while let Some(span) = spans.peek() {
            let span_end = span_start + span.content.len();
            let shown = row.start.max(span_start)..row.end.min(span_end);

            if !shown.is_empty() {
                let part = &span.content[shown.start - span_start..shown.end - span_start];
                let style = match span.style.fg {
                    Some(MUTED) => theme::muted(),
                    _ => span.style,
                };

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
            pictures: Vec::new(),
        });

        if let Some(next) = rows.get(nth + 1) {
            joint = joint_of(&text[row.end..next.start]);
        }
    }

    out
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

fn rows_of(rows: &[Row], block: usize) -> Range<usize> {
    let start = rows.partition_point(|row| row.block < block);
    let end = rows.partition_point(|row| row.block <= block);

    start..end
}

#[cfg(test)]
pub fn text_rows(blocks: &[Block], cols: usize) -> Vec<Row> {
    let room = Room {
        cols,
        rows: 40,
        cell_ratio: 0.5,
    };

    rows(blocks, room, &mut Album::new("".as_ref(), false))
}

#[cfg(test)]
mod tests {
    use ratatui::style::Stylize;

    use super::*;
    use crate::markdown::blocks;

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
        let mut album = Album::new(folder.path(), true);
        let mut rows_in = |cols| {
            let room = Room {
                cols,
                rows: 40,
                cell_ratio: 0.5,
            };

            rows(&blocks, room, &mut album)
        };

        let wide = rows_in(12);
        let counts: Vec<usize> = wide.iter().map(|row| row.pictures.len()).collect();
        assert_eq!(counts, [2, 1, 1, 0]);

        let used: Vec<usize> = wide.iter().map(|row| row.line.width()).collect();
        assert_eq!(used, [12, 10, 5, 3]);
        assert!(wide[1].line.to_string().ends_with("  two"));
        assert_eq!(wide[3].line.to_string(), "one");

        let counts: Vec<usize> = rows_in(11).iter().map(|row| row.pictures.len()).collect();
        assert_eq!(counts, [1, 1, 1, 0, 0, 1, 0]);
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
