use std::{io, ops::Range};

use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind},
    layout::Rect,
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
};

use super::palette;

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

    loop {
        let height = terminal.size()?.height as usize;
        terminal.draw(|f| {
            if is_split {
                draw_split(f, lines, marks, colors, rows, top)
            } else {
                draw(f, lines, marks, colors, top)
            }
        })?;

        let Event::Key(key) = event::read()? else {
            continue;
        };

        if key.kind != KeyEventKind::Press {
            continue;
        }

        let count = if is_split { rows.len() } else { lines.len() };
        let last = count.saturating_sub(height);
        top = match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
            KeyCode::Char('j') | KeyCode::Down => top + 1,
            KeyCode::Char('k') | KeyCode::Up => top.saturating_sub(1),
            KeyCode::Char(' ') | KeyCode::PageDown => top + height,
            KeyCode::Char('b') | KeyCode::PageUp => top.saturating_sub(height),
            KeyCode::Char('g') | KeyCode::Home => 0,
            KeyCode::Char('G') | KeyCode::End => last,
            KeyCode::Char('s') => {
                if is_split {
                    is_split = false;

                    let top = rows.get(top).map_or(0, |r| r.first());
                    top.min(lines.len().saturating_sub(height))
                } else {
                    is_split = true;

                    let top = rows
                        .iter()
                        .position(|r| r.first() >= top)
                        .unwrap_or_default();
                    top.min(rows.len().saturating_sub(height))
                }
            }
            _ => top,
        }
        .min(last);
    }
}

fn draw_split(
    frame: &mut Frame,
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    rows: &[Row],
    top: usize,
) {
    let area = frame.area();
    let half = area.width / 2;

    for (y, rw) in (area.y..area.bottom()).zip(rows.iter().skip(top)) {
        let full = Rect {
            y,
            height: 1,
            ..area
        };

        let left = Rect {
            width: half,
            ..full
        };

        let right = Rect {
            x: area.x + half,
            width: area.width - half,
            ..full
        };

        match *rw {
            Row::Wide(i) => {
                frame.render_widget(row(&lines[i], &marks[i], &colors[i]), full)
            }
            Row::Pair(old, new) => {
                if let Some(i) = old {
                    frame.render_widget(
                        side(&lines[i], &marks[i], &colors[i], true),
                        left,
                    );
                }
                if let Some(i) = new {
                    frame.render_widget(
                        side(&lines[i], &marks[i], &colors[i], false),
                        right,
                    );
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
) -> Line<'a> {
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

    let mut spans = vec![
        Span::styled(format!("{n:>4} "), Style::new().add_modifier(Modifier::DIM)),
        Span::styled(format!("{mark} "), style),
    ];
    spans.extend(split(text, marks, colors, style));

    tinted(Line::from(spans), style)
}

fn draw(
    frame: &mut Frame,
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
    colors: &[Vec<(Range<usize>, Color)>],
    top: usize,
) {
    let area = frame.area();

    for (y, i) in (area.y..area.bottom()).zip(top..lines.len()) {
        let full = Rect {
            y,
            height: 1,
            ..area
        };

        frame.render_widget(row(&lines[i], &marks[i], &colors[i]), full);
    }
}

fn row<'a>(
    line: &'a super::Line,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
) -> Line<'a> {
    match line {
        super::Line::File(path) => {
            Line::styled(path.as_ref(), Style::new().fg(Color::Cyan)).add_modifier(Modifier::BOLD)
        }
        super::Line::Hunk(text) => Line::styled(text.as_ref(), Style::new().fg(Color::Blue)),
        super::Line::Same { old, new, line } => numbered(
            Some(*old),
            Some(*new),
            ' ',
            line.as_ref(),
            &[],
            colors,
            Style::new(),
        ),
        super::Line::Add { new, line } => numbered(
            None,
            Some(*new),
            '+',
            line.as_ref(),
            marks,
            colors,
            Style::new().fg(Color::Green).bg(palette::tints().add),
        ),
        super::Line::Del { old, line } => numbered(
            Some(*old),
            None,
            '-',
            line.as_ref(),
            marks,
            colors,
            Style::new().fg(Color::Red).bg(palette::tints().del),
        ),
        super::Line::Note(text) => {
            Line::styled(text.as_ref(), Style::new().add_modifier(Modifier::DIM))
        }
    }
}

fn numbered<'a>(
    old: Option<u32>,
    new: Option<u32>,
    mark: char,
    text: &'a str,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    style: Style,
) -> Line<'a> {
    let num = |n: Option<u32>| n.map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));

    let mut spans = vec![
        Span::styled(
            format!("{} {}", num(old), num(new)),
            Style::new().add_modifier(Modifier::DIM),
        ),
        Span::styled(format!("{mark} "), style),
    ];
    spans.extend(split(text, marks, colors, style));

    tinted(Line::from(spans), style)
}

fn tinted(line: Line<'_>, style: Style) -> Line<'_> {
    match style.bg {
        Some(bg) => line.bg(bg),
        None => line,
    }
}

fn split<'a>(
    text: &'a str,
    marks: &[Range<usize>],
    colors: &[(Range<usize>, Color)],
    style: Style,
) -> Vec<Span<'a>> {
    let mut cuts: Vec<usize> = colors
        .iter()
        .map(|(r, _)| r.start)
        .chain(marks.iter().flat_map(|r| [r.start, r.end]))
        .chain([0, text.len()])
        .collect();

    cuts.sort_unstable();
    cuts.dedup();

    cuts.windows(2)
        .map(|w| {
            let piece = &text[w[0]..w[1]];

            let style = if marks.iter().any(|m| m.contains(&w[0])) {
                Style { bg: palette::tints().mark(style.bg), ..style }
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
