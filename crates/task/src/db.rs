use std::{collections::HashMap, io, path::Path};

use clap::ValueEnum;
use rusqlite::{
    Connection, OptionalExtension, Result, Row, Transaction, TransactionBehavior, params,
    types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef},
};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[derive(Clone)]
pub struct Project {
    pub id: i64,
    pub key: String,
    pub name: String,
}

#[derive(Clone)]
pub struct Task {
    pub row_id: i64,
    pub id: String,
    pub title: String,
    pub notes: String,

    pub project: Project,
    pub state: State,
    pub created: String,
    pub updated: i64,
    pub is_unread: bool,

    pub parent: Option<String>,
    pub subs_closed: usize,
    pub subs_total: usize,
}

pub struct Activity {
    pub id: i64,
    pub author: String,
    pub at: i64,
    pub edited_at: Option<i64>,

    pub is_unread: bool,
    pub entry: Entry,
}

impl Activity {
    pub fn is_comment(&self) -> bool {
        matches!(self.entry, Entry::Comment(_))
    }
}

pub enum Entry {
    Added,
    Comment(String),
    State(State),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum State {
    Backlog,
    #[value(alias = "next")]
    Todo,
    #[value(alias = "doing")]
    Progress,
    Review,
    Done,
    #[value(alias = "cancelled")]
    Canceled,
    Duplicate,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Backlog => "backlog",
            State::Todo => "todo",
            State::Progress => "progress",
            State::Review => "review",
            State::Done => "done",
            State::Canceled => "canceled",
            State::Duplicate => "duplicate",
        }
    }

    pub fn is_closed(self) -> bool {
        match self {
            State::Backlog | State::Todo | State::Progress | State::Review => false,
            State::Done | State::Canceled | State::Duplicate => true,
        }
    }
}

impl ToSql for State {
    fn to_sql(&self, target: Assign<'_>) -> Result<()> {
        self.as_str().to_sql(target)
    }
}

impl FromSql for State {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        match value.as_str()? {
            "backlog" => Ok(State::Backlog),
            "todo" => Ok(State::Todo),
            "progress" => Ok(State::Progress),
            "review" => Ok(State::Review),
            "done" => Ok(State::Done),
            "canceled" => Ok(State::Canceled),
            "duplicate" => Ok(State::Duplicate),
            other => Err(FromSqlError::Other(
                format!("unknown task state {other:?}").into(),
            )),
        }
    }
}

pub fn open(path: &Path) -> io::Result<Connection> {
    let conn = Connection::open(path).map_err(io::Error::other)?;
    init(&conn)?;

    Ok(conn)
}

fn init(conn: &Connection) -> io::Result<()> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(io::Error::other)?;

    migrations::run(conn)
}

mod migrations {
    use std::io;

    use rusqlite::{Connection, Result};

    use super::begin;

    const MIGRATIONS: [&str; 10] = [
        include_str!("../migrations/1_tables.sql"),
        include_str!("../migrations/2_deleted.sql"),
        include_str!("../migrations/3_position.sql"),
        include_str!("../migrations/4_notes.sql"),
        include_str!("../migrations/5_activity.sql"),
        include_str!("../migrations/6_seen.sql"),
        include_str!("../migrations/7_added.sql"),
        include_str!("../migrations/8_states.sql"),
        include_str!("../migrations/9_parent.sql"),
        include_str!("../migrations/10_edited.sql"),
    ];

    pub fn run(conn: &Connection) -> io::Result<()> {
        let version = version(conn).map_err(io::Error::other)?;

        if version > MIGRATIONS.len() {
            return Err(io::Error::other(
                "a newer rxb wrote your tasks, run `rxb upgrade`",
            ));
        }

        if version == MIGRATIONS.len() {
            return Ok(());
        }

        upgrade(conn).map_err(io::Error::other)
    }

    fn upgrade(conn: &Connection) -> Result<()> {
        let change = begin(conn)?;
        let current = version(&change)?;

        for (index, sql) in MIGRATIONS.iter().enumerate().skip(current) {
            change.execute_batch(sql)?;
            change.pragma_update(None, "user_version", index as i64 + 1)?;
        }

        change.commit()
    }

