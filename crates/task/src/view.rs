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
    Branch, Columns, NO_PROJECT, add_comment, add_sub, add_task, ago, branches, current_project,
    db::{self, Entry, Project, State, Task},
    detail, editor, frame, group_name,
    input::Input,
    login_name, move_task, open_subs_text, pad,
    page::Page,
    rename_task, root_count, save_text, subs_of, title_note, tree_order,
};

const REFRESH: Duration = Duration::from_secs(1);
const LIST_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "space done",
    "c close",
    "b/t/s/r move",
    "a add",
    "A sub-issue",
    "e edit",
    "/ find",
    "p project",
    "J/K reorder",
    "tab tabs",
    "? help",
    "q quit",
];
const CLOSED_HINTS: &[&str] = &[
    "j/k",
    "enter open",
    "space reopen",
    "c close as",
    "/ find",
    "p project",
    "tab tabs",
    "? help",
    "q quit",
];
const PAGE_HINTS: &[&str] = &[
    "esc back",
    "e edit",
    "m comment",
    "space done",
    "c close",
    "b/t/s/r move",
    "A sub-issue",
    "j/k",
    "d d delete comment",
    "? help",
    "q quit",
];
const CLOSED_PAGE_HINTS: &[&str] = &[
    "esc back",
    "e edit",
    "m comment",
    "space reopen",
    "c close as",
    "j/k",
    "d d delete comment",
    "? help",
    "q quit",
];
const SUB_HINTS: &[&str] = &[
    "esc back",
    "enter open",
    "e edit",
    "m comment",
    "c close",
    "b/t/s/r move",
    "j/k",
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
pub const UNREAD_COLOR: Color = Color::Cyan;
const TITLE_WIDTH_MIN: usize = 24;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Open,
    Closed,
}

const TABS: [(Tab, &str); 2] = [(Tab::Open, "Open"), (Tab::Closed, "Closed")];

impl Tab {
    fn of(state: State) -> Tab {
        if state.is_closed() {
            Tab::Closed
        } else {
            Tab::Open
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
        comment: i64,
        name: String,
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
    Under(String),
    TitleOf(String),
}

impl Target {
    fn label(&self) -> String {
        match self {
            Target::NewIn(project) => format!(" new task in {}: ", project.key),
            Target::Under(parent) => format!(" new sub-issue of {parent}: "),
            Target::TitleOf(id) => format!(" edit {id}: "),
        }
    }

    fn save(&self, conn: &Connection, title: &str, author: &str) -> io::Result<String> {
        match self {
            Target::NewIn(project) => add_task(conn, project, title, "", author),
            Target::Under(parent) => add_sub(conn, parent, title, "", author),
            Target::TitleOf(id) => rename_task(conn, id, title),
        }
    }
}

enum Choice {
    ShowAll,
    Show(Project),
    AddTo(Project),
    CloseAs(State),
}

impl Choice {
    fn label(&self) -> (&str, &str) {
        match self {
            Choice::ShowAll => ("all", "every project"),
            Choice::Show(project) | Choice::AddTo(project) => (&project.key, &project.name),
            Choice::CloseAs(state) => (detail::state_name(*state), ""),
        }
    }
}

#[derive(Default)]
struct View {
    author: String,
    page: Option<Page>,
    parent_page: Option<Page>,
    tab: Tab,
    tasks: Vec<Task>,
    picked: usize,
    top: usize,
    only: Option<Project>,
    find: String,
    pending_g: bool,
    list_rows: usize,
    open_count: usize,
    closed_count: usize,
    unread_open: usize,
    unread_closed: usize,
    notice: Option<String>,
    mode: Mode,
    action_error: Option<String>,
    read_error: Option<String>,
}

enum After {
    Nothing,
    EditPage,
    Comment,
    Quit,
}

pub fn run(conn: &Connection) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "this screen needs a terminal, use `rxb task ls` for plain text",
        ));
    }

    let mut view = View::new(login_name());
    view.load(conn)?;

    let mut terminal = ratatui::try_init()?;
    theme::load();

    let result = execute!(io::stdout(), EnableBracketedPaste)
        .and_then(|()| event_loop(&mut terminal, conn, &mut view));

    let pasting = execute!(io::stdout(), DisableBracketedPaste);
    let restored = ratatui::try_restore();

    result.and(pasting).and(restored)
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    conn: &Connection,
    view: &mut View,
) -> io::Result<()> {
    loop {
        terminal.draw(|frame| draw(frame, view))?;

        if !event::poll(REFRESH)? {
            theme::reload();
            view.refresh(conn);
            continue;
        }

        let event = event::read()?;

        if let Event::Paste(text) = &event {
            view.paste(conn, text);
        }

        let Event::Key(key) = event else {
            continue;
        };

        if key.kind != KeyEventKind::Press {
            continue;
        }

        match view.on_key(conn, key) {
            After::Nothing => {}
            After::EditPage => edit_page(terminal, conn, view)?,
            After::Comment => write_comment(terminal, conn, view)?,
            After::Quit => return Ok(()),
        }
    }
}

