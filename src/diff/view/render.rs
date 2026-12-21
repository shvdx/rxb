use super::*;

const NOTE_GUTTER_COLS: usize = "1234 1234 ".len();

pub(super) fn draw_screen(
    frame: &mut Frame,
    area: Rect,
    state: &State,
    layout: &Layout,
    spots: &mut Vec<(Rect, Spot)>,
) -> Vec<(usize, Rect)> {
    let Screen {
        patch,
        nav,
        collapsed,
        head,
    } = current(state);
    let nav = *nav;

    let head_area = Rect {
        height: layout.head_rows as u16,
        ..area
    };
    let body = Rect {
        y: area.y + layout.head_rows as u16,
        height: area.height.saturating_sub(layout.head_rows as u16),
        ..area
    };
    let list = Rect {
        width: layout.list_cols as u16,
        ..body
    };
    let view = Rect {
        x: body.x + layout.list_cols as u16,
        width: layout.view_width as u16,
        ..body
    };
    let branch_part = (state.tab == Tab::Diff).then_some((
        &state.history,
        &state.branches[..],
        layout.in_branches,
    ));

    draw_head(frame, head_area, head);
    spots.push((list, Spot::Files));
    spots.push((view, Spot::View));
    draw_files(frame, list, patch, collapsed, nav, branch_part, spots);

    let visible = nav.top..layout.range.end;
    let drawn = if nav.is_split {
        draw_split(frame, view, patch, visible)
    } else {
        draw(frame, view, patch, visible)
    };

    if nav.focus == Focus::Diff {
        mark_selection(frame, nav, &drawn);
        mark_cursor(frame, view, &patch.lines, &patch.rows, nav, &drawn);
    }

    drawn
}

fn draw(frame: &mut Frame, area: Rect, patch: &Patch, visible: Range<usize>) -> Vec<(usize, Rect)> {
    let Patch {
        lines,
        marks,
        colors,
        notes,
        ..
    } = patch;
    let cols = area.width as usize;

    let mut drawn = Vec::new();
    let mut y = area.y;

    for i in visible {
        if y >= area.bottom() {
            break;
        }

        let shown = row(&lines[i], &marks[i], &colors[i], cols);
        let used = draw_lines(frame, area, y, shown);

        drawn.push((
            i,
            Rect {
                y,
                height: used,
                ..area
            },
        ));
        y += used;
        y += draw_lines(frame, area, y, note_rows(&notes[i], cols));
    }

    drawn
}

fn draw_lines(frame: &mut Frame, area: Rect, top: u16, lines: Vec<Line>) -> u16 {
    let mut y = top;

    for line in lines {
        if y >= area.bottom() {
            break;
        }

        frame.render_widget(line, row_rect(area, y));
        y += 1;
    }

    y - top
}

pub(super) fn row<'a>(
    line: &'a diff::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    cols: usize,
) -> Vec<Line<'a>> {
    match line {
        diff::Line::File(path) => vec![
            Line::styled(path.as_ref(), Style::new().fg(Color::Cyan)).add_modifier(Modifier::BOLD),
        ],
        diff::Line::Hunk(text) => vec![Line::styled(
            text.as_ref(),
            Style::new().fg(palette::tints().muted),
        )],
        diff::Line::Same { old, new, line } => wrapped(
            gutter(Some(*old), Some(*new)),
            ' ',
            line.as_ref(),
            &[],
            colors,
            Style::new(),
            cols,
        ),
        diff::Line::Add { new, line } => wrapped(
            gutter(None, Some(*new)),
            '▌',
            line.as_ref(),
            marks,
            colors,
            Style::new().fg(Color::Green).bg(palette::tints().add),
            cols,
        ),
        diff::Line::Del { old, line } => wrapped(
            gutter(Some(*old), None),
            '▌',
            line.as_ref(),
            marks,
            colors,
            Style::new().fg(Color::Red).bg(palette::tints().del),
            cols,
        ),
        diff::Line::Rename(from) => vec![Line::styled(
            format!("renamed from {from}"),
            Style::new().fg(palette::tints().muted),
        )],
        diff::Line::Note(text) => vec![Line::styled(
            text.as_ref(),
            Style::new().fg(palette::tints().muted),
        )],
    }
}

pub(super) fn row_note_rows(notes: &[Vec<LineNote>], row: Row, cols: usize) -> Vec<Line<'static>> {
    let (old, new) = match row {
        Row::Wide(i) => (None, Some(i)),
        Row::Pair(old, new) => (old, new),
    };
    let left = old.map_or(&[][..], |i| &notes[i][..]);
    let right = new.map_or(&[][..], |i| &notes[i][..]);

    let mut rows = note_rows(left, cols);

    rows.extend(note_rows(right, cols));

    rows
}

