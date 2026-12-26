use ratatui::{
    style::Stylize,
    text::{Line, Span},
};

use crate::{
    img::{
        album::Album,
        kitty::{SIDE_CELLS_MAX, Shown},
        picture::{PX_PER_COL, Room, Width},
        shelf::{Framed, in_borders, in_frame, moved_parts, spots_of},
    },
    rows::{Part, Strip},
};

const DIAGRAM_COLS_MIN: usize = 20;
const DIAGRAM_FRAME_ROWS: usize = 2;

const SHRINK_MIN: f64 = 0.8;
const CELLS_SHRINK_MIN: f64 = 0.5;

pub fn shown_diagram(
    source: &str,
    block: usize,
    strip_start: usize,
    room: Room,
    album: &Album,
) -> Result<Vec<Part>, Option<Span<'static>>> {
    if !album.is_on || room.cols < DIAGRAM_COLS_MIN {
        return Err(None);
    }

    let inner = Room {
        rows: room.rows.saturating_sub(DIAGRAM_FRAME_ROWS).max(1),
        ..in_frame(room)
    };

    match album.show_diagram(block, inner) {
        Some(Ok(shown)) => Ok(diagram_parts(shown, strip_start, room)),
        Some(Err(reason)) => {
            let reason = format!("can't draw this diagram, {reason}");
            let reason = text::printable(&reason, 0).into_owned();

            Err(Some(Span::raw(reason).red()))
        }
        None => Ok(source
            .lines()
            .chain([""])
            .map(|_| Part::default())
            .collect()),
    }
}

impl Room {
    pub fn fit_diagram(self, (width, height): (u32, u32)) -> Option<(u16, u16)> {
        let cols = f64::from(width) / f64::from(PX_PER_COL);
        let rows = cols * f64::from(height) / f64::from(width) * self.cell_ratio;

        if cols.max(rows) * CELLS_SHRINK_MIN > SIDE_CELLS_MAX as f64 {
            return None;
        }

        let room_cols = if cols <= self.cols as f64 {
            self.cols
        } else {
            self.wide_cols
        };

        let shrink = (room_cols as f64 / cols)
            .min(self.rows as f64 / rows)
            .clamp(SHRINK_MIN, 1.0);

        let wish = if shrink < 1.0 {
            (cols * shrink).floor() as u32 * PX_PER_COL
        } else {
            width
        };
        let room = Room {
            cols: SIDE_CELLS_MAX,
            rows: SIDE_CELLS_MAX,
            ..self
        };

        Some(room.fit((width, height), Some(Width::Pixels(wish))))
    }
}

