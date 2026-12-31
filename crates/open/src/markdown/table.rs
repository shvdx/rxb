use pulldown_cmark::Alignment;
use ratatui::{
    style::Stylize,
    text::{Line, Span},
};

use crate::{
    img::{
        album::Album,
        picture::{Picture, Room},
        shelf::place_of,
    },
    markdown::{
        inline::{self, Inline, Text},
        laid::{Laid, laid},
    },
    rows::{CODE_COLS_MIN, Part, Strip, wrap_laid},
};

pub const COLUMN_FRAME: usize = 3;
const COLUMN_COLS_MIN: usize = 8;
const SQUEEZED_COLS_MIN: usize = 4;
const COLUMN_COLS_MAX: usize = 24;

#[derive(Debug, PartialEq)]
pub struct Table {
    pub aligns: Vec<Alignment>,
    pub rows: Vec<Vec<Text>>,
    pub has_head: bool,
    pub source: String,
}

impl Table {
    pub fn parts(&self, start: usize, room: Room, album: &mut Album) -> Option<Vec<Part>> {
        let mut rows: Vec<Vec<Laid>> = Vec::with_capacity(self.rows.len());

        for row in &self.rows {
            rows.push(row.iter().map(|cell| laid(cell, room, album)).collect());
        }

        if let Some(head) = rows.first_mut().filter(|_| self.has_head) {
            for cell in head {
                let spans = cell.spans.iter().cloned();
                cell.spans = spans.map(Stylize::bold).collect();
            }
        }

        let wishes = self.wishes(&rows);

        if room.wraps_code || room.cols < CODE_COLS_MIN {
            let widths = fitted(&wishes, room.cols, SQUEEZED_COLS_MIN)?;

            return Some(self.framed(&rows, &widths));
        }

        let widest = COLUMN_COLS_MAX.min(room.cols - COLUMN_FRAME - 1);
        let least = COLUMN_COLS_MIN.min(widest);

        if let Some(widths) = fitted(&wishes, room.cols, least) {
            return Some(self.framed(&rows, &widths));
        }

        let widths: Vec<usize> = wishes.iter().map(|&wish| wish.min(widest)).collect();

        Some(moved(self.framed(&rows, &widths), start, room.cols))
    }

    fn wishes(&self, rows: &[Vec<Laid>]) -> Vec<usize> {
        let mut wishes = vec![1; self.aligns.len()];

        for row in rows {
            for (wish, cell) in wishes.iter_mut().zip(row) {
                *wish = cell_cols(&cell.spans).max(*wish);
            }
        }

        wishes
    }

    fn framed(&self, rows: &[Vec<Laid>], widths: &[usize]) -> Vec<Part> {
        let edge = |edges| Part::new_line(border(widths, edges));
        let mut out = vec![edge(["╭", "┬", "╮"])];

        for (nth, row) in rows.iter().enumerate() {
            if nth > 0 {
                out.push(edge(["├", "┼", "┤"]));
            }

            out.extend(self.row_parts(row, widths));
        }

        out.push(edge(["╰", "┴", "╯"]));

        out
    }

    fn row_parts(&self, row: &[Laid], widths: &[usize]) -> Vec<Part> {
        let cells: Vec<Vec<Part>> = row
            .iter()
            .zip(widths)
            .map(|(cell, &width)| wrap_laid(cell, width))
            .collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);

        (0..height)
            .map(|nth| {
                let mut spans = vec![Span::styled("│", theme::rule())];
                let mut pictures = Vec::new();
                let mut links = Vec::new();
                let mut column_start = 1;

                for (column, (width, align)) in widths.iter().zip(&self.aligns).enumerate() {
                    let part = cells.get(column).and_then(|parts| parts.get(nth));
                    let line = part.map_or(&[][..], |part| &part.line.spans);
                    let free = width.saturating_sub(spans_cols(line));

                    let left = match align {
                        Alignment::Right => free,
                        Alignment::Center => free / 2,
                        Alignment::Left | Alignment::None => 0,
                    };

                    if let Some(part) = part {
                        let text_start = column_start + left + 1;

                        pictures.extend(part.pictures.iter().map(|it| it.moved(text_start)));
                        links.extend(part.links.iter().map(|link| link.moved(text_start)));
                    }

                    spans.push(Span::raw(" ".repeat(left + 1)));
                    spans.extend_from_slice(line);
                    spans.push(Span::raw(" ".repeat(free - left + 1)));
                    spans.push(Span::styled("│", theme::rule()));
                    column_start += width + COLUMN_FRAME;
                }

                Part {
                    pictures,
                    links,
                    ..Part::new_line(Line::from(spans))
                }
            })
            .collect()
    }
}

