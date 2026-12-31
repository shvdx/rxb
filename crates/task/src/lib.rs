mod author;
mod db;
mod detail;
mod draft;
mod drawn;
mod folder;
mod frame;
mod input;
mod page;
mod row;
mod style;
mod text;
mod tree;
mod view;

use std::{
    cmp::Reverse,
    env,
    io::{self, ErrorKind, IsTerminal, Read, Write},
    path::Path,
};

use clap::Subcommand;
use rusqlite::Connection;

use author::{author_from, login_name, may_move, valid_name};
use db::{Activity, Entry, Project, State, Task};
use folder::db_path;
use style::state_name;
use text::{ago, printable};
use tree::{sub_cells, subs_heading, subs_of, task_list};

const NO_PROJECT: &str = "no project here, run `rxb task init <KEY>` in its top folder";
const NO_PARENT: &str = "none";
const COMMENT_BYTES_MAX: u64 = 16 * 1024;

const TASK: &str = "A task's id, like APP-1";
const BY: &str = "Who does it, you if left out; agents have to say who they are";

#[derive(Debug, Subcommand)]
pub enum Cmd {
    #[command(about = "Make this folder a project, or change its key and name")]
    Init {
        #[arg(help = "Letters and digits, APP gives ids like APP-1")]
        key: String,
        #[arg(help = "The folder's name if left out")]
        name: Option<String>,
    },
    #[command(about = "Add a task to the backlog of the project you're in")]
    Add {
        title: String,
        #[arg(
            long,
            value_name = "TEXT",
            allow_hyphen_values = true,
            help = "What the task is about"
        )]
        notes: Option<String>,
        #[arg(
            long,
            value_name = "ID",
            help = "Add it as a sub-issue of this task, from any folder"
        )]
        under: Option<String>,
        #[arg(long, value_name = "NAME", value_parser = valid_name, help = BY)]
        by: Option<String>,
    },
    #[command(about = "List the open tasks of every project")]
    Ls,
    #[command(about = "Print a task with its notes, sub-issues and activity")]
    Show {
        #[arg(help = TASK)]
        id: String,
    },
    #[command(about = "Comment on a task")]
    Comment {
        #[arg(help = TASK)]
        id: String,
        #[arg(help = "Reads what you pipe in if left out, at most 16 KB")]
        text: Option<String>,
        #[arg(long, value_name = "NAME", value_parser = valid_name, help = BY)]
        by: Option<String>,
    },
    #[command(about = "Show what others wrote, edited or moved since your last entry")]
    Replies {
        #[arg(
            long,
            value_name = "NAME",
            value_parser = valid_name,
            help = "Whose replies, yours if left out; agents have to say who they are"
        )]
        by: Option<String>,
    },
    #[command(about = "Move a task to another state, or under another task")]
    Mv {
        #[arg(help = TASK)]
        id: String,
        #[arg(
            required_unless_present = "under",
            help = "The last three close the task"
        )]
        state: Option<State>,
        #[arg(
            long,
            value_name = "ID",
            help = "Make it a sub-issue of this task, none takes it out"
        )]
        under: Option<String>,
        #[arg(long, value_name = "NAME", value_parser = valid_name, help = BY)]
        by: Option<String>,
    },
}

pub fn run(cmd: Option<Cmd>) -> io::Result<()> {
    let conn = db::open(&db_path()?)?;

    let Some(cmd) = cmd else {
        return view::run(&conn);
    };

    match cmd {
        Cmd::Init { key, name } => init(&conn, &key, name)?,
        Cmd::Add {
            title,
            notes,
            under,
            by,
        } => {
            let author = author_from(by)?;
            let notes = notes.unwrap_or_default();

            let id = match under {
                Some(parent) => add_sub(&conn, &parent, &title, &notes, &author)?,
                None => add_task(&conn, &current_project(&conn)?, &title, &notes, &author)?,
            };

            print_line(&id)?;
        }
        Cmd::Ls => ls(&conn)?,
        Cmd::Show { id } => show(&conn, &id)?,
        Cmd::Comment { id, text, by } => {
            let author = author_from(by)?;
            let text = text.map_or_else(piped_text, Ok)?;
            let id = add_comment(&conn, &id, &author, &text)?;

            print_line(&format!("commented on {id}"))?;
        }
        Cmd::Replies { by } => {
            print(&replies(&conn, &author_from(by)?)?)?;
        }
        Cmd::Mv {
            id,
            state,
            under,
            by,
        } => {
            let author = author_from(by)?;

            if let Some(parent) = under {
                print_line(&put_under(&conn, &id, &parent, &author)?)?;
            }

            if let Some(state) = state {
                print_line(&moved_text(&conn, &id, state, &author, &login_name())?)?;
            }
        }
    }

    Ok(())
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

    print_line(&format!("{key} => {root}"))
}

