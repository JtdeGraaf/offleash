-- The reviews that were open in the window, so they open again after a restart.
CREATE TABLE open_tabs (
  position INTEGER PRIMARY KEY,
  -- The folder it was opened from.
  worktree TEXT NOT NULL,
  -- Null when a commit was checked out.
  branch TEXT,
  -- 0 for a branch that is looked at as it is in git.
  is_checked_out INTEGER NOT NULL,
  base TEXT NOT NULL,
  is_shown INTEGER NOT NULL
) STRICT;
