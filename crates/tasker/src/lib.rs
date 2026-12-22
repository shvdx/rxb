use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use clap::Subcommand;
use rusqlite::Connection;
use unicode_width::UnicodeWidthStr;

mod db;
mod input;
mod migrations;
mod view;

use db::{Project, State, Task};

const GROUPS: [(&str, State); 4] = [
    ("In progress", State::Doing),
    ("Up next", State::Next),
    ("Backlog", State::Backlog),
    ("Done since yesterday", State::Done),
];

const NO_PROJECT: &str = "no project here, run `rxb task init <KEY>` in its top folder";

const TITLE_WIDTH_MAX: usize = 60;

#[derive(Debug, Subcommand)]
pub enum Cmd {
    Init { key: String, name: Option<String> },
    Add { title: String },
    Ls,
    Mv { id: String, state: State },
}

pub fn run(cmd: Option<Cmd>) -> io::Result<()> {
    let conn = db::open(&db_path()?).map_err(io::Error::other)?;

    let Some(cmd) = cmd else {
        return view::run(&conn);
    };

    match cmd {
        Cmd::Init { key, name } => init(&conn, &key, name),
        Cmd::Add { title } => {
            println!("{}", add_task(&conn, &current_project(&conn)?, &title)?);
            Ok(())
        }
        Cmd::Ls => ls(&conn),
        Cmd::Mv { id, state } => {
            println!("{} => {}", move_task(&conn, &id, state)?, state.as_str());
            Ok(())
        }
    }
}

fn init(conn: &Connection, key: &str, name: Option<String>) -> io::Result<()> {
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(io::Error::other("the key can only have letters and digits"));
    }

    let root = current_folder()?;
    let key = key.to_ascii_uppercase();
    let owner = db::key_owner(conn, &key).map_err(io::Error::other)?;

    if let Some(owner) = owner.filter(|owner| *owner != root) {
        return Err(io::Error::other(format!(
            "{key} is already used by {owner}"
        )));
    }

    let name = name.unwrap_or_else(|| folder_name(&root));
    db::register(conn, &key, &name, &root).map_err(io::Error::other)?;

    println!("{key} => {root}");
    Ok(())
}

fn current_folder() -> io::Result<String> {
    let folder = env::current_dir()
        .map_err(|err| io::Error::other(format!("could not read the current folder: {err}")))?;

    folder
        .into_os_string()
        .into_string()
        .map_err(|_| io::Error::other("the folder path is not valid UTF-8"))
}

fn folder_name(root: &str) -> String {
    Path::new(root)
        .file_name()
        .map_or_else(|| root.to_owned(), |name| name.to_string_lossy().into())
}

fn add_task(conn: &Connection, project: &Project, title: &str) -> io::Result<String> {
    let title = checked_title(title)?;
    let num = db::add(conn, project.id, title).map_err(io::Error::other)?;

    Ok(format!("{}-{num}", project.key))
}

fn checked_title(title: &str) -> io::Result<&str> {
    let title = title.trim();

    if title.is_empty() {
        return Err(io::Error::other("the title is empty"));
    }

    Ok(title)
}

fn current_project(conn: &Connection) -> io::Result<Project> {
    let folder = current_folder()?;

    for root in Path::new(&folder).ancestors().filter_map(Path::to_str) {
        if let Some(project) = db::project_at(conn, root).map_err(io::Error::other)? {
            return Ok(project);
        }
    }

    Err(io::Error::other(NO_PROJECT))
}

fn ls(conn: &Connection) -> io::Result<()> {
    let tasks = db::recent_tasks(conn).map_err(io::Error::other)?;

    let text = if tasks.is_empty() {
        "no open or recent tasks, add one with `rxb task add <TITLE>`\n".to_owned()
    } else {
        task_list(&tasks)
    };

    io::stdout().write_all(text.as_bytes())
}

fn task_list(tasks: &[Task]) -> String {
    let mut columns = Columns::of(tasks);
    columns.title = columns.title.min(TITLE_WIDTH_MAX);

    let mut groups = Vec::new();

    for (heading, state) in GROUPS {
        let rows: Vec<String> = tasks
            .iter()
            .filter(|task| task.state == state)
            .map(|task| format!("  {}\n", columns.row(task, &task.title)))
            .collect();

        if !rows.is_empty() {
            groups.push(format!("{heading} {}\n{}", rows.len(), rows.concat()));
        }
    }

    groups.join("\n")
}

