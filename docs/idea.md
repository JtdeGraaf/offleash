# Offleash: idea and tech stack

Dec 22, 2026 · @Jan

## The idea

This was the first plan. Some of it was built in another way: a review now has groups of whole files instead of the order the code runs. The [decisions](decisions.md) are newer than this page.

Offleash is a light desktop app that shows code changes in the order the code runs, live while they are being built and again when they are ready for review. It opens local worktrees and existing pull requests from Bitbucket and GitHub.

The name says how it works: the AI runs free, and you keep watching. The app never holds it back or changes its work.

It solves three problems:

- **Pull request diffs are hard to follow.** Files are listed by path, so the reader has to work out the flow from controller to service to query.
- **Work is spread over many worktrees.** Running several agents at once can leave more than a hundred worktrees across a few repos. Opening each one in an IDE is not workable.
- **Agents write code out of sight.** The first real look is often the finished pull request, when changing direction is expensive.

Three requirements shape the design:

- **No AI in the program.** It contains no model, prompts or AI keys, and never calls an AI service. Everything it works out comes from git and from parsing the code.
- **Controllable by AI.** Claude or any other tool that supports MCP can open, order and annotate a review from outside. Every feature also works by hand.
- **Fast and light.** It must stay open all day next to several running Claude sessions.

## What you see

**Inbox.** All worktrees of the repos you point it at, wherever they are on disk, plus the open pull requests on Bitbucket and GitHub. They are grouped by the ticket key in the branch name, so a ticket with work in three repos is one entry. Active work is on top; worktrees without recent changes are hidden by default.

**Live view.** The newest change is on top and appears within a second or so of a save. Follow mode jumps to each edit and pauses as soon as you scroll. If the agent submitted a plan, its steps fill in as it works, and edits outside the plan stand out.

**Review view.** The changes are split into steps that follow the flow, such as endpoint, service, query and database script, with tests next to the code they cover. After a fix, only the affected steps are marked as changed.

**Comments.** Click a line and type. Comments are stored locally, and an agent can read them, fix the code and mark them as handled.

## Watch while Claude works

You can keep a worktree open in the live view while Claude edits, commits or deletes it. The app is a silent observer and must never get in the way:

- **Read only.** It never changes files, the branch or the staging area of a worktree. Comments and plans are stored in the app’s own data folder.
- **No git locks.** Every git command that reads a worktree runs with `--no-optional-locks`. Without it, a plain `git status` can briefly lock the worktree and make Claude’s commit fail.
- **No open files.** It reads a file, closes it and waits for a short pause in the edits before updating the view.
- **Commits do not empty the view.** It shows everything since the branch started, so changes stay visible after Claude commits them.
- **Deleted worktrees close cleanly.** The app stops watching at once and keeps your comments.

A small trial on Windows confirmed the lock problem. A script made 25 rounds of edits and commits while another process checked the same worktree continuously. With plain git commands, 13 of the 25 commits failed. With `--no-optional-locks`, all 25 succeeded. The watched worktree could be deleted in both cases.

## Flow order without AI

The app works out the order from the code itself. It starts at changed methods that no other changed method calls, then follows the calls down to the other changes.

- **Between repos,** it matches endpoint paths from frontend to backend, and table and package names from Java to the database scripts.
- **An agent can send a better order** or add notes. These are optional, marked as coming from outside, and can be switched off.
- **Nothing is hidden.** The code always comes from git, and any change without a place is listed under “Not in the flow”.

## Click through the code

Navigation works as in IntelliJ, inside the diff and in unchanged code:

- **Click** a call to see the method under the line, or a method name to see its usages. **Ctrl+click** goes there.
- **Peek** at code without leaving the diff, with back and forward.
- **Callers on each changed method,** such as “5 callers, 2 not in this diff”. This points to code the change might break.
- **Missing tests:** a mark on changed methods that no test calls directly.

