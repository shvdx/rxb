use std::{iter, ops::Range, rc::Rc};

use ::text::{Selection, line_cols};
use open::MarkdownSpot;
use ratatui::text::{Line, Span};

use crate::{
    drawn::Drawn,
    text::{TAB, wrapped},
};

pub struct Row {
    pub line: Line<'static>,
    pub text: Option<Text>,
    pub item: Option<usize>,
}

pub struct Text {
    pub shown: String,
    pub lead: usize,
    origin: Origin,
}

enum Origin {
    Written(Written),
    Markdown { drawn: Rc<Drawn>, line: usize },
}

pub struct Written {
    source: Rc<str>,
    start: usize,
    unwritten: Vec<Range<usize>>,
    ends_source: bool,
}

pub enum Piece<'a> {
    Written {
        from: &'a Written,
        range: Range<usize>,
    },
    Markdown {
        drawn: &'a Rc<Drawn>,
        selection: Selection<MarkdownSpot>,
    },
}

pub struct Cell<'a> {
    pub shown: &'a str,
    pub source: &'a str,
}

impl Row {
    pub fn bare(line: impl Into<Line<'static>>) -> Row {
        Row {
            line: line.into(),
            text: None,
            item: None,
        }
    }

    pub fn hint(text: &'static str) -> Row {
        Row::bare(Line::styled(text, theme::muted()))
    }

    pub fn gap() -> Row {
        Row::new(Line::default(), 0..0)
    }

    pub fn new(line: Line<'static>, spans: Range<usize>) -> Row {
        let lead = line.spans[..spans.start].iter().map(Span::width).sum();
        let shown = line.spans[spans].iter().map(|span| span.content.as_ref());
        let shown: String = shown.collect();

        let written = Written {
            source: shown.as_str().into(),
            start: 0,
            unwritten: Vec::new(),
            ends_source: false,
        };

        Row {
            text: Some(Text {
                shown,
                lead,
                origin: Origin::Written(written),
            }),
            ..Row::bare(line)
        }
    }

    pub fn indented(text: String) -> Row {
        let line = Line::from(vec![Span::from(" "), Span::from(text)]);

        Row::new(line, 1..2)
    }

    pub fn bold(mut self) -> Row {
        self.line.style = self.line.style.bold();

        self
    }

    pub fn ended_at(mut self, kept: usize, mark: &'static str) -> Row {
        if let Some(text) = &mut self.text {
            text.shown.truncate(kept);
            self.line = Row::indented(format!("{}{mark}", text.shown)).line;
        }

        self
    }

    pub fn wrapped(source: &str, width: usize, row: impl Fn(String) -> Row) -> Vec<Row> {
        let written: Rc<str> = source.into();
        let mut start = 0;

        let rows = wrapped(source, width).into_iter().map(|part| {
            let count = part.text.len() - part.hang;
            let mut row = row(part.text);

            if let Some(text) = &mut row.text {
                let unwritten = 0..part.hang;

                text.origin = Origin::Written(Written {
                    source: written.clone(),
                    start,
                    unwritten: iter::once(unwritten).collect(),
                    ends_source: false,
                });
            }

            start += count;

            row
        });

        rows.collect()
    }

