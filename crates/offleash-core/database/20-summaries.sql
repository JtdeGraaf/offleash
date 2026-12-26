-- What an AI tool wrote about the changes of a branch, for the user to read first.
CREATE TABLE summaries (
  worktree TEXT NOT NULL,
  -- Null when a commit is checked out.
  branch TEXT,
  text TEXT NOT NULL,
  written_at INTEGER NOT NULL,
  UNIQUE (worktree, branch)
) STRICT;
