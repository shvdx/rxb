use pulldown_cmark::Alignment;
use ratatui::{
    style::Stylize,
    text::{Line, Span},
};

use crate::{
    inline::{self, Inline},
    picture::Picture,
    rows::{Part, wrap},
};

pub const COLUMN_FRAME: usize = 3;
const COLUMN_COLS_MIN: usize = 4;

pub type Cell = Vec<Span<'static>>;

#[derive(Debug, PartialEq)]
pub struct Table {
    pub aligns: Vec<Alignment>,
    pub rows: Vec<Vec<Cell>>,
    pub has_head: bool,
    pub source: String,
}

impl Table {
    pub fn lines(&self, cols: usize) -> Option<Vec<Line<'static>>> {
        let widths = self.widths(cols)?;
        let mut out = vec![border(&widths, ["╭", "┬", "╮"])];

        for (nth, row) in self.rows.iter().enumerate() {
            if nth > 0 {
                out.push(border(&widths, ["├", "┼", "┤"]));
            }

            if nth == 0 && self.has_head {
                let bold = |cell: &Cell| cell.iter().cloned().map(Stylize::bold).collect();
                let head: Vec<Cell> = row.iter().map(bold).collect();

                out.extend(self.row_lines(&head, &widths));
            } else {
                out.extend(self.row_lines(row, &widths));
            }
        }

        out.push(border(&widths, ["╰", "┴", "╯"]));

        Some(out)
    }

    fn widths(&self, cols: usize) -> Option<Vec<usize>> {
        let count = self.aligns.len();
        let room = cols.checked_sub(count * COLUMN_FRAME + 1)?;

        let mut widths = vec![1; count];

        for row in &self.rows {
            for (width, cell) in widths.iter_mut().zip(row) {
                *width = cell_cols(cell).max(*width);
            }
        }

        let widest = (1..=room).rev().find(|&widest| {
            let used: usize = widths.iter().map(|width| widest.min(*width)).sum();
            used <= room
        })?;

        let is_cut = widths.iter().any(|&width| width > widest);

        if is_cut && widest < COLUMN_COLS_MIN {
            return None;
        }

        Some(widths.iter().map(|width| widest.min(*width)).collect())
    }

    fn row_lines(&self, row: &[Cell], widths: &[usize]) -> Vec<Line<'static>> {
        let cells: Vec<Vec<Part>> = row
            .iter()
            .zip(widths)
            .map(|(cell, &width)| wrap(cell, width))
            .collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);

        (0..height)
            .map(|nth| {
                let mut spans = vec![Span::styled("│", theme::rule())];

                for (column, (width, align)) in widths.iter().zip(&self.aligns).enumerate() {
                    let part = cells.get(column).and_then(|parts| parts.get(nth));
                    let line = part.map_or(&[][..], |part| &part.line.spans);
                    let free = width.saturating_sub(spans_cols(line));

                    let left = match align {
                        Alignment::Right => free,
                        Alignment::Center => free / 2,
                        Alignment::Left | Alignment::None => 0,
                    };

                    spans.push(Span::raw(" ".repeat(left + 1)));
                    spans.extend_from_slice(line);
                    spans.push(Span::raw(" ".repeat(free - left + 1)));
                    spans.push(Span::styled("│", theme::rule()));
                }

                Line::from(spans)
            })
            .collect()
    }
}

pub fn text_of(rows: &[Vec<Inline>]) -> Vec<Vec<Cell>> {
    rows.iter()
        .map(|row| row.iter().map(Inline::text).collect())
        .collect()
}

pub fn pictures_in(rows: &[Vec<Inline>], has_head: bool) -> Option<Vec<Vec<Picture>>> {
    let (head, body) = rows.split_at(usize::from(has_head).min(rows.len()));
    let has_picture = |rows: &[Vec<Inline>]| rows.iter().flatten().any(Inline::has_picture);

    let (head, body) = if has_picture(head) {
        (None, rows)
    } else {
        (head.first(), body)
    };

    if !has_picture(body) {
        return None;
    }

    body.iter()
        .map(|row| {
            let mut pictures = Vec::new();

            for (column, cell) in row.iter().enumerate() {
                let title = head.and_then(|head| head.get(column));
                pictures.extend(picture_in(cell, title)?);
            }

            Some(pictures)
        })
        .filter(|row| row.as_ref().is_none_or(|row| !row.is_empty()))
        .collect()
}

