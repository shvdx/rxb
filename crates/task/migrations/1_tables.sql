CREATE TABLE project (
  id   INTEGER PRIMARY KEY,
  key  TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  root TEXT NOT NULL UNIQUE
);

CREATE TABLE task (
  id      INTEGER PRIMARY KEY,
  project INTEGER NOT NULL REFERENCES project(id),
  num     INTEGER NOT NULL,
  title   TEXT NOT NULL,
  state   TEXT NOT NULL DEFAULT 'backlog'
          CHECK (state IN ('backlog', 'next', 'doing', 'done')),
  created INTEGER NOT NULL DEFAULT (unixepoch()),
  done_at INTEGER,
  updated INTEGER NOT NULL DEFAULT 0,
  UNIQUE (project, num)
);
