use std::{
    io::{self, IsTerminal},
    mem,
    time::Duration,
};

use ratatui::{
    DefaultTerminal, Frame, Terminal,
    backend::CrosstermBackend,
    crossterm::{
        cursor::Show,
        event::{
            self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent,
            KeyEventKind, KeyModifiers,
        },
        execute,
        terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
    },
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::Paragraph,
};
use rusqlite::Connection;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    Columns, GROUPS, NO_PROJECT, add_task, ago, current_project,
    db::{self, Project, State, Task},
    delete_task, detail, frame,
    input::Input,
    move_task, notes, pad, rename_task, save_notes,
};

const REFRESH: Duration = Duration::from_secs(1);
const LIST_HINTS: &[&str] = &[
    "j/k",
    "space done",
    "b/n/s move",
    "a add",
    "e edit",
    "o notes",
    "d d delete",
    "/ find",
    "p project",
    "J/K reorder",
    "tab tabs",
    "? help",
    "q quit",
];
const DONE_HINTS: &[&str] = &[
    "j/k",
    "space reopen",
    "o notes",
    "d d delete",
    "/ find",
    "p project",
    "tab tabs",
    "? help",
    "q quit",
];
const CHOOSE_HINTS: &[&str] = &["j/k", "enter choose", "esc cancel"];
const WRITE_HINTS: &[&str] = &["enter save", "esc cancel"];
const SEARCH_HINTS: &[&str] = &["enter keep", "esc clear"];
const DELETE_HINTS: &[&str] = &["d delete", "esc cancel"];
const HELP_HINTS: &[&str] = &["j/k scroll", "esc close"];

const LIST_ROWS_MIN: u16 = 8;
const CHOICE_ROWS_MAX: usize = 8;
const TITLE_WIDTH_MIN: usize = 24;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Open,
    Done,
}

const TABS: [(Tab, &str); 2] = [(Tab::Open, " Open "), (Tab::Done, " Done ")];

impl Tab {
    fn of(state: State) -> Tab {
        match state {
            State::Done => Tab::Done,
            State::Backlog | State::Next | State::Doing => Tab::Open,
        }
    }
}

#[derive(Default)]
enum Mode {
    #[default]
    List,
    Choose {
        question: &'static str,
        choices: Vec<Choice>,
        picked: usize,
    },
    Write {
        target: Target,
        input: Input,
    },
    Delete {
        id: String,
        title: String,
    },
    Search(Input),
    Help {
        top: usize,
    },
}

impl Mode {
    fn add_to(project: Project) -> Mode {
        Mode::Write {
            target: Target::NewIn(project),
            input: Input::default(),
        }
    }
}

enum Target {
    NewIn(Project),
    TitleOf(String),
}

impl Target {
    fn label(&self) -> String {
        match self {
            Target::NewIn(project) => format!(" new task in {}: ", project.key),
            Target::TitleOf(id) => format!(" edit {id}: "),
        }
    }

    fn save(&self, conn: &Connection, title: &str) -> io::Result<String> {
        match self {
            Target::NewIn(project) => add_task(conn, project, title),
            Target::TitleOf(id) => rename_task(conn, id, title),
        }
    }
}

enum Choice {
    ShowAll,
    Show(Project),
    AddTo(Project),
}

impl Choice {
    fn label(&self) -> (&str, &str) {
        match self {
            Choice::ShowAll => ("all", "every project"),
            Choice::Show(project) | Choice::AddTo(project) => (&project.key, &project.name),
        }
    }
}

#[derive(Default)]
struct Today {
    tab: Tab,
    tasks: Vec<Task>,
    picked: usize,
    top: usize,
    only: Option<Project>,
    find: String,
    pending_g: bool,
    list_rows: usize,
    open_count: usize,
    done_count: usize,
    notice: Option<String>,
    mode: Mode,
    action_error: Option<String>,
    read_error: Option<String>,
}

enum After {
    Nothing,
    EditNotes,
    Quit,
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
    theme::load();

    let result = execute!(io::stdout(), EnableBracketedPaste)
        .and_then(|()| event_loop(&mut terminal, conn, &mut today));