fn fitted(wishes: &[usize], cols: usize, least: usize) -> Option<Vec<usize>> {
    let room = cols.checked_sub(wishes.len() * COLUMN_FRAME + 1)?;

    let widest = (1..=room).rev().find(|&widest| {
        let used: usize = wishes.iter().map(|wish| widest.min(*wish)).sum();
        used <= room
    })?;

    let is_cut = wishes.iter().any(|&wish| wish > widest);

    if is_cut && widest < least {
        return None;
    }

    Some(wishes.iter().map(|wish| widest.min(*wish)).collect())
}

fn moved(parts: Vec<Part>, start: usize, cols: usize) -> Vec<Part> {
    let table_cols = parts[0].line.width();
    assert!(table_cols > cols);

    let strip = Strip::by_half(start, table_cols - cols, cols);
    let seen = strip.start..strip.start + cols;

    let percent = seen.end * 100 / table_cols;
    let place = Line::from(place_of(strip, &format!("{percent}%")));

    let shown = parts.into_iter().map(|part| Part {
        pictures: part
            .pictures
            .iter()
            .filter_map(|it| it.cut(&seen))
            .collect(),
        links: part.links.iter().filter_map(|it| it.cut(&seen)).collect(),
        strip: Some(strip),
        seen: Some(seen.clone()),
        ..part
    });

    let place = Part {
        strip: Some(strip),
        ..Part::new_line(place)
    };

    shown.chain([place]).collect()
}

pub fn text_of(rows: &[Vec<Inline>]) -> Vec<Vec<Text>> {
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
        Some(inline::Part::Text(text)) => {
            let link = text.links.into_iter().next().map(|(_, target)| target);
            picture.link = picture.link.or(link);

            text.spans
        }
        Some(inline::Part::Pictures(_)) => return None,
        None => title.map(|title| title.text().spans).unwrap_or_default(),
    };

    parts.next().is_none().then_some(Some(picture))
}

fn cell_cols(spans: &[Span]) -> usize {
    let text = spans_text(spans);

    text.split('\n').map(text::text_cols).max().unwrap_or(0)
}

pub fn spans_text(spans: &[Span]) -> String {
    spans.iter().map(|span| span.content.as_ref()).collect()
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
    use crate::{lines::Markdown, rows::shown};

    fn moves(source: &str, cols: usize) -> bool {
        shown(source, cols).iter().any(|line| line.ends_with('›'))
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
            "╭────┬──────────╮",
            "│ id │ text     │",
            "├────┼──────────┤",
            "│ 1  │ one two  │",
            "│    │ three    │",
            "├────┼──────────┤",
            "│ 2  │ four     │",
            "╰────┴──────────╯",
        ];

        assert_eq!(shown(source, 17), expected);
        assert!(moves(source, 16));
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

        for cols in 23..40 {
            let widths: Vec<usize> = shown(source, cols)
                .iter()
                .map(|line| text::text_cols(line))
                .collect();

            assert!(widths[0] <= cols);
            assert!(widths.iter().all(|width| *width == widths[0]));
        }
    }

    #[test]
    fn short_columns_keep_their_width_and_move_nothing() {
        let short =
            "| a | b | c | d | e | f |\n|---|---|---|---|---|---|\n| 1 | 2 | 3 | 4 | 5 | 6 |";
        assert_eq!(shown(short, 25)[1], "│ a │ b │ c │ d │ e │ f │");
        assert!(moves(short, 24));

        let mixed = "| a | b | c |\n|---|---|---|\n| 1 | 2 | one two three |";
        assert_eq!(shown(mixed, 20)[1], "│ a │ b │ c        │");
        assert!(moves(mixed, 19));
    }

    #[test]
    fn what_can_not_move_still_squeezes_its_columns() {
        let source = "| a | b | c |\n|---|---|---|\n| 1 | 2 | one two three |";
        let line = |cols| Markdown::new(source, cols).lines()[1].to_string();

        assert_eq!(line(16), "│ a │ b │ c    │");
        assert_eq!(line(15), "|---|---|---|");
    }

    #[test]
    fn any_table_has_a_place_in_any_window() {
        for columns in 1..8 {
            for word in ["a", "abcdef", "abcdefgh", "one two three four five six"] {
                let row = format!("|{}", format!("{word}|").repeat(columns));
                let source = format!("{row}\n|{}\n{row}", "-|".repeat(columns));

                for cols in 1..60 {
                    assert!(!shown(&source, cols).is_empty());
                }
            }
        }
    }
}
