-- What several reviews are together, such as a ticket with work in several repositories: the same number means the same tab.
-- Null for a review on its own.
ALTER TABLE open_tabs ADD COLUMN together INTEGER;
ALTER TABLE open_tabs ADD COLUMN together_title TEXT;
-- The other worktrees to show together with this one, as a JSON list.
ALTER TABLE window_requests ADD COLUMN together TEXT NOT NULL DEFAULT '[]';