    let pasting = execute!(io::stdout(), DisableBracketedPaste);
    let restored = ratatui::try_restore();

    result.and(pasting).and(restored)
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    conn: &Connection,
    today: &mut Today,
) -> io::Result<()> {
    loop {
        terminal.draw(|frame| draw(frame, today))?;

        if !event::poll(REFRESH)? {
            theme::reload();
            today.refresh(conn);
            continue;
        }

        let event = event::read()?;

        if let Event::Paste(text) = &event {
            today.paste(conn, text);
        }

        let Event::Key(key) = event else {
            continue;
        };

        if key.kind != KeyEventKind::Press {
            continue;
        }

        match today.on_key(conn, key) {
            After::Nothing => {}
            After::EditNotes => edit_notes(terminal, conn, today)?,
            After::Quit => return Ok(()),
        }
    }
}

fn edit_notes(
    terminal: &mut DefaultTerminal,
    conn: &Connection,
    today: &mut Today,
) -> io::Result<()> {
    let Some(task) = today.tasks.get(today.picked) else {
        return Ok(());
    };

    disable_raw_mode()?;
    execute!(
        io::stdout(),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Show
    )?;

    let result = notes::edit(&task.id, &task.notes, |text| {
        save_notes(conn, &task.id, text)
    });

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    *terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;

    today.refresh(conn);
    today.action_error = result.err().map(|err| err.to_string());
    Ok(())
}

impl Today {
    fn on_key(&mut self, conn: &Connection, key: KeyEvent) -> After {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.ctrl_key(key.code);
        }

        self.action_error = None;
        self.notice = None;

        match self.mode {
            Mode::List => return self.list_key(conn, key.code),
            Mode::Choose { .. } => self.choose_key(conn, key.code),
            Mode::Write { .. } => self.write_key(conn, key.code),
            Mode::Delete { .. } => self.delete_key(conn, key.code),
            Mode::Search(_) => self.search_key(conn, key.code),
            Mode::Help { .. } => self.help_key(key.code),
        }