struct Columns {
    id: usize,
    title: usize,
    project: usize,
    updated: usize,
}

impl Columns {
    fn of(tasks: &[Task]) -> Columns {
        let widest = |text: fn(&Task) -> &str| {
            let widths = tasks.iter().map(|task| text(task).width());
            widths.max().unwrap_or(0)
        };

        Columns {
            id: widest(|task| &task.id),
            title: widest(|task| &task.title),
            project: widest(|task| &task.project.name),
            updated: widest(|task| &task.updated),
        }
    }

    fn row(&self, task: &Task, title: &str) -> String {
        let id = pad(&task.id, self.id);
        let title = pad(title, self.title);
        let project = pad(&task.project.name, self.project);

        if self.updated == 0 {
            return format!("{id}   {title}   {project}");
        }

        format!("{id}   {title}   {project}   {}", task.updated)
    }

    fn width_beside_title(&self) -> usize {
        let gaps = if self.updated == 0 { 6 } else { 9 };

        self.id + self.project + self.updated + gaps
    }
}

fn pad(text: &str, width: usize) -> String {
    let gap = width.saturating_sub(text.width());

    format!("{text}{}", " ".repeat(gap))
}

fn move_task(conn: &Connection, id: &str, state: State) -> io::Result<String> {
    let (key, num) = parse_id(id)?;
    let found = db::set_state(conn, &key, num, state).map_err(io::Error::other)?;

    found_id(found, &key, num)
}

fn rename_task(conn: &Connection, id: &str, title: &str) -> io::Result<String> {
    let title = checked_title(title)?;
    let (key, num) = parse_id(id)?;
    let found = db::set_title(conn, &key, num, title).map_err(io::Error::other)?;

    found_id(found, &key, num)
}

fn delete_task(conn: &Connection, id: &str) -> io::Result<String> {
    let (key, num) = parse_id(id)?;
    let found = db::delete(conn, &key, num).map_err(io::Error::other)?;

    found_id(found, &key, num)
}

fn parse_id(id: &str) -> io::Result<(String, u32)> {
    let parts = id.split_once('-');
    let parsed = parts.and_then(|(key, num)| Some((key.to_ascii_uppercase(), num.parse().ok()?)));

    parsed.ok_or_else(|| io::Error::other(format!("{id:?} is not a task id, they look like RXB-1")))
}

fn found_id(found: bool, key: &str, num: u32) -> io::Result<String> {
    if !found {
        return Err(io::Error::other(format!("no task {key}-{num}")));
    }

    Ok(format!("{key}-{num}"))
}

fn db_path() -> io::Result<PathBuf> {
    let data = data_dir().ok_or_else(|| io::Error::other("no data directory for tasks.db"))?;

    let dir = data.join("rxb");
    fs::create_dir_all(&dir)
        .map_err(|err| io::Error::other(format!("could not create {}: {err}", dir.display())))?;

    Ok(dir.join("tasks.db"))
}

fn data_dir() -> Option<PathBuf> {
    if let Some(data) = env_dir("XDG_DATA_HOME") {
        return Some(data);
    }

    if cfg!(windows) {
        return env_dir("LOCALAPPDATA");
    }

    Some(env_dir("HOME")?.join(".local/share"))
}

fn env_dir(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, title: &str, state: State) -> Task {
        Task {
            row_id: 0,
            id: id.to_owned(),
            title: title.to_owned(),
            project: Project {
                id: 1,
                key: "APP".to_owned(),
                name: "app".to_owned(),
            },
            state,
            updated: "2026-12-22 10:00".to_owned(),
        }
    }

    #[test]
    fn groups_come_in_order_and_empty_ones_are_left_out() {
        let tasks = [
            task("APP-1", "日本", State::Backlog),
            task("APP-10", "Login", State::Doing),
        ];

        let expected = "In progress 1\n  APP-10   Login   app   2026-12-22 10:00\n\n\
                        Backlog 1\n  APP-1    日本    app   2026-12-22 10:00\n";

        assert_eq!(task_list(&tasks), expected);
    }
}
