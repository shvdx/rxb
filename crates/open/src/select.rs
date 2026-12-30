use std::ops::Range;

use ratatui::text::Span;

use crate::{
    link::addresses_in,
    markdown::frame::Edge,
    rows::{BAR, Joint, Row, rows_of},
};

const BORDERS: &str = "─│╭╮╰╯├┤┬┴┼";
const PICTURE_ROOM: char = '\u{a0}';

pub type Spot = text::Spot<(usize, usize)>;
pub type Selection = text::Selection<Spot>;

pub fn spot_at(rows: &[Row], index: usize, col: Option<usize>) -> Spot {
    let row = &rows[index];
    let nth = index - rows_of(rows, row.block).start;

    let col = col.and_then(|col| col.checked_sub(row.lead_cols()));
    let col = col.map(|col| col.saturating_add(row.hidden_cols()));

    text::Spot::at((row.block, nth), &row.text(), col)
}

pub fn address_at(rows: &[Row], spot: Spot) -> Option<String> {
    let goes_on = |row: &&Row| row.joint == Joint::None;
    let index = index_of(rows, spot);

    let start = index - rows[1..=index].iter().rev().take_while(goes_on).count();
    let end = index + rows[index + 1..].iter().take_while(goes_on).count();

    let before: String = rows[start..index].iter().map(Row::text).collect();
    let after: String = rows[index..=end].iter().map(Row::text).collect();

    let at = before.len() + spot.start;
    let line = before + &after;
    let mut addresses = addresses_in(&line).into_iter();

    addresses
        .find(|address| address.contains(&at))
        .map(|address| line[address].to_owned())
}

fn index_of(rows: &[Row], spot: Spot) -> usize {
    let (block, nth) = spot.row;
    let index = rows_of(rows, block).start + nth;

    index.min(rows.len().saturating_sub(1))
}

pub fn selected_cols(rows: &[Row], selection: &Selection, index: usize) -> Option<Range<usize>> {
    let bytes = bytes_in(rows, selection, index)?;
    let row = &rows[index];

    if is_edge(row) {
        return None;
    }

    let text = row.text();
    let room = row.seen.as_ref().map_or(usize::MAX, Range::len);
    let col = |at: usize| {
        let col = text::text_cols(&text[..at]).saturating_sub(row.hidden_cols());

        row.lead_cols() + col.min(room)
    };

    Some(col(bytes.start)..col(bytes.end))
}

fn bytes_in(rows: &[Row], selection: &Selection, index: usize) -> Option<Range<usize>> {
    let text = rows.get(index)?.text();
    let on_row = |spot: Spot| spot.on(index_of(rows, spot));
    let selection = text::Selection {
        anchor: on_row(selection.anchor),
        head: on_row(selection.head),
    };

    selection.bytes(index, &text)
}

pub fn selected_text(rows: &[Row], selection: &Selection) -> String {
    let (first, last) = selection.ends();
    let (first, last) = (index_of(rows, first), index_of(rows, last));
    let mut out = String::new();

    for index in first..=last {
        let row = &rows[index];
        let bytes = bytes_in(rows, selection, index).unwrap_or_default();

        let is_whole = bytes.start == 0 && first < last;
        let Some(text) = words(row, &bytes) else {
            continue;
        };

        if index > first {
            out.push_str(match row.joint {
                Joint::NewLine => "\n",
                Joint::Space => " ",
                Joint::None => "",
            });
        }

        if is_whole {
            out.push_str(&mark(row));
        }

        out.push_str(&text);
    }

    out.trim_matches('\n').to_owned()
}

fn words(row: &Row, bytes: &Range<usize>) -> Option<String> {
    let is_picture = row.strip.is_some() && row.seen.is_none();

    if is_edge(row) || is_picture {
        return None;
    }

    let mut cells = vec![String::new()];
    let mut start = 0;

    for span in row.content() {
        let end = start + span.content.len();
        let shown = bytes.start.max(start)..bytes.end.min(end);

        if is_border(row, span) {
            cells.push(String::new());
        } else if !shown.is_empty() {
            let part = &span.content[shown.start - start..shown.end - start];
            let cell = cells.last_mut().expect("at least one cell");

            cell.push_str(part.trim_matches(PICTURE_ROOM));
        }

        start = end;
    }

    if cells.len() == 1 {
        return cells.pop();
    }

    let cells: Vec<&str> = cells.iter().map(|cell| cell.trim()).collect();
    let row = cells.join("\t");
    let row = row.trim_matches('\t');

    (!row.is_empty()).then(|| row.to_owned())
}

fn is_edge(row: &Row) -> bool {
    row.frame
        .is_some_and(|frame| matches!(frame.edge, Edge::Top | Edge::Bottom))
}

fn is_border(row: &Row, span: &Span) -> bool {
    let is_line = !span.content.is_empty() && span.content.chars().all(|it| BORDERS.contains(it));
    let is_heading_line = row.frame.is_none() && span.style.fg == theme::muted().fg;

    is_line && (span.style.fg == theme::rule().fg || is_heading_line)
}

