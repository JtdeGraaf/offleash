-- What Offleash told the user, so a closed message can be read again.
CREATE TABLE messages (
  text TEXT PRIMARY KEY,
  told_at INTEGER NOT NULL
) STRICT;
