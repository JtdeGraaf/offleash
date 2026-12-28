-- An AI tool groups the changes of one branch. Another branch in the same worktree has other changes.
CREATE TABLE groups_of_branches (
  worktree TEXT NOT NULL,
  -- Null when a commit is checked out.
  branch TEXT,
  position INTEGER NOT NULL,
  title TEXT NOT NULL,
  note TEXT,
  UNIQUE (worktree, branch, position)
) STRICT;

CREATE TABLE files_of_groups (
  worktree TEXT NOT NULL,
  branch TEXT,
  path TEXT NOT NULL,
  group_position INTEGER NOT NULL,
  position INTEGER NOT NULL,
  UNIQUE (worktree, branch, path)
) STRICT;

-- Until now the branch was not known. It was most likely the one that was on screen last.
INSERT INTO groups_of_branches
SELECT worktree,
  (SELECT branch FROM review_progress WHERE review_progress.worktree = arranged_groups.worktree ORDER BY seen_at DESC LIMIT 1),
  position, title, note
FROM arranged_groups;

INSERT INTO files_of_groups
SELECT worktree,
  (SELECT branch FROM review_progress WHERE review_progress.worktree = arranged_files.worktree ORDER BY seen_at DESC LIMIT 1),
  path, group_position, position
FROM arranged_files;

DROP TABLE arranged_groups;
DROP TABLE arranged_files;
ALTER TABLE groups_of_branches RENAME TO arranged_groups;
ALTER TABLE files_of_groups RENAME TO arranged_files;