pub(super) fn note_rows(notes: &[LineNote], cols: usize) -> Vec<Line<'static>> {
    let indent = " ".repeat(NOTE_GUTTER_COLS);
    let muted = Style::new().fg(palette::tints().muted);
    let room = cols.saturating_sub(NOTE_GUTTER_COLS + 2);

    let mut rows = Vec::new();

    for note in notes {
        let color = match note.kind {
            NoteKind::Posted => Color::Blue,
            NoteKind::Pending => Color::Yellow,
            NoteKind::Resolved => palette::tints().muted,
        };
        let bar = || {
            vec![
                Span::raw(indent.clone()),
                Span::styled("┃ ", Style::new().fg(color)),
            ]
        };

        let mut head = bar();

        head.push(Span::styled(note.head.clone(), muted));
        rows.push(Line::from(head));

        for piece in word_wrap(&note.body, room) {
            let mut text = bar();

            text.push(Span::raw(piece));
            rows.push(Line::from(text));
        }
    }

    rows
}

fn gutter(old: Option<u32>, new: Option<u32>) -> String {
    let num = |number: Option<u32>| {
        number.map_or_else(|| "    ".to_owned(), |number| format!("{number:>4}"))
    };

    format!("{} {} ", num(old), num(new))
}

fn wrapped<'a>(
    gutter: String,
    mark: char,
    text: &'a str,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    style: Style,
    cols: usize,
) -> Vec<Line<'a>> {
    let blank = " ".repeat(gutter.len());
    let pieces = breaks(text, cols.saturating_sub(gutter.len() + 2));

    pieces
        .into_iter()
        .enumerate()
        .map(|(k, piece)| {
            let gutter = if k == 0 {
                gutter.clone()
            } else {
                blank.clone()
            };
            let mark = format!("{mark} ");

            let mut spans = vec![
                Span::styled(gutter, Style::new().fg(palette::tints().muted)),
                Span::styled(mark, style),
            ];
            spans.extend(split(text, piece, marks, colors, style));

            tinted(Line::from(spans), style)
        })
        .collect()
}

fn breaks(text: &str, cols: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut used) = (0, 0);

    for (i, c) in text.char_indices() {
        let width = c.width().unwrap_or(0);

        if used + width > cols && used > 0 {
            out.push(start..i);
            (start, used) = (i, 0);
        }

        used += width;
    }

    out.push(start..text.len());

    out
}

fn tinted(line: Line<'_>, style: Style) -> Line<'_> {
    match style.bg {
        Some(bg) => line.bg(bg),
        None => line,
    }
}

pub(super) fn split<'a>(
    text: &'a str,
    window: Range<usize>,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    style: Style,
) -> Vec<Span<'a>> {
    let found = diff::find::ranges(text);
    let mut cuts: Vec<usize> = colors
        .iter()
        .map(|(span, _)| span.start)
        .chain(marks.iter().flat_map(|mark| [mark.start, mark.end]))
        .chain(found.iter().flat_map(|hit| [hit.start, hit.end]))
        .filter(|at| window.contains(at))
        .chain([window.start, window.end])
        .collect();

    cuts.sort_unstable();
    cuts.dedup();

    cuts.windows(2)
        .map(|pair| {
            let (start, end) = (pair[0], pair[1]);
            let piece = &text[start..end];
            let style = if found.iter().any(|hit| hit.contains(&start)) {
                Style {
                    bg: Some(palette::tints().found),
                    ..style
                }
            } else if marks.iter().any(|mark| mark.contains(&start)) {
                Style {
                    bg: palette::tints().mark(style.bg),
                    ..style
                }
            } else {
                style
            };

            match colors.iter().find(|(span, _)| span.contains(&start)) {
                Some((_, Color::Indexed(diff::syntax::COMMENT))) => {
                    Span::styled(piece, style.fg(palette::tints().muted))
                }
                Some((_, fg)) => Span::styled(piece, style.fg(*fg)),
                None => Span::styled(piece, style),
            }
        })
        .collect()
}

fn draw_split(
    frame: &mut Frame,
    area: Rect,
    patch: &Patch,
    visible: Range<usize>,
) -> Vec<(usize, Rect)> {
    let Patch {
        lines,
        marks,
        colors,
        rows,
        notes,
        ..
    } = patch;
    let (left_cols, right_cols) = split_widths(area.width as usize);
    let mut drawn = Vec::new();
    let mut y = area.y;

    for at in visible {
        if y >= area.bottom() {
            break;
        }

        let used = match rows[at] {
            Row::Wide(i) => {
                let shown = row(&lines[i], &marks[i], &colors[i], area.width as usize);

                draw_lines(frame, area, y, shown)
            }
            Row::Pair(old, new) => {
                let left = old.map_or_else(Vec::new, |i| {
                    side(&lines[i], &marks[i], &colors[i], true, left_cols)
                });
                let right = new.map_or_else(Vec::new, |i| {
                    side(&lines[i], &marks[i], &colors[i], false, right_cols)
                });

                draw_pair(frame, area, y, left_cols, left, right)
            }
        };

        drawn.push((
            at,
            Rect {
                y,
                height: used,
                ..area
            },
        ));
        y += used;
        y += draw_lines(
            frame,
            area,
            y,
            row_note_rows(notes, rows[at], area.width as usize),
        );
    }

    drawn
}