fn edit_page(terminal: &mut DefaultTerminal, conn: &Connection, view: &mut View) -> io::Result<()> {
    let Some(task) = view.current().cloned() else {
        return Ok(());
    };

    let text = format!("{}\n\n{}", task.title, task.notes);
    let text = format!("{}\n", text.trim_end());

    let result = outside(terminal, || {
        editor::edit(&task.id, &text, |edited| save_text(conn, &task.id, edited))
    })?;

    view.refresh(conn);
    view.action_error = result.err().map(|err| err.to_string());
    Ok(())
}

fn write_comment(
    terminal: &mut DefaultTerminal,
    conn: &Connection,
    view: &mut View,
) -> io::Result<()> {
    let Some(task) = view.current().cloned() else {
        return Ok(());
    };

    let result = outside(terminal, || {
        editor::edit(&format!("{}-comment", task.id), "", |text| {
            add_comment(conn, &task.id, &view.author, text).map(|_| ())
        })
    })?;

    view.refresh(conn);

    match (result, &mut view.page) {
        (Err(err), _) => view.action_error = Some(err.to_string()),
        (Ok(()), Some(page)) if page.task.id == task.id => page.go_bottom(),
        (Ok(()), _) => {}
    }

    Ok(())
}

fn outside<T>(terminal: &mut DefaultTerminal, run: impl FnOnce() -> T) -> io::Result<T> {
    disable_raw_mode()?;
    execute!(
        io::stdout(),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        Show
    )?;

    let result = run();

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableBracketedPaste)?;
    *terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;

    Ok(result)
}

impl View {
    fn new(author: String) -> View {
        View {
            author,
            ..View::default()
        }
    }

    fn on_key(&mut self, conn: &Connection, key: KeyEvent) -> After {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.ctrl_key(key.code);
        }

        self.action_error = None;
        self.notice = None;

        match self.mode {
            Mode::List if self.page.is_some() => return self.page_key(conn, key.code),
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

        if let (Mode::List, Some(page)) = (&self.mode, &mut self.page) {
            match code {
                KeyCode::Char('c') => return After::Quit,
                KeyCode::Char('d') => page.half_down(),
                KeyCode::Char('u') => page.half_up(),
                _ => {}
            }

            return After::Nothing;
        }

        match (&self.mode, code) {
            (_, KeyCode::Char('c')) => return After::Quit,
            (Mode::List, KeyCode::Char('d')) => self.pick(self.picked + half),
            (Mode::List, KeyCode::Char('u')) => self.pick(self.picked.saturating_sub(half)),
            _ => {}
        }

        After::Nothing
    }

    fn page_key(&mut self, conn: &Connection, code: KeyCode) -> After {
        self.mark_read(conn);

        let Some(page) = &mut self.page else {
            return After::Nothing;
        };

        let after_g = mem::take(&mut self.pending_g);

        match code {
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => page.go_top(),
            KeyCode::Char('G') | KeyCode::End => page.go_bottom(),
            KeyCode::Char('j') | KeyCode::Down => page.down(),
            KeyCode::Char('k') | KeyCode::Up => page.up(),
            KeyCode::Char('m') => return After::Comment,
            KeyCode::Char('d') => self.start_delete(),
            KeyCode::Char('e') => return After::EditPage,
            KeyCode::Esc => self.close_page(conn),
            KeyCode::Enter => {
                if let Some(sub) = page.picked_sub().cloned() {
                    self.open_page(conn, &sub);
                }
            }
            KeyCode::Char('/' | 'a' | 'p' | 'J' | 'K') => {}
            KeyCode::Tab | KeyCode::BackTab => {
                self.close_page(conn);
                self.close_page(conn);
                return self.list_key(conn, code);
            }
            _ => return self.list_key(conn, code),
        }

        After::Nothing
    }

    fn open_page(&mut self, conn: &Connection, task: &Task) {
        match db::activity(conn, task.row_id, &self.author) {
            Ok(activity) => {
                let page = Page::new(task.clone(), activity, &self.author);

                self.parent_page = self.page.replace(page);
                self.refresh(conn);
            }
            Err(err) => self.action_error = Some(err.to_string()),
        }

        self.mark_read(conn);
    }

    fn mark_read(&mut self, conn: &Connection) {
        let Some(page) = &self.page else {
            return;
        };
        let Some(newest) = page.newest_unread() else {
            return;
        };

        match db::mark_read(conn, page.task.row_id, newest) {
            Ok(_) => self.refresh(conn),
            Err(err) => self.action_error = Some(err.to_string()),
        }
    }

    fn close_page(&mut self, conn: &Connection) {
        let Some(page) = self.page.take() else {
            return;
        };

        self.pick_id(&page.task.id);

        if self.parent_page.is_some() {
            self.page = self.parent_page.take();
            self.refresh(conn);
        }
    }

    fn current(&self) -> Option<&Task> {
        match &self.page {
            Some(page) => Some(page.picked_sub().unwrap_or(&page.task)),
            None => self.tasks.get(self.picked),
        }
    }

