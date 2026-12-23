-- What was said before the user replied. The comment itself has the last words.
CREATE TABLE exchanges (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  comment INTEGER NOT NULL REFERENCES comments (id),
  text TEXT NOT NULL,
  answer TEXT NOT NULL
) STRICT;
CREATE INDEX exchanges_by_comment ON exchanges (comment);

-- The user sends it later, together with others.
ALTER TABLE comments ADD COLUMN is_held INTEGER NOT NULL DEFAULT 0;
-- A comment on several lines is kept at the last one.
ALTER TABLE comments ADD COLUMN lines_above INTEGER NOT NULL DEFAULT 0;

-- How far each review was when it was last on screen.
CREATE TABLE review_progress (
  worktree TEXT NOT NULL,
  -- Empty when a commit was checked out.
  branch TEXT NOT NULL,
  reviewed INTEGER NOT NULL,
  files INTEGER NOT NULL,
  -- In seconds since 1970.
  seen_at INTEGER NOT NULL,
  PRIMARY KEY (worktree, branch)
) STRICT;
