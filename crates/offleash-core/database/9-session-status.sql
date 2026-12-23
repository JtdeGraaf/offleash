-- What the session did last: working, stopped or closed. Null when no hook told about it.
ALTER TABLE sessions ADD COLUMN status TEXT;
ALTER TABLE sessions ADD COLUMN status_at INTEGER;
-- The program the session runs in, to notice when it is gone without a word.
ALTER TABLE sessions ADD COLUMN process INTEGER;
-- Whether something waits to wake it up.
ALTER TABLE sessions ADD COLUMN is_listening INTEGER NOT NULL DEFAULT 0;