    fn version(conn: &Connection) -> Result<usize> {
        let version: u32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;

        Ok(version as usize)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_newer_database_is_left_alone() {
            let conn = Connection::open_in_memory().unwrap();
            run(&conn).unwrap();

            let newer = MIGRATIONS.len() + 1;
            conn.pragma_update(None, "user_version", newer as i64)
                .unwrap();

            assert!(run(&conn).unwrap_err().to_string().contains("rxb upgrade"));
            assert_eq!(version(&conn).unwrap(), newer);
        }

        #[test]
        fn a_version_1_database_keeps_its_tasks() {
            let conn = Connection::open_in_memory().unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.execute_batch(
                "PRAGMA user_version = 1;
                 INSERT INTO project (key, name, root) VALUES ('ONE', 'one', '/one');
                 INSERT INTO task (project, num, title) VALUES (1, 1, 'a'), (1, 2, 'b');",
            )
            .unwrap();

            run(&conn).unwrap();
            run(&conn).unwrap();

            let tasks: u32 = conn
                .query_row("SELECT COUNT(*) FROM task", [], |row| row.get(0))
                .unwrap();
            assert_eq!(tasks, 2);
            assert_eq!(version(&conn).unwrap(), MIGRATIONS.len());
        }

        #[test]
        fn old_states_get_their_new_names() {
            let conn = Connection::open_in_memory().unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
            conn.execute_batch(&MIGRATIONS[..7].concat()).unwrap();
            conn.execute_batch(
                "PRAGMA user_version = 7;
                 INSERT INTO project (key, name, root) VALUES ('ONE', 'one', '/one');
                 INSERT INTO task (project, num, title, state, notes, position)
                 VALUES (1, 1, 'a', 'next', 'why', 5), (1, 2, 'b', 'doing', '', 6);
                 INSERT INTO activity (id, task, author, state, comment, seen)
                 VALUES (3, 1, 'me', 'next', NULL, 1), (9, 2, 'claude', NULL, 'look', 0);",
            )
            .unwrap();

            run(&conn).unwrap();

            let rows = |sql: &str| -> Vec<String> {
                let mut query = conn.prepare(sql).unwrap();
                let rows = query.query_map([], |row| row.get(0)).unwrap();
                rows.map(Result::unwrap).collect()
            };
            let tasks = "SELECT concat_ws(' ', id, title, state, notes, position) FROM task";
            assert_eq!(rows(tasks), ["1 a todo why 5", "2 b progress  6"]);
            let activity = "SELECT concat_ws(' ', id, task, state, comment, seen) FROM activity";
            assert_eq!(rows(activity), ["3 1 todo 1", "9 2 look 0"]);
            assert!(conn.execute("DELETE FROM task WHERE id = 1", []).is_err());
        }
    }
}

fn begin(conn: &Connection) -> Result<Transaction<'_>> {
    Transaction::new_unchecked(conn, TransactionBehavior::Immediate)
}

pub fn key_owner(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row("SELECT root FROM project WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
}

pub fn register(conn: &Connection, key: &str, name: &str, root: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO project (key, name, root) VALUES (?1, ?2, ?3)
         ON CONFLICT (root) DO UPDATE SET key = ?1, name = ?2",
        params![key, name, root],
    )?;

    Ok(())
}

pub fn project_at(conn: &Connection, root: &str) -> Result<Option<Project>> {
    conn.query_row(
        "SELECT id, key, name FROM project WHERE root = ?1",
        [root],
        |row| project_from(row, 0),
    )
    .optional()
}

pub fn projects(conn: &Connection) -> Result<Vec<Project>> {
    let mut query = conn.prepare("SELECT id, key, name FROM project ORDER BY key")?;
    let projects = query.query_map([], |row| project_from(row, 0))?;

    projects.collect()
}