        After::Nothing
    }

    fn ctrl_key(&mut self, code: KeyCode) -> After {
        let half = (self.list_rows / 2).max(1);

        match (&self.mode, code) {
            (_, KeyCode::Char('c')) => return After::Quit,
            (Mode::List, KeyCode::Char('d')) => self.pick(self.picked + half),
            (Mode::List, KeyCode::Char('u')) => self.pick(self.picked.saturating_sub(half)),
            _ => {}
        }

        After::Nothing
    }

    fn list_key(&mut self, conn: &Connection, code: KeyCode) -> After {
        let after_g = mem::take(&mut self.pending_g);

        match code {
            KeyCode::Char('q') => return After::Quit,
            KeyCode::Char('o') => return After::EditNotes,
            KeyCode::Tab | KeyCode::BackTab => match self.tab {
                Tab::Open => self.open_tab(conn, Tab::Done),
                Tab::Done => self.open_tab(conn, Tab::Open),
            },
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.pick(0),
            KeyCode::Char('G') | KeyCode::End => self.pick(usize::MAX),
            KeyCode::Char('/') => self.mode = Mode::Search(Input::new(&self.find)),
            KeyCode::Esc => self.search(conn, String::new()),
            KeyCode::Char('j') | KeyCode::Down => self.pick(self.picked + 1),
            KeyCode::Char('k') | KeyCode::Up => self.pick(self.picked.saturating_sub(1)),
            KeyCode::Char('J') => self.reorder(conn, self.picked.checked_add(1)),
            KeyCode::Char('K') => self.reorder(conn, self.picked.checked_sub(1)),
            KeyCode::Char('a') => self.start_add(conn),
            KeyCode::Char('e') => self.start_edit(),
            KeyCode::Char('p') => self.start_show(conn),
            KeyCode::Char('b') => self.move_picked(conn, State::Backlog),
            KeyCode::Char('n') => self.move_picked(conn, State::Next),
            KeyCode::Char('s') => self.move_picked(conn, State::Doing),
            KeyCode::Char(' ') => self.toggle_done(conn),
            KeyCode::Char('d') => self.start_delete(),
            KeyCode::Char('?') => self.mode = Mode::Help { top: 0 },
            _ => {}
        }

        After::Nothing
    }

    fn pick(&mut self, index: usize) {
        self.picked = index.min(self.tasks.len().saturating_sub(1));
    }

    fn reorder(&mut self, conn: &Connection, neighbour: Option<usize>) {
        let Some(task) = self.tasks.get(self.picked) else {
            return;
        };

        if task.state == State::Done {
            self.action_error = Some("done tasks stay sorted by finish time".to_owned());
            return;
        }

        let other = neighbour.and_then(|index| self.tasks.get(index));
        let Some(other) = other.filter(|other| other.state == task.state) else {
            return;
        };

        match db::swap(conn, task.row_id, other.row_id) {
            Ok(()) => self.refresh(conn),
            Err(err) => self.action_error = Some(err.to_string()),
        }
    }

    fn toggle_done(&mut self, conn: &Connection) {
        let state = self.tasks.get(self.picked).map(|task| task.state);

        match state {
            Some(State::Done) => self.move_picked(conn, State::Doing),
            Some(_) => self.move_picked(conn, State::Done),
            None => {}
        }
    }

    fn move_picked(&mut self, conn: &Connection, state: State) {
        let Some(task) = self.tasks.get(self.picked) else {
            return;
        };

        let is_leaving = Tab::of(state) != self.tab;

        match move_task(conn, &task.id, state) {
            Ok(id) => {
                self.notice = is_leaving.then(|| format!("{id} is {}", detail::state_name(state)));
                self.refresh(conn);
            }
            Err(err) => self.action_error = Some(err.to_string()),
        }
    }

    fn start_add(&mut self, conn: &Connection) {
        if let Some(project) = &self.only {
            self.mode = Mode::add_to(project.clone());
            return;
        }

        let Some(mut projects) = self.projects(conn) else {
            return;
        };

        if projects.len() == 1 {
            self.mode = Mode::add_to(projects.remove(0));
            return;
        }

        let picked = self.likely_project(conn, &projects);

        self.mode = Mode::Choose {
            question: " new task in which project?",
            choices: projects.into_iter().map(Choice::AddTo).collect(),
            picked,
        };
    }

    fn start_show(&mut self, conn: &Connection) {
        let Some(projects) = self.projects(conn) else {
            return;
        };

        let picked = match self.only {
            Some(_) => 0,
            None => self.likely_project(conn, &projects) + 1,
        };

        let mut choices = vec![Choice::ShowAll];
        choices.extend(projects.into_iter().map(Choice::Show));

        self.mode = Mode::Choose {
            question: " show which project?",
            choices,
            picked,
        };
    }

    fn projects(&mut self, conn: &Connection) -> Option<Vec<Project>> {
        match db::projects(conn) {
            Ok(projects) if projects.is_empty() => {
                self.action_error = Some(NO_PROJECT.to_owned());
                None
            }
            Ok(projects) => Some(projects),
            Err(err) => {
                self.action_error = Some(err.to_string());
                None
            }
        }
    }

    fn likely_project(&self, conn: &Connection, projects: &[Project]) -> usize {
        let likely = match self.tasks.get(self.picked) {
            Some(task) => Some(task.project.id),
            None => current_project(conn).ok().map(|project| project.id),
        };

        projects
            .iter()
            .position(|project| Some(project.id) == likely)
            .unwrap_or(0)
    }

    fn choose_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Choose {
            choices, picked, ..
        } = &mut self.mode
        else {
            return;
        };

        match code {
            KeyCode::Char('j') | KeyCode::Down => *picked = (*picked + 1).min(choices.len() - 1),
            KeyCode::Char('k') | KeyCode::Up => *picked = picked.saturating_sub(1),
            KeyCode::Esc => self.mode = Mode::List,
            KeyCode::Enter => match choices.remove(*picked) {
                Choice::ShowAll => self.show(conn, None),
                Choice::Show(project) => self.show(conn, Some(project)),
                Choice::AddTo(project) => self.mode = Mode::add_to(project),
            },
            _ => {}
        }
    }

    fn show(&mut self, conn: &Connection, only: Option<Project>) {
        self.only = only;
        self.mode = Mode::List;
        self.refresh(conn);
    }

    fn start_edit(&mut self) {
        if let Some(task) = self.tasks.get(self.picked) {
            self.mode = Mode::Write {
                target: Target::TitleOf(task.id.clone()),
                input: Input::new(&task.title),
            };
        }
    }

    fn write_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Write { target, input } = &mut self.mode else {
            return;
        };

        match code {
            KeyCode::Esc => self.mode = Mode::List,
            KeyCode::Enter => match target.save(conn, input.text()) {
                Ok(id) => {
                    self.mode = Mode::List;
                    self.refresh(conn);

                    if !self.pick_id(&id) {
                        self.search(conn, String::new());
                    }

                    if !self.pick_id(&id) {
                        self.open_tab(conn, Tab::Open);
                        self.pick_id(&id);
                    }
                }
                Err(err) => self.action_error = Some(err.to_string()),
            },
            _ => input.on_key(code),
        }
    }

    fn start_delete(&mut self) {
        if let Some(task) = self.tasks.get(self.picked) {
            self.mode = Mode::Delete {
                id: task.id.clone(),
                title: task.title.clone(),
            };
        }
    }

    fn delete_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Delete { id, .. } = &self.mode else {
            return;
        };

        match code {
            KeyCode::Char('d') => {
                let result = delete_task(conn, id);

                self.mode = Mode::List;
                self.refresh(conn);
                self.action_error = result.err().map(|err| err.to_string());
            }
            KeyCode::Esc => self.mode = Mode::List,
            _ => {}
        }
    }

    fn open_tab(&mut self, conn: &Connection, tab: Tab) {
        self.tab = tab;
        self.refresh(conn);
    }

    fn search_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Search(input) = &mut self.mode else {
            return;
        };

        match code {
            KeyCode::Enter => self.mode = Mode::List,
            KeyCode::Esc => {
                self.mode = Mode::List;
                self.search(conn, String::new());
            }
            _ => {
                input.on_key(code);
                let find = input.text().to_owned();
                self.search(conn, find);
            }
        }
    }

    fn search(&mut self, conn: &Connection, find: String) {
        if self.find != find {
            self.find = find;
            self.refresh(conn);
        }
    }

    fn help_key(&mut self, code: KeyCode) {
        let Mode::Help { top } = &mut self.mode else {
            return;
        };

        match code {
            KeyCode::Char('j') | KeyCode::Down => *top = top.saturating_add(1),
            KeyCode::Char('k') | KeyCode::Up => *top = top.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => *top = 0,
            KeyCode::Char('G') | KeyCode::End => *top = usize::MAX,
            KeyCode::Esc | KeyCode::Char('?' | 'q') => self.mode = Mode::List,
            _ => {}
        }
    }

    fn paste(&mut self, conn: &Connection, text: &str) {
        match &mut self.mode {
            Mode::Write { input, .. } => input.paste(text),
            Mode::Search(input) => {
                input.paste(text);
                let find = input.text().to_owned();
                self.search(conn, find);
            }
            _ => {}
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

        self.tasks = db::all_tasks(conn).map_err(io::Error::other)?;
        self.tasks.retain(|task| is_match(task, &self.find));

        if let Some(only) = &self.only {
            self.tasks.retain(|task| task.project.id == only.id);
        }

        self.done_count = self.count(State::Done);
        self.open_count = self.tasks.len() - self.done_count;

        self.tasks.retain(|task| Tab::of(task.state) == self.tab);
        self.tasks
            .sort_by_key(|task| GROUPS.iter().position(|(_, state)| *state == task.state));

        self.pick(self.picked);

        if let Some(id) = picked {
            self.pick_id(&id);
        }

        Ok(())
    }

    fn pick_id(&mut self, id: &str) -> bool {
        let index = self.tasks.iter().position(|task| task.id == id);

        if let Some(index) = index {
            self.picked = index;
        }

        index.is_some()
    }

    fn count(&self, state: State) -> usize {
        self.tasks.iter().filter(|task| task.state == state).count()
    }
}

