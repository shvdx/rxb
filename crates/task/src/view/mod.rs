mod draw;
mod keys;
mod mouse;

use std::{
    io::{self, IsTerminal},
    mem, panic,
    time::{Duration, Instant},
};

use ratatui::{
    DefaultTerminal, Terminal,
    backend::CrosstermBackend,
    crossterm::{
        cursor::Show,
        event::{
            DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
            Event, KeyEventKind,
        },
        execute,
        style::Print,
        terminal::{
            Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode,
            enable_raw_mode,
        },
    },
};
use rusqlite::Connection;
use theme::Events;

use crate::{
    add_comment, add_sub, add_task,
    author::login_name,
    db::{self, Activity, Entry, Project, State, Task},
    draft,
    input::Input,
    move_task,
    page::Page,
    rename_task, save_comment, save_text,
    style::state_name,
    tree::{Branch, branches, subs_of, tree_order},
};

use draw::{draw, named_state};
use mouse::{Marking, Sheet, line_count};

const REFRESH: Duration = Duration::from_secs(1);
const MOUSE_EVENTS: &str = "\x1b[?1002h\x1b[?1006h";

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Open,
    Closed,
}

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
        question: String,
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
    CloseAs(State, Vec<String>),
}

impl Choice {
    fn label(&self) -> (&str, &str) {
        match self {
            Choice::ShowAll => ("all", "every project"),
            Choice::Show(project) | Choice::AddTo(project) => (&project.key, &project.name),
            Choice::CloseAs(state, _) => (state_name(*state), ""),
        }
    }
}

#[derive(Default)]
struct View {
    author: String,
    mode: Mode,
    pending_g: bool,

    tab: Tab,
    only: Option<Project>,
    find: String,

    tasks: Vec<Task>,
    picked: usize,
    top: usize,
    list_rows: usize,

    page: Option<Page>,
    parent_page: Option<Page>,

    open_count: usize,
    closed_count: usize,
    unread_open: usize,
    unread_closed: usize,

    sheet: Sheet,
    detail: Sheet,
    marking: Marking,

    said: Option<String>,
    notice: Option<String>,
    action_error: Option<String>,
    read_error: Option<String>,
}

enum After {
    Nothing,
    EditPage,
    Comment,
    EditComment,
    Copy(String),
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

    theme::watch_end();
    let mut terminal = ratatui::try_init()?;
    let_go_on_panic();

    let result = take_input().and_then(|()| event_loop(&mut terminal, conn, &mut view));

    let released = let_go();
    let restored = ratatui::try_restore();

    result.and(released).and(restored)
}

fn let_go_on_panic() {
    let hook = panic::take_hook();

    panic::set_hook(Box::new(move |info| {
        _ = let_go();
        hook(info);
    }));
}

fn let_go() -> io::Result<()> {
    execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)
}

fn take_input() -> io::Result<()> {
    execute!(io::stdout(), Clear(ClearType::All), EnableBracketedPaste)?;

    if cfg!(windows) {
        execute!(io::stdout(), EnableMouseCapture)
    } else {
        execute!(io::stdout(), Print(MOUSE_EVENTS))
    }
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    conn: &Connection,
    view: &mut View,
) -> io::Result<()> {
    let mut events = Events::start()?;
    let mut quiet_since = Instant::now();

    while !theme::is_asked_to_end() {
        terminal.draw(|frame| draw(frame, view))?;

        let quiet_left = REFRESH.saturating_sub(quiet_since.elapsed());

        let Some(event) = events.next(view.drag_wait().min(quiet_left))? else {
            view.scroll_drag();

            if quiet_since.elapsed() >= REFRESH {
                events.ask_again()?;
                view.reload(conn);
                quiet_since = Instant::now();
            }

            continue;
        };

        quiet_since = Instant::now();

        match view.on_event(conn, event) {
            After::Nothing => {}
            After::EditPage => edit_page(terminal, &mut events, conn, view)?,
            After::Comment => write_comment(terminal, &mut events, conn, view)?,
            After::EditComment => edit_comment(terminal, &mut events, conn, view)?,
            After::Copy(text) => view.say_copied(text::copy(&text, &line_count(&text))),
            After::Quit => break,
        }
    }

    let_go()?;
    events.settle()
}

