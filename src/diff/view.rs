use std::{io, ops::Range};

use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    layout::Rect,
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType},
};
use unicode_width::UnicodeWidthChar;

use super::palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Diff,
    Commits,
    Prs,
    Stash,
}

const TAGS: [(Tab, &str); 4] = [
    (Tab::Diff, "Diff"),
    (Tab::Commits, "Commits"),
    (Tab::Prs, "PRs"),
    (Tab::Stash, "Stash"),
];

const HINTS: &str = " j/k  ^d/^u  gg/G  ]/[ file  }/{ hunk  s split  tab/S-tab tabs  q quit ";

#[derive(Debug, Clone, Copy)]
enum Row {
    Wide(usize),
    Pair(Option<usize>, Option<usize>),
}

impl Row {
    fn first(self) -> usize {
        match self {
            Row::Wide(i) => i,
            Row::Pair(old, new) => old.or(new).expect("pair holds a side"),
        }
    }
}

fn split_rows(lines: &[super::Line]) -> Vec<Row> {
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;

    while i < lines.len() {
        match lines[i] {
            super::Line::Same { .. } => {
                out.push(Row::Pair(Some(i), Some(i)));
                i += 1;
            }
            super::Line::Del { .. } | super::Line::Add { .. } => {
                let dels = i;
                while i < lines.len() && matches!(lines[i], super::Line::Del { .. }) {
                    i += 1;
                }

                let adds = i;
                while i < lines.len() && matches!(lines[i], super::Line::Add { .. }) {
                    i += 1;
                }

                let (del_count, add_count) = (adds - dels, i - adds);
                for k in 0..del_count.max(add_count) {
                    let old = (k < del_count).then_some(dels + k);
                    let new = (k < add_count).then_some(adds + k);
                    out.push(Row::Pair(old, new));
                }
            }
            _ => {
                out.push(Row::Wide(i));
                i += 1;
            }
        }
    }

    out
}

pub fn run(lines: Vec<super::Line>) -> io::Result<()> {
    let marks = super::myers::emphasis(&lines);
    let rows = split_rows(&lines);
    let colors = super::syntax::colors(&lines);

    let mut terminal = ratatui::init();
    palette::load();
    let result = event_loop(&mut terminal, &lines, &marks, &colors, &rows);
    ratatui::restore();
    result
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    rows: &[Row],
) -> io::Result<()> {
    let mut top = 0usize;
    let mut is_split = true;
    let mut tab = Tab::Diff;
    let mut pending_g = false;

    loop {
        let size = terminal.size()?;
        let height = (size.height as usize).saturating_sub(2);
        let width = (size.width as usize).saturating_sub(2);

        terminal.draw(|f| {
            let frame_block = Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::new().fg(Color::DarkGray))
                .title(tabs_title(tab))
                .title_bottom(
                    Line::styled(HINTS, Style::new().fg(Color::DarkGray)).right_aligned(),
                );

            let body = frame_block.inner(f.area());
            f.render_widget(frame_block, f.area());

            match tab {
                Tab::Diff => {
                    if is_split {
                        draw_split(f, body, lines, marks, colors, rows, top)
                    } else {
                        draw(f, body, lines, marks, colors, top)
                    }
                }
                _ => draw_placeholder(f, body, tab),
            }
        })?;

        let Event::Key(key) = event::read()? else {
            continue;
        };

        if key.kind != KeyEventKind::Press {
            continue;
        }

        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let after_g = std::mem::take(&mut pending_g);

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
            KeyCode::Char('g') if !after_g => {
                pending_g = true;
                continue;
            }
            KeyCode::Tab => {
                tab = shift(tab, 1);
                continue;
            }
            KeyCode::BackTab => {
                tab = shift(tab, TAGS.len() - 1);
                continue;
            }
            _ => {}
        }

        if tab != Tab::Diff {
            continue;
        }

        let last_inline = last_top(lines.len(), height, |i| {
            row(&lines[i], &marks[i], &colors[i], width).len()
        });
        let last_split = last_top(rows.len(), height, |r| {
            pair_height(lines, marks, colors, rows[r], width)
        });
        let last = if is_split { last_split } else { last_inline };
        top = match key.code {
            KeyCode::Char('j') | KeyCode::Down => top + 1,
            KeyCode::Char('k') | KeyCode::Up => top.saturating_sub(1),
            KeyCode::Char('d') if ctrl => top + height / 2,
            KeyCode::Char('u') if ctrl => top.saturating_sub(height / 2),
            KeyCode::Char('f') if ctrl => top + height,
            KeyCode::PageDown => top + height,
            KeyCode::Char('b') if ctrl => top.saturating_sub(height),
            KeyCode::PageUp => top.saturating_sub(height),
            KeyCode::Char('g') | KeyCode::Home => 0,
            KeyCode::Char('G') | KeyCode::End => last,
            KeyCode::Char(']') => jump(lines, rows, is_split, top, true, is_file),
            KeyCode::Char('[') => jump(lines, rows, is_split, top, false, is_file),
            KeyCode::Char('}') => jump(lines, rows, is_split, top, true, is_hunk),
            KeyCode::Char('{') => jump(lines, rows, is_split, top, false, is_hunk),
            KeyCode::Char('s') => {
                if is_split {
                    is_split = false;

                    let top = rows.get(top).map_or(0, |r| r.first());
                    top.min(last_inline)
                } else {
                    is_split = true;

                    let top = rows
                        .iter()
                        .position(|r| r.first() >= top)
                        .unwrap_or_default();
                    top.min(last_split)
                }
            }
            _ => top,
        }
        .min(last);
    }
}

