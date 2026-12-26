use std::ops::Range;

use ratatui::{
    style::Style,
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    album::Album,
    inline::MUTED,
    kitty::Shown,
    picture::{Picture, Room},
    rows::{Part, Strip, wrap},
    table::{COLUMN_FRAME, border, cols_of},
};

const PICTURE_GAP: usize = 2;

pub fn shelf_parts(pictures: &[Picture], room: Room, album: &mut Album) -> Vec<Part> {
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

pub fn strip_parts(pictures: &[Picture], start: usize, room: Room, album: &mut Album) -> Vec<Part> {
    let inner = Room {
        cols: room.cols.saturating_sub(COLUMN_FRAME + 1).max(1),
        ..room
    };
    let shelf: Vec<Framed> = pictures
        .iter()
        .map(|picture| framed(picture, inner, album))
        .collect();

    let spots = spots_of(&shelf);
    let cols = spots.last().map_or(0, |spot| spot.end);

    if cols <= room.cols {
        return in_borders(&shelf, 0..shelf.len());
    }

    let has_picture = shelf.iter().any(|framed| framed.shown.is_some());

    if !has_picture || room.cols <= COLUMN_FRAME + 1 {
        return shelf_parts(pictures, room, album);
    }

    let start_max = cols - room.cols;
    let start = start.min(start_max);
    let shown = start..start + room.cols;

    let before = spots.partition_point(|spot| spot.start < start);
    let after = spots.partition_point(|spot| spot.start <= start);
    let strip = Strip {
        start,
        start_max,

        previous: spots[before.saturating_sub(1)].start.min(start),
        next: spots
            .get(after)
            .map_or(start_max, |spot| spot.start.min(start_max)),
    };

    let seen = spots.partition_point(|spot| spot.end <= shown.start + 1);
    let seen_end = spots.partition_point(|spot| spot.start < shown.end);

    let mut parts = in_borders(&shelf, seen..seen_end);

    for part in &mut parts {
        part.line = cut_cols(&part.line, start - spots[seen].start, room.cols);
    }

    parts.push(Part::new_line(position(&spots, &shown)));

    for part in &mut parts {
        part.strip = Some(strip);
    }

    parts
}

fn spots_of(shelf: &[Framed]) -> Vec<Range<usize>> {
    let mut start = 0;

    shelf
        .iter()
        .map(|framed| {
            let spot = start..start + framed.cols + COLUMN_FRAME + 1;
            start = spot.end - 1;

            spot
        })
        .collect()
}

fn in_borders(shelf: &[Framed], seen: Range<usize>) -> Vec<Part> {
    let height = shelf.iter().map(|framed| framed.height).max().unwrap_or(0);
    let is_whole = (seen.start == 0, seen.end == shelf.len());

    let cells = &shelf[seen];
    let widths: Vec<usize> = cells.iter().map(|framed| framed.cols).collect();
    let lines: Vec<Vec<Line>> = cells.iter().map(Framed::lines).collect();

    let edge = |left, cross, right| {
        let left = if is_whole.0 { left } else { cross };
        let right = if is_whole.1 { right } else { cross };

        Part::new_line(border(&widths, [left, cross, right]))
    };

    let mut parts = vec![edge("╭", "┬", "╮")];

    parts.extend((0..height).map(|nth| {
        let mut spans = vec![Span::styled("│", theme::rule())];
        let mut pictures = Vec::new();

        for (framed, lines) in cells.iter().zip(&lines) {
            let line = lines.get(nth).map_or(&[][..], |line| &line.spans);
            let free = framed.cols.saturating_sub(cols_of(line));

            spans.push(Span::raw(" "));
            spans.extend_from_slice(line);
            spans.push(Span::raw(" ".repeat(free + 1)));
            spans.push(Span::styled("│", theme::rule()));

            pictures.extend(framed.shown.filter(|shown| nth < shown.rows.into()));
        }

        Part {
            pictures,
            ..Part::new_line(Line::from(spans))
        }
    }));

    parts.push(edge("╰", "┴", "╯"));

    parts
}

fn position(spots: &[Range<usize>], shown: &Range<usize>) -> Line<'static> {
    let first = spots.partition_point(|spot| spot.start < shown.start);
    let last = spots.partition_point(|spot| spot.end <= shown.end);
    let count = spots.len();

    let left = if shown.start > 0 { "‹" } else { " " };
    let right = if last < count { "›" } else { " " };

    let text = if first + 1 < last {
        format!("{left} {}-{last}/{count} {right}", first + 1)
    } else {
        format!("{left} {last}/{count} {right}")
    };

    Line::from(Span::styled(text, theme::muted()))
}

fn cut_cols(line: &Line, start: usize, cols: usize) -> Line<'static> {
    let shown = start..start + cols;
    let mut at = 0;
    let mut spans = Vec::new();

    for span in &line.spans {
        let mut part = String::new();

        for symbol in span.content.graphemes(true) {
            let symbol_end = at + text::symbol_cols(symbol);

            if at >= shown.start && symbol_end <= shown.end {
                part.push_str(symbol);
            } else {
                let cut = symbol_end
                    .min(shown.end)
                    .saturating_sub(at.max(shown.start));
                part.push_str(&" ".repeat(cut));
            }

            at = symbol_end;
        }

        spans.push(Span::styled(part, span.style));
    }

    Line::from(spans)
}

struct Framed<'a> {
    picture: &'a Picture,
    shown: Option<Shown>,

    cols: usize,
    height: usize,
}

