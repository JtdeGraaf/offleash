-- What each change looked like when the user sent a comment, to show only what is new since.
CREATE TABLE commented_changes (
  worktree TEXT NOT NULL,
  comparison TEXT NOT NULL,
  path TEXT NOT NULL,
  patch TEXT NOT NULL,
  PRIMARY KEY (worktree, comparison, path)
) STRICT;
