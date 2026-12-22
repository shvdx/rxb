use std::{
    io::{self, IsTerminal},
    time::Duration,
};

use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};
use rusqlite::Connection;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    GROUPS,
    db::{self, State, Task},
    move_task, pad,
};

const REFRESH: Duration = Duration::from_secs(1);
const KEYS: &str = " j/k move · b backlog · n next · s doing · d done · q quit";

#[derive(Default)]
struct Today {
    tasks: Vec<Task>,
    picked: usize,
    top: usize,
    move_error: Option<String>,
    read_error: Option<String>,
}

pub fn run(conn: &Connection) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "this screen needs a terminal, use `rxb task ls` for plain text",
        ));
    }

    let mut today = Today::default();
    today.load(conn)?;

    let mut terminal = ratatui::try_init()?;
    let result = event_loop(&mut terminal, conn, &mut today);
    let restored = ratatui::try_restore();

    result.and(restored)
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    conn: &Connection,
    today: &mut Today,
) -> io::Result<()> {
    loop {
        terminal.draw(|frame| draw(frame, today))?;

        if !event::poll(REFRESH)? {
            today.refresh(conn);
            continue;
        }

        let Event::Key(key) = event::read()? else {
            continue;
        };

        if key.kind == KeyEventKind::Press && !today.on_key(conn, key) {
            return Ok(());
        }
    }
}

impl Today {
    fn on_key(&mut self, conn: &Connection, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return key.code != KeyCode::Char('c');
        }

        self.move_error = None;

        match key.code {
            KeyCode::Char('q') => return false,
            KeyCode::Char('j') | KeyCode::Down => self.pick(self.picked + 1),
            KeyCode::Char('k') | KeyCode::Up => self.pick(self.picked.saturating_sub(1)),
            KeyCode::Char('b') => self.move_picked(conn, State::Backlog),
            KeyCode::Char('n') => self.move_picked(conn, State::Next),
            KeyCode::Char('s') => self.move_picked(conn, State::Doing),
            KeyCode::Char('d') => self.move_picked(conn, State::Done),
            _ => {}
        }

        true
    }

    fn pick(&mut self, index: usize) {
        self.picked = index.min(self.tasks.len().saturating_sub(1));
    }

    fn move_picked(&mut self, conn: &Connection, state: State) {
        let Some(task) = self.tasks.get(self.picked) else {
            return;
        };

        match move_task(conn, &task.id, state) {
            Ok(_) => self.refresh(conn),
            Err(err) => self.move_error = Some(err.to_string()),
        }
    }

    fn refresh(&mut self, conn: &Connection) {
        let result = self.load(conn);

        self.read_error = result
            .err()
            .map(|err| format!("could not read the tasks: {err}"));
    }

    fn load(&mut self, conn: &Connection) -> io::Result<()> {
        let picked = self.tasks.get(self.picked).map(|task| task.id.clone());

        self.tasks = db::recent_tasks(conn).map_err(io::Error::other)?;
        self.tasks
            .sort_by_key(|task| GROUPS.iter().position(|(_, state)| *state == task.state));

        let found = self
            .tasks
            .iter()
            .position(|task| Some(&task.id) == picked.as_ref());

        self.pick(found.unwrap_or(self.picked));
        Ok(())
    }

    fn count(&self, state: State) -> usize {
        self.tasks.iter().filter(|task| task.state == state).count()
    }
}

fn draw(frame: &mut Frame, today: &mut Today) {
    let [head, body, foot] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(0),
        Constraint::Length(2),
    ])
    .areas(frame.area());

    let (lines, picked_line) = body_lines(today, body.width.into());
    today.top = scroll_top(today.top, picked_line, lines.len(), body.height.into());
    let visible = lines.into_iter().skip(today.top).take(body.height.into());

    let footer = match today.read_error.as_ref().or(today.move_error.as_ref()) {
        Some(error) => Line::from(format!(" {error}")).fg(Color::Red),
        None => Line::from(KEYS),
    };

    frame.render_widget(Paragraph::new(summary(today)), head);
    frame.render_widget(Paragraph::new(visible.collect::<Vec<_>>()), body);
    frame.render_widget(Paragraph::new(vec![Line::default(), footer]), foot);
}

fn summary(today: &Today) -> Line<'static> {
    let doing = today.count(State::Doing);
    let done = today.count(State::Done);

    Line::from(vec![
        Span::from(" Today").bold(),
        Span::from(format!(
            " · {doing} in progress · {done} done since yesterday"
        )),
    ])
}