    pub fn markdown(drawn: &Rc<Drawn>, lead: &[Span<'static>]) -> Vec<Row> {
        if drawn.lines.is_empty() {
            return Row::plain(drawn, lead);
        }

        let lines = drawn.lines.iter().enumerate();

        let rows = lines.map(|(index, line)| {
            let mut line = line.clone();
            line.spans.splice(..0, lead.iter().cloned());

            let spans = lead.len()..line.spans.len();
            let mut row = Row::new(line, spans);

            if let Some(text) = &mut row.text {
                text.origin = Origin::Markdown {
                    drawn: drawn.clone(),
                    line: index,
                };
            }

            row
        });

        rows.collect()
    }

    fn plain(drawn: &Drawn, lead: &[Span<'static>]) -> Vec<Row> {
        let row = |text: String| {
            let spans = [lead, &[Span::from(text)]].concat();

            Row::new(spans.into(), lead.len()..lead.len() + 1)
        };
        let lines = drawn.source.lines();

        lines
            .flat_map(|line| Row::wrapped(line, drawn.cols, row))
            .collect()
    }

    pub fn cells(line: Line<'static>, lead: usize, cells: &[Cell]) -> Row {
        let mut shown = String::new();
        let mut unwritten = Vec::new();

        for cell in cells {
            let written = shown.len() + cell.source.len() + 1;

            shown.push_str(cell.shown);

            if written < shown.len() {
                unwritten.push(written..shown.len());
            }
        }

        let sources: Vec<&str> = cells.iter().map(|cell| cell.source).collect();
        let written = Written {
            source: sources.join(" ").into(),
            start: 0,
            unwritten,
            ends_source: true,
        };

        Row {
            text: Some(Text {
                shown,
                lead,
                origin: Origin::Written(written),
            }),
            ..Row::bare(line)
        }
    }

    pub fn shown(&self) -> &str {
        self.text.as_ref().map_or("", |text| &text.shown)
    }
}

impl Written {
    fn range(&self, shown: Range<usize>, is_whole_end: bool) -> Range<usize> {
        let start = self.source_at(shown.start, false);
        let end = if self.ends_source && is_whole_end {
            self.source.len()
        } else {
            self.source_at(shown.end, true)
        };

        start..end.max(start)
    }

    fn source_at(&self, shown: usize, is_end: bool) -> usize {
        let skipped = self.unwritten.iter().map(|gap| {
            let end = shown.min(gap.end);
            end.saturating_sub(gap.start)
        });
        let target = self.start + shown - skipped.sum::<usize>();

        let mut used = 0;

        for (at, letter) in self.source.char_indices() {
            if used >= target {
                return at;
            }

            used += shown_len(letter);

            if used > target {
                return if is_end { at + letter.len_utf8() } else { at };
            }
        }

        self.source.len()
    }
}

fn shown_len(letter: char) -> usize {
    match letter {
        '\t' => TAB.len(),
        _ if letter.is_control() => 1,
        _ => letter.len_utf8(),
    }
}

pub fn pieces<'a>(marked: impl Iterator<Item = (&'a Text, Range<usize>)>) -> Vec<Piece<'a>> {
    let mut pieces = Vec::new();

    for (text, shown) in marked {
        let next = Piece::new(text, shown);

        match (pieces.last_mut(), next) {
            (
                Some(Piece::Written { from, range }),
                Piece::Written {
                    from: next,
                    range: more,
                },
            ) if Rc::ptr_eq(&from.source, &next.source) => {
                range.end = more.end;
            }
            (
                Some(Piece::Markdown { drawn, selection }),
                Piece::Markdown {
                    drawn: next,
                    selection: more,
                },
            ) if Rc::ptr_eq(drawn, next) => {
                selection.head = more.head;
            }
            (_, next) => pieces.push(next),
        }
    }

    pieces
}

pub fn copied_text(pieces: &[Piece]) -> String {
    let texts: Vec<String> = pieces.iter().filter_map(Piece::text).collect();

    texts.join("\n").trim_end_matches(' ').to_owned()
}

pub fn marked_cols(pieces: &[Piece], text: &Text, shown: &Range<usize>) -> Option<Range<usize>> {
    let cols = match &text.origin {
        Origin::Written(_) => cols_in(&text.shown, shown),
        Origin::Markdown { drawn, line } => {
            let selection = pieces.iter().find_map(|piece| piece.selection_in(drawn))?;

            drawn.markdown.selected_cols(selection, *line)?
        }
    };

    (!cols.is_empty()).then(|| text.lead + cols.start..text.lead + cols.end)
}

fn cols_in(shown: &str, bytes: &Range<usize>) -> Range<usize> {
    line_cols(&shown[..bytes.start])..line_cols(&shown[..bytes.end])
}

