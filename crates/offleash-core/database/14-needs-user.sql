-- The agent did not do what the comment asks, or doubts it, so the user has to decide.
ALTER TABLE comments ADD COLUMN needs_user INTEGER NOT NULL DEFAULT 0;
