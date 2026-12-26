use ratatui::{
    style::Style,
    text::{Line, Span},
};

use crate::{
    album::Album,
    inline::MUTED,
    kitty::Shown,
    picture::{Picture, Room},
    rows::{Part, wrap},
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
