use super::*;

const NOTE_GUTTER_COLS: usize = "1234 1234 ".len();
const SIDE_GUTTER_COLS: usize = "1234 ".len();
const TAB_COLS: usize = 4;
const TAB_MARK: &str = "⇥";
const RETURN_MARK: &str = "␍";
const THREAD_HINT: &str = " enter reply · resolve ";

#[derive(Clone, Copy)]
struct Code<'a, 'b> {
    text: &'a str,
    marks: &'b [Range<usize>],
    colors: &'b [(Range<usize>, Color)],
    find: &'b str,
}

pub fn draw_screen(
    frame: &mut Frame,
    area: Rect,
    state: &State,
    layout: &Layout,
    spots: &mut Vec<(Rect, Spot)>,
) -> Vec<(usize, Rect)> {
    let screen = current(state);
    let Screen {
        patch, nav, head, ..
    } = screen;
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
    draw_files(frame, list, screen, branch_part, &state.find, spots);

    let visible = nav.top..layout.range.end;
    let drawn = if nav.is_split {
        draw_split(frame, view, patch, visible, &state.find)
    } else {
        draw(frame, view, patch, visible, &state.find)
    };

    if nav.focus == Focus::Diff {
        mark_selection(frame, nav, &drawn);
        mark_cursor(frame, view, &patch.lines, &patch.rows, nav, &drawn);
        hint_threads(frame, view, patch, nav, &drawn);
    }

    mark_notes(frame, view, patch, nav.is_split, &drawn);

    drawn
}

fn mark_notes(
    frame: &mut Frame,
    view: Rect,
    patch: &Patch,
    is_split: bool,
    drawn: &[(usize, Rect)],
) {
    for &(at, rect) in drawn {
        for (line, x) in note_spots(patch, is_split, at, view.width as usize) {
            let Some(kind) = note_mark(&patch.notes[line]) else {
                continue;
            };
            let spot = (rect.x + x as u16, rect.y);

            if let Some(cell) = frame.buffer_mut().cell_mut(spot) {
                cell.set_symbol("●").set_fg(note_color(kind));
            }
        }
    }
}

fn hint_threads(frame: &mut Frame, view: Rect, patch: &Patch, nav: Nav, drawn: &[(usize, Rect)]) {
    let Some(&(_, rect)) = drawn.iter().find(|(at, _)| *at == nav.cursor) else {
        return;
    };

    let spots = note_spots(patch, nav.is_split, nav.cursor, view.width as usize);
    let Some(&(last, x)) = spots.last() else {
        return;
    };

    let has_thread = spots.iter().any(|&(line, _)| {
        patch.notes[line]
            .iter()
            .any(|note| note.kind != NoteKind::Pending)
    });
    let used = x + 2 + code(&patch.lines[last]).map_or(0, line_cols);
    let hint_cols = THREAD_HINT.width();

    if !has_thread || used + hint_cols + 1 > view.width as usize {
        return;
    }

    let hint = Rect {
        x: rect.x + view.width - hint_cols as u16,
        y: rect.y,
        width: hint_cols as u16,
        height: 1,
    };

    frame.render_widget(Line::styled(THREAD_HINT, palette::muted()), hint);
}

fn note_spots(patch: &Patch, is_split: bool, at: usize, cols: usize) -> Vec<(usize, usize)> {
    if !is_split {
        return vec![(at, NOTE_GUTTER_COLS)];
    }

    let (left_cols, _) = split_widths(cols);

    match patch.rows[at] {
        Row::Wide(line) => vec![(line, NOTE_GUTTER_COLS)],
        Row::Pair(old, new) => {
            let old = old.map(|line| (line, SIDE_GUTTER_COLS));
            let new = new.map(|line| (line, left_cols + 1 + SIDE_GUTTER_COLS));

            old.into_iter().chain(new).collect()
        }
    }
}

