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
    let shelf: Vec<Framed> = pictures
        .iter()
        .map(|picture| framed(picture, room, album))
        .collect();

    let spots = spots_of(&shelf);
    let cols = spots.last().map_or(0, |spot| spot.end);
    let has_picture = shelf.iter().any(|framed| framed.shown.is_some());

    if cols <= room.cols || !has_picture {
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

    let seen = spots.partition_point(|spot| spot.end <= shown.start);
    let count = spots[seen..].partition_point(|spot| spot.start < shown.end);
    let shift = shown.start.saturating_sub(spots[seen].start);
    let indent = spots[seen].start.saturating_sub(shown.start);

    let mut parts = side_by_side(&shelf[seen..seen + count]);
    let height = shelf.iter().map(|framed| framed.height).max();
    parts.resize_with(height.unwrap_or(0), || Part::new_line(Line::default()));

    for part in &mut parts {
        part.line = cut_cols(&part.line, shift, room.cols - indent);
        part.line.spans.insert(0, Span::raw(" ".repeat(indent)));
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
            let spot = start..start + framed.cols;
            start = spot.end + PICTURE_GAP;

            spot
        })
        .collect()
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
        cols: 12,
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
        parts[1..]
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
        assert_eq!(below(&start), ["p0     p1", "  1-2/4 ›"]);
        assert_eq!(start[0].pictures.len(), 2);
        assert_eq!(steps(0), (0, 0, 7));

        assert_eq!(below(&strip(&widths, 7)), ["p1     p2", "‹ 2-3/4 ›"]);
        assert_eq!(steps(7), (7, 0, 14));
        assert_eq!(steps(9), (9, 7, 14));

        for start in [14, 15, 99] {
            assert_eq!(below(&strip(&widths, start)), ["p2     p3", "‹ 3-4/4"]);
            assert_eq!(steps(start), (14, 7, 14));
        }
    }

    #[test]
    fn pictures_at_the_edges_are_cut() {
        let widths = [9, 9, 9];

        let start = strip(&widths, 0);
        assert_eq!(below(&start), ["p0         p", "  1/3 ›"]);
        assert_eq!(start[0].pictures.len(), 2);
        assert_eq!(start[0].line.width(), 12);

        let middle = strip(&widths, 1);
        assert_eq!(below(&middle), ["0         p1", "‹ 1/3 ›"]);

        let end = strip(&widths, 99);
        assert_eq!(below(&end), ["   p2", "‹ 3/3"]);
        assert_eq!(end[0].pictures.len(), 2);
        assert_eq!(end[0].line.width(), 12);
    }

    #[test]
    fn pictures_that_fit_are_no_strip() {
        let parts = strip(&[5, 5], 3);

        assert_eq!(below(&parts), ["p0     p1"]);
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
