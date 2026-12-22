CREATE TABLE activity (
  id      INTEGER PRIMARY KEY,
  task    INTEGER NOT NULL REFERENCES task(id),
  author  TEXT NOT NULL CHECK (length(author) BETWEEN 1 AND 32),
  at      INTEGER NOT NULL DEFAULT (unixepoch()),
  comment TEXT,
  state   TEXT CHECK (state IN ('backlog', 'next', 'doing', 'done')),
  CHECK ((comment IS NULL) <> (state IS NULL))
);

CREATE INDEX activity_task ON activity (task);
