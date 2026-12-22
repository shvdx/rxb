CREATE TABLE old_activity AS SELECT * FROM activity;
DROP TABLE activity;

ALTER TABLE task RENAME TO old_task;

CREATE TABLE task (
  id         INTEGER PRIMARY KEY,
  project    INTEGER NOT NULL REFERENCES project(id),
  num        INTEGER NOT NULL,
  title      TEXT NOT NULL,
  notes      TEXT NOT NULL DEFAULT '',
  state      TEXT NOT NULL DEFAULT 'backlog'
             CHECK (state IN ('backlog', 'todo', 'progress', 'review',
                              'done', 'canceled', 'duplicate')),
  position   INTEGER NOT NULL DEFAULT 0,
  created    INTEGER NOT NULL DEFAULT (unixepoch()),
  updated    INTEGER NOT NULL DEFAULT 0,
  done_at    INTEGER,
  deleted_at INTEGER,
  UNIQUE (project, num)
);

INSERT INTO task (id, project, num, title, notes, state, position, created, updated, done_at,
                  deleted_at)
SELECT id, project, num, title, notes,
       CASE state WHEN 'next' THEN 'todo' WHEN 'doing' THEN 'progress' ELSE state END,
       position, created, updated, done_at, deleted_at
FROM old_task;

DROP TABLE old_task;

CREATE TABLE activity (
  id      INTEGER PRIMARY KEY,
  task    INTEGER NOT NULL REFERENCES task(id),
  author  TEXT NOT NULL CHECK (length(author) BETWEEN 1 AND 32),
  at      INTEGER NOT NULL DEFAULT (unixepoch()),
  comment TEXT,
  state   TEXT CHECK (state IN ('backlog', 'todo', 'progress', 'review',
                                'done', 'canceled', 'duplicate')),
  added   INTEGER NOT NULL DEFAULT 0,
  seen    INTEGER NOT NULL DEFAULT 0,
  CHECK ((comment IS NULL) <> (state IS NULL))
);

INSERT INTO activity (id, task, author, at, comment, state, added, seen)
SELECT id, task, author, at, comment,
       CASE state WHEN 'next' THEN 'todo' WHEN 'doing' THEN 'progress' ELSE state END,
       added, seen
FROM old_activity;

DROP TABLE old_activity;

CREATE INDEX activity_task ON activity (task);
