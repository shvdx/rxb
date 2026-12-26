use std::ops::Range;

use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};

use unicode_segmentation::GraphemeCursor;

use crate::rows::{Joint, Row};

const QUERY_SIZE_MAX: usize = 256;

#[derive(Default)]
pub struct Find {
    pub query: String,
    pub is_typing: bool,

    marks: Vec<Mark>,
    current: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct Mark {
    row: usize,
    hit: usize,
    range: Range<usize>,
}

impl Find {
    pub fn add(&mut self, text: &str) {
        add_to(&mut self.query, text);
    }

    pub fn search(&mut self, rows: &[Row]) {
        self.marks = marks(rows, &self.query);
        self.current = self.current.min(self.count().saturating_sub(1));
    }

    pub fn blocks(&self, rows: &[Row]) -> Vec<usize> {
        let marks = marks(rows, &self.query);
        let mut blocks: Vec<usize> = marks.iter().map(|mark| rows[mark.row].block).collect();
        blocks.dedup();

        blocks
    }

    fn count(&self) -> usize {
        self.marks.last().map_or(0, |mark| mark.hit + 1)
    }

    pub fn row(&self) -> Option<usize> {
        self.place().map(|(row, _)| row)
    }

    pub fn place(&self) -> Option<(usize, Range<usize>)> {
        let first = self.marks.partition_point(|mark| mark.hit < self.current);

        self.marks
            .get(first)
            .map(|mark| (mark.row, mark.range.clone()))
    }

    pub fn go_down_from(&mut self, row: usize) {
        let below = self.marks.partition_point(|mark| mark.row < row);

        self.current = self.marks.get(below).map_or(0, |mark| mark.hit);
    }

    pub fn go_next(&mut self, shown: &Range<usize>) {
        if !self.is_shown(shown) {
            self.go_down_from(shown.start);
        } else if self.current + 1 < self.count() {
            self.current += 1;
        } else {
            self.current = 0;
        }
    }

    pub fn go_back(&mut self, shown: &Range<usize>) {
        let above = if self.is_shown(shown) {
            self.current.checked_sub(1)
        } else {
            let above = self.marks.partition_point(|mark| mark.row < shown.start);
            above.checked_sub(1).map(|at| self.marks[at].hit)
        };

        self.current = above.unwrap_or(self.count().saturating_sub(1));
    }

    fn is_shown(&self, shown: &Range<usize>) -> bool {
        self.row().is_some_and(|row| shown.contains(&row))
    }

    pub fn painted(&self, index: usize, row: &Row) -> Line<'static> {
        let start = self.marks.partition_point(|mark| mark.row < index);
        let count = self.marks[start..].partition_point(|mark| mark.row == index);
        let marks = &self.marks[start..start + count];

        if marks.is_empty() {
            return row.line.clone();
        }

        let (lead, content) = row.line.spans.split_at(row.lead);
        let mut out = lead.to_vec();
        let mut span_start = 0;

        for span in content {
            let span_end = span_start + span.content.len();
            let mut at = span_start;

            for mark in marks {
                let lit = mark.range.start.max(at)..mark.range.end.min(span_end);

                if lit.is_empty() {
                    continue;
                }

                let mut add = |range: Range<usize>, style| {
                    let part = &span.content[range.start - span_start..range.end - span_start];
                    out.push(Span::styled(part.to_owned(), style));
                };

                if at < lit.start {
                    add(at..lit.start, span.style);
                }

                add(lit.clone(), lit_style(span.style, mark.hit == self.current));
                at = lit.end;
            }

            if at < span_end {
                let rest = &span.content[at - span_start..];
                out.push(Span::styled(rest.to_owned(), span.style));
            }

            span_start = span_end;
        }

        Line::from(out)
    }

    pub fn title(&self, cols: usize) -> Option<Line<'static>> {
        let place = (self.current + 1, self.count());

        query_title("/", &self.query, self.is_typing, place, cols)
    }
}