fn edit_page(
    terminal: &mut DefaultTerminal,
    events: &mut Events,
    conn: &Connection,
    view: &mut View,
) -> io::Result<()> {
    let Some(task) = view.current().cloned() else {
        return Ok(());
    };

    let text = format!("{}\n\n{}", task.title, task.notes);
    let text = format!("{}\n", text.trim_end());
    let save = |edited: &str| save_text(conn, &task.id, edited);

    edit_draft(terminal, events, conn, view, &task.id, &text, save)?;

    Ok(())
}

fn write_comment(
    terminal: &mut DefaultTerminal,
    events: &mut Events,
    conn: &Connection,
    view: &mut View,
) -> io::Result<()> {
    let Some(task) = view.current().cloned() else {
        return Ok(());
    };

    let name = format!("{}-comment", task.id);
    let author = view.author.clone();
    let save = |text: &str| add_comment(conn, &task.id, &author, text).map(|_| ());

    let is_saved = edit_draft(terminal, events, conn, view, &name, "", save)?;

    if let Some(page) = &mut view.page
        && is_saved
        && page.task.id == task.id
    {
        page.go_bottom();
    }

    Ok(())
}

fn edit_comment(
    terminal: &mut DefaultTerminal,
    events: &mut Events,
    conn: &Connection,
    view: &mut View,
) -> io::Result<()> {
    let Some(page) = &view.page else {
        return Ok(());
    };

    let Some(Activity {
        id,
        entry: Entry::Comment(before),
        ..
    }) = page.picked_activity()
    else {
        return Ok(());
    };

    let (id, before) = (*id, before.clone());
    let name = format!("{}-comment", page.task.id);
    let text = format!("{before}\n");

    let author = view.author.clone();
    let save = |text: &str| save_comment(conn, id, &author, &before, text);

    edit_draft(terminal, events, conn, view, &name, &text, save)?;

    Ok(())
}

fn edit_draft(
    terminal: &mut DefaultTerminal,
    events: &mut Events,
    conn: &Connection,
    view: &mut View,
    name: &str,
    text: &str,
    save: impl FnOnce(&str) -> io::Result<()>,
) -> io::Result<bool> {
    let result = outside(terminal, events, || draft::edit(name, text, save))?;
    let is_saved = result.is_ok();

    view.refresh(conn);
    view.action_error = result.err().map(|err| err.to_string());

    Ok(is_saved)
}

