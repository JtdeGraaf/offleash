-- The page of a web app that a comment is about, such as '/account'. Null for any other comment. `about` is 'everything' then,
-- `side` tells which version, and `code` is the element the user clicked on.
ALTER TABLE comments ADD COLUMN page TEXT;
-- In pixels of the page.
ALTER TABLE comments ADD COLUMN page_width INTEGER;
