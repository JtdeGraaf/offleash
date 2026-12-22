# Architecture

```
crates/
  offleash-core/     everything the app knows and does; no window library
  offleash-window/   the GPUI window; builds the `offleash` program
```

- **`offleash-window` depends on `offleash-core`, never the other way round.** The core has to keep running in the
  system tray without a window, and has to survive a switch to Tauri.
- **The window only shows and forwards.** Rules, git, parsing, storage and MCP belong in the core.
- **`gpui-kit` is the only window dependency.** It brings the matching GPUI with it, so don't add `gpui` separately.

The window doesn't use the core yet; that dependency arrives with the first real screen.

## Reading worktrees

An agent may be working in any worktree the app watches, so:

- Every git command goes through `read_git` in `crates/offleash-core/src/git.rs`, which adds `--no-optional-locks`.
  Only pass it commands that read. Pull request fetches write to the clone and will need their own function.
- Read a file and close it at once.
- Stop watching a folder as soon as it is gone.
- Comments, plans and the index live in the app's own data folder.

## Tests

Core tests run the real `git` on temporary repositories. Fake only what is outside this PC, like the Bitbucket and
GitHub APIs.
