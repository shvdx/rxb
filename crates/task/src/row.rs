use std::{ops::Range, rc::Rc};

use ratatui::text::{Line, Span};

use crate::text::{TAB, wrapped};

#[derive(Debug)]
pub struct Row {
    pub line: Line<'static>,
    pub text: Option<Text>,
    pub item: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub shown: String,
    pub lead: usize,

    source: Rc<str>,
    start: usize,
    unwritten: Vec<Range<usize>>,
    ends_source: bool,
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

    pub fn gap() -> Row {
        Row::new(Line::default(), 0..0)
    }

    pub fn new(line: Line<'static>, spans: Range<usize>) -> Row {
        let lead = line.spans[..spans.start].iter().map(Span::width).sum();
        let shown = line.spans[spans].iter().map(|span| span.content.as_ref());

        let shown: String = shown.collect();
        let source = shown.as_str().into();

        Row {
            text: Some(Text {
                shown,
                lead,

                source,
                start: 0,
                unwritten: Vec::new(),
                ends_source: false,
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
                text.source = written.clone();
                text.start = start;
                text.unwritten.push(0..part.hang);
            }

            start += count;

            row
        });

        rows.collect()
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

        Row {
            text: Some(Text {
                shown,
                lead,

                source: sources.join(" ").into(),
                start: 0,
                unwritten,
                ends_source: true,
            }),
            ..Row::bare(line)
        }
    }

    pub fn shown(&self) -> &str {
        self.text.as_ref().map_or("", |text| &text.shown)
    }
}

impl Text {
    fn source_range(&self, shown: Range<usize>) -> Range<usize> {
        let is_whole_end = self.ends_source && shown.end == self.shown.len();

        let start = self.source_at(shown.start, false);
        let end = if is_whole_end {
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

pub fn copied_text<'a>(marked: impl Iterator<Item = (&'a Text, Range<usize>)>) -> String {
    let mut lines: Vec<(&Text, Range<usize>)> = Vec::new();

    for (text, shown) in marked {
        let written = text.source_range(shown);

        match lines.last_mut() {
            Some((line, range)) if Rc::ptr_eq(&line.source, &text.source) => {
                range.end = written.end;
            }
            _ => lines.push((text, written)),
        }
    }

    let lines = lines.into_iter();
    let lines: Vec<&str> = lines.map(|(text, range)| &text.source[range]).collect();

    lines.join("\n").trim_end_matches(' ').to_owned()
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

        copied_text(marked.map(|(index, row)| {
            let start = if index == from.0 { from.1 } else { 0 };
            let end = if index == to.0 {
                to.1
            } else {
                row.shown().len()
            };

            (row.text.as_ref().unwrap(), start..end)
        }))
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

            assert_eq!(whole, source.trim_end_matches(' '), "{rows:?}");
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
