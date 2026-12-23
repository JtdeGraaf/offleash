-- Groups an AI tool put the changes of a worktree in. A group always has files.
CREATE TABLE arranged_groups (
  worktree TEXT NOT NULL,
  position INTEGER NOT NULL,
  title TEXT NOT NULL,
  note TEXT,
  PRIMARY KEY (worktree, position)
) STRICT;

CREATE TABLE arranged_files (
  worktree TEXT NOT NULL,
  path TEXT NOT NULL,
  group_position INTEGER NOT NULL,
  position INTEGER NOT NULL,
  PRIMARY KEY (worktree, path)
) STRICT;
