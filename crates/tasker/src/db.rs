use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Result, params};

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

pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    init(&conn)?;

    Ok(conn)
}

fn init(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    conn.execute_batch(SCHEMA)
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

#[cfg(test)]
mod tests {
    use super::*;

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
