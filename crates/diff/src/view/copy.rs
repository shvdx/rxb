use super::*;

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

pub fn mouse_drag(
    nav: &mut Nav,
    drag: &mut Drag,
    event: MouseEvent,
    drawn: &[(usize, Rect)],
) -> bool {
    let spot = Position::new(event.column, event.row);

    match event.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            let Some(&(at, _)) = drawn.iter().find(|(_, rect)| rect.contains(spot)) else {
                return false;
            };

            nav.focus = Focus::Diff;
            nav.cursor = at;
            nav.anchor = Some(at);
            *drag = Drag::Held;
            false
        }
        MouseEventKind::Drag(MouseButton::Left) if *drag == Drag::Held => {
            if let Some(at) = nearest_row(drawn, event.row) {
                nav.cursor = at;
            }

            false
        }
        MouseEventKind::Up(MouseButton::Left) if *drag == Drag::Held => {
            if nav.anchor == Some(nav.cursor) {
                nav.anchor = None;
                *drag = Drag::Idle;
                return false;
            }

            *drag = Drag::Released;
            true
        }
        _ => false,
    }
}

fn nearest_row(drawn: &[(usize, Rect)], y: u16) -> Option<usize> {
    let &(first, top) = drawn.first()?;
    let &(last, _) = drawn.last()?;

    if y < top.y {
        return Some(first.saturating_sub(1));
    }

    Some(
        drawn
            .iter()
            .find(|(_, rect)| y < rect.bottom())
            .map_or(last + 1, |(at, _)| *at),
    )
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

    #[test]
    fn drag_past_the_edges_steps_one_row_out() {
        let rect = |y: u16, height: u16| Rect::new(10, y, 40, height);
        let drawn = [(4, rect(2, 1)), (5, rect(3, 2)), (6, rect(5, 1))];

        assert_eq!(nearest_row(&drawn, 0), Some(3));
        assert_eq!(nearest_row(&drawn, 2), Some(4));
        assert_eq!(nearest_row(&drawn, 4), Some(5));
        assert_eq!(nearest_row(&drawn, 5), Some(6));
        assert_eq!(nearest_row(&drawn, 9), Some(7));
        assert_eq!(nearest_row(&[], 3), None);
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
