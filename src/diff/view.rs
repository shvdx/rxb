use std::{io, ops::Range};

use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

pub fn run(lines: Vec<super::Line>) -> io::Result<()> {
    let marks = super::myers::emphasis(&lines);

    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &lines, &marks);
    ratatui::restore();
    result
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    lines: &[super::Line],
    marks: &[Vec<Range<usize>>],
) -> io::Result<()> {
    let mut top = 0usize;

    loop {
        let height = terminal.size()?.height as usize;
        terminal.draw(|f| draw(f, lines, marks, top))?;

        let Event::Key(key) = event::read()? else {
            continue;
        };

        if key.kind != KeyEventKind::Press {
            continue;
        }

        let last = lines.len().saturating_sub(height);
        top = match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
            KeyCode::Char('j') | KeyCode::Down => top + 1,
            KeyCode::Char('k') | KeyCode::Up => top.saturating_sub(1),
            KeyCode::Char(' ') | KeyCode::PageDown => top + height,
            KeyCode::Char('b') | KeyCode::PageUp => top.saturating_sub(height),
            KeyCode::Char('g') | KeyCode::Home => 0,
            KeyCode::Char('G') | KeyCode::End => last,
            _ => top,
        }
        .min(last);
    }
}

fn draw(frame: &mut Frame, lines: &[super::Line], marks: &[Vec<Range<usize>>], top: usize) {
    let area = frame.area();
    let rows: Vec<Line> = lines
        .iter()
        .zip(marks)
        .skip(top)
        .take(area.height as usize)
        .map(|(line, marks)| row(line, marks))
        .collect();
    frame.render_widget(Paragraph::new(rows), area);
}

fn row<'a>(line: &'a super::Line, marks: &[Range<usize>]) -> Line<'a> {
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
            Style::new(),
        ),
        super::Line::Add { new, line } => numbered(
            None,
            Some(*new),
            '+',
            line.as_ref(),
            marks,
            Style::new().fg(Color::Green),
        ),
        super::Line::Del { old, line } => numbered(
            Some(*old),
            None,
            '-',
            line.as_ref(),
            marks,
            Style::new().fg(Color::Red),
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
    spans.extend(split(text, marks, style));

    Line::from(spans)
}

fn split<'a>(text: &'a str, marks: &[Range<usize>], style: Style) -> Vec<Span<'a>> {
    let mut out = Vec::with_capacity(marks.len() * 2 + 1);
    let mut at = 0;

    for r in marks.into_iter() {
        out.push(Span::styled(&text[at..r.start], style));
        out.push(Span::styled(
            &text[r.clone()],
            style.add_modifier(Modifier::REVERSED),
        ));

        at = r.end;
    }

    out.push(Span::styled(&text[at..], style));
    out
}