fn note_mark(notes: &[LineNote]) -> Option<NoteKind> {
    [NoteKind::Posted, NoteKind::Pending, NoteKind::Resolved]
        .into_iter()
        .find(|kind| notes.iter().any(|note| note.kind == *kind))
}

fn note_color(kind: NoteKind) -> Color {
    match kind {
        NoteKind::Posted => Color::Blue,
        NoteKind::Pending => Color::Yellow,
        NoteKind::Resolved => palette::tints().muted,
    }
}

fn draw(
    frame: &mut Frame,
    area: Rect,
    patch: &Patch,
    visible: Range<usize>,
    find: &str,
) -> Vec<(usize, Rect)> {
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

        let shown = row(&lines[i], &marks[i], &colors[i], find, cols);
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

pub fn row<'a>(
    line: &'a diff::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    find: &str,
    cols: usize,
) -> Vec<Line<'a>> {
    let code = |text: &'a str| Code {
        text,
        marks,
        colors,
        find,
    };

    match line {
        diff::Line::File(path) => vec![
            Line::styled(path.as_ref(), Style::new().fg(Color::Cyan)).add_modifier(Modifier::BOLD),
        ],
        diff::Line::Hunk(text) => vec![Line::styled(printable(text, 0), palette::muted())],
        diff::Line::Same { old, new, line } => wrapped(
            gutter(Some(*old), Some(*new)),
            ' ',
            Code {
                marks: &[],
                ..code(line)
            },
            Style::new(),
            cols,
        ),
        diff::Line::Add { new, line } => wrapped(
            gutter(None, Some(*new)),
            '▌',
            code(line),
            Style::new().fg(Color::Green).bg(palette::tints().add),
            cols,
        ),
        diff::Line::Del { old, line } => wrapped(
            gutter(Some(*old), None),
            '▌',
            code(line),
            Style::new().fg(Color::Red).bg(palette::tints().del),
            cols,
        ),
        diff::Line::Rename(from) => vec![Line::styled(
            format!("renamed from {from}"),
            palette::muted(),
        )],
        diff::Line::Note(text) => vec![Line::styled(text.as_ref(), palette::muted())],
    }
}

pub fn row_note_rows(notes: &[Vec<LineNote>], row: Row, cols: usize) -> Vec<Line<'static>> {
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

pub fn note_rows(notes: &[LineNote], cols: usize) -> Vec<Line<'static>> {
    let indent = " ".repeat(NOTE_GUTTER_COLS);
    let muted = palette::muted();
    let room = cols.saturating_sub(NOTE_GUTTER_COLS + 2);

    let mut rows = Vec::new();

    for note in notes {
        let color = note_color(note.kind);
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
    code: Code<'a, '_>,
    style: Style,
    cols: usize,
) -> Vec<Line<'a>> {
    let blank = " ".repeat(gutter.len());
    let pieces = breaks(code.text, cols.saturating_sub(gutter.len() + 2));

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
                Span::styled(gutter, palette::muted()),
                Span::styled(mark, style),
            ];
            spans.extend(split(code, piece, style));

            tinted(Line::from(spans), style)
        })
        .collect()
}

fn breaks(text: &str, cols: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let (mut start, mut used) = (0, 0);

    for (i, symbol) in text.grapheme_indices(true) {
        let is_full = used + code_cols(symbol, used) > cols;

        if is_full && used > 0 {
            out.push(start..i);
            (start, used) = (i, 0);
        }

        used += code_cols(symbol, used);
    }

    out.push(start..text.len());

    out
}

pub fn printable(text: &str, column: usize) -> Cow<'_, str> {
    if !text.contains(char::is_control) {
        return Cow::Borrowed(text);
    }

    let mut out = String::with_capacity(text.len());
    let mut used = column;

    for symbol in text.graphemes(true) {
        let cols = code_cols(symbol, used);

        match symbol {
            "\t" => out.extend(iter::repeat_n(' ', cols)),
            _ if symbol.contains(char::is_control) => continue,
            _ => out.push_str(symbol),
        }

        used += cols;
    }

    Cow::Owned(out)
}