fn framed<'a>(picture: &'a Picture, room: Room, album: &mut Album) -> Framed<'a> {
    let shown = album.show(picture, room);

    let cols = match shown {
        Some(shown) => shown.cols.into(),
        None => text::text_cols(&picture.label).clamp(1, room.cols),
    };
    let picture_height = match shown {
        Some(shown) => shown.rows.into(),
        None => label_lines(picture, cols).len(),
    };

    Framed {
        picture,
        shown,

        cols,
        height: picture_height + caption_lines(picture, cols).len(),
    }
}

impl Framed<'_> {
    fn lines(&self) -> Vec<Line<'static>> {
        let mut lines = match self.shown {
            Some(shown) => shown.lines(),
            None => label_lines(self.picture, self.cols),
        };

        lines.extend(caption_lines(self.picture, self.cols));

        lines
    }
}

fn label_lines(picture: &Picture, cols: usize) -> Vec<Line<'static>> {
    let label = Span::styled(picture.label.clone(), Style::new().fg(MUTED));

    lines_of(&[label], cols)
}

fn caption_lines(picture: &Picture, cols: usize) -> Vec<Line<'static>> {
    if picture.caption.is_empty() {
        return Vec::new();
    }

    lines_of(&picture.caption, cols)
}

fn lines_of(spans: &[Span<'static>], cols: usize) -> Vec<Line<'static>> {
    wrap(spans, cols)
        .into_iter()
        .map(|part| part.line)
        .collect()
}

fn side_by_side(shelf: &[Framed]) -> Vec<Part> {
    let lines: Vec<Vec<Line>> = shelf.iter().map(Framed::lines).collect();
    let height = shelf.iter().map(|framed| framed.height).max();

    (0..height.unwrap_or(0))
        .map(|nth| {
            let mut spans = Vec::new();
            let mut pictures = Vec::new();
            let mut blank = 0;

            for (framed, lines) in shelf.iter().zip(&lines) {
                let line = lines.get(nth).map_or(&[][..], |line| &line.spans);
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

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Room = Room {
        cols: 17,
        rows: 40,
        cell_ratio: 0.5,
    };

    fn strip(widths: &[u32], start: usize) -> Vec<Part> {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let mut album = Album::new(folder.path(), true);
        let mut pictures = Vec::new();

        for (nth, cols) in widths.iter().enumerate() {
            let name = format!("{nth}.png");
            image::DynamicImage::new_rgb8(cols * 8, 16)
                .save(folder.path().join(&name))
                .expect("a saved picture");

            pictures.push(Picture {
                dark: name.clone(),
                light: name,

                label: String::new(),
                width: None,
                caption: vec![Span::raw(format!("p{nth}"))],
            });
        }

        strip_parts(&pictures, start, ROOM, &mut album)
    }

    fn below(parts: &[Part]) -> Vec<String> {
        parts[2..]
            .iter()
            .map(|part| part.line.to_string().trim_end().to_owned())
            .collect()
    }

    #[test]
    fn a_strip_knows_its_neighbors_and_stops_at_its_end() {
        let widths = [5, 5, 5, 5];
        let steps = |start| {
            let strip = strip(&widths, start)[0].strip.expect("a strip");
            (strip.start, strip.previous, strip.next)
        };

        let start = strip(&widths, 0);
        assert_eq!(start[0].line.to_string(), "╭───────┬───────┬");
        assert_eq!(
            below(&start),
            ["│ p0    │ p1    │", "╰───────┴───────┴", "  1-2/4 ›"]
        );
        assert_eq!(steps(0), (0, 0, 8));

        let middle = strip(&widths, 8);
        assert_eq!(middle[0].line.to_string(), "┬───────┬───────┬");
        assert_eq!(below(&middle)[2], "‹ 2-3/4 ›");
        assert_eq!(steps(8), (8, 0, 16));
        assert_eq!(steps(9), (9, 8, 16));

        for start in [16, 17, 99] {
            let end = strip(&widths, start);

            assert_eq!(end[0].line.to_string(), "┬───────┬───────╮");
            assert_eq!(
                below(&end),
                ["│ p2    │ p3    │", "┴───────┴───────╯", "‹ 3-4/4"]
            );
            assert_eq!(steps(start), (16, 8, 16));
        }
    }

    #[test]
    fn pictures_at_the_edges_are_cut_with_their_border() {
        let widths = [9, 9, 9];

        let start = strip(&widths, 0);
        assert_eq!(start[0].line.to_string(), "╭───────────┬────");
        assert_eq!(below(&start)[0], "│ p0        │ p1");
        assert_eq!(below(&start)[2], "  1/3 ›");
        assert_eq!(start[1].pictures.len(), 2);

        let middle = strip(&widths, 3);
        assert_eq!(below(&middle)[0], "0        │ p1");

        let end = strip(&widths, 99);
        assert_eq!(end[0].line.to_string(), "────┬───────────╮");
        assert_eq!(below(&end)[0], "    │ p2        │");
        assert_eq!(below(&end)[2], "‹ 3/3");

        for start in 0..30 {
            for part in &strip(&widths, start)[..4] {
                assert_eq!(part.line.width(), 17);
            }
        }
    }

    #[test]
    fn pictures_that_fit_have_borders_and_do_not_move() {
        let parts = strip(&[5, 5], 3);

        assert_eq!(parts[0].line.to_string(), "╭───────┬───────╮");
        assert_eq!(below(&parts), ["│ p0    │ p1    │", "╰───────┴───────╯"]);
        assert!(parts.iter().all(|part| part.strip.is_none()));
    }

    #[test]
    fn wide_symbols_are_never_cut_in_half() {
        let line = Line::from("a漢字b");

        assert_eq!(cut_cols(&line, 0, 9).to_string(), "a漢字b");
        assert_eq!(cut_cols(&line, 2, 3).to_string(), " 字");
        assert_eq!(cut_cols(&line, 0, 4).to_string(), "a漢 ");
    }
}
