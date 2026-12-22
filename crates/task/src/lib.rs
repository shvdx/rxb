use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    env, fs,
    io::{self, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use clap::Subcommand;
use rusqlite::Connection;
use unicode_width::UnicodeWidthStr;

mod db;
mod detail;
mod editor;
mod frame;
mod input;
mod page;
mod view;

use db::{Activity, Entry, Project, State, Task};

const GROUPS: [(&str, State); 7] = [
    ("In review", State::Review),
    ("In progress", State::Progress),
    ("Todo", State::Todo),
    ("Backlog", State::Backlog),
    ("Done", State::Done),
    ("Canceled", State::Canceled),
    ("Duplicate", State::Duplicate),
];

const NO_PROJECT: &str = "no project here, run `rxb task init <KEY>` in its top folder";

const NO_PARENT: &str = "none";

const AUTHOR_LENGTH_MAX: usize = 32;

const AGENT_MARKS: [&str; 2] = ["AI_AGENT", "CLAUDECODE"];

const COMMENT_BYTES_MAX: u64 = 16 * 1024;

const TITLE_WIDTH_MAX: usize = 60;

#[derive(Debug, Subcommand)]
pub enum Cmd {
    Init {
        key: String,
        name: Option<String>,
    },
    Add {
        title: String,
        #[arg(long, allow_hyphen_values = true)]
        notes: Option<String>,
        #[arg(long)]
        under: Option<String>,
        #[arg(long, value_parser = author)]
        by: Option<String>,
    },
    Ls,
    Show {
        id: String,
    },
    Comment {
        id: String,
        text: Option<String>,
        #[arg(long, value_parser = author)]
        by: Option<String>,
    },
    Replies {
        #[arg(long, value_parser = author)]
        by: Option<String>,
    },
    Mv {
        id: String,
        #[arg(required_unless_present = "under")]
        state: Option<State>,
        #[arg(long)]
        under: Option<String>,
        #[arg(long, value_parser = author)]
        by: Option<String>,
    },
}

pub fn run(cmd: Option<Cmd>) -> io::Result<()> {
    let conn = db::open(&db_path()?).map_err(io::Error::other)?;

    let Some(cmd) = cmd else {
        return view::run(&conn);
    };

    match cmd {
        Cmd::Init { key, name } => init(&conn, &key, name),
        Cmd::Add {
            title,
            notes,
            under,
            by,
        } => {
            let author = checked_author(by, &login_name(), is_agent())?;
            let notes = notes.unwrap_or_default();

            let id = match under {
                Some(parent) => add_sub(&conn, &parent, &title, &notes, &author)?,
                None => add_task(&conn, &current_project(&conn)?, &title, &notes, &author)?,
            };

            println!("{id}");
            Ok(())
        }
        Cmd::Ls => ls(&conn),
        Cmd::Show { id } => show(&conn, &id),
        Cmd::Comment { id, text, by } => {
            let author = checked_author(by, &login_name(), is_agent())?;
            let text = text.map_or_else(piped_text, Ok)?;

            println!("commented on {}", add_comment(&conn, &id, &author, &text)?);
            Ok(())
        }
        Cmd::Replies { by } => {
            let author = checked_author(by, &login_name(), is_agent())?;

            io::stdout().write_all(replies(&conn, &author)?.as_bytes())
        }
        Cmd::Mv {
            id,
            state,
            under,
            by,
        } => {
            let me = login_name();
            let author = checked_author(by, &me, is_agent())?;

            if let Some(parent) = under {
                println!("{}", put_under(&conn, &id, &parent, &author, &me)?);
            }

            let Some(state) = state else {
                return Ok(());
            };

            check_mover(&conn, &id, state, &author, &me)?;
            let id = move_task(&conn, &id, state, &author)?;

            println!("{id} => {}", state.as_str());

            if let Some(note) = subs_note(&conn, &id)? {
                println!("{note}");
            }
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

fn add_task(
    conn: &Connection,
    project: &Project,
    title: &str,
    notes: &str,
    author: &str,
) -> io::Result<String> {
    let title = checked_title(title)?;
    let notes = trimmed_notes(notes);
    let num = db::add(conn, project.id, None, title, notes, author).map_err(io::Error::other)?;

    Ok(format!("{}-{num}", project.key))
}

fn add_sub(
    conn: &Connection,
    parent: &str,
    title: &str,
    notes: &str,
    author: &str,
) -> io::Result<String> {
    let title = checked_title(title)?;
    let notes = trimmed_notes(notes);
    let parent = find_task(conn, parent)?;

    if let Some(top) = &parent.parent {
        return Err(io::Error::other(format!(
            "{} is a sub-issue of {top} and can't have its own",
            parent.id
        )));
    }

    let project = &parent.project;
    let num = db::add(conn, project.id, Some(parent.row_id), title, notes, author)
        .map_err(io::Error::other)?;

    Ok(format!("{}-{num}", project.key))
}

fn put_under(
    conn: &Connection,
    id: &str,
    parent: &str,
    author: &str,
    me: &str,
) -> io::Result<String> {
    if author != me {
        return Err(io::Error::other(format!(
            "putting a task under another one is up to {me}"
        )));
    }

    let task = find_task(conn, id)?;

    if parent == NO_PARENT {
        db::set_parent(conn, task.row_id, None).map_err(io::Error::other)?;
        return Ok(format!("{} stands alone", task.id));
    }

    let parent = find_task(conn, parent)?;

    let problem = if parent.id == task.id {
        Some("a task can't be under itself".to_owned())
    } else if parent.project.id != task.project.id {
        Some(format!("{} is in another project", parent.id))
    } else if let Some(top) = &parent.parent {
        Some(format!("{} is a sub-issue of {top}", parent.id))
    } else if task.subs_total > 0 {
        Some(format!("{} has sub-issues of its own", task.id))
    } else {
        None
    };

    if let Some(problem) = problem {
        return Err(io::Error::other(problem));
    }

    db::set_parent(conn, task.row_id, Some(parent.row_id)).map_err(io::Error::other)?;
    Ok(format!("{} is under {}", task.id, parent.id))
}

fn find_task(conn: &Connection, id: &str) -> io::Result<Task> {
    let (key, num) = parse_id(id)?;
    let id = format!("{key}-{num}");
    let tasks = db::all_tasks(conn, &login_name()).map_err(io::Error::other)?;

    tasks
        .into_iter()
        .find(|task| task.id == id)
        .ok_or_else(|| io::Error::other(format!("no task {id}")))
}

fn subs_note(conn: &Connection, id: &str) -> io::Result<Option<String>> {
    let task = find_task(conn, id)?;

    Ok(open_subs_text(&task).filter(|_| task.state.is_closed()))
}

fn open_subs_text(task: &Task) -> Option<String> {
    match task.subs_open() {
        0 => None,
        1 => Some("1 sub-issue still open".to_owned()),
        count => Some(format!("{count} sub-issues still open")),
    }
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
    let tasks = db::open_tasks(conn, &login_name()).map_err(io::Error::other)?;

    let text = if tasks.is_empty() {
        "no open tasks, add one with `rxb task add <TITLE>`\n".to_owned()
    } else {
        task_list(tasks)
    };

    io::stdout().write_all(text.as_bytes())
}

fn task_list(tasks: Vec<Task>) -> String {
    let tasks = tree_order(tasks);
    let branches = branches(&tasks);
    let mut columns = Columns::of(&tasks);
    columns.title = columns.title.min(TITLE_WIDTH_MAX);

    let mut text = String::new();
    let mut heading = None;

    for (task, branch) in tasks.iter().zip(&branches) {
        if *branch == Branch::Root && heading != Some(task.state) {
            let gap = if heading.is_some() { "\n" } else { "" };
            let count = root_count(&tasks, &branches, task.state);

            text.push_str(&format!("{gap}{} {count}\n", group_name(task.state)));
            heading = Some(task.state);
        }

        let row = columns.cells(task, *branch, &task.title).concat();
        let dates = columns.dates(&task.created, &ago(task.updated));
        text.push_str(&format!("  {row}{dates}\n"));
    }

    text
}

fn group_of(state: State) -> usize {
    let index = GROUPS.iter().position(|(_, group)| *group == state);

    index.expect("every state has a group")
}

fn group_name(state: State) -> &'static str {
    GROUPS[group_of(state)].0
}

fn root_count(tasks: &[Task], branches: &[Branch], state: State) -> usize {
    let rows = tasks.iter().zip(branches);

    rows.filter(|(task, branch)| **branch == Branch::Root && task.state == state)
        .count()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Branch {
    Root,
    Middle,
    Last,
}

impl Branch {
    fn mark(self) -> &'static str {
        match self {
            Branch::Root => "",
            Branch::Middle => "├ ",
            Branch::Last => "└ ",
        }
    }
}

fn tree_order(mut tasks: Vec<Task>) -> Vec<Task> {
    tasks.sort_by_key(|task| group_of(task.state));

    let ids: HashSet<String> = tasks.iter().map(|task| task.id.clone()).collect();
    let is_in = |ids: &HashSet<String>, task: &Task| {
        let parent = task.parent.as_ref();
        parent.is_some_and(|parent| ids.contains(parent))
    };
    let tops = tasks.iter().filter(|task| !is_in(&ids, task));
    let tops: HashSet<String> = tops.map(|task| task.id.clone()).collect();

    let (subs, roots): (Vec<Task>, Vec<Task>) =
        tasks.into_iter().partition(|task| is_in(&tops, task));
    let mut subs_of: HashMap<String, Vec<Task>> = HashMap::new();

    for sub in subs {
        let parent = sub.parent.clone().unwrap_or_default();
        subs_of.entry(parent).or_default().push(sub);
    }

    let mut ordered = Vec::new();

    for root in roots {
        let subs = subs_of.remove(&root.id).unwrap_or_default();

        ordered.push(root);
        ordered.extend(subs);
    }

    ordered
}

fn branches(tasks: &[Task]) -> Vec<Branch> {
    let mut branches = Vec::new();
    let mut root = None;

    for (index, task) in tasks.iter().enumerate() {
        let is_under = |task: &Task| root.is_some() && task.parent.as_deref() == root;

        branches.push(if !is_under(task) {
            root = Some(task.id.as_str());
            Branch::Root
        } else if tasks.get(index + 1).is_some_and(is_under) {
            Branch::Middle
        } else {
            Branch::Last
        });
    }

    branches
}

fn title_note(task: &Task, branch: Branch) -> String {
    match &task.parent {
        _ if task.subs_total > 0 => format!("  {}/{}", task.subs_closed, task.subs_total),
        Some(parent) if branch == Branch::Root => format!("  ‹ {parent}"),
        _ => String::new(),
    }
}

fn last_cell(task: &Task, branch: Branch) -> &str {
    match branch {
        Branch::Root => &task.project.name,
        Branch::Middle | Branch::Last => detail::state_name(task.state),
    }
}

struct Columns {
    id: usize,
    title: usize,
    project: usize,
    created: usize,
    updated: usize,
}

impl Columns {
    fn of(tasks: &[Task]) -> Columns {
        let branches = branches(tasks);
        let widest = |text: fn(&Task, Branch) -> String| {
            let rows = tasks.iter().zip(&branches);
            let widths = rows.map(|(task, branch)| text(task, *branch).width());
            widths.max().unwrap_or(0)
        };

        Columns {
            id: widest(|task, branch| format!("{}{}", branch.mark(), task.id)),
            title: widest(|task, branch| format!("{}{}", task.title, title_note(task, branch))),
            project: widest(|task, branch| last_cell(task, branch).to_owned()),
            created: widest(|task, _| task.created.clone()),
            updated: widest(|task, _| ago(task.updated)),
        }
    }

    fn cells(&self, task: &Task, branch: Branch, title: &str) -> [String; 3] {
        let id = pad(&format!("{}{}", branch.mark(), task.id), self.id);
        let note = pad(
            &title_note(task, branch),
            self.title.saturating_sub(title.width()),
        );
        let last = pad(last_cell(task, branch), self.project);

        [format!("{id}   {title}"), note, format!("   {last}")]
    }

    fn dates(&self, created: &str, updated: &str) -> String {
        let mut dates = String::new();

        for (text, width) in [(created, self.created), (updated, self.updated)] {
            if width > 0 {
                dates.push_str("   ");
                dates.push_str(&pad(text, width));
            }
        }

        dates.trim_end().to_owned()
    }

    fn width_beside_title(&self) -> usize {
        let dates = [self.created, self.updated].into_iter();
        let dates: usize = dates
            .filter(|width| *width > 0)
            .map(|width| width + 3)
            .sum();

        self.id + self.project + 6 + dates
    }
}

fn ago(updated: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |time| time.as_secs().cast_signed());

    age_text(now.saturating_sub(updated))
}

fn age_text(seconds: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;

    match seconds {
        ..MINUTE => "just now".to_owned(),
        MINUTE..HOUR => format!("{}m ago", seconds / MINUTE),
        HOUR..DAY => format!("{}h ago", seconds / HOUR),
        _ if seconds < 30 * DAY => format!("{}d ago", seconds / DAY),
        _ if seconds < 365 * DAY => format!("{}mo ago", seconds / (30 * DAY)),
        _ => format!("{}y ago", seconds / (365 * DAY)),
    }
}

fn pad(text: &str, width: usize) -> String {
    let gap = width.saturating_sub(text.width());

    format!("{text}{}", " ".repeat(gap))
}

fn author(name: &str) -> Result<String, String> {
    let name = name.trim();
    let length = name.chars().count();

    if name.is_empty() {
        return Err("the name is empty".to_owned());
    }

    if name.contains(char::is_control) {
        return Err("the name can't have line breaks or control characters".to_owned());
    }

    if length > AUTHOR_LENGTH_MAX {
        return Err(format!(
            "at most {AUTHOR_LENGTH_MAX} characters, this has {length}"
        ));
    }

    Ok(name.to_owned())
}

fn is_agent() -> bool {
    AGENT_MARKS
        .iter()
        .any(|name| env::var_os(name).is_some_and(|mark| !mark.is_empty()))
}

fn checked_author(by: Option<String>, me: &str, is_agent: bool) -> io::Result<String> {
    match by {
        None if is_agent => Err(io::Error::other(
            "an agent has to say who it is, with --by <NAME>",
        )),
        Some(name) if is_agent && name == me => Err(io::Error::other(format!(
            "{me} is the user, an agent needs its own name in --by"
        ))),
        Some(name) => Ok(name),
        None => Ok(me.to_owned()),
    }
}

fn login_name() -> String {
    let names = ["USER", "USERNAME"].into_iter();
    let found = names
        .filter_map(|name| env::var(name).ok())
        .find_map(|name| {
            let short: String = name.chars().take(AUTHOR_LENGTH_MAX).collect();
            author(&short).ok()
        });

    found.unwrap_or_else(|| "me".to_owned())
}

fn show(conn: &Connection, id: &str) -> io::Result<()> {
    let task = find_task(conn, id)?;
    let tasks = db::all_tasks(conn, &login_name()).map_err(io::Error::other)?;
    let activity = db::activity(conn, task.row_id, &login_name()).map_err(io::Error::other)?;

    let text = task_text(&task, &subs_of(&tasks, &task.id), &activity);
    io::stdout().write_all(text.as_bytes())
}

fn subs_of(tasks: &[Task], id: &str) -> Vec<Task> {
    let subs = tasks
        .iter()
        .filter(|task| task.parent.as_deref() == Some(id));
    let mut subs: Vec<Task> = subs.cloned().collect();

    subs.sort_by_key(|task| group_of(task.state));
    subs
}

fn subs_heading(task: &Task) -> String {
    format!("Sub-issues {}/{}", task.subs_closed, task.subs_total)
}

fn sub_cells(subs: &[Task]) -> Vec<[String; 2]> {
    let states = subs.iter().map(|sub| detail::state_name(sub.state));
    let state_width = states.map(UnicodeWidthStr::width).max().unwrap_or(0);
    let id_width = subs.iter().map(|sub| sub.id.width()).max().unwrap_or(0);

    let cells = subs.iter().map(|sub| {
        let state = detail::state_name(sub.state);
        [pad(&sub.id, id_width), pad(state, state_width)]
    });

    cells.collect()
}

fn task_text(task: &Task, subs: &[Task], activity: &[Activity]) -> String {
    let mut text = format!("{}\n{}\n", task.title, detail::about(task));

    if !task.notes.is_empty() {
        text.push_str(&format!("\n{}\n", printable(&task.notes)));
    }

    if !subs.is_empty() {
        text.push_str(&format!("\n{}\n", subs_heading(task)));
    }

    for (sub, [id, state]) in subs.iter().zip(sub_cells(subs)) {
        text.push_str(&format!("  {id}   {state}   {}\n", sub.title));
    }

    for entry in activity {
        text.push('\n');
        text.push_str(&activity_text(entry));
    }

    text
}

fn activity_text(activity: &Activity) -> String {
    let author = &activity.author;
    let age = ago(activity.at);

    match &activity.entry {
        Entry::Added => format!("{author} added it · {age}\n"),
        Entry::State(state) => {
            let state = detail::state_name(*state);
            format!("{author} moved it to {state} · {age}\n")
        }
        Entry::Comment(comment) => {
            let comment = printable(comment).replace('\n', "\n  ");
            format!("{author} · {age}\n  {comment}\n")
        }
    }
}

fn replies(conn: &Connection, me: &str) -> io::Result<String> {
    let mut has_written = false;
    let mut found = Vec::new();

    for task in db::all_tasks(conn, me).map_err(io::Error::other)? {
        let activity = db::activity(conn, task.row_id, me).map_err(io::Error::other)?;

        let Some(last) = activity.iter().rposition(|entry| entry.author == me) else {
            continue;
        };
        has_written = true;

        let is_open = !task.state.is_closed();
        let new = activity[last + 1..].iter();
        let new: Vec<&Activity> = new.filter(|entry| is_open || entry.is_comment()).collect();

        if let Some(newest) = new.last() {
            let state = detail::state_name(task.state);
            let entries: String = new.iter().map(|entry| activity_text(entry)).collect();

            found.push((
                newest.id,
                format!("{} · {state} · {}\n\n{entries}", task.id, task.title),
            ));
        }
    }

    if !has_written {
        return Ok(format!("{me} has not written on any task yet\n"));
    }

    if found.is_empty() {
        return Ok(format!("no replies to {me}\n"));
    }

    found.sort_by_key(|(newest, _)| Reverse(*newest));
    let texts: Vec<String> = found.into_iter().map(|(_, text)| text).collect();

    Ok(texts.join("\n"))
}

fn printable(text: &str) -> String {
    text.replace(
        |letter: char| letter.is_control() && !matches!(letter, '\n' | '\t'),
        " ",
    )
}

fn piped_text() -> io::Result<String> {
    let input = io::stdin();

    if input.is_terminal() {
        return Err(io::Error::other("give the comment as text, or pipe it in"));
    }

    let mut text = String::new();
    input
        .take(COMMENT_BYTES_MAX + 1)
        .read_to_string(&mut text)?;

    Ok(text)
}

fn add_comment(conn: &Connection, id: &str, author: &str, text: &str) -> io::Result<String> {
    let text = text.trim();

    if text.is_empty() {
        return Err(io::Error::other("the comment is empty"));
    }

    if text.len() as u64 > COMMENT_BYTES_MAX {
        let limit = COMMENT_BYTES_MAX / 1024;
        return Err(io::Error::other(format!(
            "a comment can be at most {limit} KB"
        )));
    }

    let (key, num) = parse_id(id)?;
    let found = db::add_comment(conn, &key, num, author, text).map_err(io::Error::other)?;

    found_id(found, &key, num)
}

fn check_mover(
    conn: &Connection,
    id: &str,
    state: State,
    author: &str,
    me: &str,
) -> io::Result<()> {
    if author == me {
        return Ok(());
    }

    let (key, num) = parse_id(id)?;
    let current = db::state_of(conn, &key, num).map_err(io::Error::other)?;

    if current.is_none_or(|(_, current)| others_may_move(current, state)) {
        return Ok(());
    }

    Err(io::Error::other(format!(
        "{author} can only move a task to review, or from backlog to todo, the rest is up to {me}"
    )))
}

fn others_may_move(current: State, target: State) -> bool {
    match target {
        State::Review => true,
        State::Todo => matches!(current, State::Backlog | State::Todo),
        _ => false,
    }
}

fn move_task(conn: &Connection, id: &str, state: State, author: &str) -> io::Result<String> {
    let (key, num) = parse_id(id)?;
    let found = db::set_state(conn, &key, num, state, author).map_err(io::Error::other)?;

    found_id(found, &key, num)
}

fn rename_task(conn: &Connection, id: &str, title: &str) -> io::Result<String> {
    let title = checked_title(title)?;
    let (key, num) = parse_id(id)?;
    let found = db::set_title(conn, &key, num, title).map_err(io::Error::other)?;

    found_id(found, &key, num)
}

fn save_text(conn: &Connection, id: &str, text: &str) -> io::Result<()> {
    let (title, notes) = split_text(text);
    let title = checked_title(title)?;
    let (key, num) = parse_id(id)?;
    let found = db::set_text(conn, &key, num, title, notes).map_err(io::Error::other)?;

    found_id(found, &key, num)?;
    Ok(())
}

fn split_text(text: &str) -> (&str, &str) {
    let (title, notes) = text.split_once('\n').unwrap_or((text, ""));

    (title, trimmed_notes(notes))
}

fn trimmed_notes(mut notes: &str) -> &str {
    while let Some((line, rest)) = notes.split_once('\n')
        && line.trim().is_empty()
    {
        notes = rest;
    }

    notes.trim_end()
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
    use clap::ValueEnum;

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
            created: "2026-12-20".to_owned(),
            updated: i64::MAX,
            notes: String::new(),
            is_unread: false,
            parent: None,
            subs_closed: 0,
            subs_total: 0,
        }
    }

    #[test]
    fn groups_come_in_order_and_empty_ones_are_left_out() {
        let tasks = [
            task("APP-1", "日本", State::Backlog),
            task("APP-10", "Login", State::Progress),
        ];

        let expected = "In progress 1\n  APP-10   Login   app   2026-12-20   just now\n\n\
                        Backlog 1\n  APP-1    日本    app   2026-12-20   just now\n";

        assert_eq!(task_list(tasks.into()), expected);
    }

    #[test]
    fn sub_issues_follow_their_task() {
        let conn = db::open(":memory:".as_ref()).unwrap();
        db::register(&conn, "APP", "app", "/app").unwrap();
        let project = db::project_at(&conn, "/app").unwrap().unwrap();
        for title in ["Login", "Upload"] {
            add_task(&conn, &project, title, "", "me").unwrap();
        }
        for title in ["Form", "Token", "Logout"] {
            add_sub(&conn, "app-1", title, "", "me").unwrap();
        }
        move_task(&conn, "APP-4", State::Progress, "me").unwrap();
        move_task(&conn, "APP-5", State::Done, "me").unwrap();

        let tasks = tree_order(db::open_tasks(&conn, "me").unwrap());
        let rows = tasks.iter().zip(branches(&tasks)).map(|(task, branch)| {
            let note = title_note(task, branch);
            format!("{}{}{note}", branch.mark(), task.id)
        });
        let expected = ["APP-1  1/3", "├ APP-4", "└ APP-3", "APP-2"];
        assert_eq!(rows.collect::<Vec<_>>(), expected);

        let err = add_sub(&conn, "APP-3", "deeper", "", "me").unwrap_err();
        assert!(err.to_string().contains("sub-issue of APP-1"));
        assert!(add_sub(&conn, "APP-9", "no parent", "", "me").is_err());

        assert_eq!(subs_note(&conn, "APP-1").unwrap(), None);
        move_task(&conn, "APP-1", State::Done, "me").unwrap();
        let note = subs_note(&conn, "APP-1").unwrap();
        assert_eq!(note.as_deref(), Some("2 sub-issues still open"));

        let text = task_list(db::open_tasks(&conn, "me").unwrap());
        assert!(text.contains("APP-4   Token  ‹ APP-1"));
    }

    #[test]
    fn a_task_can_be_put_under_another_and_taken_out() {
        let conn = db::open(":memory:".as_ref()).unwrap();
        for (key, root) in [("APP", "/app"), ("ARC", "/arc")] {
            db::register(&conn, key, key, root).unwrap();
            let project = db::project_at(&conn, root).unwrap().unwrap();
            for title in ["a", "b", "c"] {
                add_task(&conn, &project, title, "", "me").unwrap();
            }
        }
        let put = |id, parent| put_under(&conn, id, parent, "me", "me");
        let parent = |id| find_task(&conn, id).unwrap().parent;

        assert!(put_under(&conn, "APP-2", "APP-1", "claude", "me").is_err());
        assert_eq!(put("app-2", "app-1").unwrap(), "APP-2 is under APP-1");
        assert_eq!(parent("APP-2").as_deref(), Some("APP-1"));

        for (id, target) in [
            ("APP-1", "APP-1"),
            ("APP-3", "ARC-1"),
            ("APP-3", "APP-2"),
            ("APP-1", "APP-3"),
            ("APP-3", "APP-9"),
        ] {
            assert!(put(id, target).is_err(), "{id} under {target}");
            assert_eq!(parent(id), None);
        }

        assert_eq!(put("APP-2", "none").unwrap(), "APP-2 stands alone");
        assert_eq!(parent("APP-2"), None);
        assert!(put("APP-1", "APP-3").is_ok());
    }

    #[test]
    fn a_task_two_levels_down_is_still_shown() {
        let below = |id: &str, parent: &str| Task {
            parent: Some(parent.to_owned()),
            ..task(id, id, State::Todo)
        };
        let tasks = vec![
            below("APP-3", "APP-2"),
            below("APP-2", "APP-1"),
            task("APP-1", "Top", State::Todo),
        ];

        let tasks = tree_order(tasks);
        let ids: Vec<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
        assert_eq!(ids, ["APP-3", "APP-1", "APP-2"]);
        assert!(branches(&tasks) == [Branch::Root, Branch::Root, Branch::Last]);
    }

    #[test]
    fn the_first_line_is_the_title() {
        assert_eq!(split_text("Title\n\n\n  a\n\nb\n\n"), ("Title", "  a\n\nb"));
        assert_eq!(split_text("Title\nnotes"), ("Title", "notes"));
        assert_eq!(split_text("Title"), ("Title", ""));
        assert_eq!(split_text("\nnotes"), ("", "notes"));
    }

    #[test]
    fn show_prints_notes_and_activity() {
        let mut task = task("APP-1", "Login", State::Progress);
        task.notes = "one\n\ntwo\u{1b}[31m".to_owned();
        let activity = [
            Entry::Added,
            Entry::State(State::Progress),
            Entry::Comment("a\nb".to_owned()),
        ]
        .map(|entry| Activity {
            id: 1,
            author: "me".to_owned(),
            at: i64::MAX,
            is_unread: false,
            entry,
        });

        let expected = "Login\n\
                        APP-1 · in progress · app · created 2026-12-20 · updated just now\n\
                        \none\n\ntwo [31m\n\
                        \nme added it · just now\n\
                        \nme moved it to in progress · just now\n\
                        \nme · just now\n  a\n  b\n";
        assert_eq!(task_text(&task, &[], &activity), expected);
    }

    #[test]
    fn replies_are_what_others_did_after_your_last_entry() {
        let conn = db::open(":memory:".as_ref()).unwrap();
        db::register(&conn, "APP", "app", "/app").unwrap();
        let project = db::project_at(&conn, "/app").unwrap().unwrap();
        for title in ["Login", "Upload", "Search"] {
            db::add(&conn, project.id, None, title, "", "me").unwrap();
        }
        assert_eq!(
            replies(&conn, "claude").unwrap(),
            "claude has not written on any task yet\n"
        );

        add_comment(&conn, "APP-1", "me", "before").unwrap();
        for id in ["APP-1", "APP-2"] {
            add_comment(&conn, id, "claude", "finished").unwrap();
        }
        assert_eq!(replies(&conn, "claude").unwrap(), "no replies to claude\n");

        add_comment(&conn, "APP-3", "me", "not for claude").unwrap();
        move_task(&conn, "APP-1", State::Done, "me").unwrap();
        assert_eq!(replies(&conn, "claude").unwrap(), "no replies to claude\n");

        add_comment(&conn, "APP-1", "me", "one\ntwo").unwrap();
        move_task(&conn, "APP-2", State::Todo, "me").unwrap();
        let expected = "APP-2 · todo · Upload\n\nme moved it to todo · just now\n\
                        \nAPP-1 · done · Login\n\nme · just now\n  one\n  two\n";
        assert_eq!(replies(&conn, "claude").unwrap(), expected);

        add_comment(&conn, "APP-2", "claude", "on it").unwrap();
        let expected = "APP-1 · done · Login\n\nme · just now\n  one\n  two\n";
        assert_eq!(replies(&conn, "claude").unwrap(), expected);
    }

    #[test]
    fn agents_need_a_name_of_their_own() {
        let author =
            |by: Option<&str>, is_agent| checked_author(by.map(str::to_owned), "me", is_agent).ok();

        assert_eq!(author(None, false).as_deref(), Some("me"));
        assert_eq!(author(Some("me"), false).as_deref(), Some("me"));
        assert_eq!(author(Some("claude"), false).as_deref(), Some("claude"));

        assert_eq!(author(None, true), None);
        assert_eq!(author(Some("me"), true), None);
        assert_eq!(author(Some("claude"), true).as_deref(), Some("claude"));
    }

    #[test]
    fn others_can_only_queue_a_task_or_hand_it_over() {
        let conn = db::open(":memory:".as_ref()).unwrap();
        db::register(&conn, "APP", "app", "/app").unwrap();
        let project = db::project_at(&conn, "/app").unwrap().unwrap();
        db::add(&conn, project.id, None, "a", "", "me").unwrap();

        for current in State::value_variants() {
            move_task(&conn, "APP-1", *current, "me").unwrap();

            for target in State::value_variants() {
                let is_allowed =
                    |author| check_mover(&conn, "APP-1", *target, author, "me").is_ok();
                let expected = match target {
                    State::Review => true,
                    State::Todo => [State::Backlog, State::Todo].contains(current),
                    _ => false,
                };

                assert!(is_allowed("me"));
                assert_eq!(is_allowed("claude"), expected);
            }
        }
    }

    #[test]
    fn names_have_a_limit_in_characters() {
        assert_eq!(
            author(" claude (rxb-tm) ").as_deref(),
            Ok("claude (rxb-tm)")
        );
        assert!(author(&"é".repeat(32)).is_ok());
        assert_eq!(
            author(&"é".repeat(33)).unwrap_err(),
            "at most 32 characters, this has 33"
        );
        assert!(author("  ").is_err());
        assert!(author("a\nb").is_err());
    }

    #[test]
    fn ages_use_the_largest_whole_unit() {
        let ages = [-5, 59, 60, 3599, 7200, 86_400, 2_592_000, 31_536_000].map(age_text);

        assert_eq!(
            ages,
            [
                "just now", "just now", "1m ago", "59m ago", "2h ago", "1d ago", "1mo ago",
                "1y ago"
            ]
        );
    }
}