    fn list_key(&mut self, conn: &Connection, code: KeyCode) -> After {
        let after_g = mem::take(&mut self.pending_g);

        match code {
            KeyCode::Char('q') => return After::Quit,
            KeyCode::Enter => {
                if let Some(task) = self.tasks.get(self.picked).cloned() {
                    self.open_page(conn, &task);
                }
            }
            KeyCode::Tab | KeyCode::BackTab => match self.tab {
                Tab::Open => self.open_tab(conn, Tab::Closed),
                Tab::Closed => self.open_tab(conn, Tab::Open),
            },
            KeyCode::Char('g') if !after_g => self.pending_g = true,
            KeyCode::Char('g') | KeyCode::Home => self.pick(0),
            KeyCode::Char('G') | KeyCode::End => self.pick(usize::MAX),
            KeyCode::Char('/') => self.mode = Mode::Search(Input::new(&self.find)),
            KeyCode::Esc => self.search(conn, String::new()),
            KeyCode::Char('j') | KeyCode::Down => self.pick(self.picked + 1),
            KeyCode::Char('k') | KeyCode::Up => self.pick(self.picked.saturating_sub(1)),
            KeyCode::Char('J') => self.reorder(conn, true),
            KeyCode::Char('K') => self.reorder(conn, false),
            KeyCode::Char('a') => self.start_add(conn),
            KeyCode::Char('A') => self.start_sub(),
            KeyCode::Char('e') => self.start_edit(),
            KeyCode::Char('p') => self.start_show(conn),
            KeyCode::Char('b') => self.move_picked(conn, State::Backlog),
            KeyCode::Char('t' | 'n') => self.move_picked(conn, State::Todo),
            KeyCode::Char('s') => self.move_picked(conn, State::Progress),
            KeyCode::Char('r') => self.move_picked(conn, State::Review),
            KeyCode::Char(' ') => self.toggle_done(conn),
            KeyCode::Char('c') => self.start_close(),
            KeyCode::Char('?') => self.mode = Mode::Help { top: 0 },
            _ => {}
        }

        After::Nothing
    }

    fn pick(&mut self, index: usize) {
        self.picked = index.min(self.tasks.len().saturating_sub(1));
    }

    fn reorder(&mut self, conn: &Connection, is_down: bool) {
        let Some(task) = self.tasks.get(self.picked) else {
            return;
        };

        if task.state.is_closed() {
            self.action_error = Some("closed tasks stay sorted by finish time".to_owned());
            return;
        }

        let branches = branches(&self.tasks);
        let place = |index: usize| {
            let task = &self.tasks[index];
            let parent = task.parent.as_ref();
            let is_root = branches[index] == Branch::Root;

            (task.state, parent.filter(|_| !is_root))
        };
        let is_beside = |index: &usize| place(*index) == place(self.picked);

        let other = if is_down {
            (self.picked + 1..self.tasks.len()).find(is_beside)
        } else {
            (0..self.picked).rev().find(is_beside)
        };
        let Some(other) = other.map(|index| &self.tasks[index]) else {
            return;
        };

        match db::swap(conn, task.row_id, other.row_id) {
            Ok(()) => self.refresh(conn),
            Err(err) => self.action_error = Some(err.to_string()),
        }
    }

    fn toggle_done(&mut self, conn: &Connection) {
        let state = self.current().map(|task| task.state);

        match state {
            Some(state) if state.is_closed() => self.move_picked(conn, State::Progress),
            Some(_) => self.move_picked(conn, State::Done),
            None => {}
        }
    }

    fn move_picked(&mut self, conn: &Connection, state: State) {
        let Some(task) = self.current() else {
            return;
        };

        let is_leaving = Tab::of(state) != self.tab;
        let open_subs = open_subs_text(task).filter(|_| state.is_closed());

        match move_task(conn, &task.id, state, &self.author) {
            Ok(id) => {
                self.notice = is_leaving.then(|| {
                    let open_subs = open_subs.map_or(String::new(), |text| format!(", {text}"));
                    format!("{id} is {}{open_subs}", detail::state_name(state))
                });
                self.refresh(conn);
            }
            Err(err) => self.action_error = Some(err.to_string()),
        }
    }

    fn start_close(&mut self) {
        let Some(task) = self.current() else {
            return;
        };

        let states = [State::Done, State::Canceled, State::Duplicate];
        let picked = states.iter().position(|state| *state == task.state);

        self.mode = Mode::Choose {
            question: " close it as?",
            choices: states.map(Choice::CloseAs).into(),
            picked: picked.unwrap_or(0),
        };
    }