pub fn query_title(
    sign: &str,
    query: &str,
    is_typing: bool,
    (nth, count): (usize, usize),
    cols: usize,
) -> Option<Line<'static>> {
    if query.is_empty() && !is_typing {
        return None;
    }

    let caret = if is_typing { "▏" } else { "" };
    let place = match count {
        _ if query.is_empty() => String::new(),
        0 => "  no match".to_owned(),
        count => format!("  {nth}/{count}"),
    };

    let around = text::text_cols(&format!(" {sign}{caret}{place} "));
    let query = end_of(query, cols.saturating_sub(around));
    let style = Style::new().fg(Color::Reset);

    let line = Line::from(vec![
        Span::styled(format!(" {sign}"), style),
        Span::styled(query.to_owned(), style.bold()),
        Span::styled(format!("{caret}{place} "), style),
    ]);

    Some(line.right_aligned())
}

pub fn lit_style(style: Style, is_current: bool) -> Style {
    let tints = theme::tints();

    if !is_current {
        return style.bg(tints.found);
    }

    let [_, (yellow, text), ..] = tints.tab_bands;

    style.bg(yellow).fg(text)
}

pub fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    let found = text::matches(text, query).into_iter();

    found.map(|range| whole_symbols(text, range)).collect()
}

pub fn add_to(query: &mut String, text: &str) {
    for letter in text.chars() {
        if query.len() + letter.len_utf8() > QUERY_SIZE_MAX {
            break;
        }

        query.push(if letter.is_control() { ' ' } else { letter });
    }
}

fn end_of(text: &str, cols: usize) -> &str {
    let mut starts = text.char_indices().map(|(at, _)| at);

    starts
        .find(|&at| text::text_cols(&text[at..]) <= cols)
        .map_or("", |at| &text[at..])
}

fn marks(rows: &[Row], query: &str) -> Vec<Mark> {
    let mut out = Vec::new();

    if query.is_empty() {
        return out;
    }

    let mut text = String::new();
    let mut parts = Vec::new();
    let mut hit = 0;

    for (index, row) in rows.iter().enumerate() {
        match row.joint {
            Joint::NewLine => {
                add_marks(&text, &parts, query, &mut hit, &mut out);
                text.clear();
                parts.clear();
            }
            Joint::Space => text.push(' '),
            Joint::None => {}
        }

        let start = text.len();
        text.extend(row.content().iter().map(|span| span.content.as_ref()));
        parts.push((index, start..text.len()));
    }

    add_marks(&text, &parts, query, &mut hit, &mut out);

    out
}

fn add_marks(
    text: &str,
    parts: &[(usize, Range<usize>)],
    query: &str,
    hit: &mut usize,
    out: &mut Vec<Mark>,
) {
    let mut first = 0;

    for found in matches(text, query) {
        first += parts[first..].partition_point(|(_, part)| part.end <= found.start);

        let before = out.len();

        for (row, part) in &parts[first..] {
            if part.start >= found.end {
                break;
            }

            let range =
                found.start.max(part.start) - part.start..found.end.min(part.end) - part.start;

            if !range.is_empty() {
                out.push(Mark {
                    row: *row,
                    hit: *hit,
                    range,
                });
            }
        }

        *hit += usize::from(out.len() > before);
    }
}

