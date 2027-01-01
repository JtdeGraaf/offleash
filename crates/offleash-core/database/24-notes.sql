-- What the user asked to change before, with a pattern that finds such code. An id is never used again, because an agent
-- can still have it.
CREATE TABLE notes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  text TEXT NOT NULL,
  -- A regular expression for one line. Empty while nobody made one.
  pattern TEXT NOT NULL,
  -- Such as `*.java`, with commas in between. Empty for all files.
  files TEXT NOT NULL,
  -- Null when it counts for all of them.
  repository TEXT,
  -- When the user last said that the pattern is right.
  approved_at INTEGER NOT NULL
) STRICT;

-- Every comment in which the user asked for it, and in which repository that was.
CREATE TABLE note_times (
  note INTEGER NOT NULL REFERENCES notes (id),
  comment INTEGER NOT NULL REFERENCES comments (id),
  repository TEXT NOT NULL,
  asked_at INTEGER NOT NULL,
  PRIMARY KEY (note, comment)
) STRICT;

-- What an agent wants to remember of a comment. It waits here until the user decides.
CREATE TABLE note_proposals (
  comment INTEGER PRIMARY KEY REFERENCES comments (id),
  text TEXT NOT NULL,
  pattern TEXT NOT NULL,
  files TEXT NOT NULL,
  -- 1 when the user doesn't want to remember the comment. An agent can't propose it again.
  is_declined INTEGER NOT NULL
) STRICT;

-- What an agent proposes for a note that has no pattern.
CREATE TABLE pattern_proposals (
  note INTEGER PRIMARY KEY REFERENCES notes (id),
  pattern TEXT NOT NULL,
  files TEXT NOT NULL,
  -- 1 when the user doesn't want it. An agent is not asked for another one.
  is_declined INTEGER NOT NULL
) STRICT;

-- Code that a note finds, but that stays as it is.
CREATE TABLE note_answers (
  note INTEGER NOT NULL REFERENCES notes (id),
  repository TEXT NOT NULL,
  path TEXT NOT NULL,
  -- The line, without the spaces around it.
  code TEXT NOT NULL,
  -- Why an agent says that the note doesn't fit. Null when the user said that the code is fine.
  reason TEXT,
  answered_at INTEGER NOT NULL,
  PRIMARY KEY (note, repository, path, code)
) STRICT;

-- How many lines of a file an agent was told about, and how many of those are gone since.
CREATE TABLE note_checks (
  worktree TEXT NOT NULL,
  -- Empty when a commit is checked out.
  branch TEXT NOT NULL,
  note INTEGER NOT NULL REFERENCES notes (id),
  path TEXT NOT NULL,
  found INTEGER NOT NULL,
  fixed INTEGER NOT NULL,
  PRIMARY KEY (worktree, branch, note, path)
) STRICT;

-- What the changes were when an agent last checked them.
CREATE TABLE note_check_times (
  worktree TEXT NOT NULL,
  branch TEXT NOT NULL,
  -- What they were compared with. Compared with something else, other lines are changed.
  base TEXT NOT NULL,
  fingerprint TEXT NOT NULL,
  PRIMARY KEY (worktree, branch)
) STRICT;

-- What changed around the line of a comment before an agent answered it, with a sign in front of each line.
CREATE TABLE comment_fixes (
  comment INTEGER PRIMARY KEY REFERENCES comments (id),
  change TEXT NOT NULL
) STRICT;

-- 1 for what the user asked an agent with a button. It is never held back or posted on a pull request.
ALTER TABLE comments ADD COLUMN is_request INTEGER NOT NULL DEFAULT 0;
-- The comment that it asks something about. Null when it is about none.
ALTER TABLE comments ADD COLUMN asks_about INTEGER REFERENCES comments (id);
