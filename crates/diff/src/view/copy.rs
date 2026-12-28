use super::*;

use text::{Drag, Pane, Released, Spot};

use crate::review::Side;

pub struct TextDrag {
    drag: Drag<Spot<usize>>,
    side: Side,
    pub is_held: bool,
}

impl Default for TextDrag {
    fn default() -> TextDrag {
        TextDrag {
            drag: Drag::default(),
            side: Side::Right,
            is_held: false,
        }
    }
}

impl TextDrag {
    pub fn is_idle(&self) -> bool {
        !self.is_held && !self.has_selection()
    }

    pub fn has_selection(&self) -> bool {
        self.drag.selection.is_some()
    }

    pub fn wait(&self, pane: Pane) -> Duration {
        self.drag.wait(pane)
    }

    pub fn pick_rows(&self, nav: &mut Nav) {
        if let Some(selection) = &self.drag.selection {
            let (anchor, head) = (selection.anchor.row, selection.head.row);

            nav.anchor = (anchor != head).then_some(anchor);
            nav.cursor = head;
        }
    }
}

pub fn selection(nav: Nav) -> Option<RangeInclusive<usize>> {
    nav.anchor
        .map(|anchor| anchor.min(nav.cursor)..=anchor.max(nav.cursor))
}

pub fn mark_selection(frame: &mut Frame, nav: Nav, drawn: &[(usize, Rect)]) {
    let Some(picked) = selection(nav) else {
        return;
    };

    let select = palette::tints().select;

    for (_, rect) in drawn.iter().filter(|(at, _)| picked.contains(at)) {
        tint(frame, *rect, select);
    }
}

pub fn press_code(screen: &mut Screen, drawn: &[(usize, Rect)], pointer: Position) -> bool {
    let Some(&(at, rect)) = drawn.iter().find(|(_, rect)| rect.contains(pointer)) else {
        return false;
    };

    let Screen {
        patch,
        nav,
        text_drag,
        ..
    } = screen;

    nav.focus = Focus::Diff;
    nav.cursor = at;
    nav.anchor = None;

    text_drag.side = side_at(patch, *nav, at, rect, pointer.x);
    text_drag.is_held = true;

    let spot = spot_at(patch, *nav, text_drag.side, drawn, pointer);

    text_drag.drag.press(pointer, spot);

    true
}

fn side_at(patch: &Patch, nav: Nav, at: usize, rect: Rect, x: u16) -> Side {
    let is_old = if nav.is_split {
        let (left_cols, _) = split_widths(rect.width.into());

        usize::from(x - rect.x) < left_cols
    } else {
        matches!(patch.lines[at], diff::Line::Del { .. })
    };

    if is_old { Side::Left } else { Side::Right }
}

pub fn drag_code(screen: &mut Screen, drawn: &[(usize, Rect)], pointer: Position) {
    if !screen.text_drag.drag.move_to(pointer) {
        return;
    }

    let side = screen.text_drag.side;

    if let Some(head) = spot_at(&screen.patch, screen.nav, side, drawn, pointer) {
        screen.nav.cursor = head.row;
        screen.text_drag.drag.select_to(head);
    }
}

pub fn scroll_code(screen: &mut Screen, drawn: &[(usize, Rect)], pane: Pane) -> bool {
    let Some(step) = screen.text_drag.drag.scroll(pane) else {
        return false;
    };

    let Screen {
        patch,
        nav,
        text_drag,
        ..
    } = screen;

    let next = match (drawn.first(), drawn.last()) {
        (_, Some((last, _))) if step.is_down => last + 1,
        (Some((first, _)), _) => first - 1,
        _ => return false,
    };
    let head = edge_of(patch, *nav, text_drag.side, next, step.is_down);

    nav.cursor = next;
    text_drag.drag.select_to(head);

    true
}

pub fn drag_pane(drawn: &[(usize, Rect)], layout: &Layout) -> Pane {
    let first = drawn.first().map_or(0, |(at, _)| *at);
    let last = drawn.last().map_or(layout.range.end, |(at, _)| *at);

    Pane {
        area: layout.view(),
        can_go_up: first > layout.range.start,
        can_go_down: last + 1 < layout.range.end,
    }
}

pub fn release_code(screen: &mut Screen) -> io::Result<Option<String>> {
    screen.text_drag.is_held = false;

    match screen.text_drag.drag.release() {
        Released::Selected => copy_dragged(screen),
        Released::Nothing | Released::Click(_) => Ok(None),
    }
}