fn draw_pair(
    frame: &mut Frame,
    area: Rect,
    top: u16,
    left_cols: usize,
    left: Vec<Line>,
    right: Vec<Line>,
) -> u16 {
    let divider = Span::styled("│", Style::new().fg(palette::tints().rule));
    let left_width = left_cols as u16;
    let mut left = left.into_iter();
    let mut right = right.into_iter();
    let mut y = top;

    while y < area.bottom() {
        let (old, new) = (left.next(), right.next());

        if old.is_none() && new.is_none() {
            break;
        }

        let full = row_rect(area, y);
        let old_rect = Rect {
            width: left_width,
            ..full
        };
        let divider_rect = Rect {
            x: area.x + left_width,
            width: 1.min(area.width - left_width),
            ..full
        };
        let new_rect = Rect {
            x: area.x + left_width + 1,
            width: area.width.saturating_sub(left_width + 1),
            ..full
        };

        frame.render_widget(divider.clone(), divider_rect);

        if let Some(line) = old {
            frame.render_widget(line, old_rect);
        }

        if let Some(line) = new {
            frame.render_widget(line, new_rect);
        }

        y += 1;
    }

    y - top
}

pub(super) fn side<'a>(
    line: &'a diff::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    is_old: bool,
    cols: usize,
) -> Vec<Line<'a>> {
    let (n, mark, text, marks, style) = match line {
        diff::Line::Same { old, new, line } => {
            let n = if is_old { *old } else { *new };

            (n, ' ', line.as_ref(), &[][..], Style::new())
        }
        diff::Line::Add { new, line } => (
            *new,
            '▌',
            line.as_ref(),
            marks,
            Style::new().fg(Color::Green).bg(palette::tints().add),
        ),
        diff::Line::Del { old, line } => (
            *old,
            '▌',
            line.as_ref(),
            marks,
            Style::new().fg(Color::Red).bg(palette::tints().del),
        ),
        _ => unreachable!("pair holds content lines"),
    };

    wrapped(format!("{n:>4} "), mark, text, marks, colors, style, cols)
}

fn mark_cursor(
    frame: &mut Frame,
    view: Rect,
    lines: &[diff::Line],
    rows: &[Row],
    nav: Nav,
    drawn: &[(usize, Rect)],
) {
    let Some(&(_, rect)) = drawn.iter().find(|(at, _)| *at == nav.cursor) else {
        return;
    };

    let halves = match (nav.is_split, rows.get(nav.cursor)) {
        (true, Some(&Row::Pair(old, new))) => {
            let (left_cols, right_cols) = split_widths(view.width as usize);
            let left = Rect {
                width: left_cols as u16,
                ..rect
            };
            let right = Rect {
                x: rect.x + left_cols as u16 + 1,
                width: right_cols as u16,
                ..rect
            };

            vec![(left, old, 4), (right, new, 4)]
        }
        (true, Some(&Row::Wide(i))) => vec![(rect, Some(i), 9)],
        _ => vec![(rect, Some(nav.cursor), 9)],
    };

    for (area, line, gutter) in halves {
        let bg = line.map_or(palette::tints().select, |i| cursor_bg(&lines[i]));

        tint(frame, area, bg);

        let has_numbers = line.is_some_and(|i| code(&lines[i]).is_some());

        if has_numbers {
            let number = Rect {
                height: 1,
                width: gutter.min(area.width),
                ..area
            };

            frame.buffer_mut().set_style(
                number,
                Style::new().fg(Color::Reset).add_modifier(Modifier::BOLD),
            );
        }
    }
}

fn cursor_bg(line: &diff::Line) -> Color {
    let tints = palette::tints();

    match line {
        diff::Line::Add { .. } => tints.add_mark,
        diff::Line::Del { .. } => tints.del_mark,
        _ => tints.select,
    }
}

pub(super) fn tint(frame: &mut Frame, area: Rect, bg: Color) {
    let found = palette::tints().found;
    let buffer = frame.buffer_mut();
    let area = area.intersection(buffer.area);

    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buffer[(x, y)];

            if cell.bg != found {
                cell.set_bg(bg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_block_wraps_under_a_bar_past_the_gutter() {
        let notes = [
            LineNote {
                head: "al · 1 hour ago".to_owned(),
                body: "use a slice here".to_owned(),
                kind: NoteKind::Posted,
            },
            LineNote {
                head: "pending".to_owned(),
                body: "why".to_owned(),
                kind: NoteKind::Pending,
            },
        ];
        let rows: Vec<String> = note_rows(&notes, 22).iter().map(Line::to_string).collect();

        assert_eq!(
            rows,
            [
                "          ┃ al · 1 hour ago",
                "          ┃ use a",
                "          ┃ slice here",
                "          ┃ pending",
                "          ┃ why",
            ]
        );
        assert!(note_rows(&[], 22).is_empty());
        assert_eq!(row_note_rows(&[Vec::new()], Row::Wide(0), 22).len(), 0);
    }
}