fn whole_symbols(text: &str, range: Range<usize>) -> Range<usize> {
    let cursor = |at| GraphemeCursor::new(at, text.len(), true);
    let is_inside = |at| cursor(at).is_boundary(text, 0) == Ok(false);

    let start = if is_inside(range.start) {
        cursor(range.start).prev_boundary(text, 0)
    } else {
        Ok(None)
    };
    let end = if is_inside(range.end) {
        cursor(range.end).next_boundary(text, 0)
    } else {
        Ok(None)
    };

    start.ok().flatten().unwrap_or(range.start)..end.ok().flatten().unwrap_or(range.end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{markdown::blocks, rows::text_rows};

    fn found(source: &str, cols: usize, query: &str) -> Vec<(usize, String)> {
        let rows = text_rows(&blocks(source), cols);

        marks(&rows, query)
            .iter()
            .map(|mark| {
                let text: String = rows[mark.row]
                    .content()
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect();

                (mark.hit, text[mark.range.clone()].to_owned())
            })
            .collect()
    }

    fn parts(expected: &[(usize, &str)]) -> Vec<(usize, String)> {
        expected
            .iter()
            .map(|(hit, text)| (*hit, (*text).to_owned()))
            .collect()
    }

    #[test]
    fn matches_go_on_over_wrapped_rows() {
        let source = "- a pull **request** and a Pull request";
        let expected = [(0, "pull"), (0, "request"), (1, "Pull"), (1, "request")];
        assert_eq!(found(source, 9, "pull request"), parts(&expected));
        assert_eq!(found(source, 99, "Pull r"), parts(&[(0, "Pull r")]));

        let expected = [(0, "bcd"), (0, "efgh"), (0, "i")];
        assert_eq!(found("abcdefghij", 4, "bcdefghi"), parts(&expected));
    }

    #[test]
    fn matches_stay_in_their_line() {
        assert!(found("a  \nb\n\nc", 9, "a b").is_empty());
        assert!(found("a  \nb\n\nc", 9, "b c").is_empty());
        assert!(found("- a\n\n> b", 9, "•").is_empty());
        assert!(found("one two", 3, " ").is_empty());
        assert!(found("one", 9, "").is_empty());

        assert_eq!(found("❤️é漢 x", 9, "é漢"), parts(&[(0, "é漢")]));
        assert_eq!(found("a❤️b", 9, "❤"), parts(&[(0, "❤️")]));
        assert_eq!(found("👨‍👩‍👧 x", 9, "👩"), parts(&[(0, "👨‍👩‍👧")]));
        assert_eq!(found("aaaa", 9, "aa"), parts(&[(0, "aa"), (1, "aa")]));
    }

    #[test]
    fn a_painted_row_keeps_its_text_and_marks_every_match() {
        let rows = text_rows(&blocks("- ab**ab**ab"), 20);
        let mut find = Find::default();
        find.add("ba");
        find.search(&rows);

        let line = find.painted(0, &rows[0]);
        let tints = theme::tints();
        let lit: Vec<(&str, Color)> = line
            .spans
            .iter()
            .filter_map(|span| Some((span.content.as_ref(), span.style.bg?)))
            .collect();

        assert_eq!(line.to_string(), "• ababab");
        assert_eq!(
            lit,
            [
                ("b", tints.tab_bands[1].0),
                ("a", tints.tab_bands[1].0),
                ("b", tints.found),
                ("a", tints.found),
            ]
        );
    }

    #[test]
    fn next_and_back_go_around_and_start_from_what_is_shown() {
        let rows = text_rows(&blocks(&"x\n\n".repeat(5)), 9);
        let mut find = Find::default();
        find.add("x");
        find.search(&rows);

        find.go_back(&(0..3));
        assert_eq!(find.row(), Some(8));

        find.go_next(&(6..9));
        assert_eq!(find.row(), Some(0));

        find.go_next(&(3..6));
        assert_eq!(find.row(), Some(4));

        find.go_back(&(7..9));
        assert_eq!(find.row(), Some(6));

        find.go_down_from(9);
        assert_eq!(find.row(), Some(0));
    }

    #[test]
    fn the_title_keeps_the_end_of_a_long_query() {
        let mut find = Find::default();
        assert!(find.title(20).is_none());

        find.is_typing = true;
        find.add("one\ntwo");

        let title = |find: &Find, cols| find.title(cols).map(|line| line.to_string());
        assert_eq!(title(&find, 40).as_deref(), Some(" /one two▏  no match "));
        assert_eq!(title(&find, 17).as_deref(), Some(" /two▏  no match "));
        assert_eq!(title(&find, 3).as_deref(), Some(" /▏  no match "));

        find.add(&"é".repeat(QUERY_SIZE_MAX));
        assert!(find.query.len() <= QUERY_SIZE_MAX);
    }
}
