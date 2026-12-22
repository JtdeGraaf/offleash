CREATE TABLE comments (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  worktree TEXT NOT NULL,
  commit_id TEXT NOT NULL,
  path TEXT NOT NULL,
  side TEXT NOT NULL CHECK (side IN ('old', 'new')),
  line INTEGER NOT NULL,
  code TEXT NOT NULL,
  text TEXT NOT NULL,
  -- Times are in seconds since 1970.
  created_at INTEGER NOT NULL,
  sent_at INTEGER,
  handled_at INTEGER,
  answer TEXT,
  closed_at INTEGER
) STRICT;

CREATE INDEX comments_by_worktree ON comments (worktree);
