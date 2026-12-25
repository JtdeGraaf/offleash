<img src="crates/offleash-window/assets/icon/offleash.svg" alt="" width="72">

# Offleash

**Your agents write the code. You still read it.**

Offleash is a light desktop app for following and reviewing what coding agents change. It shows the changes in the order
the code runs instead of by file name: live while an agent works, and again when it is done. You comment on a line, and
the agent that wrote it gets your comment.

There is no AI in the program. It works everything out from git and from the code itself.

![Claude Code adds discount codes to a webshop while Offleash shows every file. A comment on a line is fixed and answered.](docs/images/demo.webp)

*A real session, redrawn from its own messages, with the waiting cut.*

## Who it is for

AI-first developers: you let agents write most of the code, often several at once, and you are still the one who answers
for it. You want to notice a wrong turn while the agent is still building, and to understand a change before it is merged.

It is not for vibe coding. If you don't look at the code, Offleash has nothing to show you.

**Status:** a prototype, made for Claude Code. Other AI tools can open reviews and read comments through MCP, but don't
get new comments by themselves. Linux support is new and was not tried on a real PC yet.

## Install

1. Download the program from the [releases](https://github.com/JtdeGraaf/offleash/releases). There is no Linux download
   yet, so [build it yourself](#build-it-yourself) there.
2. Follow the [install guide](docs/install.md). It has a prompt that lets Claude Code connect itself.
3. Start a new Claude session, so it knows Offleash.

## How to use it

### 1. Open your work

In a Claude session in one of your repositories, ask:

> open this in Offleash

Offleash opens on the worktree Claude works in. You can also start Offleash yourself and click "Add repository". The inbox
then lists all worktrees of that repository, grouped by ticket.

### 2. Watch while the agent builds

Changes appear about a second after the agent saves them. Turn on "Follow" to jump to every edit. Offleash only reads the
worktree, so it never gets in the agent's way.

### 3. Review it in reading order

Click "Start reviewing". The changes are split into groups that belong together, in the order to read them, with
translations, documentation and generated files apart.

- Click an underlined name to see the code it leads to, right under the line.
- F7 goes to the next change.
- "Reviewed, next" (Alt+Enter) marks the group and goes on. A file that changes after that is marked "changed again".

Do the groups not fit? Ask Claude: "group this review by feature".

### 4. Comment, and let the agent fix it

Point at a line, click the plus button and write.

- **Enter** sends the comment now.
- **Ctrl+Enter** holds it, until you click "Send comments" to send them all together.

With the [hooks](#how-it-connects-to-claude-code), Claude gets it by itself. Without them, tell Claude: "handle my Offleash comments". Its
answer shows at your comment, and the fix in the changes. An answer in orange needs you.

### What to ask Claude

| Ask | What happens |
| --- | --- |
| "open this in Offleash" | Shows the worktree Claude works in |
| "show me the worktree of ABC-142" | Finds a worktree by ticket, branch or repository |
| "handle my Offleash comments" | Reads your comments and works on them |
| "group this review by feature" | Replaces the groups with its own |
| "review https://github.com/a/b/pull/7 in Offleash" | Fetches a pull request and opens it |

### Languages

Links from a name to its code work in Java, TypeScript, C# and Rust. Files in other languages show up too, without those
links.

## How it connects to Claude Code

There are two connections. The [install guide](docs/install.md) sets up both.

**The MCP server lets Claude use Offleash.** Claude Code starts `offleash mcp` by itself and gets these tools:

| Tool | What Claude does with it |
| --- | --- |
| `open_review` | Opens a worktree or pull request, and starts Offleash when it is closed |
| `list_worktrees` | Finds a worktree by ticket, branch or repository |
| `get_comments` | Reads your open comments |
| `resolve_comment` | Answers a comment, and says whether it needs you |
| `get_groups`, `set_groups` | Reads the groups of a review, and replaces them with its own |
| `set_pull_request_comments` | Shows what others said on a pull request as notes |

This is enough to use Offleash. You only have to tell Claude when there are comments: "handle my Offleash comments".

**The hooks bring your comments to Claude without asking.** They are optional. A hook is a command that Claude Code runs
at a fixed moment, here `offleash hook` or `offleash wait`:

| Hook | What it does |
| --- | --- |
| `UserPromptSubmit`, `PostToolBatch` | While Claude works: hands over new comments at its next step |
| `Stop` | When Claude is done: hands over new comments, then waits, so a later comment wakes Claude up |
| `StopFailure`, `Interrupt`, `SessionEnd` | Only update the status you see in the tab |

A comment goes to the session that opened the review. When no session did, it goes to the next one that works in that
worktree. The hooks run in all your projects, and say nothing when there is no comment.

To check both, run `claude mcp list` in a terminal: `offleash` should be connected. In a Claude session, `/hooks` lists
the hooks. Sessions that were already open have to be started again.

**Another AI tool** can use the same server when it supports MCP. Most take something like this, with your own path:

```json
{ "mcpServers": { "offleash": { "command": "C:/Users/<you>/.offleash/offleash.exe", "args": ["mcp"] } } }
```

The hooks only work in Claude Code.

## Review a pull request

Give Claude the link: "review https://github.com/a/b/pull/7 in Offleash". The install guide also installs the
skill for it, `offleash-pr`. Claude fetches the pull request into its own worktree, without a branch, and opens it.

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

A session that is done waits a week at most for your comments.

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

## Build it yourself

You need git and [Rust](https://rustup.rs/). On Windows also the Visual Studio Build Tools with the "Desktop development
with C++" workload, and on Linux a C compiler and the libraries that `.github/workflows/ci.yml` installs.
`rust-toolchain.toml` picks the Rust version.

```
cargo run
cargo test --workspace
```

The first build compiles GPUI and takes a while. To install what you built, run this, and again after every change you
want to use:

```
bash scripts/install.sh
```

Then let Claude Code use it in all your projects, with the full path to the program. On Linux that is
`/home/<you>/.cargo/bin/offleash`.

```
claude mcp add --scope user offleash -- C:/Users/<you>/.cargo/bin/offleash.exe mcp
```

For the hooks, copy the `hooks` part of `.claude/settings.json` to `~/.claude/settings.json`.

For a release, set `version` in `Cargo.toml`, commit and push. When CI is green, push a tag with the same number, such as
`0.1.0`. GitHub then makes a release for Windows and Linux. It tests again when CI did not pass for that commit.
`bash scripts/package.sh` packs the one for your own system.

## Documents

- [The idea and tech stack](docs/idea.md)
- [Product](PRODUCT.md) and [design](DESIGN.md)
- [Architecture](docs/architecture.md)
- [Decisions](docs/decisions.md)
- [Roadmap](ROADMAP.md)

## License

[Apache License 2.0](LICENSE).
