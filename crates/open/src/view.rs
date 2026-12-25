use std::{io, mem, time::Duration};

use ratatui::{
    DefaultTerminal, Frame,
    crossterm::{
        event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
        execute,
        terminal::{Clear, ClearType},
    },
    layout::{Constraint, Margin},
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{Block as Border, BorderType, Paragraph},
};
use theme::{Events, Tints};

use crate::{
    markdown::Block,
    rows::{Place, Row, rows},
};

const REFRESH: Duration = Duration::from_secs(1);
const TEXT_COLS_MAX: u16 = 100;
const HINTS: &str = " j/k  ^d/^u  gg/G  q quit ";

enum After {
    Nothing,
    Quit,
}

struct View<'a> {
    name: &'a str,
    blocks: &'a [Block],

    rows: Vec<Row>,
    rows_for: Option<(usize, Tints)>,

    top: usize,
    place: Place,
    height: usize,
    pending_g: bool,
}

pub fn run(name: &str, blocks: &[Block]) -> io::Result<()> {
    let mut view = View::new(name, blocks);

    theme::watch_end();
    let mut terminal = ratatui::try_init()?;

    let result = execute!(io::stdout(), Clear(ClearType::All))
        .and_then(|()| event_loop(&mut terminal, &mut view));
    let restored = ratatui::try_restore();

    result.and(restored)
}

fn event_loop(terminal: &mut DefaultTerminal, view: &mut View) -> io::Result<()> {
    let mut events = Events::start()?;

    while !theme::is_asked_to_end() {
        terminal.draw(|frame| view.draw(frame))?;

        let Some(event) = events.next(REFRESH)? else {
            events.ask_again()?;
            continue;
        };

        let Event::Key(key) = event else {
            continue;
        };

        if key.kind == KeyEventKind::Release {
            continue;
        }

        match view.on_key(key) {
            After::Nothing => {}
            After::Quit => break,
        }
    }

    events.settle()
}

impl<'a> View<'a> {
    fn new(name: &'a str, blocks: &'a [Block]) -> View<'a> {
        View {
            name,
            blocks,

            rows: Vec::new(),
            rows_for: None,

            top: 0,
            place: Place::default(),
            height: 0,
            pending_g: false,
        }
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let column = area
            .inner(Margin::new(2, 1))
            .centered_horizontally(Constraint::Max(TEXT_COLS_MAX));

        self.lay_out(column.width.max(1).into());
        self.height = column.height.into();
        self.top = self.top.min(self.last_top());

        let shown = self.rows.iter().skip(self.top).take(self.height);
        let lines: Vec<Line> = shown.map(|row| row.line.clone()).collect();

        frame.render_widget(self.border(area.width.into()), area);