fn is_match(task: &Task, find: &str) -> bool {
    let text = format!("{} {} {}", task.id, task.title, task.notes).to_lowercase();

    find.to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

fn draw(frame: &mut Frame, today: &mut Today) {
    let area = frame.area();
    let block = frame::outer(
        tab_line(today.tab),
        &summary(today),
        hints(today),
        area.width,
    );
    let inside = block.inner(area);

    frame.render_widget(block, area);
    draw_inside(frame, today, inside);

    if let Mode::Help { top } = &mut today.mode {
        frame::draw_help(frame, top);
    }
}

fn hints(today: &Today) -> &'static [&'static str] {
    match today.mode {
        Mode::List if today.tab == Tab::Done => DONE_HINTS,
        Mode::List => LIST_HINTS,
        Mode::Choose { .. } => CHOOSE_HINTS,
        Mode::Write { .. } => WRITE_HINTS,
        Mode::Search(_) => SEARCH_HINTS,
        Mode::Delete { .. } => DELETE_HINTS,
        Mode::Help { .. } => HELP_HINTS,
    }
}

fn draw_inside(frame: &mut Frame, today: &mut Today, area: Rect) {
    let (foot_lines, cursor) = foot_lines(today, area.width.into());
    let foot_height = u16::try_from(foot_lines.len()).unwrap_or(u16::MAX);

    let detail_lines = match today.tasks.get(today.picked) {
        Some(task) => detail::lines(task, area.width.into()),
        None => Vec::new(),
    };
    let rows_needed = 1 + LIST_ROWS_MIN + detail::HEIGHT + foot_height;
    let has_detail = !detail_lines.is_empty() && area.height >= rows_needed;
    let detail_height = if has_detail { detail::HEIGHT } else { 0 };

    let [labels, body, detail, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(detail_height),
        Constraint::Length(foot_height),
    ])
    .areas(area);

    let columns = fitted_columns(&today.tasks, body.width.into());
    let (lines, picked_line) = body_lines(today, &columns);
    today.list_rows = body.height.into();
    today.top = scroll_top(today.top, picked_line, lines.len(), today.list_rows);
    let visible = lines.into_iter().skip(today.top).take(today.list_rows);

    frame.render_widget(date_labels(&columns), labels);
    frame.render_widget(Paragraph::new(visible.collect::<Vec<_>>()), body);
    frame.render_widget(Paragraph::new(detail_lines), detail);
    frame.render_widget(Paragraph::new(foot_lines), foot);

    if let Some(column) = cursor
        && foot.height > 1
    {
        frame.set_cursor_position((foot.x + column, foot.y + 1));
    }
}