    fn start_sub(&mut self) {
        if let Some(task) = self.current() {
            let parent = task.parent.as_ref().unwrap_or(&task.id);

            self.mode = Mode::Write {
                target: Target::Under(parent.clone()),
                input: Input::default(),
            };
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
                Choice::CloseAs(state) => {
                    self.mode = Mode::List;
                    self.move_picked(conn, state);
                }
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
            KeyCode::Enter => match target.save(conn, input.text(), &self.author) {
                Ok(id) => {
                    self.mode = Mode::List;
                    self.refresh(conn);

                    if self.page.is_some() {
                        return;
                    }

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
        let picked = self.page.as_ref().and_then(Page::picked_activity);

        let Some(activity) = picked else {
            self.action_error = Some("tasks can't be deleted, press c to close it".to_owned());
            return;
        };

        match &activity.entry {
            Entry::Comment(text) => {
                let first = text.lines().next().unwrap_or_default();

                self.mode = Mode::Delete {
                    comment: activity.id,
                    name: format!("comment \"{first}\""),
                };
            }
            Entry::Added | Entry::State(_) => {
                self.action_error = Some("only comments can be deleted here".to_owned());
            }
        }
    }

    fn delete_key(&mut self, conn: &Connection, code: KeyCode) {
        let Mode::Delete { comment, .. } = &self.mode else {
            return;
        };

        match code {
            KeyCode::Char('d') => {
                let result = db::delete_comment(conn, *comment);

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

        self.tasks = db::all_tasks(conn, &self.author).map_err(io::Error::other)?;
        self.load_page(conn)?;
        self.tasks.retain(|task| is_match(task, &self.find));

        if let Some(only) = &self.only {
            self.tasks.retain(|task| task.project.id == only.id);
        }

        let closed = self.tasks.iter().filter(|task| task.state.is_closed());
        self.closed_count = closed.count();
        self.open_count = self.tasks.len() - self.closed_count;
        self.unread_open = self.unread_count(Tab::Open);
        self.unread_closed = self.unread_count(Tab::Closed);

        self.tasks.retain(|task| Tab::of(task.state) == self.tab);
        self.tasks = tree_order(mem::take(&mut self.tasks));

        self.pick(self.picked);

        if let Some(id) = picked {
            self.pick_id(&id);
        }

        Ok(())
    }

    fn unread_count(&self, tab: Tab) -> usize {
        let unread = self.tasks.iter().filter(|task| task.is_unread);

        unread.filter(|task| Tab::of(task.state) == tab).count()
    }

    fn load_page(&mut self, conn: &Connection) -> io::Result<()> {
        let Some(page) = &mut self.page else {
            return Ok(());
        };

        match self.tasks.iter().find(|task| task.id == page.task.id) {
            Some(task) => {
                page.task = task.clone();
                page.set_subs(subs_of(&self.tasks, &task.id));
                let activity = db::activity(conn, task.row_id, &self.author);
                page.set_activity(activity.map_err(io::Error::other)?);
            }
            None => {
                self.notice = Some(format!("{} was deleted", page.task.id));
                self.page = self.parent_page.take();
            }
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
}

fn is_match(task: &Task, find: &str) -> bool {
    let text = format!("{} {} {}", task.id, task.title, task.notes).to_lowercase();

    find.to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

fn draw(frame: &mut Frame, view: &mut View) {
    let area = frame.area();
    let block = frame::outer(tab_line(view), &summary(view), hints(view), area.width);
    let inside = block.inner(area);

    frame.render_widget(block, area);
    draw_inside(frame, view, inside);

    if let Mode::Help { top } = &mut view.mode {
        frame::draw_help(frame, top);
    }
}

fn hints(view: &View) -> &'static [&'static str] {
    let page_state = view.page.as_ref().map(|page| page.task.state);
    let sub = view.page.as_ref().and_then(Page::picked_sub);

    match view.mode {
        Mode::List if sub.is_some() => SUB_HINTS,
        Mode::List if page_state.is_some_and(State::is_closed) => CLOSED_PAGE_HINTS,
        Mode::List if page_state.is_some() => PAGE_HINTS,
        Mode::List if view.tab == Tab::Closed => CLOSED_HINTS,
        Mode::List => LIST_HINTS,
        Mode::Choose { .. } => CHOOSE_HINTS,
        Mode::Write { .. } => WRITE_HINTS,
        Mode::Search(_) => SEARCH_HINTS,
        Mode::Delete { .. } => DELETE_HINTS,
        Mode::Help { .. } => HELP_HINTS,
    }
}

fn draw_inside(frame: &mut Frame, view: &mut View, area: Rect) {
    let (foot_lines, cursor) = foot_lines(view, area.width.into());
    let foot_height = u16::try_from(foot_lines.len()).unwrap_or(u16::MAX);

    if let Some(page) = &mut view.page {
        let [body, foot] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(foot_height)]).areas(area);
        let lines = page.visible_lines(body.width.into(), body.height.into());

        frame.render_widget(Paragraph::new(lines), body);
        frame.render_widget(Paragraph::new(foot_lines), foot);
        place_cursor(frame, foot, cursor);
        return;
    }

    let detail_lines = match view.tasks.get(view.picked) {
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

    let columns = fitted_columns(&view.tasks, body.width.into());
    let (lines, picked_line) = body_lines(view, &columns);
    view.list_rows = body.height.into();
    view.top = scroll_top(view.top, picked_line, lines.len(), view.list_rows);
    let visible = lines.into_iter().skip(view.top).take(view.list_rows);

    frame.render_widget(date_labels(&columns), labels);
    frame.render_widget(Paragraph::new(visible.collect::<Vec<_>>()), body);
    frame.render_widget(Paragraph::new(detail_lines), detail);
    frame.render_widget(Paragraph::new(foot_lines), foot);

    place_cursor(frame, foot, cursor);
}

fn place_cursor(frame: &mut Frame, foot: Rect, cursor: Option<u16>) {
    if let Some(column) = cursor
        && foot.height > 1
    {
        frame.set_cursor_position((foot.x + column, foot.y + 1));
    }
}

fn foot_lines(view: &View, width: usize) -> (Vec<Line<'static>>, Option<u16>) {
    let mut lines = Vec::new();
    let mut cursor = None;

    match &view.mode {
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
        Mode::Delete { name, .. } => {
            let name = shorten(name, width.saturating_sub(" delete ? ".width()));

            lines.push(Line::from(format!(" delete {name}?")).bold());
        }
    }

    if let Some(error) = view.read_error.as_ref().or(view.action_error.as_ref()) {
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

fn tab_line(view: &View) -> Line<'static> {
    let [green, yellow, ..] = theme::tints().tab_bands;
    let mut spans = vec![Span::raw(" ")];

    for ((tab, name), (bg, text)) in TABS.into_iter().zip([yellow, green]) {
        let (style, dot) = if tab == view.tab {
            let style = Style::new().fg(text).bg(bg).bold();
            (style, style)
        } else {
            (Style::new(), Style::new().fg(UNREAD_COLOR))
        };
        let unread = match tab {
            Tab::Open => view.unread_open,
            Tab::Closed => view.unread_closed,
        };

        spans.push(Span::styled(format!(" {name} "), style));

        if unread > 0 {
            spans.push(Span::styled(format!("●{unread} "), dot));
        }

        spans.push(Span::raw(" "));
    }

    Line::from(spans)
}

fn summary(view: &View) -> String {
    if let Some(page) = &view.page {
        if let Some(sub) = page.picked_sub() {
            let state = detail::state_name(sub.state);
            return format!("{} › {} · {state}", page.task.id, sub.id);
        }

        let state = detail::state_name(page.task.state);
        let open_subs = open_subs_text(&page.task).filter(|_| page.task.state.is_closed());
        let open_subs = open_subs.map_or(String::new(), |text| format!(", {text}"));

        return format!("{} · {state}{open_subs}", page.task.id);
    }

    let mut parts = Vec::new();

    if let Some(project) = &view.only {
        parts.push(project.name.clone());
    }

    parts.push(format!("{} open", view.open_count));
    parts.push(format!("{} closed", view.closed_count));

    if !view.find.is_empty() && matches!(view.mode, Mode::List) {
        parts.push(format!("/{} · esc clears", view.find));
    }

    parts.extend(view.notice.clone());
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

fn body_lines(view: &View, columns: &Columns) -> (Vec<Line<'static>>, usize) {
    if view.tasks.is_empty() {
        let hint = match (view.find.is_empty(), view.tab) {
            (false, _) => " nothing matches",
            (true, Tab::Open) => " no open tasks, press a to add one",
            (true, Tab::Closed) => " nothing closed yet",
        };
        return (vec![Line::from(hint)], 0);
    }

    let mut lines = Vec::new();
    let mut picked_at = 0;
    let mut heading = None;
    let branches = branches(&view.tasks);

    for (index, (task, branch)) in view.tasks.iter().zip(&branches).enumerate() {
        if *branch == Branch::Root && heading != Some(task.state) {
            if heading.is_some() {
                lines.push(Line::default());
            }

            let count = root_count(&view.tasks, &branches, task.state);
            lines.push(heading_line(task.state, count));
            heading = Some(task.state);
        }

        let is_picked = index == view.picked;

        if is_picked {
            picked_at = lines.len();
        }

        let note_width = title_note(task, *branch).width();
        let title = shorten(&task.title, columns.title.saturating_sub(note_width));
        let [text, note, last] = columns.cells(task, *branch, &title);
        let dates = columns.dates(&task.created, &ago(task.updated));
        let mut line = picked_line(text.into(), color_of(task.state), is_picked);

        if task.is_unread {
            let mark = if is_picked { " ▌" } else { "  " };

            line.spans[0] = Span::from(mark).fg(color_of(task.state));
            line.spans.insert(1, Span::from("●").fg(UNREAD_COLOR));
        }

        let last = Span::from(last);
        let last = match branch {
            Branch::Root if is_picked => last.bold(),
            Branch::Root => last,
            Branch::Middle | Branch::Last => last.fg(color_of(task.state)),
        };

        line.push_span(Span::styled(note, theme::muted()));
        line.push_span(last);
        line.push_span(Span::styled(dates, theme::muted()));
        lines.push(line);
    }

    (lines, picked_at)
}

fn heading_line(state: State, count: usize) -> Line<'static> {
    let name = group_name(state);

    Line::from(vec![
        Span::styled(format!(" {name}"), Style::new().fg(color_of(state)).bold()),
        Span::from(format!(" {count}")),
    ])
}

fn picked_line(text: Span<'static>, color: Color, is_picked: bool) -> Line<'static> {
    if is_picked {
        Line::from(vec![Span::from(" ▌ ").fg(color), text.bold()])
    } else {
        Line::from(vec![Span::from("   "), text])
    }
}

pub fn color_of(state: State) -> Color {
    match state {
        State::Progress => Color::Yellow,
        State::Todo => Color::Blue,
        State::Backlog => Color::Magenta,
        State::Review | State::Done => Color::Green,
        State::Canceled | State::Duplicate => theme::tints().muted,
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
            db::add(&conn, project.id, None, title, "", "me").unwrap();
        }

        conn
    }

    fn press(view: &mut View, conn: &Connection, keys: &str) {
        for key in keys.chars() {
            let after = view.on_key(conn, KeyCode::Char(key).into());
            assert!(matches!(after, After::Nothing));
        }
    }

    fn screen(view: &mut View, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width + 2, height + 2)).unwrap();
        terminal.draw(|frame| draw(frame, view)).unwrap();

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
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "js");

        let expected = [
            "",
            " In progress 1",
            " ▌ APP-2   A title that…    app",
            "",
            " Backlog 1",
            "   APP-1   Login            app",
        ];
        assert_eq!(screen(&mut view, 31, 10)[..6], expected);
    }

    #[test]
    fn a_new_task_goes_to_the_picked_project() {
        let conn = conn_with(&["Login"]);
        db::register(&conn, "ARC", "arc", "/arc").unwrap();
        let arc = db::project_at(&conn, "/arc").unwrap().unwrap();
        db::add(&conn, arc.id, None, "Upload", "", "me").unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "a");
        let rows = screen(&mut view, 50, 14);
        assert_eq!(rows[12..14], [" ▌ APP   app", "   ARC   arc"]);

        press(&mut view, &conn, "j");
        view.on_key(&conn, KeyCode::Enter.into());
        press(&mut view, &conn, "quit");
        view.paste(&conn, "ting\nsd");
        assert_eq!(
            screen(&mut view, 40, 12)[11],
            " new task in ARC: quitting sd"
        );

        view.on_key(&conn, KeyCode::Enter.into());

        assert_eq!(view.tasks[view.picked].id, "ARC-2");
        assert_eq!(view.tasks[view.picked].title, "quitting sd");
        assert!(matches!(view.mode, Mode::List));
    }

    #[test]
    fn one_project_can_be_shown_and_added_to() {
        let conn = conn_with(&["Login"]);
        db::register(&conn, "ARC", "arc", "/arc").unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "pj");
        view.on_key(&conn, KeyCode::Enter.into());
        assert!(view.tasks.is_empty());
        assert_eq!(summary(&view), "arc · 0 open · 0 closed");

        press(&mut view, &conn, "aUpload");
        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(view.tasks.len(), 1);
        assert_eq!(view.tasks[0].id, "ARC-1");

        press(&mut view, &conn, "p");
        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(view.tasks.len(), 2);
    }

    #[test]
    fn a_title_can_be_edited() {
        let conn = conn_with(&["Fx login"]);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "e");
        view.on_key(&conn, KeyCode::Home.into());
        view.on_key(&conn, KeyCode::Right.into());
        press(&mut view, &conn, "i");
        assert_eq!(screen(&mut view, 60, 12)[11], " edit APP-1: Fix login");

        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(view.tasks[0].title, "Fix login");
    }

    #[test]
    fn closing_asks_how() {
        let conn = conn_with(&["Login", "Upload"]);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "dd");
        assert!(matches!(view.mode, Mode::List));
        assert_eq!(view.tasks.len(), 2);

        press(&mut view, &conn, "cj");
        let rows = screen(&mut view, 60, 12);
        let expected = [" close it as?", "   done", " ▌ canceled", "   duplicate"];
        assert_eq!(rows[8..], expected);

        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(titles(&view), ["Upload"]);
        assert_eq!(summary(&view), "1 open · 1 closed · APP-1 is canceled");

        view.on_key(&conn, KeyCode::Enter.into());
        press(&mut view, &conn, "c");
        view.on_key(&conn, KeyCode::Esc.into());
        assert_eq!(summary(&view), "APP-2 · backlog");

        press(&mut view, &conn, "cG");
        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(summary(&view), "APP-2 · done");
    }

