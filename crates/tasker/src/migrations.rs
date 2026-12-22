use rusqlite::{Connection, Result, Transaction, TransactionBehavior};

const MIGRATIONS: [&str; 4] = [
    include_str!("../migrations/1_tables.sql"),
    include_str!("../migrations/2_deleted.sql"),
    include_str!("../migrations/3_position.sql"),
    include_str!("../migrations/4_notes.sql"),
];

pub fn run(conn: &Connection) -> Result<()> {
    if version(conn)? >= MIGRATIONS.len() {
        return Ok(());
    }

    let change = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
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
}
