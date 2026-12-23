-- What the window is asked to show, the oldest first. Several sessions can ask while it still starts.
CREATE TABLE window_requests (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  -- Null only asks for the window itself.
  worktree TEXT,
  -- Null means the branch it is stacked on, or else the main branch.
  base TEXT,
  path TEXT,
  line INTEGER
) STRICT;
DROP TABLE window_request;
