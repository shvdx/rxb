use std::{ops::Range, sync::Arc};

use ratatui::{
    style::{Style, Stylize},
    text::{Line, Span},
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{
    img::{
        album::Album,
        kitty::{Cells, Shown},
        picture::{Found, Picture, Room},
    },
    link::{LinkCells, Target},
    markdown::{
        inline::MUTED,
        table::{COLUMN_FRAME, border, spans_cols},
    },
    rows::{Part, Strip, wrap},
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

pub fn in_frame(room: Room) -> Room {
    Room {
        cols: room.cols.saturating_sub(COLUMN_FRAME + 1).max(1),
        wide_cols: room.wide_cols.saturating_sub(COLUMN_FRAME + 1).max(1),
        ..room
    }
}

pub fn strip_parts(pictures: &[Picture], start: usize, room: Room, album: &mut Album) -> Vec<Part> {
    let inner = in_frame(room);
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

    let place = shown_place(&spots, &(start..start + room.cols));

    moved_parts(&shelf, &spots, strip, &place, room.cols)
}

pub fn diagram_parts(shown: Shown, start: usize, room: Room) -> Vec<Part> {
    let shelf = [Framed {
        lines: vec![Line::default(); shown.rows.into()],
        shown: Some(shown),
        cols: shown.cols.into(),
        link: None,
    }];

    let spots = spots_of(&shelf);
    let cols = spots[0].end;

    if cols <= room.cols {
        return in_borders(&shelf, 0..1);
    }

    let room_cols = room.wide_cols;

    if cols <= room_cols {
        return wide(in_borders(&shelf, 0..1), cols);
    }

    let start_max = cols - room_cols;
    let start = start.min(start_max);
    let step = room_cols / 2;

    let strip = Strip {
        start,
        start_max,

        previous: start.saturating_sub(step),
        next: (start + step).min(start_max),
    };

    let seen = format!("{}%", (start + room_cols) * 100 / cols);
    let parts = moved_parts(&shelf, &spots, strip, &seen, room_cols);

    if room_cols > room.cols {
        return wide(parts, room_cols);
    }

    parts
}

fn wide(mut parts: Vec<Part>, cols: usize) -> Vec<Part> {
    for part in &mut parts {
        part.wide = Some(cols);
    }

    parts
}

fn moved_parts(
    shelf: &[Framed],
    spots: &[Range<usize>],
    strip: Strip,
    place: &str,
    cols: usize,
) -> Vec<Part> {
    let Strip {
        start, start_max, ..
    } = strip;

    let seen = spots.partition_point(|spot| spot.end <= start + 1);
    let seen_end = spots.partition_point(|spot| spot.start < start + cols);

    let mut parts = in_borders(shelf, seen..seen_end);

    let seen_start = start - spots[seen].start;
    let seen_cols = seen_start..seen_start + cols;

    for part in &mut parts {
        part.line = cut_cols(&part.line, &seen_cols);
        part.pictures = part
            .pictures
            .iter()
            .filter_map(|cells| cells.cut(&seen_cols))
            .collect();
        part.links = part
            .links
            .iter()
            .filter_map(|link| link.cut(&seen_cols))
            .collect();
    }

    let left = if start > 0 { "‹" } else { " " };
    let right = if start < start_max { "›" } else { " " };
    let place = Span::styled(format!("{left} {place} {right}"), theme::muted());

    parts.push(Part::new_line(Line::from(place)));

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
    let height = shelf
        .iter()
        .map(|framed| framed.lines.len())
        .max()
        .unwrap_or(0);
    let is_whole = (seen.start == 0, seen.end == shelf.len());

    let cells = &shelf[seen];
    let widths: Vec<usize> = cells.iter().map(|framed| framed.cols).collect();

    let edge = |left, cross, right| {
        let left = if is_whole.0 { left } else { cross };
        let right = if is_whole.1 { right } else { cross };

        Part::new_line(border(&widths, [left, cross, right]))
    };

    let mut parts = vec![edge("╭", "┬", "╮")];

    parts.extend((0..height).map(|nth| {
        let mut spans = vec![Span::styled("│", theme::rule())];
        let mut pictures = Vec::new();
        let mut links = Vec::new();
        let mut at = COLUMN_FRAME - 1;

        for framed in cells {
            let line = framed.lines.get(nth).map_or(&[][..], |line| &line.spans);
            let free = framed.cols.saturating_sub(spans_cols(line));

            spans.push(Span::raw(" "));
            spans.extend_from_slice(line);
            spans.push(Span::raw(" ".repeat(free + 1)));
            spans.push(Span::styled("│", theme::rule()));

            pictures.extend(framed.cells(nth, at));
            links.extend(framed.link(nth, at));
            at += framed.cols + COLUMN_FRAME;
        }

        Part {
            pictures,
            links,
            ..Part::new_line(Line::from(spans))
        }
    }));

    parts.push(edge("╰", "┴", "╯"));

    parts
}

fn shown_place(spots: &[Range<usize>], shown: &Range<usize>) -> String {
    let first = spots.partition_point(|spot| spot.start < shown.start);
    let last = spots.partition_point(|spot| spot.end <= shown.end);
    let count = spots.len();

    if first + 1 < last {
        format!("{}-{last}/{count}", first + 1)
    } else {
        format!("{last}/{count}")
    }
}

fn cut_cols(line: &Line, shown: &Range<usize>) -> Line<'static> {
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

struct Framed {
    lines: Vec<Line<'static>>,
    shown: Option<Shown>,
    cols: usize,
    link: Option<Arc<Target>>,
}

impl Framed {
    fn cells(&self, row: usize, at: usize) -> Option<Cells> {
        let shown = self.shown.filter(|shown| row < shown.rows.into())?;

        Some(Cells {
            shown,
            row,
            cols: 0..shown.cols.into(),
            at,
        })
    }

    fn link(&self, row: usize, at: usize) -> Option<LinkCells> {
        let target = self.link.as_ref().filter(|_| row < self.lines.len())?;

        Some(LinkCells {
            cols: at..at + self.cols,
            target: Arc::clone(target),
        })
    }
}

fn framed(picture: &Picture, room: Room, album: &mut Album) -> Framed {
    let shown = album.show(picture, room);
    let label = label(picture);

    let cols = match shown {
        Some(shown) => shown.cols.into(),
        None => spans_cols(&label).clamp(1, room.cols),
    };
    let mut lines = match shown {
        Some(shown) => vec![Line::default(); shown.rows.into()],
        None => lines_of(&label, cols),
    };

    lines.extend(caption_lines(picture, cols));

    Framed {
        lines,
        shown,
        cols,
        link: picture.link.clone(),
    }
}

pub fn label(picture: &Picture) -> Vec<Span<'static>> {
    let mut label = vec![Span::styled(picture.label.clone(), Style::new().fg(MUTED))];

    let source = picture.source(theme::tints().is_light);

    if let Some(Found::Failed(reason)) = source.found.get() {
        label.push(Span::raw(format!(" {reason}")).red());
    }

    label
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
    let height = shelf.iter().map(|framed| framed.lines.len()).max();

    (0..height.unwrap_or(0))
        .map(|nth| {
            let mut spans = Vec::new();
            let mut pictures = Vec::new();
            let mut links = Vec::new();

            let mut blank = 0;
            let mut at = 0;

            for framed in shelf {
                let line = framed.lines.get(nth).map_or(&[][..], |line| &line.spans);
                let used = spans_cols(line);

                if used > 0 {
                    spans.push(Span::raw(" ".repeat(blank)));
                    spans.extend_from_slice(line);
                    blank = 0;
                }

                blank += framed.cols.saturating_sub(used) + PICTURE_GAP;

                pictures.extend(framed.cells(nth, at));
                links.extend(framed.link(nth, at));
                at += framed.cols + PICTURE_GAP;
            }

            Part {
                pictures,
                links,
                ..Part::new_line(Line::from(spans))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::img::picture::Address;

    const ROOM: Room = Room {
        cols: 17,
        wide_cols: 17,
        rows: 40,
        cell_ratio: 0.5,
    };

    fn strip(widths: &[u32], start: usize) -> Vec<Part> {
        let mut album = Album::new(true);
        let mut pictures = Vec::new();

        for (nth, cols) in widths.iter().enumerate() {
            let name = Address::File(format!("{nth}.png"));
            let picture = Picture {
                caption: vec![Span::raw(format!("p{nth}"))],
                ..Picture::new(name.clone(), name, String::new())
            };

            _ = picture.dark.found.set(Found::Picture {
                size: (cols * 8, 16),
                fetched: None,
            });
            pictures.push(picture);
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
    fn a_wide_diagram_moves_by_half_the_room() {
        let shown = |cols| Shown {
            id: 1,
            cols,
            rows: 2,
        };

        let whole = diagram_parts(shown(13), 5, ROOM);
        assert_eq!(whole.len(), 4);
        assert!(whole.iter().all(|part| part.strip.is_none()));

        for (start, line, edge) in [
            (0, "  56% ›", "╭────────────────"),
            (8, "‹ 83% ›", "─────────────────"),
            (99, "‹ 100%  ", "────────────────╮"),
        ] {
            let parts = diagram_parts(shown(26), start, ROOM);
            let strip = parts[0].strip.expect("a strip");

            assert_eq!(parts[0].line.to_string(), edge);
            assert_eq!(parts[4].line.to_string(), line);
            assert_eq!((strip.start, strip.start_max), (start.min(13), 13));

            assert_eq!(strip.previous, strip.start.saturating_sub(8));
            assert_eq!(strip.next, (strip.start + 8).min(13));
        }
    }

    #[test]
    fn wide_symbols_are_never_cut_in_half() {
        let line = Line::from("a漢字b");

        assert_eq!(cut_cols(&line, &(0..9)).to_string(), "a漢字b");
        assert_eq!(cut_cols(&line, &(2..5)).to_string(), " 字");
        assert_eq!(cut_cols(&line, &(0..4)).to_string(), "a漢 ");
    }
}