fn foot_lines(today: &Today, width: usize) -> (Vec<Line<'static>>, Option<u16>) {
    let mut lines = Vec::new();
    let mut cursor = None;

    match &today.mode {
        Mode::List | Mode::Help { .. } => {}
        Mode::Choose {
            question,
            choices,
            picked,
        } => {
            lines.push(Line::from(*question).bold());
            lines.extend(choice_lines(choices, *picked));
        }
        Mode::Write { target, input } => {
            let (line, column) = input_line(&target.label(), input, width);

            cursor = column;
            lines.push(line);
        }
        Mode::Search(input) => {
            let (line, column) = input_line(" / ", input, width);

            cursor = column;
            lines.push(line);
        }
        Mode::Delete { id, title } => {
            let label = format!(" delete {id} ");
            let title = shorten(title, width.saturating_sub(label.width() + 3));

            lines.push(Line::from(format!("{label}\"{title}\"?")).bold());
        }
    }

    if let Some(error) = today.read_error.as_ref().or(today.action_error.as_ref()) {
        let rows = detail::wrap(error, width.saturating_sub(2)).into_iter();
        lines.extend(rows.map(|row| Line::from(format!(" {row}")).fg(Color::Red)));
    }

    if !lines.is_empty() {
        lines.insert(0, Line::default());
    }

    (lines, cursor)
}