fn spot_at(
    patch: &Patch,
    nav: Nav,
    side: Side,
    drawn: &[(usize, Rect)],
    pointer: Position,
) -> Option<Spot<usize>> {
    let &(first, top) = drawn.first()?;

    if pointer.y < top.y {
        return Some(edge_of(patch, nav, side, first, false));
    }

    let above = drawn.iter().rev().find(|(_, rect)| rect.y <= pointer.y);
    let &(at, rect) = above?;

    let code = code_on(patch, nav, side, at);
    let Some(code) = code.filter(|_| pointer.y < rect.bottom()) else {
        return Some(edge_of(patch, nav, side, at, true));
    };

    let area = code_area(nav, side, code.lead, rect);
    let nth = usize::from(pointer.y - rect.y);
    let pieces = breaks(code.text, area.width.into());
    let Some(piece) = pieces.get(nth) else {
        return Some(edge_of(patch, nav, side, at, true));
    };

    let col = pointer.x.checked_sub(area.x).map(usize::from);
    let spot = Spot::at(at, &code.text[piece.clone()], col);

    Some(Spot {
        start: piece.start + spot.start,
        end: piece.start + spot.end,
        ..spot
    })
}

fn edge_of(patch: &Patch, nav: Nav, side: Side, at: usize, is_end: bool) -> Spot<usize> {
    let text = code_on(patch, nav, side, at).map_or("", |code| code.text);

    Spot::at(at, text, is_end.then_some(usize::MAX))
}

struct Code<'a> {
    text: &'a str,
    lead: usize,
}

fn code_on(patch: &Patch, nav: Nav, side: Side, at: usize) -> Option<Code<'_>> {
    let is_old = side == Side::Left;

    let line = match (nav.is_split, patch.rows.get(at)) {
        (false, _) => at,
        (true, Some(&Row::Pair(old, new))) => (if is_old { old } else { new })?,
        (true, _) => return None,
    };
    let line = patch.lines.get(line)?;

    let text = match line {
        diff::Line::Same { line, .. } => line,
        diff::Line::Del { line, .. } if is_old => line,
        diff::Line::Add { line, .. } if !is_old => line,
        _ => return None,
    };

    Some(Code {
        text,
        lead: lead_cols(line, nav.is_split, is_old),
    })
}

fn code_area(nav: Nav, side: Side, lead: usize, rect: Rect) -> Rect {
    let (left_cols, right_cols) = split_widths(rect.width.into());

    let (start, cols) = match (nav.is_split, side) {
        (false, _) => (0, rect.width.into()),
        (true, Side::Left) => (0, left_cols),
        (true, Side::Right) => (left_cols + 1, right_cols),
    };

    Rect {
        x: rect.x + (start + lead) as u16,
        width: cols.saturating_sub(lead) as u16,
        ..rect
    }
}

pub fn mark_dragged(frame: &mut Frame, screen: &Screen, drawn: &[(usize, Rect)]) {
    let Screen {
        patch,
        nav,
        text_drag,
        ..
    } = screen;
    let Some(selection) = &text_drag.drag.selection else {
        return;
    };

    for &(at, rect) in drawn {
        let Some(code) = code_on(patch, *nav, text_drag.side, at) else {
            continue;
        };
        let Some(bytes) = selection.bytes(at, code.text) else {
            continue;
        };

        let area = code_area(*nav, text_drag.side, code.lead, rect);
        let pieces = breaks(code.text, area.width.into());

        for (piece, row) in pieces.into_iter().zip(area.rows()) {
            mark_piece(frame, code.text, piece, &bytes, row);
        }
    }
}

fn mark_piece(frame: &mut Frame, text: &str, piece: Range<usize>, bytes: &Range<usize>, row: Rect) {
    let start = bytes.start.clamp(piece.start, piece.end);
    let end = bytes.end.clamp(piece.start, piece.end);

    let from = line_cols(&text[piece.start..start]) as u16;
    let to = line_cols(&text[piece.start..end]) as u16;

    let marked = Rect {
        x: row.x + from,
        width: to - from,
        ..row
    };

    tint(frame, marked.intersection(row), palette::tints().select);
}

pub fn copy_dragged(screen: &Screen) -> io::Result<Option<String>> {
    copy_text(&dragged_text(screen))
}

pub fn copy_text(text: &str) -> io::Result<Option<String>> {
    if text.trim().is_empty() {
        return Ok(None);
    }

    copy(text, &plural(text.lines().count(), "line")).map(Some)
}

fn dragged_text(screen: &Screen) -> String {
    let Screen {
        patch,
        nav,
        text_drag,
        ..
    } = screen;
    let Some(selection) = &text_drag.drag.selection else {
        return String::new();
    };

    let (first, last) = selection.ends();
    let picked: Vec<&str> = (first.row..=last.row)
        .filter_map(|at| {
            let code = code_on(patch, *nav, text_drag.side, at)?;
            let bytes = selection.bytes(at, code.text)?;

            Some(code.text[bytes].trim_end_matches('\r'))
        })
        .collect();

    picked.join("\n").trim_matches('\n').to_owned()
}