        if self.rows.is_empty() {
            let note = Line::styled("this file has no text to show", theme::muted());
            frame.render_widget(note, column);
        } else {
            frame.render_widget(Paragraph::new(lines), column);
        }
    }

    fn lay_out(&mut self, cols: usize) {
        let rows_for = Some((cols, theme::tints()));

        if self.rows_for == rows_for {
            return;
        }

        self.rows = rows(self.blocks, cols);
        self.rows_for = rows_for;
        self.top = self.place.top(&self.rows);
    }

    fn border(&self, cols: usize) -> Border<'static> {
        let name = format!(" {} ", self.name);
        let progress = format!(" {}% ", self.percent_seen());
        let room = cols.saturating_sub(text::text_cols(&progress) + 3);

        let border = Border::bordered()
            .border_type(BorderType::Rounded)
            .border_style(theme::rule())
            .title_style(Style::new().fg(Color::Reset))
            .title(name.bold())
            .title_bottom(progress);

        if text::text_cols(HINTS) > room {
            return border;
        }

        border.title_bottom(Line::styled(HINTS, theme::muted()).right_aligned())
    }

    fn percent_seen(&self) -> usize {
        let count = self.rows.len();
        let seen = (self.top + self.height).min(count);

        (seen * 100).checked_div(count).unwrap_or(100)
    }

    fn last_top(&self) -> usize {
        self.rows.len().saturating_sub(self.height)
    }

    fn on_key(&mut self, key: KeyEvent) -> After {
        let after_g = mem::take(&mut self.pending_g);
        let half = (self.height / 2).max(1);

        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c') => return After::Quit,
                KeyCode::Char('d') => self.scroll_down(half),
                KeyCode::Char('u') => self.scroll_up(half),
                _ => {}
            }

            return After::Nothing;
        }

        match key.code {
            KeyCode::Char('q') => return After::Quit,
            KeyCode::Char('j') | KeyCode::Down => self.scroll_down(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_up(1),
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.scroll_to(0),
            KeyCode::Char('G') | KeyCode::End => self.scroll_to(self.last_top()),
            _ => {}
        }

        After::Nothing
    }

    fn scroll_down(&mut self, count: usize) {
        self.scroll_to(self.top + count);
    }

    fn scroll_up(&mut self, count: usize) {
        self.scroll_to(self.top.saturating_sub(count));
    }

    fn scroll_to(&mut self, top: usize) {
        self.top = top.min(self.last_top());
        self.place = Place::at(self.top, &self.rows);
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;
    use crate::markdown::blocks;

    fn draw(view: &mut View, cols: u16, rows: u16) -> String {
        let backend = TestBackend::new(cols, rows);
        let mut terminal = Terminal::new(backend).expect("a test terminal");
        terminal.draw(|frame| view.draw(frame)).expect("a frame");

        terminal.backend().to_string()
    }

    fn press(view: &mut View, keys: &str) {
        for key in keys.chars() {
            let after = view.on_key(KeyCode::Char(key).into());
            assert!(matches!(after, After::Nothing));
        }
    }

    #[test]
    fn keys_scroll_and_stop_at_both_ends() {
        let blocks = blocks("one\n\ntwo\n\nthree\n\nfour");
        let mut view = View::new("a.md", &blocks);
        assert!(draw(&mut view, 40, 5).contains("one"));

        press(&mut view, "k");
        assert_eq!(view.top, 0);

        press(&mut view, "jj");
        assert!(draw(&mut view, 40, 5).contains("two"));

        press(&mut view, "Gj");
        assert_eq!(view.top, 4);
        assert!(draw(&mut view, 40, 5).contains(" 100% "));

        press(&mut view, "g");
        assert_eq!(view.top, 4);

        press(&mut view, "g");
        assert_eq!(view.top, 0);

        let after = view.on_key(KeyCode::Char('q').into());
        assert!(matches!(after, After::Quit));
    }

    #[test]
    fn the_text_is_in_the_middle_of_a_wide_pane() {
        let blocks = blocks("***");
        let line_in = |cols| {
            let screen = draw(&mut View::new("a.md", &blocks), cols, 3);
            let row = screen.lines().nth(1).expect("a row").trim_matches('"');
            let text = row.trim_matches('│');

            let left = text.len() - text.trim_start().len();
            let right = text.len() - text.trim_end().len();
            (left, text.trim().chars().count(), right)
        };

        assert_eq!(line_in(60), (1, 56, 1));
        assert_eq!(line_in(104), (1, 100, 1));
        assert_eq!(line_in(144), (21, 100, 21));
    }

    #[test]
    fn many_new_widths_never_move_the_page() {
        let blocks = blocks(&format!(
            "start\n\n- a{}\n\nend",
            " long item\n- b".repeat(40)
        ));
        let mut view = View::new("a.md", &blocks);

        draw(&mut view, 60, 12);
        press(&mut view, "jjjjjjjjjjj");
        let before = draw(&mut view, 60, 12);

        for cols in (6..60).rev().chain(6..60) {
            draw(&mut view, cols, 12);
        }

        assert_eq!(draw(&mut view, 60, 12), before);
    }

    #[test]
    fn every_size_can_be_drawn() {
        let blocks = blocks("# a title\n\nsome text ❤️\n\n- a");

        for (cols, rows) in [(1, 1), (2, 2), (4, 3), (5, 4), (300, 80)] {
            let mut view = View::new("a.md", &blocks);
            draw(&mut view, cols, rows);
            press(&mut view, "jG");
            draw(&mut view, cols, rows);
        }

        let mut empty = View::new("a.md", &[]);
        assert!(draw(&mut empty, 60, 5).contains("this file has no text to show"));
        press(&mut empty, "jGgg");
    }
}