fn mark(row: &Row) -> String {
    let lead = row.line.spans[..row.lead].iter();
    let lead: Vec<&Span> = lead.filter(|span| span.content != BAR).collect();

    let muted = theme::muted().fg;
    let has_mark = lead.iter().any(|span| span.style.fg == muted);

    if !has_mark {
        return String::new();
    }

    lead.iter().map(|span| span.content.as_ref()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{markdown::blocks, rows::text_rows};

    fn picked(source: &str, cols: usize, from: (usize, usize), to: (usize, usize)) -> String {
        let rows = text_rows(&blocks(source), cols);
        let spot = |(row, col)| spot_at(&rows, row, Some(col));
        let selection = |anchor, head| selected_text(&rows, &Selection { anchor, head });

        let text = selection(spot(from), spot(to));
        assert_eq!(selection(spot(to), spot(from)), text);

        text
    }

    fn all(source: &str, cols: usize) -> String {
        let last = text_rows(&blocks(source), cols).len() - 1;

        picked(source, cols, (0, 0), (last, usize::MAX))
    }

    #[test]
    fn wrapped_lines_are_joined_again() {
        assert_eq!(picked("one two three", 7, (0, 4), (1, 1)), "two th");
        assert_eq!(picked("abcdefgh", 4, (0, 2), (1, 0)), "cde");
        assert_eq!(picked("one two", 20, (0, 1), (0, 1)), "n");
        assert_eq!(all("a b\n\nc  \nd", 20), "a b\n\nc\nd");
        assert_eq!(picked("a漢字b", 20, (0, 2), (0, 3)), "漢字");
    }

    #[test]
    fn only_the_text_is_taken() {
        assert_eq!(all("> one two\n> three", 9), "one two three");
        assert_eq!(all("# a\n\nb\n\n---\n\nc", 9), "a\n\nb\n\n\nc");
        assert_eq!(all("```sh\nls  -a\n\n  b\n```", 30), "ls  -a\n\n  b");
        assert_eq!(all("- a\n  - [x] b\n\n1. c", 30), "• a\n  ☑ b\n\n1. c");
        assert_eq!(picked("- abc", 30, (0, 0), (0, 3)), "ab");

        let table = "| a | b |\n|---|--:|\n| c d | 1 |\n| e | |";
        assert_eq!(all(table, 30), "a\tb\nc d\t1\ne");
        assert_eq!(picked(table, 30, (3, 2), (3, 2)), "c");
    }

    #[test]
    fn an_address_is_found_over_wrapped_lines() {
        let rows = text_rows(&blocks("see `https://a.b/cdefghij` x"), 10);
        let address = |row, col| address_at(&rows, spot_at(&rows, row, Some(col)));

        let lines: Vec<String> = rows.iter().map(Row::text).collect();
        assert_eq!(lines, ["see", "https://a.", "b/cdefghij", "x"]);

        for (row, col) in [(1, 0), (1, 9), (2, 0), (2, 9)] {
            assert_eq!(address(row, col).as_deref(), Some("https://a.b/cdefghij"));
        }

        for (row, col) in [(0, 2), (0, 9), (3, 0), (3, 60)] {
            assert_eq!(address(row, col), None);
        }
    }

    #[test]
    fn code_that_was_moved_gives_what_is_under_the_pointer() {
        let mut rows = text_rows(&blocks("```\n0123456789abcdef\nxy\n```"), 14);
        for row in &mut rows {
            row.seen = row.seen.take().map(|seen| seen.start + 4..seen.end + 4);
        }

        let selection = |from, to| Selection {
            anchor: spot_at(&rows, 1, Some(from)),
            head: spot_at(&rows, to, Some(5)),
        };

        assert_eq!(selected_text(&rows, &selection(3, 1)), "567");
        assert_eq!(selected_cols(&rows, &selection(3, 1), 1), Some(3..6));

        let both = selection(3, 2);
        assert_eq!(selected_text(&rows, &both), "56789abcdef\nxy");
        assert_eq!(selected_cols(&rows, &both, 1), Some(3..12));
        assert_eq!(selected_cols(&rows, &both, 2), Some(2..2));
        assert_eq!(selected_cols(&rows, &selection(3, 3), 3), None);
    }

    #[test]
    fn the_cells_of_a_selection_are_known() {
        let rows = text_rows(&blocks("- one two three"), 9);
        let selection = Selection {
            anchor: spot_at(&rows, 1, Some(3)),
            head: spot_at(&rows, 0, Some(6)),
        };

        assert_eq!(selected_cols(&rows, &selection, 0), Some(6..9));
        assert_eq!(selected_cols(&rows, &selection, 1), Some(2..4));
        assert_eq!(selected_cols(&rows, &selection, 2), None);
    }
}