fn outside<T>(
    terminal: &mut DefaultTerminal,
    events: &mut Events,
    run: impl FnOnce() -> T,
) -> io::Result<T> {
    let_go()?;
    events.settle()?;

    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen, Show)?;

    let result = run();

    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    take_input()?;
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

    fn on_event(&mut self, conn: &Connection, event: Event) -> After {
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Press => return self.on_key(conn, key),
            Event::Mouse(mouse) => return self.on_mouse(conn, mouse),
            Event::Paste(text) => self.paste(conn, &text),
            Event::Resize(..) => self.marking = Marking::default(),
            _ => {}
        }

        After::Nothing
    }

    fn current(&self) -> Option<&Task> {
        match &self.page {
            Some(page) => Some(page.picked_sub().unwrap_or(&page.task)),
            None => self.tasks.get(self.picked),
        }
    }

    fn reload(&mut self, conn: &Connection) {
        if !self.marking.is_held {
            self.refresh(conn);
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

    fn unread_count(&self, tab: Tab) -> usize {
        let unread = self.tasks.iter().filter(|task| task.is_unread);

        unread.filter(|task| Tab::of(task.state) == tab).count()
    }

    fn pick(&mut self, index: usize) {
        self.picked = index.min(self.tasks.len().saturating_sub(1));
    }

    fn pick_id(&mut self, id: &str) -> bool {
        let index = self.tasks.iter().position(|task| task.id == id);

        if let Some(index) = index {
            self.picked = index;
        }

        index.is_some()
    }

    fn fail(&mut self, err: impl ToString) {
        self.action_error = Some(err.to_string());
    }

    fn open_page(&mut self, conn: &Connection, task: &Task) {
        match db::activity(conn, task.row_id, &self.author) {
            Ok(activity) => {
                let page = Page::new(task.clone(), activity, &self.author);

                self.parent_page = self.page.replace(page);
                self.refresh(conn);
            }
            Err(err) => self.fail(err),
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
            Err(err) => self.fail(err),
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

    fn open_tab(&mut self, conn: &Connection, tab: Tab) {
        self.tab = tab;
        self.refresh(conn);
    }

    fn search(&mut self, conn: &Connection, find: String) {
        if self.find != find {
            self.find = find;
            self.refresh(conn);
        }
    }

    fn show(&mut self, conn: &Connection, only: Option<Project>) {
        self.only = only;
        self.mode = Mode::List;
        self.refresh(conn);
    }

    fn reorder(&mut self, conn: &Connection, is_down: bool) {
        let Some(task) = self.tasks.get(self.picked) else {
            return;
        };

        if task.state.is_closed() {
            self.fail("closed tasks stay sorted by finish time");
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
            Err(err) => self.fail(err),
        }
    }

    fn toggle_done(&mut self, conn: &Connection) {
        let Some(task) = self.current() else {
            return;
        };

        let is_closed = match self.marking.ids.as_slice() {
            [] | [_] => task.state.is_closed(),
            ids => ids.iter().all(|id| self.is_closed(id)),
        };

        let state = if is_closed {
            State::Progress
        } else {
            State::Done
        };

        self.move_marked(conn, state);
    }

    fn is_closed(&self, id: &str) -> bool {
        let subs = self.page.iter().flat_map(|page| &page.subs);
        let task = self.tasks.iter().chain(subs).find(|task| task.id == id);

        task.is_some_and(|task| task.state.is_closed())
    }

    fn move_marked(&mut self, conn: &Connection, state: State) {
        let ids = mem::take(&mut self.marking.ids);

        self.move_all(conn, &ids, state);
    }

    fn move_all(&mut self, conn: &Connection, ids: &[String], state: State) {
        if ids.len() < 2 {
            return self.move_picked(conn, state);
        }

        let mut errors = Vec::new();

        for id in ids {
            if let Err(err) = move_task(conn, id, state, &self.author) {
                errors.push(err.to_string());
            }
        }

        let name = state_name(state);

        self.said = match ids.len() - errors.len() {
            0 => None,
            1 => Some(format!("1 task is {name}")),
            count => Some(format!("{count} tasks are {name}")),
        };

        self.refresh(conn);

        if !errors.is_empty() {
            self.fail(errors.join("; "));
        }
    }

    fn move_picked(&mut self, conn: &Connection, state: State) {
        let Some(task) = self.current() else {
            return;
        };

        let is_leaving = Tab::of(state) != self.tab;
        let name = named_state(task, state);

        match move_task(conn, &task.id, state, &self.author) {
            Ok(id) => {
                self.notice = is_leaving.then(|| format!("{id} is {name}"));
                self.refresh(conn);
            }
            Err(err) => self.fail(err),
        }
    }
}

fn is_match(task: &Task, find: &str) -> bool {
    let text = format!("{} {} {}", task.id, task.title, task.notes).to_lowercase();

    find.to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

#[cfg(test)]
mod tests {
    use ratatui::{
        backend::TestBackend,
        crossterm::event::{
            KeyCode, KeyEvent, KeyModifiers, MouseEvent,
            MouseEventKind::{ScrollDown, ScrollUp},
        },
    };

    use super::{
        draw::{summary, tab_line},
        *,
    };
    use crate::tests::conn_with;

    pub fn view_of(conn: &Connection) -> View {
        let mut view = View::new("me".to_owned());
        view.load(conn).unwrap();

        view
    }

    pub fn press(view: &mut View, conn: &Connection, keys: &str) {
        for key in keys.chars() {
            let after = view.on_key(conn, KeyCode::Char(key).into());
            assert!(matches!(after, After::Nothing));
        }
    }

    pub fn screen(view: &mut View, width: u16, height: u16) -> Vec<String> {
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

    fn titles(view: &View) -> Vec<&str> {
        let titles = view.tasks.iter().map(|task| task.title.as_str());

        titles.collect()
    }

    #[test]
    fn the_cursor_follows_a_moved_task() {
        let conn = conn_with(&["Login", "A title that is too long"]);
        let mut view = view_of(&conn);

        press(&mut view, &conn, "js");

        let expected = [
            "",
            " In progress 1",
            " ▌ APP-2   A title that is too…",
            "",
            " Backlog 1",
            "   APP-1   Login",
        ];
        assert_eq!(screen(&mut view, 31, 10)[..6], expected);
    }

    #[test]
    fn a_new_task_goes_to_the_picked_project() {
        let conn = conn_with(&["Login"]);
        db::register(&conn, "ARC", "arc", "/arc").unwrap();
        let arc = db::project_at(&conn, "/arc").unwrap().unwrap();
        db::add(&conn, arc.id, None, "Upload", "", "me").unwrap();
        let mut view = view_of(&conn);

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
        let mut view = view_of(&conn);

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
        let mut view = view_of(&conn);

        press(&mut view, &conn, "e");
        view.on_key(&conn, KeyCode::Home.into());
        view.on_key(&conn, KeyCode::Right.into());
        press(&mut view, &conn, "i");
        assert_eq!(screen(&mut view, 60, 12)[11], " edit APP-1: Fix login");

        view.on_key(&conn, KeyCode::Enter.into());
        assert_eq!(view.tasks[0].title, "Fix login");
    }

    #[test]
    fn a_title_can_be_typed_on_any_keyboard() {
        let conn = conn_with(&["a"]);
        let mut view = view_of(&conn);

        let alt_gr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        let keys = [
            KeyEvent::new(KeyCode::Char('h'), KeyModifiers::CONTROL),
            KeyEvent::new(KeyCode::Char('@'), alt_gr),
            KeyEvent::new(KeyCode::Char('b'), alt_gr),
            KeyCode::Enter.into(),
        ];

        press(&mut view, &conn, "abc");

        for key in keys {
            view.on_key(&conn, key);
        }

        assert_eq!(titles(&view), ["a", "b@"]);
    }

    #[test]
    fn closing_asks_how() {
        let conn = conn_with(&["Login", "Upload"]);
        let mut view = view_of(&conn);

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
        let mut view = view_of(&conn);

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
        let mut view = view_of(&conn);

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
    fn only_your_own_comment_opens_for_editing() {
        let conn = conn_with(&["Login"]);
        add_comment(&conn, "APP-1", "me", "mine").unwrap();
        add_comment(&conn, "APP-1", "claude", "theirs").unwrap();
        let mut view = view_of(&conn);
        view.on_key(&conn, KeyCode::Enter.into());
        screen(&mut view, 60, 20);

        press(&mut view, &conn, "a");
        let error = view.action_error.as_deref();
        assert_eq!(error, Some("only comments can be edited with a"));

        press(&mut view, &conn, "Ga");
        let error = view.action_error.as_deref();
        assert_eq!(error, Some("you can only edit your own comments"));

        screen(&mut view, 60, 20);
        press(&mut view, &conn, "k");
        let after = view.on_key(&conn, KeyCode::Char('a').into());
        assert!(matches!(after, After::EditComment));

        save_comment(&conn, 2, "me", "mine", "better").unwrap();
        view.refresh(&conn);
        let rows = screen(&mut view, 60, 20);
        let row = rows.iter().position(|row| row == "▌│ better").unwrap();
        assert_eq!(rows[row - 1], "▌me · just now · edited just now");
    }

    #[test]
    fn unread_marks_wait_until_the_task_is_opened() {
        let conn = conn_with(&["Login", "Upload"]);
        move_task(&conn, "APP-2", State::Done, "claude").unwrap();
        add_comment(&conn, "APP-1", "claude", "look here").unwrap();
        let mut view = view_of(&conn);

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
        let mut view = view_of(&conn);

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
        let mut view = view_of(&conn);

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
    fn the_wheel_moves_but_never_types() {
        let conn = conn_with(&["a", "b", "c"]);
        let mut view = view_of(&conn);
        let wheel = |view: &mut View, kind| {
            let mouse = MouseEvent {
                kind,
                column: 4,
                row: 4,
                modifiers: KeyModifiers::NONE,
            };
            assert!(matches!(view.on_mouse(&conn, mouse), After::Nothing));
        };

        for (kind, picked) in [(ScrollDown, 1), (ScrollDown, 2), (ScrollUp, 1)] {
            wheel(&mut view, kind);
            assert_eq!(view.picked, picked);
        }

        press(&mut view, &conn, "?");
        wheel(&mut view, ScrollDown);
        assert!(matches!(view.mode, Mode::Help { top: 1 }));
        press(&mut view, &conn, "?");

        press(&mut view, &conn, "/b");
        view.fail("kept");
        wheel(&mut view, ScrollDown);
        assert!(matches!(&view.mode, Mode::Search(input) if input.text() == "b"));
        assert!(view.action_error.is_some());
    }

    #[test]
    fn a_narrow_list_gives_the_titles_the_room() {
        let conn = conn_with(&["Login page forgets the session"]);
        add_sub(&conn, "APP-1", "Set the cookie", "", "me").unwrap();
        db::register(&conn, "ARC", "payments-service", "/arc").unwrap();
        let arc = db::project_at(&conn, "/arc").unwrap().unwrap();
        db::add(
            &conn,
            arc.id,
            None,
            "Upload fails for large files",
            "",
            "me",
        )
        .unwrap();
        let mut view = view_of(&conn);

        let expected = [
            " Backlog 2",
            " ▌ APP-1     Login page forgets the…  0/1",
            "   └ APP-2   Set the cookie       backlog",
            "   ARC-1     Upload fails for large files",
        ];
        assert_eq!(screen(&mut view, 41, 10)[1..5], expected);

        let wide = screen(&mut view, 70, 10);
        assert!(wide[4].contains("   payments-service   "), "{wide:#?}");

        let tiny = screen(&mut view, 26, 10);
        assert_eq!(tiny[3], "   └ APP-2   Set the cook…");
    }

    #[test]
    fn the_bottom_line_keeps_help_or_the_message() {
        let conn = conn_with(&["Login", "Upload"]);
        add_sub(&conn, "APP-1", "Form", "", "me").unwrap();
        let mut view = view_of(&conn);
        let bottom = |view: &mut View, width| {
            let mut terminal = Terminal::new(TestBackend::new(width, 12)).unwrap();
            terminal.draw(|frame| draw(frame, view)).unwrap();
            let cells = terminal.backend().buffer().content();

            cells[cells.len() - usize::from(width)..]
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };

        press(&mut view, &conn, " ");
        let expected = "╰ APP-1 is done, 1 sub-issue still open ─╯";
        assert_eq!(bottom(&mut view, 42), expected);
        assert!(bottom(&mut view, 80).starts_with("╰ 2 open · 1 closed · APP-1 is done"));

        view.on_key(&conn, KeyCode::Enter.into());
        assert!(bottom(&mut view, 32).ends_with("… ─ ? help  q quit ╯"));
        assert!(bottom(&mut view, 20).starts_with("╰ APP-"));
    }

    #[test]
    fn a_small_window_shows_what_the_keys_act_on() {
        let conn = conn_with(&["Login", "Upload", "Search"]);
        let mut view = view_of(&conn);

        press(&mut view, &conn, "G");
        assert_eq!(
            screen(&mut view, 40, 1),
            [" ▌ APP-3   Search   app   just now"]
        );

        press(&mut view, &conn, "cjj");
        for height in 3..8 {
            let rows = screen(&mut view, 40, height);
            assert!(
                rows.contains(&" ▌ APP-3   Search   app   just now".to_owned()),
                "{rows:?}"
            );
            assert!(rows.contains(&" ▌ duplicate".to_owned()), "{rows:?}");
        }
    }

    #[test]
    fn half_pages_follow_the_window() {
        let conn = conn_with(&["a"; 30]);
        let mut view = view_of(&conn);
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
        let mut view = view_of(&conn);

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

    #[test]
    fn the_detail_pane_needs_a_tall_window() {
        let conn = conn_with(&["Login"]);
        save_text(&conn, "APP-1", "Login\n\nCheck the token first.").unwrap();
        let mut view = view_of(&conn);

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
        let mut view = view_of(&conn);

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
        let mut view = view_of(&conn);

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