fn line_cols(text: &str) -> usize {
    text.graphemes(true)
        .fold(0, |used, symbol| used + code_cols(symbol, used))
}

fn code_cols(symbol: &str, column: usize) -> usize {
    match symbol {
        "\t" => TAB_COLS - column % TAB_COLS,
        "\r" => RETURN_MARK.width(),
        _ => symbol_cols(symbol),
    }
}

pub fn symbol_cols(symbol: &str) -> usize {
    if symbol.contains(char::is_control) {
        return 0;
    }

    usize::from(symbol.cell_width())
}

pub fn text_cols(text: &str) -> usize {
    text.graphemes(true).map(symbol_cols).sum()
}

fn tinted(line: Line<'_>, style: Style) -> Line<'_> {
    match style.bg {
        Some(bg) => line.bg(bg),
        None => line,
    }
}

fn split<'a>(code: Code<'a, '_>, window: Range<usize>, style: Style) -> Vec<Span<'a>> {
    let Code {
        text,
        marks,
        colors,
        find,
    } = code;
    let found = diff::find::matches(text, find);
    let mut cuts: Vec<usize> = colors
        .iter()
        .map(|(span, _)| span.start)
        .chain(marks.iter().flat_map(|mark| [mark.start, mark.end]))
        .chain(found.iter().flat_map(|hit| [hit.start, hit.end]))
        .chain(
            text.match_indices(['\t', '\r'])
                .flat_map(|(at, _)| [at, at + 1]),
        )
        .filter(|at| window.contains(at))
        .chain([window.start, window.end])
        .collect();

    cuts.sort_unstable();
    cuts.dedup();

    let mut column = 0;

    cuts.windows(2)
        .map(|pair| {
            let (start, end) = (pair[0], pair[1]);
            let mark = control_mark(&text[start..end], column);
            let is_mark = mark.is_some();
            let piece = mark.map_or_else(|| printable(&text[start..end], column), Cow::Owned);

            column += text_cols(&piece);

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

            if is_mark {
                return Span::styled(piece, style.fg(palette::tints().muted));
            }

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

fn control_mark(piece: &str, column: usize) -> Option<String> {
    match piece {
        "\t" => {
            let cols = code_cols(piece, column);

            Some(format!("{TAB_MARK:<cols$}"))
        }
        "\r" => Some(RETURN_MARK.to_owned()),
        _ => None,
    }
}

fn draw_split(
    frame: &mut Frame,
    area: Rect,
    patch: &Patch,
    visible: Range<usize>,
    find: &str,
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
                let shown = row(&lines[i], &marks[i], &colors[i], find, area.width as usize);

                draw_lines(frame, area, y, shown)
            }
            Row::Pair(old, new) => {
                let left = old.map_or_else(Vec::new, |i| {
                    side(&lines[i], &marks[i], &colors[i], true, find, left_cols)
                });
                let right = new.map_or_else(Vec::new, |i| {
                    side(&lines[i], &marks[i], &colors[i], false, find, right_cols)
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
    let divider = Span::styled("│", palette::rule());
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

pub fn side<'a>(
    line: &'a diff::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    is_old: bool,
    find: &str,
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

    let code = Code {
        text,
        marks,
        colors,
        find,
    };

    wrapped(format!("{n:>4} "), mark, code, style, cols)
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

pub fn tint(frame: &mut Frame, area: Rect, bg: Color) {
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

    #[test]
    fn tabs_reach_the_next_stop_and_wrap_with_the_line() {
        assert_eq!(printable("\ta\tbcd\te\r", 0), "    a   bcd e");
        assert_eq!(printable("\tx", 3), " x");
        assert!(matches!(printable("plain", 2), Cow::Borrowed("plain")));

        assert_eq!(breaks("\tab", 6).len(), 1);
        assert_eq!(breaks("abc\td", 4), [0..4, 4..5]);
        assert_eq!(breaks("abcd\te", 6), [0..4, 4..6]);
        assert_eq!(breaks("\t\t", 2), [0..1, 1..2]);
    }

    #[test]
    fn a_tab_is_marked_and_keeps_its_width_when_the_line_is_split() {
        let code = Code {
            text: "\tif\tx",
            marks: &[0..1, 3..4],
            colors: &[(1..3, Color::Blue)],
            find: "x",
        };
        let shown = |window| Line::from(split(code, window, Style::new())).to_string();

        assert_eq!(shown(0..5), "⇥   if⇥ x");
        assert_eq!(shown(3..5), "⇥   x");
    }

    #[test]
    fn emoji_are_as_wide_as_they_are_drawn() {
        assert_eq!(text_cols("❤️"), 2);
        assert_eq!(text_cols("👨‍👩‍👧 🇮🇳"), 5);
        assert_eq!(breaks("a❤️b", 3).len(), 2);
        assert_eq!(breaks("👨‍👩‍👧b", 3).len(), 1);
    }

    #[test]
    fn a_carriage_return_is_marked_and_takes_a_column() {
        let code = Code {
            text: "ab\r",
            marks: &[],
            colors: &[],
            find: "",
        };

        assert_eq!(
            Line::from(split(code, 0..3, Style::new())).to_string(),
            "ab␍"
        );
        assert_eq!(line_cols("\tab\r"), 7);
        assert_eq!(breaks("ab\r", 2), [0..2, 2..3]);
        assert_eq!(printable("ab\r", 0), "ab");
    }

    fn noted_patch() -> (Patch, [usize; 3]) {
        let patch_text = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n";
        let mut patch = Patch::new(diff::parse(patch_text));
        let note = |kind| LineNote {
            head: String::new(),
            body: String::new(),
            kind,
        };
        let at = |text: &str| {
            patch
                .lines
                .iter()
                .position(|line| code(line) == Some(text))
                .expect("line")
        };
        let (a, b, c) = (at("a"), at("b"), at("c"));

        patch.notes[a] = vec![note(NoteKind::Resolved), note(NoteKind::Posted)];
        patch.notes[c] = vec![note(NoteKind::Pending)];

        (patch, [a, b, c])
    }

    #[test]
    fn commented_lines_get_a_mark_and_the_cursor_line_a_hint() {
        let (patch, [a, b, c]) = noted_patch();
        let area = Rect::new(0, 0, 40, 3);
        let drawn = vec![
            (
                a,
                Rect {
                    y: 0,
                    height: 1,
                    ..area
                },
            ),
            (
                b,
                Rect {
                    y: 1,
                    height: 1,
                    ..area
                },
            ),
            (
                c,
                Rect {
                    y: 2,
                    height: 1,
                    ..area
                },
            ),
        ];
        let mut nav = Screen::new(Patch::new(Vec::new())).nav;

        nav.cursor = a;
        nav.focus = Focus::Diff;

        let buffer = rendered(40, 3, |frame| {
            mark_notes(frame, area, &patch, false, &drawn);
            hint_threads(frame, area, &patch, nav, &drawn);
        });
        let row = |y: u16| row_text(&buffer, y);

        assert_eq!(buffer[(10, 0)].fg, Color::Blue);
        assert_eq!(
            row(0).trim_end(),
            format!("{}●{}", " ".repeat(10), " ".repeat(6)) + THREAD_HINT.trim_end()
        );
        assert_eq!(row(1).trim(), "");
        assert_eq!(buffer[(10, 2)].symbol(), "●");
        assert_eq!(buffer[(10, 2)].fg, Color::Yellow);
        assert_eq!(note_mark(&[]), None);
        let pair = patch
            .rows
            .iter()
            .position(|row| matches!(row, Row::Pair(Some(old), _) if *old == b))
            .expect("pair");

        assert_eq!(note_spots(&patch, true, pair, 41), [(b, 5), (c, 26)]);
    }
}
