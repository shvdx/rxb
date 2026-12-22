use std::path::Path;

use clap::ValueEnum;
use rusqlite::{
    Connection, OptionalExtension, Result, Row, Transaction, TransactionBehavior, params,
    types::{Assign, FromSql, FromSqlError, FromSqlResult, ToSql, ValueRef},
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS project (
  id   INTEGER PRIMARY KEY,
  key  TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  root TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS task (
  id      INTEGER PRIMARY KEY,
  project INTEGER NOT NULL REFERENCES project(id),
  num     INTEGER NOT NULL,
  title   TEXT NOT NULL,
  state   TEXT NOT NULL DEFAULT 'backlog'
          CHECK (state IN ('backlog', 'next', 'doing', 'done')),
  created INTEGER NOT NULL DEFAULT (unixepoch()),
  done_at INTEGER,
  UNIQUE (project, num)
);
";

const ADD_UPDATED: &str = "
ALTER TABLE task ADD COLUMN updated INTEGER NOT NULL DEFAULT 0;
UPDATE task SET updated = COALESCE(done_at, created);
";

const VERSION: i64 = 1;

#[derive(Clone)]
pub struct Project {
    pub id: i64,
    pub key: String,
    pub name: String,
}

pub struct Task {
    pub id: String,
    pub title: String,
    pub project: Project,
    pub state: State,
    pub updated: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum State {
    Backlog,
    Next,
    Doing,
    Done,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Backlog => "backlog",
            State::Next => "next",
            State::Doing => "doing",
            State::Done => "done",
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
            "next" => Ok(State::Next),
            "doing" => Ok(State::Doing),
            "done" => Ok(State::Done),
            other => Err(FromSqlError::Other(
                format!("unknown task state {other:?}").into(),
            )),
        }
    }
}

pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    init(&conn)?;

    Ok(conn)
}

fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;

    if version(conn)? >= VERSION {
        return Ok(());
    }

    let change = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;

    if version(&change)? < 1 {
        change.execute_batch(SCHEMA)?;
        change.execute_batch(ADD_UPDATED)?;
    }

    change.pragma_update(None, "user_version", VERSION)?;
    change.commit()
}

fn version(conn: &Connection) -> Result<i64> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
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

pub fn add(conn: &Connection, project: i64, title: &str) -> Result<i64> {
    conn.query_row(
        "INSERT INTO task (project, num, title, updated)
         VALUES (?1, (SELECT COALESCE(MAX(num), 0) + 1 FROM task WHERE project = ?1), ?2,
                 unixepoch())
         RETURNING num",
        params![project, title],
        |row| row.get(0),
    )
}

pub fn recent_tasks(conn: &Connection) -> Result<Vec<Task>> {
    let mut query = conn.prepare(
        "SELECT p.key || '-' || t.num, t.title, t.state,
                strftime('%Y-%m-%d %H:%M', t.updated, 'unixepoch', 'localtime'),
                p.id, p.key, p.name
         FROM task t JOIN project p ON p.id = t.project
         WHERE t.state <> 'done'
            OR t.done_at >= unixepoch('now', 'localtime', 'start of day', '-1 day', 'utc')
         ORDER BY t.done_at DESC, t.id",
    )?;

    let tasks = query.query_map([], |row| {
        Ok(Task {
            id: row.get(0)?,
            title: one_line(row.get(1)?),
            state: row.get(2)?,
            updated: row.get(3)?,
            project: project_from(row, 4)?,
        })
    })?;

    tasks.collect()
}

fn one_line(text: String) -> String {
    text.replace(char::is_control, " ")
}

pub fn set_state(conn: &Connection, key: &str, num: u32, state: State) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE task
         SET state = ?3,
             updated = CASE WHEN state = ?3 THEN updated ELSE unixepoch() END,
             done_at = CASE WHEN ?3 = 'done' THEN COALESCE(done_at, unixepoch()) END
         WHERE num = ?2 AND project = (SELECT id FROM project WHERE key = ?1)",
        params![key, num, state],
    )?;

    Ok(changed == 1)
}

pub fn set_title(conn: &Connection, key: &str, num: u32, title: &str) -> Result<bool> {
    let changed = conn.execute(
        "UPDATE task
         SET title = ?3,
             updated = CASE WHEN title = ?3 THEN updated ELSE unixepoch() END
         WHERE num = ?2 AND project = (SELECT id FROM project WHERE key = ?1)",
        params![key, num, title],
    )?;

    Ok(changed == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_done_tasks_keep_a_finish_time() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();

        register(&conn, "ONE", "one", "/one").unwrap();
        let project = project_at(&conn, "/one").unwrap().unwrap();
        add(&conn, project.id, "a").unwrap();

        for state in [State::Doing, State::Done, State::Next] {
            assert!(set_state(&conn, "ONE", 1, state).unwrap());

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
    fn an_older_database_gets_the_updated_time() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        register(&conn, "ONE", "one", "/one").unwrap();
        conn.execute_batch(
            "INSERT INTO task (project, num, title, state, created, done_at)
             VALUES (1, 1, 'open', 'next', 100, NULL), (1, 2, 'finished', 'done', 100, 200);",
        )
        .unwrap();

        init(&conn).unwrap();
        init(&conn).unwrap();

        assert_eq!(updated_of(&conn, 1), 100);
        assert_eq!(updated_of(&conn, 2), 200);

        set_state(&conn, "ONE", 1, State::Next).unwrap();
        assert_eq!(updated_of(&conn, 1), 100);

        set_state(&conn, "ONE", 1, State::Doing).unwrap();
        assert!(updated_of(&conn, 1) > 200);
    }

    fn updated_of(conn: &Connection, num: i64) -> i64 {
        conn.query_row("SELECT updated FROM task WHERE num = ?1", [num], |row| {
            row.get(0)
        })
        .unwrap()
    }

    #[test]
    fn numbers_count_per_project() {
        let conn = Connection::open_in_memory().unwrap();
        init(&conn).unwrap();

        register(&conn, "ONE", "one", "/one").unwrap();
        register(&conn, "TWO", "two", "/two").unwrap();
        let one = project_at(&conn, "/one").unwrap().unwrap();
        let two = project_at(&conn, "/two").unwrap().unwrap();

        assert_eq!(add(&conn, one.id, "a").unwrap(), 1);
        assert_eq!(add(&conn, one.id, "b").unwrap(), 2);
        assert_eq!(add(&conn, two.id, "c").unwrap(), 1);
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
