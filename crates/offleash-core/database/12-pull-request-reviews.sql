-- Worktrees with a pull request of someone else. Comments there are held until the user finishes the review.
CREATE TABLE pull_request_reviews (
  worktree TEXT PRIMARY KEY,
  -- The page of the pull request.
  link TEXT NOT NULL
) STRICT;