fn shift(tab: Tab, by: usize) -> Tab {
    let at = TAGS
        .iter()
        .position(|(t, _)| *t == tab)
        .expect("tab listed");

    TAGS[(at + by) % TAGS.len()].0
}

fn tabs_title(active: Tab) -> Line<'static> {
    let mut spans = vec![Span::raw(" ")];

    for &(tab, name) in &TAGS {
        let style = if tab == active {
            Style::new()
                .fg(Color::Blue)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            Style::new().fg(Color::Reset)
        };

        spans.push(Span::styled(format!(" {name} "), style));
        spans.push(Span::raw(" "));
    }

    Line::from(spans)
}

fn draw_placeholder(frame: &mut Frame, area: Rect, tab: Tab) {
    let name = TAGS.iter().find(|(t, _)| *t == tab).expect("tab listed").1;

    let middle = Rect {
        y: area.y + area.height / 2,
        height: 1.min(area.height),
        ..area
    };

    let text = Line::styled(
        format!("{name}: not built yet"),
        Style::new().fg(Color::DarkGray),
    );

    frame.render_widget(text.centered(), middle);
}

fn is_file(line: &super::Line) -> bool {
    matches!(line, super::Line::File(_))
}

fn is_hunk(line: &super::Line) -> bool {
    matches!(line, super::Line::Hunk(_))
}

fn jump(
    lines: &[super::Line],
    rows: &[Row],
    is_split: bool,
    top: usize,
    forward: bool,
    target: fn(&super::Line) -> bool,
) -> usize {
    let hit = |at: usize| {
        if is_split {
            matches!(rows[at], Row::Wide(i) if target(&lines[i]))
        } else {
            target(&lines[at])
        }
    };
    let count = if is_split { rows.len() } else { lines.len() };

    if forward {
        (top + 1..count).find(|&at| hit(at)).unwrap_or(top)
    } else {
        (0..top).rev().find(|&at| hit(at)).unwrap_or(top)
    }
}

fn last_top(count: usize, height: usize, row_height: impl Fn(usize) -> usize) -> usize {
    let mut used = 0;

    for i in (0..count).rev() {
        used += row_height(i);
        if used > height {
            return (i + 1).min(count - 1);
        }
    }

    0
}

fn split_widths(width: usize) -> (usize, usize) {
    let half = width / 2;

    (half, width.saturating_sub(half + 1))
}

fn pair_height(
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    rw: Row,
    width: usize,
) -> usize {
    let (left_cols, right_cols) = split_widths(width);

    match rw {
        Row::Wide(_) => 1,
        Row::Pair(old, new) => {
            let left = old.map_or(0, |i| {
                side(&lines[i], &marks[i], &colors[i], true, left_cols).len()
            });
            let right = new.map_or(0, |i| {
                side(&lines[i], &marks[i], &colors[i], false, right_cols).len()
            });

            left.max(right)
        }
    }
}