fn diagram_parts(shown: Shown, start: usize, room: Room) -> Vec<Part> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        diagram::Pen,
        markdown::blocks,
        rows::{all_rows, text_rows},
    };

    const ROOM: Room = Room {
        cols: 100,
        wide_cols: 200,
        rows: 40,
        cell_ratio: 0.5,
    };

    const NARROW_ROOM: Room = Room {
        cols: 17,
        wide_cols: 17,
        ..ROOM
    };

    #[test]
    fn diagrams_fit_the_pane_as_long_as_they_stay_readable() {
        assert_eq!(ROOM.fit_diagram((400, 160)), Some((50, 10)));
        assert_eq!(ROOM.fit_diagram((1200, 400)), Some((150, 25)));

        assert_eq!(ROOM.fit_diagram((2000, 400)), Some((200, 20)));
        assert_eq!(ROOM.fit_diagram((1600, 800)), Some((160, 40)));
        assert_eq!(ROOM.fit_diagram((1600, 1700)), Some((160, 85)));

        assert_eq!(ROOM.fit_diagram((800, 2000)), Some((80, 100)));
        assert_eq!(ROOM.fit_diagram((2200, 400)), Some((220, 20)));
        assert_eq!(ROOM.fit_diagram((4000, 1600)), Some((297, 59)));

        assert_eq!(ROOM.fit_diagram((5000, 100)), None);
        assert_eq!(ROOM.fit_diagram((100, 10_000)), None);
    }

    #[test]
    fn a_wide_diagram_moves_by_half_the_room() {
        let shown = |cols| Shown {
            id: 1,
            cols,
            rows: 2,
        };

        let whole = diagram_parts(shown(13), 5, NARROW_ROOM);
        assert_eq!(whole.len(), 4);
        assert!(whole.iter().all(|part| part.strip.is_none()));

        for (start, line, edge) in [
            (0, "  56% ›", "╭────────────────"),
            (8, "‹ 83% ›", "─────────────────"),
            (99, "‹ 100%  ", "────────────────╮"),
        ] {
            let parts = diagram_parts(shown(26), start, NARROW_ROOM);
            let strip = parts[0].strip.expect("a strip");

            assert_eq!(parts[0].line.to_string(), edge);
            assert_eq!(parts[4].line.to_string(), line);
            assert_eq!((strip.start, strip.start_max), (start.min(13), 13));

            assert_eq!(strip.previous, strip.start.saturating_sub(8));
            assert_eq!(strip.next, (strip.start + 8).min(13));
        }
    }

    #[test]
    fn diagrams_are_code_where_pictures_are_not_shown() {
        let expected = ["  mermaid", "  pie", "  \"a\": 1", "  "];

        let rows = text_rows(&blocks("```mermaid\npie\n\"a\": 1\n```"), 40);
        let lines: Vec<String> = rows.iter().map(|row| row.line.to_string()).collect();

        assert_eq!(lines, expected);
    }

    #[test]
    fn a_broken_diagram_has_its_reason_above_its_code() {
        let blocks = blocks("```Mermaid\npie\n x y\n```");
        let mut album = Album::new(true);
        album.keep_diagram(0, Err("line 2: nothing".to_owned()));
        let room = Room {
            cols: 80,
            wide_cols: 80,
            rows: 40,
            cell_ratio: 0.5,
        };

        let rows = all_rows(&blocks, room, &mut album);
        let lines: Vec<String> = rows.iter().map(|row| row.line.to_string()).collect();

        assert_eq!(lines[0], "  can't draw this diagram, line 2: nothing");
        assert_eq!(lines[1..], ["  mermaid", "  pie", "   x y", "  "]);
    }

    #[test]
    fn a_diagram_starts_where_the_text_does() {
        let mut album = Album::new(true);
        album.keep_diagram(0, Pen::new(theme::tints()).draw("flowchart LR\nA --> B"));

        let mut first = |source: &str| {
            let rows = all_rows(&blocks(source), ROOM, &mut album);

            rows[0].line.to_string()
        };

        assert!(first("```mermaid\nflowchart LR\nA --> B\n```").starts_with("╭─"));
        assert!(first("- ```mermaid\n  flowchart LR\n  A --> B\n  ```").starts_with("• ╭─"));
        assert!(first("> ```mermaid\n> flowchart LR\n> A --> B\n> ```").starts_with("▎ ╭─"));
    }

    #[test]
    fn a_wide_diagram_uses_the_pane_but_never_hides_a_bar() {
        let diagram = "```mermaid\nflowchart LR\nA --> B --> C --> D --> E\n```";
        let drawn = Pen::new(theme::tints()).draw("flowchart LR\nA --> B --> C --> D --> E");
        let mut album = Album::new(true);
        album.keep_diagram(0, drawn);
        let room = Room {
            cols: 40,
            wide_cols: 150,
            rows: 40,
            cell_ratio: 0.5,
        };
        let mut first = |source: &str| all_rows(&blocks(source), room, &mut album);

        let alone = first(diagram).swap_remove(1);
        assert_eq!(alone.wide, Some(alone.line.width()));
        assert!(alone.line.width() > 40);
        assert_eq!(alone.lead, 0);

        let quoted = first(&format!("> {}", diagram.replace('\n', "\n> "))).swap_remove(1);
        assert_eq!(quoted.wide, None);
        assert_eq!(quoted.line.width(), 40);
        assert!(quoted.line.to_string().starts_with("▎ "));
    }
}