fn picture_in(cell: &Inline, title: Option<&Inline>) -> Option<Option<Picture>> {
    let mut parts = cell.parts().into_iter();

    let mut picture = match parts.next() {
        Some(inline::Part::Pictures(mut pictures)) if pictures.len() == 1 => pictures.remove(0),
        Some(_) => return None,
        None => return Some(None),
    };

    picture.caption = match parts.next() {
        Some(inline::Part::Text(text)) => text,
        Some(inline::Part::Pictures(_)) => return None,
        None => title.map(Inline::text).unwrap_or_default(),
    };

    parts.next().is_none().then_some(Some(picture))
}

fn cell_cols(cell: &Cell) -> usize {
    let text: String = cell.iter().map(|span| span.content.as_ref()).collect();

    text.split('\n').map(text::text_cols).max().unwrap_or(0)
}

pub fn spans_cols(spans: &[Span]) -> usize {
    spans
        .iter()
        .map(|span| text::text_cols(&span.content))
        .sum()
}

pub fn border(widths: &[usize], [left, cross, right]: [&str; 3]) -> Line<'static> {
    let parts: Vec<String> = widths.iter().map(|width| "─".repeat(width + 2)).collect();
    let text = format!("{left}{}{right}", parts.join(cross));

    Line::from(Span::styled(text, theme::rule()))
}

#[cfg(test)]
mod tests {
    use crate::{markdown::blocks, rows::text_rows};

    fn shown(source: &str, cols: usize) -> Vec<String> {
        text_rows(&blocks(source), cols)
            .iter()
            .map(|row| row.line.to_string())
            .collect()
    }

    #[test]
    fn columns_line_up_and_follow_their_alignment() {
        let source = "| a | b | c |\n|---|:-:|--:|\n| one | ❤️ | 漢字 |\n| x | `y` **zz** | \\| |";
        let expected = [
            "╭─────┬──────┬──────╮",
            "│ a   │  b   │    c │",
            "├─────┼──────┼──────┤",
            "│ one │  ❤️  │ 漢字 │",
            "├─────┼──────┼──────┤",
            "│ x   │ y zz │    | │",
            "╰─────┴──────┴──────╯",
        ];

        assert_eq!(shown(source, 40), expected);
    }

    #[test]
    fn the_widest_columns_shrink_and_their_cells_wrap() {
        let source = "| id | text |\n|---|---|\n| 1 | one two three |\n| 2 | four |";
        let expected = [
            "╭────┬─────────╮",
            "│ id │ text    │",
            "├────┼─────────┤",
            "│ 1  │ one two │",
            "│    │ three   │",
            "├────┼─────────┤",
            "│ 2  │ four    │",
            "╰────┴─────────╯",
        ];

        assert_eq!(shown(source, 16), expected);
    }

    #[test]
    fn a_table_without_room_shows_its_source() {
        let source = "| a | b | c |\n|---|---|---|\n| one | twotwo | threes |";

        assert_eq!(shown(source, 9).concat(), source.replace('\n', ""));
        assert_eq!(shown("|a|\n|-|\n|b|", 5)[1], "│ a │");
        assert_eq!(shown("|a|\n|-|\n|b|", 4)[0], "|a|");
    }

    #[test]
    fn every_line_of_a_table_is_as_wide_as_the_others() {
        let source = "| a | b |\n|---|---|\n| ❤️ one two | 漢字漢字 three |\n| `x` |";

        for cols in 16..40 {
            let widths: Vec<usize> = shown(source, cols)
                .iter()
                .map(|line| text::text_cols(line))
                .collect();

            assert!(widths[0] <= cols);
            assert!(widths.iter().all(|width| *width == widths[0]));
        }
    }
}
