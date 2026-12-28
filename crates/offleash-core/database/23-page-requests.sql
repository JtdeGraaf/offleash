-- What agents want from the pages of a web app. The review of the worktree does it and answers.
CREATE TABLE page_requests (
    id INTEGER PRIMARY KEY,
    worktree TEXT NOT NULL,
    request TEXT NOT NULL,
    is_taken INTEGER NOT NULL DEFAULT 0,
    answer TEXT,
    asked_at INTEGER NOT NULL
);

-- A setup of an agent. It waits here until the user takes it over or not.
CREATE TABLE proposed_web_apps (
    repository TEXT NOT NULL,
    folder TEXT NOT NULL,
    setup TEXT NOT NULL,
    PRIMARY KEY (repository, folder)
);