fn print_line(line: &str) -> io::Result<()> {
    print(&format!("{line}\n"))
}

fn print(text: &str) -> io::Result<()> {
    let mut out = io::stdout();
    let printed = out.write_all(text.as_bytes()).and_then(|()| out.flush());

    match printed {
        Err(err) if err.kind() == ErrorKind::BrokenPipe => Ok(()),
        printed => printed,
    }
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

fn current_project(conn: &Connection) -> io::Result<Project> {
    let folder = current_folder()?;

    for root in Path::new(&folder).ancestors().filter_map(Path::to_str) {
        if let Some(project) = db::project_at(conn, root).map_err(io::Error::other)? {
            return Ok(project);
        }
    }

    Err(io::Error::other(NO_PROJECT))
}

fn checked_title(title: &str) -> io::Result<&str> {
    let title = title.trim();

    if title.is_empty() {
        return Err(io::Error::other("the title is empty"));
    }

    Ok(title)
}

fn trimmed_notes(mut notes: &str) -> &str {
    while let Some((line, rest)) = notes.split_once('\n')
        && line.trim().is_empty()
    {
        notes = rest;
    }

    notes.trim_end()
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

fn find_task(conn: &Connection, id: &str) -> io::Result<Task> {
    let id = checked_id(id)?;
    let tasks = db::all_tasks(conn, &login_name()).map_err(io::Error::other)?;

    tasks
        .into_iter()
        .find(|task| task.id == id)
        .ok_or_else(|| io::Error::other(format!("no task {id}")))
}

fn checked_id(id: &str) -> io::Result<String> {
    let parts = id.split_once('-');
    let parsed = parts.and_then(|(key, num)| Some((key.to_ascii_uppercase(), num.parse().ok()?)));

    let Some((key, num)): Option<(String, u32)> = parsed else {
        return Err(io::Error::other(format!(
            "{id:?} is not a task id, they look like RXB-1"
        )));
    };

    Ok(format!("{key}-{num}"))
}

fn ls(conn: &Connection) -> io::Result<()> {
    let tasks = db::open_tasks(conn, &login_name()).map_err(io::Error::other)?;

    let text = if tasks.is_empty() {
        "no open tasks, add one with `rxb task add <TITLE>`\n".to_owned()
    } else {
        task_list(tasks)
    };

    print(&text)
}

fn show(conn: &Connection, id: &str) -> io::Result<()> {
    let task = find_task(conn, id)?;
    let tasks = db::all_tasks(conn, &login_name()).map_err(io::Error::other)?;
    let activity = db::activity(conn, task.row_id, &login_name()).map_err(io::Error::other)?;

    print(&task_text(&task, &subs_of(&tasks, &task.id), &activity))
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
    let age = age_of(activity);

    match &activity.entry {
        Entry::Added => format!("{author} added it · {age}\n"),
        Entry::State(state) => {
            let state = state_name(*state);
            format!("{author} moved it to {state} · {age}\n")
        }
        Entry::Comment(comment) => {
            let comment = printable(comment).replace('\n', "\n  ");
            format!("{author} · {age}\n  {comment}\n")
        }
    }
}

fn age_of(activity: &Activity) -> String {
    let age = ago(activity.at);

    match activity.edited_at {
        Some(edited_at) => format!("{age} · edited {}", ago(edited_at)),
        None => age,
    }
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
    let text = checked_comment(text)?;
    let task = find_task(conn, id)?;
    db::add_comment(conn, task.row_id, author, text).map_err(io::Error::other)?;

    Ok(task.id)
}

fn checked_comment(text: &str) -> io::Result<&str> {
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

    Ok(text)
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
        let is_new = |(index, entry): &(usize, &Activity)| {
            let is_edited = entry.edited_at >= Some(activity[last].at);

            *index > last || (is_edited && entry.author != me)
        };

        let new = activity.iter().enumerate().filter(is_new);
        let new = new.map(|(_, entry)| entry);
        let new: Vec<&Activity> = new.filter(|entry| is_open || entry.is_comment()).collect();

        if let Some(newest) = new.last() {
            let state = state_name(task.state);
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

fn put_under(conn: &Connection, id: &str, parent: &str, author: &str) -> io::Result<String> {
    let me = login_name();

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

fn moved_text(
    conn: &Connection,
    id: &str,
    state: State,
    author: &str,
    me: &str,
) -> io::Result<String> {
    let task = find_task(conn, id)?;
    let is_allowed = |current| author == me || may_move(current, state);

    if !db::set_state(conn, task.row_id, state, author, is_allowed).map_err(io::Error::other)? {
        return Err(io::Error::other(format!(
            "{author} can only move a task to review, or from backlog to todo, \
             the rest is up to {me}"
        )));
    }

    let note = open_subs_note(&task, state).map_or(String::new(), |note| format!("\n{note}"));

    Ok(format!("{} => {}{note}", task.id, state.as_str()))
}

fn open_subs_note(task: &Task, state: State) -> Option<String> {
    let count = task.subs_total - task.subs_closed;

    if !state.is_closed() || count == 0 {
        return None;
    }

    let noun = if count == 1 {
        "sub-issue"
    } else {
        "sub-issues"
    };

    Some(format!("{count} {noun} still open"))
}

fn move_task(conn: &Connection, id: &str, state: State, author: &str) -> io::Result<String> {
    let task = find_task(conn, id)?;
    db::set_state(conn, task.row_id, state, author, |_| true).map_err(io::Error::other)?;

    Ok(task.id)
}

fn rename_task(conn: &Connection, id: &str, title: &str) -> io::Result<String> {
    let title = checked_title(title)?;
    let task = find_task(conn, id)?;
    db::set_title(conn, task.row_id, title).map_err(io::Error::other)?;

    Ok(task.id)
}

fn save_text(conn: &Connection, id: &str, text: &str) -> io::Result<()> {
    let (title, notes) = split_text(text);
    let title = checked_title(title)?;
    let task = find_task(conn, id)?;
    db::set_text(conn, task.row_id, title, notes).map_err(io::Error::other)?;

    Ok(())
}

fn split_text(text: &str) -> (&str, &str) {
    let (title, notes) = text.split_once('\n').unwrap_or((text, ""));

    (title, trimmed_notes(notes))
}

fn save_comment(
    conn: &Connection,
    id: i64,
    author: &str,
    before: &str,
    text: &str,
) -> io::Result<()> {
    let text = checked_comment(text)?;

    if text == before.trim() {
        return Ok(());
    }

    if !db::set_comment(conn, id, author, before, text).map_err(io::Error::other)? {
        return Err(io::Error::other(
            "the comment was changed or deleted meanwhile",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::Command;

    use super::*;

    pub fn conn_with(titles: &[&str]) -> Connection {
        let conn = db::open(":memory:".as_ref()).unwrap();
        add_project(&conn, "APP", titles);

        conn
    }

    fn add_project(conn: &Connection, key: &str, titles: &[&str]) {
        db::register(conn, key, "app", key).unwrap();
        let project = db::project_at(conn, key).unwrap().unwrap();

        for title in titles {
            add_task(conn, &project, title, "", "me").unwrap();
        }
    }

    pub fn task(id: &str, title: &str, state: State) -> Task {
        Task {
            row_id: 0,
            id: id.to_owned(),
            title: title.to_owned(),
            notes: String::new(),

            project: Project {
                id: 1,
                key: "APP".to_owned(),
                name: "app".to_owned(),
            },
            state,
            created: "2026-12-20".to_owned(),
            updated: i64::MAX,
            is_unread: false,

            parent: None,
            subs_closed: 0,
            subs_total: 0,
        }
    }

    pub fn activity(author: &str, entry: Entry) -> Activity {
        Activity {
            id: 1,
            author: author.to_owned(),
            at: i64::MAX,
            edited_at: None,

            is_unread: false,
            entry,
        }
    }

    #[test]
    fn every_command_and_option_says_what_it_does() {
        let task = Cmd::augment_subcommands(Command::new("task"));

        for command in task.get_subcommands() {
            let name = command.get_name();
            assert!(command.get_about().is_some(), "{name}");

            for option in command.get_opts() {
                assert!(option.get_help().is_some(), "{name} {}", option.get_id());
            }
        }
    }

    #[test]
    fn a_task_can_be_put_under_another_and_taken_out() {
        let conn = conn_with(&["a", "b", "c"]);
        add_project(&conn, "ARC", &["a"]);
        let put = |id, parent| put_under(&conn, id, parent, &login_name());
        let parent = |id| find_task(&conn, id).unwrap().parent;

        assert!(put_under(&conn, "APP-2", "APP-1", "claude").is_err());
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
        .map(|entry| activity("me", entry));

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
        let conn = conn_with(&["Login", "Upload", "Search"]);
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
    fn an_edited_comment_is_a_reply_again() {
        let conn = conn_with(&["Login"]);
        add_comment(&conn, "APP-1", "me", "two files").unwrap();
        add_comment(&conn, "APP-1", "claude", "done").unwrap();
        conn.execute_batch("UPDATE activity SET at = at - 7200;")
            .unwrap();
        assert_eq!(replies(&conn, "claude").unwrap(), "no replies to claude\n");

        save_comment(&conn, 2, "me", "two files", "one file\n").unwrap();
        let expected = "APP-1 · backlog · Login\n\nme · 2h ago · edited just now\n  one file\n";
        assert_eq!(replies(&conn, "claude").unwrap(), expected);
        let expected = "APP-1 · backlog · Login\n\nclaude · 2h ago\n  done\n";
        assert_eq!(replies(&conn, "me").unwrap(), expected);

        conn.execute_batch("UPDATE activity SET edited_at = edited_at - 60 WHERE id = 2;")
            .unwrap();
        add_comment(&conn, "APP-1", "claude", "one file now").unwrap();
        assert_eq!(replies(&conn, "claude").unwrap(), "no replies to claude\n");
    }

    #[test]
    fn only_a_real_edit_of_your_own_comment_is_saved() {
        let conn = conn_with(&["Login"]);
        add_comment(&conn, "APP-1", "me", "mine").unwrap();
        let save = |author, before, text| save_comment(&conn, 2, author, before, text);
        let saved = || {
            let entry = db::activity(&conn, 1, "me").unwrap().remove(1);
            let Entry::Comment(text) = entry.entry else {
                panic!("the comment is gone");
            };

            (text, entry.edited_at.is_some())
        };

        let too_long = "x".repeat(16 * 1024 + 1);

        save("me", "mine", "\nmine\n").unwrap();
        for (author, before, text) in [
            ("me", "mine", " \n"),
            ("me", "mine", too_long.as_str()),
            ("me", "older", "new"),
            ("claude", "mine", "new"),
        ] {
            assert!(save(author, before, text).is_err());
        }
        assert_eq!(saved(), ("mine".to_owned(), false));

        save("me", "mine", "new").unwrap();
        assert_eq!(saved(), ("new".to_owned(), true));

        db::delete_comment(&conn, 2).unwrap();
        let err = save("me", "new", "newer").unwrap_err();
        assert!(err.to_string().contains("deleted meanwhile"));
    }
}