fn input_line(label: &str, input: &Input, width: usize) -> (Line<'static>, Option<u16>) {
    let room = width.saturating_sub(label.width() + 1);
    let (text, column) = input.visible(room);
    let column = (label.width() + column).min(width.saturating_sub(1));

    (
        Line::from(format!("{label}{text}")),
        u16::try_from(column).ok(),
    )
}

fn choice_lines(choices: &[Choice], picked: usize) -> Vec<Line<'static>> {
    let key_width = choices.iter().map(|choice| choice.label().0.width()).max();
    let top = (picked + 1).saturating_sub(CHOICE_ROWS_MAX);
    let visible = choices.iter().enumerate().skip(top).take(CHOICE_ROWS_MAX);

    visible
        .map(|(index, choice)| {
            let (key, name) = choice.label();
            let key = pad(key, key_width.unwrap_or(0));
            let text = Span::from(format!("{key}   {name}"));

            picked_line(text, Color::Magenta, index == picked)
        })
        .collect()
}

fn tab_line(active: Tab) -> Line<'static> {
    let [green, yellow, ..] = theme::tints().tab_bands;
    let mut spans = vec![Span::raw(" ")];

    for ((tab, name), (bg, text)) in TABS.into_iter().zip([yellow, green]) {
        let style = if tab == active {
            Style::new().fg(text).bg(bg).bold()
        } else {
            Style::new()
        };

        spans.push(Span::styled(name, style));
        spans.push(Span::raw(" "));
    }

    Line::from(spans)
}

fn summary(today: &Today) -> String {
    let mut parts = Vec::new();

    if let Some(project) = &today.only {
        parts.push(project.name.clone());
    }

    parts.push(format!("{} open", today.open_count));
    parts.push(format!("{} done", today.done_count));

    if !today.find.is_empty() && matches!(today.mode, Mode::List) {
        parts.push(format!("/{} · esc clears", today.find));
    }

    parts.extend(today.notice.clone());
    parts.join(" · ")
}

fn date_labels(columns: &Columns) -> Line<'static> {
    let before = 3 + columns.id + columns.title + columns.project + 6;
    let labels = columns.dates("created", "updated");

    Line::styled(format!("{}{labels}", " ".repeat(before)), theme::muted())
}

fn fitted_columns(tasks: &[Task], width: usize) -> Columns {
    let mut columns = Columns::of(tasks);
    let room = |columns: &Columns| width.saturating_sub(3 + columns.width_beside_title());
    let title_min = columns.title.min(TITLE_WIDTH_MIN);

    if columns.updated > 0 {
        columns.updated = columns.updated.max("updated".width());
    }

    if room(&columns) < title_min {
        columns.created = 0;
    }

    if room(&columns) < title_min {
        columns.updated = 0;
    }

    columns.title = columns.title.min(room(&columns));
    columns
}

fn body_lines(today: &Today, columns: &Columns) -> (Vec<Line<'static>>, usize) {
    if today.tasks.is_empty() {
        let hint = match (today.find.is_empty(), today.tab) {
            (false, _) => " nothing matches",
            (true, Tab::Open) => " no open tasks, press a to add one",
            (true, Tab::Done) => " nothing done yet",
        };
        return (vec![Line::from(hint)], 0);
    }

    let mut lines = Vec::new();
    let mut picked_at = 0;
    let mut heading = None;

    for (index, task) in today.tasks.iter().enumerate() {
        if heading != Some(task.state) {
            if heading.is_some() {
                lines.push(Line::default());
            }

            lines.push(heading_line(task.state, today));
            heading = Some(task.state);
        }

        let is_picked = index == today.picked;

        if is_picked {
            picked_at = lines.len();
        }

        let title = shorten(&task.title, columns.title);
        let text = Span::from(columns.row(task, &title));
        let dates = columns.dates(&task.created, &ago(task.updated));
        let mut line = picked_line(text, color_of(task.state), is_picked);

        line.push_span(Span::styled(dates, theme::muted()));
        lines.push(line);
    }

    (lines, picked_at)
}

