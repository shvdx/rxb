use std::io;

use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};

pub fn run(lines: Vec<super::Line>) -> io::Result<()> {
    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &lines);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, lines: &[super::Line]) -> io::Result<()> {
    let mut top = 0usize;

    loop {
        let height = terminal.size()?.height as usize;
        terminal.draw(|f| draw(f, lines, top))?;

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

fn draw(frame: &mut Frame, lines: &[super::Line], top: usize) {
    let area = frame.area();
    let rows: Vec<Line> = lines
        .iter()
        .skip(top)
        .take(area.height as usize)
        .map(row)
        .collect();
    frame.render_widget(Paragraph::new(rows), area);
}

fn row(line: &super::Line) -> Line<'_> {
    match line {
        super::Line::File(path) => {
            Line::styled(path.as_ref(), Style::new().fg(Color::Cyan)).add_modifier(Modifier::BOLD)
        }
        super::Line::Hunk(text) => Line::styled(text.as_ref(), Style::new().fg(Color::Blue)),
        super::Line::Same { old, new, line } => {
            numbered(Some(*old), Some(*new), ' ', line.as_ref(), Style::new())
        }
        super::Line::Add { new, line } => numbered(
            None,
            Some(*new),
            '+',
            line.as_ref(),
            Style::new().fg(Color::Green),
        ),
        super::Line::Del { old, line } => numbered(
            Some(*old),
            None,
            '-',
            line.as_ref(),
            Style::new().fg(Color::Red),
        ),
        super::Line::Note(text) => {
            Line::styled(text.as_ref(), Style::new().add_modifier(Modifier::DIM))
        }
    }
}

fn numbered(old: Option<u32>, new: Option<u32>, mark: char, text: &str, style: Style) -> Line<'_> {
    let num = |n: Option<u32>| n.map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));

    Line::from(vec![
        Span::styled(
            format!("{} {}", num(old), num(new)),
            Style::new().add_modifier(Modifier::DIM),
        ),
        Span::styled(format!("{mark} "), style),
        Span::styled(text, style),
    ])
}
