use super::*;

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

    draw_head(frame, head_area, head);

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

    spots.push((list, Spot::Files));
    spots.push((view, Spot::View));
    draw_files(frame, list, patch, collapsed, nav, branch_part, spots);

    let Patch {
        lines,
        marks,
        colors,
        rows,
        ..
    } = patch;
    let visible = nav.top..layout.range.end;
    let drawn = if nav.is_split {
        draw_split(frame, view, lines, marks, colors, rows, visible)
    } else {
        draw(frame, view, lines, marks, colors, visible)
    };

    if nav.focus == Focus::Diff {
        mark_selection(frame, nav, &drawn);
        mark_cursor(frame, view, lines, rows, nav, &drawn);
    }

    drawn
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

fn grow(drawn: &mut [(usize, Rect)], y: u16) {
    if let Some((_, rect)) = drawn.last_mut() {
        rect.height = y - rect.y;
    }
}

fn draw_split(
    frame: &mut Frame,
    area: Rect,
    lines: &[diff::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    rows: &[Row],
    visible: Range<usize>,
) -> Vec<(usize, Rect)> {
    let (left_cols, right_cols) = split_widths(area.width as usize);
    let mut drawn = Vec::new();
    let mut y = area.y;

    for at in visible {
        if y < area.bottom() {
            drawn.push((
                at,
                Rect {
                    y,
                    height: 1,
                    ..area
                },
            ));
        }

        match rows[at] {
            Row::Wide(i) => {
                for line in row(&lines[i], &marks[i], &colors[i], area.width as usize) {
                    if y >= area.bottom() {
                        return drawn;
                    }

                    let full = Rect {
                        y,
                        height: 1,
                        ..area
                    };

                    frame.render_widget(line, full);
                    y += 1;
                    grow(&mut drawn, y);
                }
            }
            Row::Pair(old, new) => {
                let left = old.map_or_else(Vec::new, |i| {
                    side(&lines[i], &marks[i], &colors[i], true, left_cols)
                });
                let right = new.map_or_else(Vec::new, |i| {
                    side(&lines[i], &marks[i], &colors[i], false, right_cols)
                });

                for k in 0..left.len().max(right.len()) {
                    if y >= area.bottom() {
                        return drawn;
                    }

                    let full = Rect {
                        y,
                        height: 1,
                        ..area
                    };

                    let left_rect = Rect {
                        width: left_cols as u16,
                        ..full
                    };

                    let divider = Rect {
                        x: area.x + left_cols as u16,
                        width: 1.min(area.width - left_cols as u16),
                        ..full
                    };

                    let right_rect = Rect {
                        x: area.x + left_cols as u16 + 1,
                        width: right_cols as u16,
                        ..full
                    };

                    frame.render_widget(
                        Span::styled("│", Style::new().fg(palette::tints().rule)),
                        divider,
                    );

                    if let Some(line) = left.get(k) {
                        frame.render_widget(line, left_rect);
                    }

                    if let Some(line) = right.get(k) {
                        frame.render_widget(line, right_rect);
                    }

                    y += 1;
                    grow(&mut drawn, y);
                }
            }
        }
    }

    drawn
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

pub(super) fn draw(
    frame: &mut Frame,
    area: Rect,
    lines: &[diff::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    visible: Range<usize>,
) -> Vec<(usize, Rect)> {
    let mut drawn = Vec::new();
    let mut y = area.y;

    for i in visible {
        if y < area.bottom() {
            drawn.push((
                i,
                Rect {
                    y,
                    height: 1,
                    ..area
                },
            ));
        }

        for line in row(&lines[i], &marks[i], &colors[i], area.width as usize) {
            if y >= area.bottom() {
                return drawn;
            }

            let full = Rect {
                y,
                height: 1,
                ..area
            };

            frame.render_widget(line, full);
            y += 1;
            grow(&mut drawn, y);
        }
    }

    drawn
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

fn gutter(old: Option<u32>, new: Option<u32>) -> String {
    let num = |n: Option<u32>| n.map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));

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
        .map(|(r, _)| r.start)
        .chain(marks.iter().flat_map(|r| [r.start, r.end]))
        .chain(found.iter().flat_map(|r| [r.start, r.end]))
        .filter(|at| window.contains(at))
        .chain([window.start, window.end])
        .collect();

    cuts.sort_unstable();
    cuts.dedup();

    cuts.windows(2)
        .map(|w| {
            let piece = &text[w[0]..w[1]];

            let style = if found.iter().any(|f| f.contains(&w[0])) {
                Style {
                    bg: Some(palette::tints().found),
                    ..style
                }
            } else if marks.iter().any(|m| m.contains(&w[0])) {
                Style {
                    bg: palette::tints().mark(style.bg),
                    ..style
                }
            } else {
                style
            };

            match colors.iter().find(|(r, _)| r.contains(&w[0])) {
                Some((_, Color::Indexed(diff::syntax::COMMENT))) => {
                    Span::styled(piece, style.fg(palette::tints().muted))
                }
                Some((_, fg)) => Span::styled(piece, style.fg(*fg)),
                None => Span::styled(piece, style),
            }
        })
        .collect()
}
