-- AI sessions that opened a review.
CREATE TABLE sessions (
  id TEXT PRIMARY KEY,
  -- What the session calls itself, so the user can tell it from others.
  name TEXT,
  -- Goes up every time the session stops and waits for comments. Only the latest wait counts.
  waiter INTEGER NOT NULL DEFAULT 0
) STRICT;

-- The session that last opened the review of a worktree. The comments on it are for that one.
CREATE TABLE review_sessions (
  worktree TEXT PRIMARY KEY,
  session TEXT NOT NULL REFERENCES sessions (id)
) STRICT;
