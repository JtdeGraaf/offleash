-- The program that waits to wake the session, to notice when it is gone without a word.
ALTER TABLE sessions ADD COLUMN waiting_process INTEGER;
ALTER TABLE sessions ADD COLUMN waiting_since INTEGER;
ALTER TABLE sessions DROP COLUMN is_listening;
