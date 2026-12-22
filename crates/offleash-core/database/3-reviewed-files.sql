-- Files the user has reviewed, with what the change looked like then.
CREATE TABLE reviewed_files (
  worktree TEXT NOT NULL,
  path TEXT NOT NULL,
  fingerprint TEXT NOT NULL,
  PRIMARY KEY (worktree, path)
) STRICT;