This uses a light index of names and calls, not a full Java language server. A language server can take 1 GB or more per project, which does not work across this many worktrees. There is one index per repo, plus the changed files of each worktree.

The price is some accuracy: when a name is ambiguous, the app shows a short list. Lombok getters need special handling because they are not in the source.

## Existing pull requests

A pull request from Bitbucket Cloud or GitHub opens in the same review view, with the same flow order and click-through.

- **From the inbox or by link:** pick one from the list, or paste its address.
- **No checkout:** the app fetches the branch into the existing clone, so your worktrees stay as they are.
- **Existing comments** from the pull request are shown on their lines.
- **Access to GitHub** goes through the GitHub CLI, which keeps the login. For Bitbucket this is still open.

**Out of scope for now:** posting comments to a pull request and approving it. The app only reads pull requests.

Both are planned for later, so the first version already prepares for them:

- **Comments keep their exact place:** repo, commit, file, line and side of the diff. A local comment can then be posted later without converting it.
- **Comments have a status and a link to the original,** so a posted comment is not posted twice.
- **Bitbucket and GitHub code sits behind one shared layer,** where posting and approving can be added.
- **Tokens are read-only for now.** Posting will need a token with more rights, which you give on purpose.
- **Posting and approving stay with you.** An AI tool may prepare a comment through MCP, but only a click in the app sends it.

## How an AI tool controls it

The app offers an MCP server on this PC. Claude, or another tool, connects to it and does its thinking on its own side; the app only stores and shows what it receives.

| MCP tool | What it does |
| --- | --- |
| `open_review` | Opens a ticket, worktree or pull request at a step, file or line |
| `submit_plan` | Sends the steps the agent intends to build |
| `submit_walkthrough` | Sends a review order and notes |
| `find_usages` | Returns the callers of a method from the index |
| `get_comments` | Reads the open comments |
| `resolve_comment` | Marks a comment as handled |