fn heading_line(state: State, today: &Today) -> Line<'static> {
    let group = GROUPS.iter().find(|(_, group)| *group == state);

    let name = match state {
        State::Done => "Done",
        _ => group.map_or("", |(name, _)| name),
    };

    Line::from(vec![
        Span::styled(format!(" {name}"), Style::new().fg(color_of(state)).bold()),
        Span::from(format!(" {}", today.count(state))),
    ])
}

fn picked_line(text: Span<'static>, color: Color, is_picked: bool) -> Line<'static> {
    if is_picked {
        Line::from(vec![Span::from(" ▌ ").fg(color), text.bold()])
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

pub fn shorten(text: &str, width: usize) -> String {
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
    use ratatui::backend::TestBackend;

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
            let after = today.on_key(conn, KeyCode::Char(key).into());
            assert!(matches!(after, After::Nothing));
        }
    }

    fn screen(today: &mut Today, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width + 2, height + 2)).unwrap();
        terminal.draw(|frame| draw(frame, today)).unwrap();

        let buffer = terminal.backend().buffer();
        let rows = buffer.content().chunks(usize::from(width) + 2);
        rows.skip(1)
            .take(height.into())
            .map(|row| row[1..row.len() - 1].iter().map(|cell| cell.symbol()))
            .map(|row| row.collect::<String>().trim_end().to_owned())
            .collect()
    }

    #[test]
    fn the_cursor_follows_a_moved_task() {
        let conn = conn_with(&["Login", "A title that is too long"]);
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, "js");

        let expected = [
            "",
            " In progress 1",
            " ▌ APP-2   A title that…    app",
            "",
            " Backlog 1",
            "   APP-1   Login            app",
        ];
        assert_eq!(screen(&mut today, 31, 10)[..6], expected);
    }

    #[test]
    fn a_new_task_goes_to_the_picked_project() {
        let conn = conn_with(&["Login"]);
        db::register(&conn, "ARC", "arc", "/arc").unwrap();
        let arc = db::project_at(&conn, "/arc").unwrap().unwrap();
        db::add(&conn, arc.id, "Upload").unwrap();
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, "a");
        let rows = screen(&mut today, 50, 14);
        assert_eq!(rows[12..14], [" ▌ APP   app", "   ARC   arc"]);

        press(&mut today, &conn, "j");
        today.on_key(&conn, KeyCode::Enter.into());
        press(&mut today, &conn, "quit");
        today.paste(&conn, "ting\nsd");
        assert_eq!(
            screen(&mut today, 40, 12)[11],
            " new task in ARC: quitting sd"
        );

        today.on_key(&conn, KeyCode::Enter.into());

        assert_eq!(today.tasks[today.picked].id, "ARC-2");
        assert_eq!(today.tasks[today.picked].title, "quitting sd");
        assert!(matches!(today.mode, Mode::List));
    }

    #[test]
    fn one_project_can_be_shown_and_added_to() {
        let conn = conn_with(&["Login"]);
        db::register(&conn, "ARC", "arc", "/arc").unwrap();
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, "pj");
        today.on_key(&conn, KeyCode::Enter.into());
        assert!(today.tasks.is_empty());
        assert_eq!(summary(&today), "arc · 0 open · 0 done");

        press(&mut today, &conn, "aUpload");
        today.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(today.tasks.len(), 1);
        assert_eq!(today.tasks[0].id, "ARC-1");

        press(&mut today, &conn, "p");
        today.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(today.tasks.len(), 2);
    }

    #[test]
    fn a_title_can_be_edited() {
        let conn = conn_with(&["Fx login"]);
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, "e");
        today.on_key(&conn, KeyCode::Home.into());
        today.on_key(&conn, KeyCode::Right.into());
        press(&mut today, &conn, "i");
        assert_eq!(screen(&mut today, 60, 12)[11], " edit APP-1: Fix login");

        today.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(today.tasks[0].title, "Fix login");
    }

    #[test]
    fn deleting_takes_two_presses() {
        let conn = conn_with(&["Login", "Upload"]);
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, "dx ");
        assert_eq!(screen(&mut today, 60, 12)[11], " delete APP-1 \"Login\"?");
        assert_eq!(today.tasks.len(), 2);

        press(&mut today, &conn, "d");
        assert_eq!(today.tasks.len(), 1);
        assert_eq!(today.tasks[today.picked].id, "APP-2");
        assert!(today.tasks[0].state == State::Backlog);
    }

    #[test]
    fn space_finishes_a_task_and_reopens_it() {
        let conn = conn_with(&["Login"]);
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, " ");
        assert!(today.tasks.is_empty());
        assert_eq!(summary(&today), "0 open · 1 done · APP-1 is done");

        today.on_key(&conn, KeyCode::Tab.into());
        press(&mut today, &conn, " ");
        assert_eq!(summary(&today), "1 open · 0 done · APP-1 is in progress");

        press(&mut today, &conn, "aNew");
        today.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(titles(&today), ["Login", "New"]);
        assert_eq!(today.picked, 1);
    }

    #[test]
    fn half_pages_follow_the_window() {
        let conn = conn_with(&["a"; 30]);
        let mut today = Today::default();
        today.load(&conn).unwrap();
        screen(&mut today, 40, 11);

        for (key, picked) in [('d', 5), ('d', 10), ('u', 5), ('u', 0), ('u', 0)] {
            today.on_key(
                &conn,
                KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL),
            );
            assert_eq!(today.picked, picked);
        }
    }

    #[test]
    fn tasks_can_be_reordered_within_their_group() {
        let conn = conn_with(&["a", "b", "c"]);
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, "KJ");
        assert_eq!(titles(&today), ["b", "a", "c"]);
        assert_eq!(today.picked, 1);

        press(&mut today, &conn, "JJ");
        assert_eq!(titles(&today), ["b", "c", "a"]);

        press(&mut today, &conn, "kknjjn");
        assert_eq!(titles(&today), ["b", "a", "c"]);
        assert_eq!(today.count(State::Next), 2);

        press(&mut today, &conn, "J");
        assert_eq!(titles(&today), ["b", "a", "c"]);
    }

    fn titles(today: &Today) -> Vec<&str> {
        let titles = today.tasks.iter().map(|task| task.title.as_str());

        titles.collect()
    }

    #[test]
    fn the_detail_pane_needs_a_tall_window() {
        let conn = conn_with(&["Login"]);
        save_notes(&conn, "APP-1", "Check the token first.").unwrap();
        let mut today = Today::default();
        today.load(&conn).unwrap();

        let rows = screen(&mut today, 80, 16);
        assert_eq!(rows[10], " Login");
        assert!(rows[11].starts_with(" APP-1 · backlog · app · created "));
        assert_eq!(rows[12], " Check the token first.");

        let rows = screen(&mut today, 80, 15);
        assert!(!rows.iter().any(|row| row.contains("token")));
    }

    #[test]
    fn search_filters_both_tabs() {
        let conn = conn_with(&["Login page", "Upload", "Old login", "Docs"]);
        move_task(&conn, "APP-3", State::Done).unwrap();
        save_notes(&conn, "APP-2", "same page as the login").unwrap();
        conn.execute_batch("UPDATE task SET done_at = 1 WHERE num = 3;")
            .unwrap();
        let mut today = Today::default();
        today.load(&conn).unwrap();

        press(&mut today, &conn, "/LOGIN page");
        assert_eq!(titles(&today), ["Login page", "Upload"]);

        today.on_key(&conn, KeyCode::Esc.into());
        press(&mut today, &conn, "/login");
        today.on_key(&conn, KeyCode::Enter.into());
        today.on_key(&conn, KeyCode::Tab.into());
        assert_eq!(titles(&today), ["Old login"]);
        assert_eq!(summary(&today), "2 open · 1 done · /login · esc clears");

        press(&mut today, &conn, "aNew one");
        today.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(today.tasks[today.picked].title, "New one");
        assert_eq!(titles(&today), ["Login page", "Upload", "Docs", "New one"]);

        press(&mut today, &conn, "ggj");
        assert_eq!(today.picked, 1);
        press(&mut today, &conn, "Gg");
        assert_eq!(today.picked, 3);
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

        assert_eq!(screen(&mut today, 40, 10)[1], " Backlog 30");
    }
}
