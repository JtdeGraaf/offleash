-- What the user's agent says about pull requests: ready to review by the user, or not yet.
CREATE TABLE pull_request_marks (
  link TEXT PRIMARY KEY,
  is_ready INTEGER NOT NULL,
  -- For the user to read.
  reason TEXT NOT NULL,
  -- The agent only looked at this one.
  head_commit TEXT NOT NULL,
  -- In seconds since 1970.
  marked_at INTEGER NOT NULL
) STRICT;