A [Claude Code hook](https://code.claude.com/docs/en/hooks) that runs after each edit tells the app which session made it. Its reply can carry new comments, which Claude reads on its next step, so you can steer it while it is building.

Once Claude has stopped, a comment wakes the session that opened the review, and no other.

## Tech stack

Use Rust for the whole app, with GPUI and GPUI Kit for the window. [GPUI](https://gpui.rs/) is the open source window library made for the Zed code editor. [GPUI Kit](https://github.com/longbridge/gpui-kit) adds ready-made parts, including a code editor with colours and fast long lists.

GPUI draws the window itself, without a browser engine. That does not guarantee low memory use, so the first test measures it. Tauri with React is the fallback.

The core is kept separate from the window, so changing the window library does not affect the rest. Closing the window leaves only the core running in the system tray.

*Diagram: AI tools stay outside the app and control it through MCP (Offleash architecture)*

+ Claude or other AI · Optional · Writes the code
+ Worktrees · Local work in all repos
+ Bitbucket, GitHub · Existing pull requests
+ Offleash core
  + Rust, no AI inside
  + Finds worktrees
  + Watches active ones
  + Reads diffs from git
  + Indexes the code
  + Works out flow order
  + Stores comments
  + Offers the MCP tools
+ App window
  + GPUI and GPUI Kit
  + Inbox
  + Live view
  + Review view
  + Click-through
+ Claude or other AI ↔ Offleash core: MCP, hook
+ Claude or other AI → Worktrees: edits files
+ Worktrees → Offleash core: changes
+ Bitbucket, GitHub → Offleash core: branches
+ Offleash core → App window: live updates
+ App window → Offleash core: comments

| Part | Choice | Why |
| --- | --- | --- |
| Core | Rust | Fast indexing and file watching with little memory |
| Window | GPUI with GPUI Kit 1.x | Built for code editors; one language for the whole app |
| Code index | tree-sitter | Fast parser for many languages; GPUI Kit uses it for code colours too |
| Git | The installed `git` command | Handles worktrees and uncommitted changes exactly as git does |
| File watching | `notify` | Common Rust library; only active worktrees are watched |
| Pull requests | Bitbucket and GitHub REST APIs | For the list and comments; the code itself comes through git |
| MCP | Official Rust SDK, over local HTTP | All sessions share the one running app |
| Storage | SQLite | Keeps the index on disk instead of in memory |

Four alternatives were considered:

- **Tauri with React:** the fallback. Quicker to build, with ready-made diff components, but it runs a browser engine.

* **TypeScript with Node:** quicker to build, but less suited to indexing many repos within a small memory budget.
* **Java and Spring Boot:** a mature choice, but heavier to keep running all day.
* **IntelliJ plugin:** has the best click-through, but ties the tool to the IDE it is meant to replace.

Rust has a cost: builds are slower, and it still has to be installed.

Five technical points need care from the start:

- **Breaking changes in GPUI.** Its [release notes](https://gpui.rs/docs/reference/release-notes/) already list 47 for the version after 0.3.0. GPUI Kit promises a stable API of its own until 2.0, but GPUI changes can still come through in its minor releases. Pin exact versions and upgrade only on purpose.
- **Text selection and search.** Selecting across diff lines, searching and comment boxes between lines may need work that a browser gives for free.
- **PL/SQL parsing.** Support in tree-sitter has to be tested on the real packages. Plain text search is the fallback.
- **Watching deleted folders.** In the trial, the test watcher reported millions of events, probably after the worktree was deleted. The app must stop watching as soon as a folder is gone, and `notify` still has to be tested for this.
- **Local access.** The MCP server must accept connections from this PC only and reject requests from websites, because it exposes source code.

## Build order

Start with a small test, because the light index and the GPUI window are the least proven parts. Index one large Java repo, then build one GPUI screen: a large diff with code colours, Ctrl+click and one comment box. Measure it on Windows against these proposed targets:

| Measure | Target |
| --- | --- |
| Memory with the window open | Under 300 MB |
| First full index | Under 1 minute |
| Update after saving a file | Under 1 second |
| Ctrl+click on 50 sampled calls | At least 45 land right or show the right method in a short list |
| Scrolling a 10,000-line diff | No visible stutter |
| Claude edits, commits and deletes a watched worktree | No failed commands on Claude’s side |

If only the GPUI screen fails, build the same screen in Tauri and compare. If the index fails, rethink the click-through first. Once both pass, build in this order:

1. **Inbox, live diffs and click-through** for local worktrees.
2. **Pull requests** from Bitbucket, then GitHub.
3. **Flow order** worked out from the index.
4. **MCP control and comments,** including while an agent is building.
5. **Several repos in one review,** so one ticket reads from database script to screen.

Before step 3, write the order for one real ticket by hand and check that it makes the review easier.

## Existing tools

None of these four describes a live view across many worktrees, or one review that spans several repos. This is based on their project pages; none has been run yet.

| Tool | License | Flow order | Comments to an agent | Windows |
| --- | --- | --- | --- | --- |
| [difit](https://github.com/yoshiko-pg/difit) | MIT | Not mentioned | Copy as a prompt | Not mentioned |
| [diffity](https://github.com/nilbuild/diffity) | MIT | Not mentioned | Yes, agent reads and resolves them | No, Mac and Linux only |
| [Codiff](https://github.com/xortive/codiff) (a fork) | To check | Yes, AI walkthrough | Copy as Markdown | Yes |
| [LaReview](https://github.com/puemos/lareview) | Apache-2.0 or MIT | Yes, grouped by flow and risk | Not mentioned | Only through WSL2 |

The recommendation is to start fresh. **LaReview** is the closest in technology, because its core is also Rust, but AI agents are part of how it works and it does not list native Windows support. Its license allows reusing parts. **Codiff** is still useful to try the flow order idea, because it runs on Windows.