impl<'a> Piece<'a> {
    fn new(text: &'a Text, shown: Range<usize>) -> Piece<'a> {
        let is_whole_end = shown.end == text.shown.len();

        match &text.origin {
            Origin::Written(from) => Piece::Written {
                from,
                range: from.range(shown, is_whole_end),
            },
            Origin::Markdown { drawn, line } => {
                let cols = cols_in(&text.shown, &shown);
                let last = if is_whole_end {
                    usize::MAX
                } else {
                    cols.end.saturating_sub(1)
                };

                let spot = |col| drawn.markdown.spot_at(*line, Some(col));
                let selection = Selection {
                    anchor: spot(cols.start),
                    head: spot(last),
                };

                Piece::Markdown { drawn, selection }
            }
        }
    }

    fn text(&self) -> Option<String> {
        match self {
            Piece::Written { from, range } => Some(from.source[range.clone()].to_owned()),
            Piece::Markdown { drawn, selection } => {
                let text = drawn.markdown.selected_text(selection);

                (!text.is_empty()).then_some(text)
            }
        }
    }

    fn selection_in(&self, shown: &Rc<Drawn>) -> Option<&Selection<MarkdownSpot>> {
        match self {
            Piece::Markdown { drawn, selection } if Rc::ptr_eq(drawn, shown) => Some(selection),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(source: &str, width: usize) -> Vec<Row> {
        Row::wrapped(source, width, |text| {
            Row::new(vec![Span::from(text)].into(), 0..1)
        })
    }

    fn copied(rows: &[Row], from: (usize, usize), to: (usize, usize)) -> String {
        let marked = rows.iter().enumerate().skip(from.0).take(to.0 + 1 - from.0);

        copied_text(&pieces(marked.map(|(index, row)| {
            let start = if index == from.0 { from.1 } else { 0 };
            let end = if index == to.0 {
                to.1
            } else {
                row.shown().len()
            };

            (row.text.as_ref().unwrap(), start..end)
        })))
    }

    #[test]
    fn wrapped_lines_are_copied_as_written() {
        for (source, width) in [
            ("fix the crash when it starts", 8),
            ("  - fix the crash when it starts", 14),
            ("\tif a:\treturn  b  c", 12),
            ("averyveryverylongword 漢字漢字漢字", 6),
            ("    ", 3),
            ("", 4),
        ] {
            let rows = rows(source, width);
            let last = rows.len() - 1;
            let whole = copied(&rows, (0, 0), (last, rows[last].shown().len()));

            assert_eq!(whole, source.trim_end_matches(' '));
        }
    }

    #[test]
    fn a_part_of_a_wrapped_line_has_no_added_indent() {
        let list = rows("- fix the crash", 10);
        assert_eq!(list[1].shown(), "  crash");
        assert_eq!(copied(&list, (0, 6), (1, 4)), "the cr");
        assert_eq!(copied(&list, (1, 0), (1, 7)), "crash");

        let code = rows("\tif a", 20);
        assert_eq!(copied(&code, (0, 2), (0, 6)), "\tif");
        assert_eq!(copied(&code, (0, 0), (0, 3)), "\t");
    }

    #[test]
    fn cells_are_copied_without_their_padding() {
        let cells = [("APP-4    ", "APP-4"), ("Fix th…", "Fix the crash")];
        let cells = cells.map(|(shown, source)| Cell { shown, source });
        let row = [Row::cells(Line::default(), 3, &cells)];
        let end = row[0].shown().len();

        assert_eq!(row[0].shown(), "APP-4    Fix th…");
        assert_eq!(copied(&row, (0, 0), (0, end)), "APP-4 Fix the crash");
        assert_eq!(copied(&row, (0, 0), (0, 7)), "APP-4");
        assert_eq!(copied(&row, (0, 7), (0, 12)), "Fix");
        assert_eq!(copied(&row, (0, 6), (0, 8)), "");

        let tab = Cell {
            shown: "a\tb",
            source: "a\tb",
        };
        let row = [Row::cells(Line::default(), 3, &[tab])];
        assert_eq!(copied(&row, (0, 0), (0, 3)), "a\tb");
    }
}
