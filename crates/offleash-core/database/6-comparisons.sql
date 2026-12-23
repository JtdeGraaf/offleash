-- The same file can be reviewed once for each pair of branches it is compared between.
ALTER TABLE reviewed_files RENAME TO old_reviewed_files;
CREATE TABLE reviewed_files (
  worktree TEXT NOT NULL,
  -- Empty for the worktree itself, compared with the main branch.
  comparison TEXT NOT NULL,
  path TEXT NOT NULL,
  fingerprint TEXT NOT NULL,
  patch TEXT,
  PRIMARY KEY (worktree, comparison, path)
) STRICT;
INSERT INTO reviewed_files (worktree, comparison, path, fingerprint, patch)
  SELECT worktree, '', path, fingerprint, patch FROM old_reviewed_files;
DROP TABLE old_reviewed_files;

-- The branch a comment is about, when that is not the one in the worktree.
ALTER TABLE comments ADD COLUMN branch TEXT;
