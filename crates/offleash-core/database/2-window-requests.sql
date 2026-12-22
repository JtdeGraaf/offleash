-- What the window is asked to show. There is only the latest one.
CREATE TABLE window_request (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  -- Null only asks for the window itself.
  worktree TEXT,
  -- Null means the main branch of the repository.
  base TEXT,
  path TEXT,
  line INTEGER
) STRICT;
