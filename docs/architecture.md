# Architecture

```
crates/
  offleash-core/     everything the app knows and does; no window library
  offleash-window/   the GPUI window; builds the `offleash` program
```

- **`offleash-window` depends on `offleash-core`, never the other way round.** The core has to keep running in the
  system tray without a window, and stays testable without one.
- **The window only shows and forwards.** Rules, git, parsing, storage and MCP belong in the core.
- **`gpui-kit` is the only window dependency.** It brings the matching GPUI with it, so don't add `gpui` separately.

## The review screen

The inbox opens it, or `offleash open <folder> [<base branch or commit>]`. `shell.rs` switches between the two. `review.rs`
reads the changes and the index in the background, takes over new edits and follows links, its folder `review/` has the live data, the steps, moving through
the code and drawing. `peek.rs` shows code that isn't among the changes, and `comments.rs` holds the comments, and `comments/line.rs` keeps
each one at its line. `side_panel.rs` lists
the changes and all files, and only tells the review what was chosen. `history.rs` remembers places to go back to. GPUI Kit's
`Diff` draws all code, also unchanged code.

## Comments and AI tools

Offleash passes comments on. It never starts, prompts or chats with an AI.

- `database.rs` opens `offleash.db` in the app's own data folder. The window, the MCP helper and the hook are separate
  programs that each open it. The window notices what the others save by asking SQLite for its data version.
- `offleash mcp` is the MCP server. An AI tool starts one for each session and talks to it over standard input and
  output, so there is no port, and it works while the window is closed.
- `window.rs` is how others reach the window: they save a request, and start the program when nobody holds
  `window.lock`. The window never switches away from a comment that isn't saved yet.
- `offleash hook` answers a Claude Code hook with the comments Claude has not seen yet. Every comment is handed over
  once, and never to a subagent.
- What an AI tool reads is in `crates/offleash-core/agent-texts` and the tool descriptions in `mcp.rs`.

## Using the window from a script

Build with `--features driver` and set `GPUI_KIT_DRIVER=stdin`. The window then takes commands such as `click`,
`scroll` and `screenshot`, one per line. Set `OFFLEASH_DATA` to a test folder to
keep your own settings out of it. With this
feature every frame draws everything again, so timings come out slower than in the real program. Never ship a build with this feature: any program of the same user could
control it.

## Data files

If something can be data, it is data. Code holds the rules and reads the values.

| What | Where |
| --- | --- |
| Colours, fonts, corner radius, code colours | `crates/offleash-window/assets/themes/*.json`, in GPUI Kit's theme format |
| Text the user reads | `crates/offleash-window/locales/*.yml` |
| Languages | One folder per language in `crates/offleash-core/languages`: file extensions, naming habits and tree-sitter queries that find methods, calls and variables. Test file patterns follow with the missing tests mark |
| Settings and limits | Defaults in `crates/offleash-core/default-settings.json`; the user's own values win, from `%APPDATA%\Offleash\settings.json` |

A new language needs its parser crate added and registered, plus its data folder. The index and flow order must never
name a language.

Data files are built into the program. Each one has a test that fails on a mistake in the file, because GPUI Kit
silently skips theme settings it doesn't know.

## The code index

`symbols.rs` reads one file: its types, methods, calls and the types of its variables. `index.rs` combines the files of
a repository and works out where a call leads:

1. A new object leads to its constructor, or to the class when it has none.
2. A call on the object itself leads to its own class, then to the same file.
3. A call on a variable leads to the type of that variable. A type from a library leads nowhere.
4. Anything else gives every method with that name, as a list to choose from.

A type without the method itself passes the call on to the closest type it extends or implements. Usages of a method
include calls through those types, and through types that override it.

While a worktree is open, the index reads every file that changed on disk again, not only the changed files on screen:
a merge also moves code the links lead to.

`cargo run --release --example index_trial -- <folder>` measures it on a real repository and shows 50 calls to judge.

## Flow order

`flow.rs` turns the changes into steps, only from the code index and the patches:

1. A step is a changed method, with the changed helpers in its file that only it calls.
2. Steps start at methods no other changed method calls, the longest flow first, and follow the calls down. A call to an
   interface continues in the classes that implement it.
3. A test goes with the first step it calls. What makes a file or function a test is in the language's data files.
4. Imports, fields and the like go with the first step in their file.
5. A step can be unfolded up to the next change of another step. Showing that one too would make the line numbers
   wrong.
6. Everything else is "Not in the flow". A test checks that every changed line is shown exactly once.

A wrong warning is worse than none. Only calls that surely go to a method count as callers, and "no test" shows only
when not even a possible test call exists.

`cargo run --release --example flow_trial -- <folder> <base>` prints the order of a real change, to judge by hand.

## Reading worktrees

An agent may be working in any worktree the app watches, so:

- Every git command goes through `read_git` in `crates/offleash-core/src/git.rs`, which adds `--no-optional-locks`.
  Only pass it commands that read. Pull request fetches write to the clone and will need their own function.
- Read a file and close it at once.
- `watch.rs` waits for a short pause in the edits before anything is read. While files are only being deleted it keeps
  waiting, because a git command running in a folder stops Windows from deleting it.
- After a change here, run `cargo run --release --example watch_trial -- inbox`. No command may fail.
- Stop watching a folder as soon as it is gone.
- Comments, plans and the index live in the app's own data folder.

## Errors and texts

- An error in the core has an English message for AI tools and the terminal. The window never shows that one:
  `error_text.rs` gives every error its text from the text file.
- A test fails when a text is used but not written, or written but not used.
- Typed text and closed comments are never lost in one click. The reader gets a warning or an undo.

## Tests

Core tests run the real `git` on temporary repositories. Fake only what is outside this PC, like the Bitbucket and
GitHub APIs.
