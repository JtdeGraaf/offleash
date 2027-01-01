-- Worktrees that Offleash made to show a pull request, also one of the user.
CREATE TABLE opened_pull_requests (
  worktree TEXT PRIMARY KEY,
  -- The page of the pull request.
  link TEXT NOT NULL
) STRICT;