fn draw_split(
    frame: &mut Frame,
    area: Rect,
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    rows: &[Row],
    top: usize,
) {
    let (left_cols, right_cols) = split_widths(area.width as usize);
    let mut y = area.y;

    for rw in rows.iter().skip(top) {
        match *rw {
            Row::Wide(i) => {
                for line in row(&lines[i], &marks[i], &colors[i], area.width as usize) {
                    if y >= area.bottom() {
                        return;
                    }

                    let full = Rect {
                        y,
                        height: 1,
                        ..area
                    };

                    frame.render_widget(line, full);
                    y += 1;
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
                        return;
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
                        Span::styled("│", Style::new().fg(Color::DarkGray)),
                        divider,
                    );

                    if let Some(line) = left.get(k) {
                        frame.render_widget(line, left_rect);
                    }
                    if let Some(line) = right.get(k) {
                        frame.render_widget(line, right_rect);
                    }

                    y += 1;
                }
            }
        }
    }
}

fn side<'a>(
    line: &'a super::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    is_old: bool,
    cols: usize,
) -> Vec<Line<'a>> {
    let (n, mark, text, marks, style) = match line {
        super::Line::Same { old, new, line } => {
            let n = if is_old { *old } else { *new };
            (n, ' ', line.as_ref(), &[][..], Style::new())
        }

        super::Line::Add { new, line } => (
            *new,
            '+',
            line.as_ref(),
            marks,
            Style::new().fg(Color::Green).bg(palette::tints().add),
        ),
        super::Line::Del { old, line } => (
            *old,
            '-',
            line.as_ref(),
            marks,
            Style::new().fg(Color::Red).bg(palette::tints().del),
        ),
        _ => unreachable!("pair holds content lines"),
    };

    wrapped(format!("{n:>4} "), mark, text, marks, colors, style, cols)
}

fn draw(
    frame: &mut Frame,
    area: Rect,
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    top: usize,
) {
    let mut y = area.y;

    for i in top..lines.len() {
        for line in row(&lines[i], &marks[i], &colors[i], area.width as usize) {
            if y >= area.bottom() {
                return;
            }

            let full = Rect {
                y,
                height: 1,
                ..area
            };

            frame.render_widget(line, full);
            y += 1;
        }
    }
}

fn row<'a>(
    line: &'a super::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    cols: usize,
) -> Vec<Line<'a>> {
    match line {
        super::Line::File(path) => vec![
            Line::styled(path.as_ref(), Style::new().fg(Color::Cyan)).add_modifier(Modifier::BOLD),
        ],
        super::Line::Hunk(text) => vec![Line::styled(text.as_ref(), Style::new().fg(Color::Blue))],
        super::Line::Same { old, new, line } => wrapped(
            gutter(Some(*old), Some(*new)),
            ' ',
            line.as_ref(),
            &[],
            colors,
            Style::new(),
            cols,
        ),
        super::Line::Add { new, line } => wrapped(
            gutter(None, Some(*new)),
            '+',
            line.as_ref(),
            marks,
            colors,
            Style::new().fg(Color::Green).bg(palette::tints().add),
            cols,
        ),
        super::Line::Del { old, line } => wrapped(
            gutter(Some(*old), None),
            '-',
            line.as_ref(),
            marks,
            colors,
            Style::new().fg(Color::Red).bg(palette::tints().del),
            cols,
        ),
        super::Line::Note(text) => vec![Line::styled(
            text.as_ref(),
            Style::new().add_modifier(Modifier::DIM),
        )],
    }
}

fn gutter(old: Option<u32>, new: Option<u32>) -> String {
    let num = |n: Option<u32>| n.map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));

    format!("{} {}", num(old), num(new))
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
            let (gutter, mark) = if k == 0 {
                (gutter.clone(), format!("{mark} "))
            } else {
                (blank.clone(), "  ".to_owned())
            };

            let mut spans = vec![
                Span::styled(gutter, Style::new().add_modifier(Modifier::DIM)),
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

fn split<'a>(
    text: &'a str,
    window: Range<usize>,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    style: Style,
) -> Vec<Span<'a>> {
    let mut cuts: Vec<usize> = colors
        .iter()
        .map(|(r, _)| r.start)
        .chain(marks.iter().flat_map(|r| [r.start, r.end]))
        .filter(|at| window.contains(at))
        .chain([window.start, window.end])
        .collect();

    cuts.sort_unstable();
    cuts.dedup();

    cuts.windows(2)
        .map(|w| {
            let piece = &text[w[0]..w[1]];

            let style = if marks.iter().any(|m| m.contains(&w[0])) {
                Style {
                    bg: palette::tints().mark(style.bg),
                    ..style
                }
            } else {
                style
            };

            match colors.iter().find(|(r, _)| r.contains(&w[0])) {
                Some((_, fg)) => Span::styled(piece, style.fg(*fg)),
                None => Span::styled(piece, style),
            }
        })
        .collect()
}