    #[test]
    fn space_finishes_a_task_and_reopens_it() {
        let conn = conn_with(&["Login"]);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, " ");
        assert!(view.tasks.is_empty());
        assert_eq!(summary(&view), "0 open · 1 closed · APP-1 is done");

        view.on_key(&conn, KeyCode::Tab.into());
        press(&mut view, &conn, " ");
        assert_eq!(summary(&view), "1 open · 0 closed · APP-1 is in progress");

        press(&mut view, &conn, "aNew");
        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(titles(&view), ["Login", "New"]);
        assert_eq!(view.picked, 1);
    }

    #[test]
    fn a_page_keeps_its_task_while_it_changes() {
        let conn = conn_with(&["Login", "Upload"]);
        save_text(&conn, "APP-2", "Upload\n\none\ntwo").unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "j");
        view.on_key(&conn, KeyCode::Enter.into());
        let rows = screen(&mut view, 80, 8);
        assert_eq!(rows[0], " Upload");
        assert!(rows[1].starts_with(" APP-2 · backlog · app"));
        assert_eq!(rows[3..5], [" one", " two"]);

        press(&mut view, &conn, " ");
        assert_eq!(summary(&view), "APP-2 · done");
        press(&mut view, &conn, "s");
        assert_eq!(summary(&view), "APP-2 · in progress");

        view.on_key(&conn, KeyCode::Esc.into());
        assert_eq!(view.tasks[view.picked].id, "APP-2");

        add_comment(&conn, "APP-2", "claude (rxb-tm)", "see #16").unwrap();
        view.on_key(&conn, KeyCode::Enter.into());
        let rows = screen(&mut view, 80, 14);
        assert!(rows[6].starts_with(" Activity 4 ──"));
        assert_eq!(rows[7], " me added it · just now");
        assert_eq!(rows[8], " me moved it to done · just now");
        assert_eq!(
            rows[11..13],
            [" claude (rxb-tm) · just now · new", " │ see #16"]
        );

        press(&mut view, &conn, "jd");
        assert!(matches!(view.mode, Mode::List));
        press(&mut view, &conn, "Gdd");
        assert_eq!(view.page.as_ref().unwrap().activity.len(), 3);

        press(&mut view, &conn, "ggdd");
        assert!(view.page.is_some());
        assert_eq!(view.tasks.len(), 2);
    }

    #[test]
    fn unread_marks_wait_until_the_task_is_opened() {
        let conn = conn_with(&["Login", "Upload"]);
        move_task(&conn, "APP-2", State::Done, "claude").unwrap();
        add_comment(&conn, "APP-1", "claude", "look here").unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        assert_eq!(tab_line(&view).to_string(), "  Open ●1   Closed ●1  ");
        assert!(screen(&mut view, 60, 14)[2].starts_with(" ▌●APP-1"));

        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(tab_line(&view).to_string(), "  Open   Closed ●1  ");

        add_comment(&conn, "APP-1", "claude", "while it is open").unwrap();
        view.refresh(&conn);
        assert_eq!(tab_line(&view).to_string(), "  Open ●1   Closed ●1  ");
        let rows = screen(&mut view, 60, 14);
        assert_eq!(rows.iter().filter(|row| row.ends_with("· new")).count(), 2);

        press(&mut view, &conn, "j");
        assert_eq!(tab_line(&view).to_string(), "  Open   Closed ●1  ");
    }

    #[test]
    fn sub_issues_can_be_added_moved_and_closed() {
        let conn = conn_with(&["Login", "Upload"]);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        for title in ["AForm", "AToken"] {
            press(&mut view, &conn, title);
            view.on_key(&conn, KeyCode::Enter.into());
        }
        assert_eq!(titles(&view), ["Login", "Form", "Token", "Upload"]);
        assert_eq!(view.picked, 2);

        press(&mut view, &conn, "K");
        assert_eq!(titles(&view), ["Login", "Token", "Form", "Upload"]);
        press(&mut view, &conn, "K");
        assert_eq!(view.picked, 1);
        press(&mut view, &conn, "kJ");
        assert_eq!(titles(&view), ["Upload", "Login", "Token", "Form"]);

        press(&mut view, &conn, "js");
        let expected = [
            "",
            " Backlog 2",
            "   APP-2     Upload       app",
            "   APP-1     Login  0/2   app",
            " ▌ ├ APP-4   Token        in progress",
            "   └ APP-3   Form         backlog",
        ];
        assert_eq!(screen(&mut view, 38, 12)[..6], expected);

        press(&mut view, &conn, " ");
        assert_eq!(titles(&view), ["Upload", "Login", "Form"]);
        press(&mut view, &conn, "k");
        view.on_key(&conn, KeyCode::Enter.into());
        let rows = screen(&mut view, 60, 16);
        assert!(rows[5].starts_with(" Sub-issues 1/2 ──"));
        let expected = ["  APP-3   backlog   Form", "  APP-4   done      Token"];
        assert_eq!(rows[6..8], expected);

        press(&mut view, &conn, "AMore");
        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(view.page.as_ref().unwrap().subs.len(), 3);

        press(&mut view, &conn, "js");
        assert_eq!(summary(&view), "APP-1 › APP-3 · in progress");
        press(&mut view, &conn, "jr");
        assert_eq!(summary(&view), "APP-1 › APP-5 · in review");
        assert_eq!(view.page.as_ref().unwrap().picked, 1);

        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(summary(&view), "APP-5 · in review");
        view.on_key(&conn, KeyCode::Esc.into());
        assert_eq!(summary(&view), "APP-1 › APP-5 · in review");

        press(&mut view, &conn, "jjj");
        let page = view.page.as_ref().unwrap();
        assert!(matches!(
            page.picked_activity().unwrap().entry,
            Entry::Added
        ));
        press(&mut view, &conn, "gg");
        press(&mut view, &conn, " ");
        assert_eq!(summary(&view), "APP-1 · done, 2 sub-issues still open");
    }

    #[test]
    fn closed_tasks_share_a_tab() {
        let conn = conn_with(&["a", "b", "c", "d"]);
        move_task(&conn, "APP-1", State::Duplicate, "me").unwrap();
        move_task(&conn, "APP-2", State::Canceled, "me").unwrap();
        move_task(&conn, "APP-3", State::Done, "me").unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "r");
        assert_eq!(view.tasks[0].state, State::Review);
        assert_eq!(summary(&view), "1 open · 3 closed");

        view.on_key(&conn, KeyCode::Tab.into());
        assert_eq!(titles(&view), ["c", "b", "a"]);

        press(&mut view, &conn, "j ");
        assert_eq!(titles(&view), ["c", "a"]);
        assert_eq!(summary(&view), "2 open · 2 closed · APP-2 is in progress");
    }

    #[test]
    fn half_pages_follow_the_window() {
        let conn = conn_with(&["a"; 30]);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();
        screen(&mut view, 40, 11);

        for (key, picked) in [('d', 5), ('d', 10), ('u', 5), ('u', 0), ('u', 0)] {
            view.on_key(
                &conn,
                KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL),
            );
            assert_eq!(view.picked, picked);
        }
    }

    #[test]
    fn tasks_can_be_reordered_within_their_group() {
        let conn = conn_with(&["a", "b", "c"]);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "KJ");
        assert_eq!(titles(&view), ["b", "a", "c"]);
        assert_eq!(view.picked, 1);

        press(&mut view, &conn, "JJ");
        assert_eq!(titles(&view), ["b", "c", "a"]);

        press(&mut view, &conn, "kknjjn");
        assert_eq!(titles(&view), ["b", "a", "c"]);
        assert_eq!(
            view.tasks
                .iter()
                .filter(|task| task.state == State::Todo)
                .count(),
            2
        );

        press(&mut view, &conn, "J");
        assert_eq!(titles(&view), ["b", "a", "c"]);
    }

    fn titles(view: &View) -> Vec<&str> {
        let titles = view.tasks.iter().map(|task| task.title.as_str());

        titles.collect()
    }

    #[test]
    fn the_detail_pane_needs_a_tall_window() {
        let conn = conn_with(&["Login"]);
        save_text(&conn, "APP-1", "Login\n\nCheck the token first.").unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        let rows = screen(&mut view, 80, 16);
        assert_eq!(rows[10], " Login");
        assert!(rows[11].starts_with(" APP-1 · backlog · app · created "));
        assert_eq!(rows[12], " Check the token first.");

        let rows = screen(&mut view, 80, 15);
        assert!(!rows.iter().any(|row| row.contains("token")));
    }

    #[test]
    fn search_filters_both_tabs() {
        let conn = conn_with(&["Login page", "Upload", "Old login", "Docs"]);
        move_task(&conn, "APP-3", State::Done, "me").unwrap();
        save_text(&conn, "APP-2", "Upload\nsame page as the login").unwrap();
        conn.execute_batch("UPDATE task SET done_at = 1 WHERE num = 3;")
            .unwrap();
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        press(&mut view, &conn, "/LOGIN page");
        assert_eq!(titles(&view), ["Login page", "Upload"]);

        view.on_key(&conn, KeyCode::Esc.into());
        press(&mut view, &conn, "/login");
        view.on_key(&conn, KeyCode::Enter.into());
        view.on_key(&conn, KeyCode::Tab.into());
        assert_eq!(titles(&view), ["Old login"]);
        assert_eq!(summary(&view), "2 open · 1 closed · /login · esc clears");

        press(&mut view, &conn, "aNew one");
        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(view.tasks[view.picked].title, "New one");
        assert_eq!(titles(&view), ["Login page", "Upload", "Docs", "New one"]);

        press(&mut view, &conn, "ggj");
        assert_eq!(view.picked, 1);
        press(&mut view, &conn, "Gg");
        assert_eq!(view.picked, 3);
    }

    #[test]
    fn scrolling_keeps_the_picked_task_in_view() {
        let titles: Vec<String> = (1..=30).map(|n| format!("task {n}")).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        let conn = conn_with(&titles);
        let mut view = View::new("me".to_owned());
        view.load(&conn).unwrap();

        for key in [
            "jjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjjj",
            "kkkkkkkkkkkkkkk",
            "kkkkkkkkkkkkkkkkkkkk",
        ] {
            press(&mut view, &conn, key);
            let rows = screen(&mut view, 40, 10);
            assert!(rows.iter().any(|row| row.contains('▌')), "{rows:#?}");
        }

        assert_eq!(screen(&mut view, 40, 10)[1], " Backlog 30");
    }
}
