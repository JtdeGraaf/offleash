-- What a comment is about: 'lines', 'file' or 'everything'. What it has no use for, such as the line, stays empty.
ALTER TABLE comments ADD COLUMN about TEXT NOT NULL DEFAULT 'lines'
  CHECK (about IN ('lines', 'file', 'everything'));