fn project_from(row: &Row<'_>, first: usize) -> Result<Project> {
    Ok(Project {
        id: row.get(first)?,
        key: row.get(first + 1)?,
        name: one_line(row.get(first + 2)?),
    })
}

fn one_line(text: String) -> String {
    text.replace(char::is_control, " ")
}

pub fn add(
    conn: &Connection,
    project: i64,
    parent: Option<i64>,
    title: &str,
    notes: &str,
    author: &str,
) -> Result<i64> {
    let change = begin(conn)?;

    let (row_id, num): (i64, i64) = change.query_row(
        "INSERT INTO task (project, num, title, notes, parent, updated, position)
         VALUES (?1, (SELECT COALESCE(MAX(num), 0) + 1 FROM task WHERE project = ?1), ?2, ?3, ?4,
                 unixepoch(), (SELECT COALESCE(MAX(position), 0) + 1 FROM task))
         RETURNING id, num",
        params![project, title, notes, parent],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;

    change.execute(
        "INSERT INTO activity (task, author, state, added) VALUES (?1, ?2, ?3, 1)",
        params![row_id, author, State::Backlog],
    )?;

    change.commit()?;

    Ok(num)
}

pub fn open_tasks(conn: &Connection, me: &str) -> Result<Vec<Task>> {
    let mut tasks = all_tasks(conn, me)?;
    tasks.retain(|task| !task.state.is_closed());

    Ok(tasks)
}

pub fn all_tasks(conn: &Connection, me: &str) -> Result<Vec<Task>> {
    let mut query = conn.prepare(
        "SELECT t.id, p.key || '-' || t.num, t.title, t.notes,
                p.id, p.key, p.name, t.state,
                strftime('%d %m %Y %I:%M %p', t.created, 'unixepoch', 'localtime'), t.updated,
                EXISTS (SELECT 1 FROM activity a
                        WHERE a.task = t.id AND a.seen = 0 AND a.author <> ?1),
                (SELECT p.key || '-' || num FROM task WHERE id = t.parent)
         FROM task t JOIN project p ON p.id = t.project
         WHERE t.deleted_at IS NULL
         ORDER BY t.done_at DESC, t.position",
    )?;

    let tasks = query.query_map([me], |row| {
        Ok(Task {
            row_id: row.get(0)?,
            id: row.get(1)?,
            title: one_line(row.get(2)?),
            notes: row.get(3)?,

            project: project_from(row, 4)?,
            state: row.get(7)?,
            created: short_date(row.get(8)?),
            updated: row.get(9)?,
            is_unread: row.get(10)?,

            parent: row.get(11)?,
            subs_closed: 0,
            subs_total: 0,
        })
    })?;

    Ok(with_sub_counts(tasks.collect::<Result<_>>()?))
}

fn with_sub_counts(mut tasks: Vec<Task>) -> Vec<Task> {
    let mut counts: HashMap<String, (usize, usize)> = HashMap::new();

    for task in &tasks {
        if let Some(parent) = &task.parent {
            let (closed, total) = counts.entry(parent.clone()).or_default();

            *closed += usize::from(task.state.is_closed());
            *total += 1;
        }
    }

    for task in &mut tasks {
        if let Some(counts) = counts.get(&task.id) {
            (task.subs_closed, task.subs_total) = *counts;
        }
    }

    tasks
}

fn short_date(date: String) -> String {
    let parts: Vec<&str> = date.split(' ').collect();

    let [day, month, year, clock, half] = parts[..] else {
        return date;
    };

    let month: Option<usize> = month.parse().ok();
    let index = month.and_then(|month| month.checked_sub(1));

    let Some(month) = index.and_then(|index| MONTHS.get(index)) else {
        return date;
    };

    let year = year.get(2..).unwrap_or(year);

    format!("{day} {month}'{year} {clock} {half}")
}

pub fn set_state(
    conn: &Connection,
    row_id: i64,
    state: State,
    author: &str,
    is_allowed: impl Fn(State) -> bool,
) -> Result<bool> {
    let change = begin(conn)?;
    let current = state_of(&change, row_id)?;

    if !is_allowed(current) {
        return Ok(false);
    }

    if current == state {
        return Ok(true);
    }

    change.execute(
        "UPDATE task
         SET state = ?2,
             updated = unixepoch(),
             position = (SELECT MAX(position) + 1 FROM task),
             done_at = CASE WHEN ?3 THEN unixepoch() END
         WHERE id = ?1",
        params![row_id, state, state.is_closed()],
    )?;

    change.execute(
        "INSERT INTO activity (task, author, state) VALUES (?1, ?2, ?3)",
        params![row_id, author, state],
    )?;

    change.commit()?;

    Ok(true)
}

fn state_of(conn: &Connection, row_id: i64) -> Result<State> {
    conn.query_row("SELECT state FROM task WHERE id = ?1", [row_id], |row| {
        row.get(0)
    })
}

pub fn set_parent(conn: &Connection, row_id: i64, parent: Option<i64>) -> Result<usize> {
    conn.execute(
        "UPDATE task SET parent = ?2, updated = unixepoch() WHERE id = ?1 AND parent IS NOT ?2",
        params![row_id, parent],
    )
}

pub fn activity(conn: &Connection, row_id: i64, me: &str) -> Result<Vec<Activity>> {
    let mut query = conn.prepare(
        "SELECT id, author, at, comment, state, seen = 0 AND author <> ?2, added, edited_at
         FROM activity WHERE task = ?1 ORDER BY id",
    )?;

    let activity = query.query_map(params![row_id, me], |row| {
        let comment: Option<String> = row.get(3)?;
        let is_added: bool = row.get(6)?;

        Ok(Activity {
            id: row.get(0)?,
            author: one_line(row.get(1)?),
            at: row.get(2)?,
            edited_at: row.get(7)?,
            is_unread: row.get(5)?,
            entry: match comment {
                Some(text) => Entry::Comment(text),
                None if is_added => Entry::Added,
                None => Entry::State(row.get(4)?),
            },
        })
    })?;

    activity.collect()
}

pub fn add_comment(conn: &Connection, row_id: i64, author: &str, text: &str) -> Result<()> {
    let change = begin(conn)?;

    change.execute(
        "INSERT INTO activity (task, author, comment) VALUES (?1, ?2, ?3)",
        params![row_id, author, text],
    )?;

    change.execute(
        "UPDATE task SET updated = unixepoch() WHERE id = ?1",
        [row_id],
    )?;

    change.commit()
}

pub fn set_comment(
    conn: &Connection,
    id: i64,
    author: &str,
    before: &str,
    text: &str,
) -> Result<bool> {
    let change = begin(conn)?;

    let count = change.execute(
        "UPDATE activity SET comment = ?4, edited_at = unixepoch()
         WHERE id = ?1 AND author = ?2 AND comment = ?3",
        params![id, author, before, text],
    )?;

    if count == 0 {
        return Ok(false);
    }

    change.execute(
        "UPDATE task SET updated = unixepoch()
         WHERE id = (SELECT task FROM activity WHERE id = ?1)",
        [id],
    )?;

    change.commit()?;

    Ok(true)
}

pub fn mark_read(conn: &Connection, row_id: i64, newest: i64) -> Result<usize> {
    conn.execute(
        "UPDATE activity SET seen = 1 WHERE task = ?1 AND id <= ?2 AND seen = 0",
        [row_id, newest],
    )
}

pub fn delete_comment(conn: &Connection, id: i64) -> Result<usize> {
    conn.execute(
        "DELETE FROM activity WHERE id = ?1 AND comment IS NOT NULL",
        [id],
    )
}

pub fn swap(conn: &Connection, first: i64, second: i64) -> Result<()> {
    let change = begin(conn)?;

    let first_position = position_of(&change, first)?;
    let second_position = position_of(&change, second)?;

    set_position(&change, first, second_position)?;
    set_position(&change, second, first_position)?;

    change.commit()
}

fn position_of(conn: &Connection, row_id: i64) -> Result<i64> {
    conn.query_row("SELECT position FROM task WHERE id = ?1", [row_id], |row| {
        row.get(0)
    })
}

fn set_position(conn: &Connection, row_id: i64, position: i64) -> Result<usize> {
    conn.execute(
        "UPDATE task SET position = ?2 WHERE id = ?1",
        [row_id, position],
    )
}

pub fn set_title(conn: &Connection, row_id: i64, title: &str) -> Result<usize> {
    conn.execute(
        "UPDATE task SET title = ?2, updated = unixepoch() WHERE id = ?1 AND title <> ?2",
        params![row_id, title],
    )
}

pub fn set_text(conn: &Connection, row_id: i64, title: &str, notes: &str) -> Result<usize> {
    conn.execute(
        "UPDATE task SET title = ?2, notes = ?3, updated = unixepoch()
         WHERE id = ?1 AND (title <> ?2 OR notes <> ?3)",
        params![row_id, title, notes],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn_with_project() -> (Connection, Project) {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();
        register(&conn, "ONE", "one", "/one").unwrap();
        let project = project_at(&conn, "/one").unwrap().unwrap();

        (conn, project)
    }

    #[test]
    fn only_done_tasks_keep_a_finish_time() {
        let (conn, project) = conn_with_project();
        add(&conn, project.id, None, "a", "", "me").unwrap();

        for state in [State::Progress, State::Done, State::Todo] {
            set_state(&conn, 1, state, "me", |_| true).unwrap();

            let (saved, finished): (State, bool) = conn
                .query_row("SELECT state, done_at IS NOT NULL FROM task", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .unwrap();

            assert_eq!(saved, state);
            assert_eq!(finished, state == State::Done);
        }
    }

    #[test]
    fn only_a_real_change_updates_the_time() {
        let (conn, project) = conn_with_project();
        add(&conn, project.id, None, "a", "", "me").unwrap();
        conn.execute_batch("UPDATE task SET updated = 100;")
            .unwrap();

        set_state(&conn, 1, State::Backlog, "me", |_| true).unwrap();
        set_title(&conn, 1, "a").unwrap();
        assert_eq!(updated_of(&conn, 1), 100);

        set_title(&conn, 1, "b").unwrap();
        assert!(updated_of(&conn, 1) > 100);
    }

    fn updated_of(conn: &Connection, num: i64) -> i64 {
        conn.query_row("SELECT updated FROM task WHERE num = ?1", [num], |row| {
            row.get(0)
        })
        .unwrap()
    }

    #[test]
    fn a_deleted_task_is_hidden_and_its_number_stays_taken() {
        let (conn, project) = conn_with_project();
        add(&conn, project.id, None, "a", "", "me").unwrap();
        add(&conn, project.id, None, "b", "", "me").unwrap();

        conn.execute("UPDATE task SET deleted_at = 1 WHERE num = 2", [])
            .unwrap();

        assert_eq!(open_tasks(&conn, "me").unwrap().len(), 1);
        assert_eq!(add(&conn, project.id, None, "d", "", "me").unwrap(), 3);
    }

    #[test]
    fn created_reads_as_a_short_date() {
        let (conn, _) = conn_with_project();

        for time in ["2026-08-26 15:45", "2026-01-06 00:05", "2026-12-31 12:00"] {
            conn.execute(
                "INSERT INTO task (project, num, title, created, position)
                 SELECT 1, COUNT(*) + 1, 'a', unixepoch(?1, 'utc'), COUNT(*) FROM task",
                [time],
            )
            .unwrap();
        }

        let tasks = open_tasks(&conn, "me").unwrap();
        let created: Vec<&str> = tasks.iter().map(|task| task.created.as_str()).collect();
        let expected = [
            "26 Aug'26 03:45 PM",
            "06 Jan'26 12:05 AM",
            "31 Dec'26 12:00 PM",
        ];
        assert_eq!(created, expected);
    }

    #[test]
    fn activity_keeps_who_did_what_in_order() {
        let (conn, project) = conn_with_project();
        add(&conn, project.id, None, "a", "", "me").unwrap();

        set_state(&conn, 1, State::Progress, "me", |_| true).unwrap();
        set_state(&conn, 1, State::Progress, "me", |_| true).unwrap();
        add_comment(&conn, 1, "claude (rxb-tm)", "looked into it").unwrap();
        assert!(add_comment(&conn, 2, "me", "no such task").is_err());
        assert!(add_comment(&conn, 1, &"x".repeat(33), "too long").is_err());

        let seen = activity(&conn, 1, "me").unwrap();
        assert_eq!(seen.len(), 3);
        assert!(matches!(seen[0].entry, Entry::Added));
        assert!(matches!(seen[1].entry, Entry::State(State::Progress)));
        assert_eq!(seen[2].author, "claude (rxb-tm)");

        assert_eq!(delete_comment(&conn, seen[0].id).unwrap(), 0);
        assert_eq!(delete_comment(&conn, seen[1].id).unwrap(), 0);
        assert_eq!(delete_comment(&conn, seen[2].id).unwrap(), 1);
    }

    #[test]
    fn a_move_that_is_not_allowed_changes_nothing() {
        let (conn, project) = conn_with_project();
        add(&conn, project.id, None, "a", "", "me").unwrap();

        let from_todo = |current| current == State::Todo;
        assert!(!set_state(&conn, 1, State::Review, "claude", from_todo).unwrap());

        assert_eq!(activity(&conn, 1, "me").unwrap().len(), 1);
        assert_eq!(state_of(&conn, 1).unwrap(), State::Backlog);
    }

    #[test]
    fn only_what_others_wrote_since_is_unread() {
        let (conn, project) = conn_with_project();
        add(&conn, project.id, None, "a", "", "me").unwrap();
        let is_unread = || all_tasks(&conn, "me").unwrap()[0].is_unread;

        add_comment(&conn, 1, "me", "mine").unwrap();
        assert!(!is_unread());

        add_comment(&conn, 1, "claude", "theirs").unwrap();
        assert!(is_unread());

        let newest = activity(&conn, 1, "me").unwrap()[2].id;
        set_state(&conn, 1, State::Done, "claude", |_| true).unwrap();
        mark_read(&conn, 1, newest).unwrap();
        assert!(is_unread());

        mark_read(&conn, 1, newest + 1).unwrap();
        assert!(!is_unread());

        delete_comment(&conn, newest).unwrap();
        add_comment(&conn, 1, "claude", "again").unwrap();
        assert!(is_unread());
    }

    #[test]
    fn a_task_added_by_someone_else_is_unread() {
        let (conn, project) = conn_with_project();

        add(&conn, project.id, None, "a", "", "me").unwrap();
        add(&conn, project.id, None, "b", "why", "claude").unwrap();
        assert!(add(&conn, project.id, None, "c", "", &"x".repeat(33)).is_err());

        let tasks = open_tasks(&conn, "me").unwrap();
        let seen: Vec<_> = tasks
            .iter()
            .map(|task| (task.title.as_str(), task.notes.as_str(), task.is_unread))
            .collect();
        assert_eq!(seen, [("a", "", false), ("b", "why", true)]);
    }

    #[test]
    fn numbers_count_per_project() {
        let (conn, one) = conn_with_project();
        register(&conn, "TWO", "two", "/two").unwrap();
        let two = project_at(&conn, "/two").unwrap().unwrap();

        assert_eq!(add(&conn, one.id, None, "a", "", "me").unwrap(), 1);
        assert_eq!(add(&conn, one.id, None, "b", "", "me").unwrap(), 2);
        assert_eq!(add(&conn, two.id, None, "c", "", "me").unwrap(), 1);
    }

    #[test]
    fn registering_a_folder_again_renames_it() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();

        register(&conn, "OLD", "old", "/folder").unwrap();
        register(&conn, "NEW", "new", "/folder").unwrap();

        assert_eq!(key_owner(&conn, "OLD").unwrap(), None);
        assert_eq!(key_owner(&conn, "NEW").unwrap().as_deref(), Some("/folder"));
    }
}
