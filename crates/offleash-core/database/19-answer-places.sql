-- The lines an agent changed for an answer. A comment can have several answers, counted from 0.
CREATE TABLE answer_places (
  comment INTEGER NOT NULL REFERENCES comments (id),
  answer INTEGER NOT NULL,
  position INTEGER NOT NULL,
  path TEXT NOT NULL,
  line INTEGER NOT NULL,
  code TEXT NOT NULL,
  PRIMARY KEY (comment, answer, position)
) STRICT;