fn body_lines(today: &Today, width: usize) -> (Vec<Line<'static>>, usize) {
    if today.tasks.is_empty() {
        let hint = " no open or recent tasks, add one with `rxb task add <TITLE>`";
        return (vec![Line::from(hint)], 0);
    }

    let widest = |text: fn(&Task) -> &str| {
        let widths = today.tasks.iter().map(|task| text(task).width());
        widths.max().unwrap_or(0)
    };
    let id_width = widest(|task| &task.id);
    let taken = " ▌ ".width() + id_width + 6 + widest(|task| &task.project);
    let title_width = widest(|task| &task.title).min(width.saturating_sub(taken));

    let mut lines = Vec::new();
    let mut picked_line = 0;
    let mut heading = None;

    for (index, task) in today.tasks.iter().enumerate() {
        if heading != Some(task.state) {
            if heading.is_some() {
                lines.push(Line::default());
            }

            lines.push(heading_line(task.state, today.count(task.state)));
            heading = Some(task.state);
        }

        let is_picked = index == today.picked;

        if is_picked {
            picked_line = lines.len();
        }

        lines.push(task_line(task, id_width, title_width, is_picked));
    }

    (lines, picked_line)
}

fn heading_line(state: State, count: usize) -> Line<'static> {
    let name = GROUPS
        .iter()
        .find(|(_, group)| *group == state)
        .map_or("", |(name, _)| name);

    Line::from(vec![
        Span::styled(format!(" {name}"), Style::new().fg(color_of(state)).bold()),
        Span::from(format!(" {count}")),
    ])
}

fn task_line(task: &Task, id_width: usize, title_width: usize, is_picked: bool) -> Line<'static> {
    let id = pad(&task.id, id_width);
    let title = pad(&shorten(&task.title, title_width), title_width);
    let text = Span::from(format!("{id}   {title}   {}", task.project));

    if is_picked {
        Line::from(vec![
            Span::from(" ▌ ").fg(color_of(task.state)),
            text.bold(),
        ])
    } else {
        Line::from(vec![Span::from("   "), text])
    }
}

fn color_of(state: State) -> Color {
    match state {
        State::Doing => Color::Yellow,
        State::Next => Color::Blue,
        State::Backlog => Color::Magenta,
        State::Done => Color::Green,
    }
}

fn shorten(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }

    let mut short = String::new();
    let mut used = 1;

    for letter in text.chars() {
        used += letter.width().unwrap_or(0);

        if used > width {
            break;
        }

        short.push(letter);
    }

    format!("{}…", short.trim_end())
}

fn scroll_top(top: usize, picked_line: usize, count: usize, height: usize) -> usize {
    let lowest = (picked_line + 1).saturating_sub(height);
    let highest = picked_line.saturating_sub(1).max(lowest);

    top.min(count.saturating_sub(height)).clamp(lowest, highest)
}

#[cfg(test)]
mod tests {
    use ratatui::{Terminal, backend::TestBackend};

    use super::*;

    fn conn_with(titles: &[&str]) -> Connection {
        let conn = db::open(":memory:".as_ref()).unwrap();
        db::register(&conn, "APP", "app", "/app").unwrap();
        let project = db::project_at(&conn, "/app").unwrap().unwrap();

        for title in titles {
            db::add(&conn, project.id, title).unwrap();
        }

        conn
    }

    fn press(today: &mut Today, conn: &Connection, keys: &str) {
        for key in keys.chars() {
            assert!(today.on_key(conn, KeyCode::Char(key).into()));
        }
    }

    fn screen(today: &mut Today, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, today)).unwrap();

        let buffer = terminal.backend().buffer();
        let rows = buffer.content().chunks(width.into());
        rows.map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .map(|row| row.trim_end().to_owned())
            .collect()
    }

    #[test]
    fn the_cursor_follows_a_moved_task() {
        let conn = conn_with(&["Login", "A title that is too long"]);
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, "js");

        let expected = [
            " Today · 1 in progress · 0 done",
            "",
            " In progress 1",
            " ▌ APP-2   A title that…    app",
            "",
            " Backlog 1",
            "   APP-1   Login            app",
        ];
        assert_eq!(screen(&mut today, 31, 9)[..7], expected);
    }

    #[test]
    fn scrolling_keeps_the_picked_task_in_view() {
        let titles: Vec<String> = (1..=30).map(|n| format!("task {n}")).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        let conn = conn_with(&titles);
        let mut today = Today::default();
        today.load(&conn).unwrap();

        for key in [
            "jjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjj",
            "kkkkkkkkkkkkkkk",
            "kkkkkkkkkkkkkkkkkkkk",
        ] {
            press(&mut today, &conn, key);
            let rows = screen(&mut today, 40, 10);
            assert!(rows.iter().any(|row| row.contains('▌')), "{rows:#?}");
        }

        assert_eq!(screen(&mut today, 40, 10)[2], " Backlog 30");
    }
}
