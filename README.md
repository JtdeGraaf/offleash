<img src="crates/offleash-window/assets/icon/offleash.svg" alt="" width="72">

# Offleash

A light desktop app for Windows and Linux that shows code changes in the order the code runs: live while an agent builds them, and
again when they are ready for review. It opens local worktrees and pull requests from Bitbucket and GitHub.

There is no AI in the program. AI tools can control it from outside through MCP.

**Status:** a prototype. See [ROADMAP.md](ROADMAP.md).

To use it without building it, see [Install Offleash](docs/install.md).

## Build and run

You need git and [Rust](https://rustup.rs/). On Windows also the Visual Studio Build Tools with the "Desktop development
with C++" workload, and on Linux a C compiler and the libraries that `.github/workflows/ci.yml` installs. `rust-toolchain.toml` picks the Rust version.

```
cargo run
cargo test --workspace
```

The first build compiles GPUI and takes a while.

For a release, set `version` in `Cargo.toml`, commit and push. When CI is green, push a tag with the same number, such as
`0.1.0`. GitHub then makes a release for Windows and Linux. It tests again when CI did not pass for that commit. `bash scripts/package.sh` packs the one for your own system.

## Documents

- [The idea and tech stack](docs/idea.md)
- [Product](PRODUCT.md) and [design](DESIGN.md)
- [Architecture](docs/architecture.md)
- [Decisions](docs/decisions.md)
- [Roadmap](ROADMAP.md)

## Connect Claude Code

Install the program first, and again after every change you want to use:

```
bash scripts/install.sh
```

Then let Claude Code use it in all your projects, with the full path to the program:

```
claude mcp add --scope user offleash -- C:/Users/<you>/.cargo/bin/offleash.exe mcp
```

On Linux that is `/home/<you>/.cargo/bin/offleash`.

Claude can now open Offleash on the worktree it works in, find and show another worktree, and read and handle your
comments. This also works while Offleash is closed. Ask for example "open this in Offleash", "show me the worktree of
HUUS-142", "handle my Offleash comments" or "group this review by feature".

Optional: hooks hand new comments to Claude by themselves. This repository has them in `.claude/settings.json`; copy the
`hooks` part to `~/.claude/settings.json` to have them everywhere. Claude then gets a comment at its next step. After it
stopped, `offleash wait` keeps waiting for a week at most: when you comment on a review that session opened, it wakes up
and goes on. No other session does.

## Review a pull request

Give Claude the link: "review https://github.com/a/b/pull/7 in Offleash". `scripts/install.sh` also installs the skill
for it, `offleash-pr`. Claude fetches the pull request into its own worktree, without a branch, and opens it.

For someone else's pull request, the bar above the review says so. Your comments then stay in Offleash until you click
"Finish review". Claude checks them, posts the ones that are right as one review from your account, and answers the ones
it doubts. Reply "post it anyway" and finish the review again to have it posted. Claude never approves or requests
changes. That it doesn't change the code is an instruction to Claude; that it gets no comment before you finish is not:
Offleash keeps them. The cross next to the text makes it your own work, and only you can do that.

What others already said on it comes along as notes, also on your own pull request. A small mark beside the line
number is all you see of them in the code. Point at it to see who said what, and click it to read the whole discussion.
The Comments list has them all, also the resolved ones and those about the pull request as a whole. They never go to
Claude as work, and are as old as the last time Claude fetched them.

## Several sessions at once

Every review has its own tab, with the name the AI session gave itself. The last session that opens a worktree gets its
comments. A review that an agent opens while you are reading another one waits in a tab marked "new". With the hooks, a
tab also shows what its session does, unless there are answers for you to read. An answer in orange needs you: Claude
didn't do what you asked, doubts it, or wants you to decide.

| Status | What happens with a comment |
| --- | --- |
| working | The agent gets it at its next step |
| ready | The agent is done for now, and the comment wakes it up |
| stopped | The agent gets it when you tell it to go on |
| closed | It waits until the session is opened again, or another agent opens the review |

## Pull requests on GitHub

The inbox and the review show the pull request of a branch: its number, and whether checks failed, someone asked for
changes, and so on. Offleash asks the [GitHub CLI](https://cli.github.com) for it, so log in there once with
`gh auth login`. It never sees your password or token. Without the GitHub CLI, or for a repository that is not on GitHub,
it shows nothing.

## Stacked branches

The two lists at the top of a review choose the branch, and what it is compared with. A branch starts out compared with
the one it is stacked on, like its pull request. Branches without a worktree work too, but don't update live.

## Keys in a review

| Key | What it does |
| --- | --- |
| F7, Shift+F7 | Next and previous change |
| Alt+Enter | Mark the group as reviewed and go to the next |
| Alt+Up, Alt+Down | Previous and next group |
| Alt+Left, Alt+Right | Back and forward |
| Alt+C | Comment on the change you stepped to |
| F4 | Open the line in your editor |
| Enter, Ctrl+Enter in a comment | Send it now, or hold it until you send them all |
| Ctrl+F, then Enter or F3 | Search all changes, or the code you opened |
| Click on an underlined name | Show the code it leads to under the line |
| Ctrl+click on an underlined name | Go to that code |
| Click on a line number | Show the commits that changed the line |
| Shift+click on another line number | Select the lines between, to comment on all of them |
| Escape | Close what is open |
| Ctrl+Tab, Ctrl+Shift+Tab | Next and previous tab |
| Ctrl+W, Ctrl+Shift+T | Close the tab, and open the last closed one again |

## Your editor

F4 and "Edit" open Visual Studio Code. For another editor, add it to `settings.json` in
`%APPDATA%\Offleash`, or on Linux in `~/.local/share/Offleash`. For Rider:

```json
"editor": {
  "program": "C:/Program Files/JetBrains/JetBrains Rider 2026.1/bin/rider64.exe",
  "arguments": ["--line", "{line}", "{path}"]
}
```

## Your AI sessions

A click on the status of a session opens it in the Claude app. A session that is busy in a terminal has to stop first.
Claude doesn't document this link; if it changes, change `sessionLink` in the same file.

## From a terminal

`offleash` opens the inbox, and `offleash open <worktree folder> [<base branch or commit>]` a worktree. Both use the
window that is already open.

## License

[Apache License 2.0](LICENSE).
