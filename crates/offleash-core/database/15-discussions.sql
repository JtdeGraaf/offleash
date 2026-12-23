-- What was said on a pull request before. Path and line are null when it is not about a file, or not about a line.
CREATE TABLE discussions (
  id INTEGER PRIMARY KEY,
  worktree TEXT NOT NULL,
  branch TEXT,
  path TEXT,
  side TEXT,
  line INTEGER,
  lines_above INTEGER,
  code TEXT,
  is_resolved INTEGER NOT NULL
) STRICT;

CREATE INDEX discussions_of_worktree ON discussions (worktree);

-- A discussion always has messages.
CREATE TABLE discussion_messages (
  discussion INTEGER NOT NULL,
  position INTEGER NOT NULL,
  author TEXT NOT NULL,
  text TEXT NOT NULL,
  link TEXT NOT NULL,
  written_at INTEGER NOT NULL,
  PRIMARY KEY (discussion, position)
) STRICT;