pub fn copy_picked(lines: &[diff::Line], rows: &[Row], nav: Nav) -> io::Result<Option<String>> {
    let split_rows = if nav.is_split { Some(rows) } else { None };
    let picked = selection(nav).unwrap_or(nav.cursor..=nav.cursor);
    let text = yank_text(lines, split_rows, picked);

    if text.is_empty() {
        return Ok(None);
    }

    let count = text.matches('\n').count();

    copy(&text, &plural(count, "line")).map(Some)
}

fn yank_text(
    lines: &[diff::Line],
    split_rows: Option<&[Row]>,
    picked: RangeInclusive<usize>,
) -> String {
    let mut indexes: Vec<usize> = match split_rows {
        Some(rows) => rows[picked]
            .iter()
            .flat_map(|row| match *row {
                Row::Wide(i) => [Some(i), None],
                Row::Pair(old, new) => [old, new],
            })
            .flatten()
            .collect(),
        None => picked.collect(),
    };

    indexes.sort_unstable();
    indexes.dedup();

    let has_new = indexes
        .iter()
        .any(|&i| matches!(lines[i], diff::Line::Same { .. } | diff::Line::Add { .. }));

    let mut out = String::new();

    for i in indexes {
        let text = match &lines[i] {
            diff::Line::Same { line, .. } | diff::Line::Add { line, .. } if has_new => line,
            diff::Line::Del { line, .. } if !has_new => line,
            _ => continue,
        };

        out.push_str(text.trim_end_matches('\r'));
        out.push('\n');
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/f b/f\n--- a/f\n+++ b/f\n\
        @@ -1,4 +1,4 @@\n one\n-old line\n+\tnew 漢字 line\n two\r\n\n";

    fn screen(patch: &str, is_split: bool) -> Screen {
        let mut screen = Screen::new(Patch::new(diff::parse(patch)));

        if is_split {
            toggle_split(&mut screen.nav, &screen.patch.rows);
        }

        screen
    }

    fn drawn(screen: &Screen, area: Rect) -> (Buffer, Vec<(usize, Rect)>) {
        let mut terminal = Terminal::new(TestBackend::new(area.right(), area.bottom())).unwrap();
        let mut rows = Vec::new();

        let count = match screen.nav.is_split {
            true => screen.patch.rows.len(),
            false => screen.patch.lines.len(),
        };
        let frame = terminal
            .draw(|frame| {
                rows = draw_rows(frame, area, screen, 0..count, "");
                mark_dragged(frame, screen, &rows);
            })
            .unwrap();

        (frame.buffer.clone(), rows)
    }

    fn dragged(screen: &mut Screen, area: Rect, from: (u16, u16), to: (u16, u16)) -> String {
        let (_, rows) = drawn(screen, area);

        screen.clear_dragged();
        press_code(screen, &rows, from.into());
        drag_code(screen, &rows, to.into());

        dragged_text(screen)
    }

    const AREA: Rect = Rect::new(3, 1, 40, 8);
    const CODE: u16 = 3 + 12;

    #[test]
    fn a_drag_picks_symbols_on_the_side_it_started_on() {
        let mut screen = screen(PATCH, false);
        let mut picked = |from, to| dragged(&mut screen, AREA, from, to);

        assert_eq!(picked((CODE + 1, 3), (CODE + 2, 3)), "ne");
        assert_eq!(picked((CODE + 2, 3), (CODE + 1, 3)), "ne");
        assert_eq!(picked((CODE + 1, 3), (CODE + 9, 5)), "ne\n\tnew 漢");
        assert_eq!(picked((CODE + 4, 4), (CODE, 6)), "line\nt");
        assert_eq!(picked((CODE, 5), (CODE + 30, 6)), "\tnew 漢字 line\ntwo");

        assert_eq!(picked((3, 3), (4, 6)), "one\n\tnew 漢字 line");
        assert_eq!(picked((CODE, 2), (CODE + 1, 3)), "on");
        assert_eq!(picked((CODE, 1), (CODE + 9, 2)), "");
        assert_eq!(picked((CODE, 60), (CODE, 3)), "");
    }

    #[test]
    fn a_split_drag_stays_in_its_half() {
        let mut screen = screen(PATCH, true);
        let (left, right) = (3 + 7, 3 + 20 + 1 + 7);

        let mut picked = |from, to| dragged(&mut screen, AREA, from, to);

        assert_eq!(picked((left, 3), (right + 2, 4)), "one\nold line");
        assert_eq!(picked((right + 1, 3), (left, 6)), "ne\n\tnew 漢字 line");
        assert_eq!(picked((left + 4, 4), (left + 5, 4)), "li");
    }

    #[test]
    fn wrapped_code_is_one_line() {
        let area = Rect::new(0, 0, 16, 12);
        let mut screen = screen(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -9999 +10000 @@\n-abcdefghij\n+0123456789\n",
            false,
        );

        assert_eq!(dragged(&mut screen, area, (13, 2), (12, 4)), "bcdefghi");
        assert_eq!(dragged(&mut screen, area, (13, 5), (15, 5)), "012");
        assert_eq!(dragged(&mut screen, area, (13, 5), (13, 6)), "0123");
    }

    #[test]
    fn what_is_marked_is_what_is_copied() {
        for (is_split, from, to) in [
            (false, (CODE + 2, 3), (CODE + 5, 6)),
            (false, (CODE + 4, 4), (CODE + 1, 6)),
            (true, (3 + 7 + 1, 3), (3 + 7 + 5, 4)),
            (true, (3 + 21 + 7 + 1, 3), (3 + 21 + 7 + 9, 5)),
        ] {
            let mut screen = screen(PATCH, is_split);
            let text = dragged(&mut screen, AREA, from, to);
            let (buffer, _) = drawn(&screen, AREA);

            let select = palette::tints().select;
            let marked: String = AREA
                .positions()
                .filter(|&at| buffer[at].bg == select)
                .map(|at| buffer[at].symbol())
                .collect();
            let plain = |text: &str| text.replace([' ', '\t', '\n', '⇥', '␍'], "");

            assert!(!marked.is_empty());
            assert_eq!(plain(&marked), plain(&text), "split {is_split}");
        }
    }

    #[test]
    fn dragging_past_an_edge_scrolls_until_the_end() {
        let area = Rect::new(3, 1, 40, 3);
        let mut screen = screen(PATCH, false);
        let layout = Layout {
            in_log: false,
            in_branches: false,

            head_rows: 0,
            height: 3,
            list_cols: 2,
            view_width: 40,
            range: 0..screen.patch.lines.len(),
        };
        let (_, rows) = drawn(&screen, area);

        assert_eq!(layout.view(), area);
        assert!(!scroll_code(&mut screen, &rows, drag_pane(&rows, &layout)));

        press_code(&mut screen, &rows, (CODE, 3).into());
        drag_code(&mut screen, &rows, (CODE, 4).into());
        assert!(screen.text_drag.wait(drag_pane(&rows, &layout)) <= text::DRAG_SCROLL);

        screen.text_drag.drag.scrolled_at -= text::DRAG_SCROLL;
        assert!(scroll_code(&mut screen, &rows, drag_pane(&rows, &layout)));
        assert_eq!(screen.nav.cursor, 3);

        let at_end = Layout {
            range: 0..3,
            ..layout
        };
        assert_eq!(
            screen.text_drag.wait(drag_pane(&rows, &at_end)),
            Duration::MAX
        );
    }

    #[test]
    fn keys_act_on_the_rows_of_a_drag_over_several_lines() {
        let mut screen = screen(PATCH, false);

        dragged(&mut screen, AREA, (CODE, 5), (CODE + 1, 3));
        screen.nav.cursor = 0;
        screen.text_drag.pick_rows(&mut screen.nav);
        assert_eq!(selection(screen.nav), Some(2..=4));

        screen.clear_dragged();
        assert_eq!(selection(screen.nav), None);
        assert!(screen.text_drag.is_idle());

        dragged(&mut screen, AREA, (CODE, 3), (CODE + 1, 3));
        screen.text_drag.pick_rows(&mut screen.nav);
        assert_eq!((screen.nav.anchor, screen.nav.cursor), (None, 2));
    }

    #[test]
    fn yank_keeps_new_side_unless_only_removed_lines_picked() {
        let t = |s: &str| s.into();
        let lines = [
            diff::Line::Hunk(t("@@ -1,3 +1,3 @@")),
            diff::Line::Same {
                old: 1,
                new: 1,
                line: t("a"),
            },
            diff::Line::Del {
                old: 2,
                line: t("b"),
            },
            diff::Line::Add {
                new: 2,
                line: t("B"),
            },
            diff::Line::Same {
                old: 3,
                new: 3,
                line: t("c"),
            },
        ];

        assert_eq!(yank_text(&lines, None, 0..=4), "a\nB\nc\n");
        assert_eq!(yank_text(&lines, None, 2..=2), "b\n");
        assert_eq!(yank_text(&lines, None, 0..=0), "");

        let rows = split_rows(&lines);

        assert_eq!(yank_text(&lines, Some(&rows), 1..=2), "a\nB\n");
        assert_eq!(yank_text(&lines, Some(&rows), 0..=3), "a\nB\nc\n");
    }
}
