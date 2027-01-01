# Roadmap

The order comes from [docs/idea.md](docs/idea.md).

## 0. Feasibility test (next)

Prove the two least proven parts before building features: the light index and the GPUI window.

- [x] Index huusplat (Java, TypeScript/TSX, SQL), slop-overflow (C#) and Offleash itself (Rust) with tree-sitter, with
      each language described in data files.
- [ ] Follow one call in huusplat from the frontend, through the endpoint, to the database script.
- [x] Index the Spring Framework source to measure speed; huusplat is too small for that.
- [ ] Keep the index on disk: Spring alone takes 272 MB in memory, nearly the whole budget with the window.
- [x] One GPUI screen: a large diff with code colours, Ctrl+click and one comment box, on GPUI Kit's own `Diff`.
- [x] Follow calls through a base class or interface.
- [ ] Usages of a very common name are slow in a huge repository: 1 second for `get` in Spring, during which the
      window waits.
- [ ] Try tree-sitter's PL/SQL support on real packages, once there are any to test with.
- [x] Check that `notify` stops cleanly when a watched folder is deleted.
- [ ] Measure on Windows:

| Measure | Target | Result |
| --- | --- | --- |
| Memory with the window open | Under 300 MB | 119 MB with a 14,800-line diff of slop-overflow; 299 MB with Spring, nearly all of it the index |
| First full index | Under 1 minute | 1.2 s for Spring (9,313 files), 0.14 s for huusplat |
| Update after saving a file | Under 1 second | 72 ms for the busiest file in Spring, without the wait for a pause in the edits |
| Ctrl+click on 50 sampled calls | At least 45 land right or show the right method in a short list | Java 48, C# 48, TypeScript 49; TSX 24 of 25; Rust 48 of 49, on this small repository only |
| Scrolling a 10,000-line diff | No visible stutter | At most 12.4 ms between two draws, on a 14,800-line diff |
| Claude edits, commits and deletes a watched worktree | No failed commands on Claude's side | 0 of 100 commits and 0 of 25 deletes failed, by a script: `cargo run -p offleash-core --release --example watch_trial` |

Measured on 2026-12-22 with `cargo run -p offleash-core --release --example index_trial`, on a PC with 16 threads and files that were
likely still in Windows' file cache. Claude judged the samples by hand. They hold only calls whose name also exists in
the repository. A call into a library counts as right when it leads nowhere. Calls on the result of another call, like
`builder().build()`, are the main misses. C# has since moved to the parser version GPUI Kit uses; 34 calls sampled again
gave 33 right.

The window was measured in a release build at 1920x1080, scrolled by a script through the whole diff at up to 3,000
pixels per step. It timed how often the window was drawn, not what reached the screen.


If the index fails, rethink the click-through first. The window stays GPUI, see
[docs/decisions.md](docs/decisions.md).

## 1. Inbox, live diffs and click-through

For local worktrees.

- [x] Inbox with all worktrees of the added repositories, grouped by ticket, with older ones hidden.
- [x] Search the inbox, and see there how far each review is and what changed since.
- [x] Live view: the newest change on top, new files included, following each edit until you take over.
- [x] Comments move along with their code while it is edited.
- [x] Keep comments after closing a worktree or the window.
- [x] Remove a repository from the inbox. Opening a review adds its repository.
- [x] Back and forward after a jump, also with Alt+Left, Alt+Right and the mouse.
- [x] Old and new code side by side, or below each other.
- [x] A list of changed files, and an explorer with all files of the repository. Both can be searched.
- [x] Generated files come last and folded, by the patterns in the settings.
- [x] Mark files as reviewed. A file comes back when its change is different.
- [x] Show only what changed since the last review of a file, instead of its whole change again.
- [ ] Closing the window leaves the app in the system tray.

## 2. Pull requests

Bitbucket first, then GitHub. Read only.

- [x] Show the status of a branch's pull request on GitHub, through the GitHub CLI.
- [x] Review someone else's pull request from its link. Claude sets it up, and checks and posts the comments afterwards.
- [x] Show what others said on the pull request as notes beside the code. An AI tool fetches them.
- [x] List the pull requests of the inbox, on GitHub and Bitbucket Cloud, and open one with a click.
- [x] Let the user's agent say which ones are ready to review, by the user's own rules.
- [x] Show the description, checks, approvals and newer commits in the review.

## 3. Review in groups

Worked out from the index. It first showed one step for each method; see [docs/decisions.md](docs/decisions.md).

- [x] Groups of whole files, with tests beside the code they cover, callers first, and nothing left out.
- [x] A start page with changed settings, database changes and all groups.
- [x] Review group by group. A file comes back when it changed.
- [x] Small repeated edits, comments, translations and generated files apart, with one tick for each kind.
- [x] Unfold the code above and below a change.
- [x] Open called code right under the line.
- [x] Step from change to change with F7, through all groups.
- [x] Search all changes with Ctrl+F.
- [x] See which commit a line comes from.
- [x] Name files that usually change along with a changed one, but didn't this time.
- [x] Show moved code as moved, also between files.
- [x] Review stacked branches one by one, and choose what to compare with.
- [x] Comment on several lines at once, and open a line in the editor.
- [x] Go from a finished branch to the next one in the stack, or to the comments that are left.
- [x] Hide lines that only changed in spaces. Files with nothing else already have their own group.
- [ ] Show the review progress of each branch in the list of branches.
- [ ] Code that was unfolded folds again when another file in the group is edited. GPUI Kit forgets it.
- [ ] Links on constants. They only follow functions and classes now.
- [ ] Jan judges it on a real ticket: does it review easier than the list of files?
- [ ] Follow a call from the frontend to its endpoint, and from code to the database scripts.

## 4. MCP control and comments

Including while an agent is building.

- [x] An agent reads comments and marks them as handled, through MCP.
- [x] New comments reach Claude Code while it works, through a hook.
- [x] All comments with their answers in one list, also closed ones and ones whose code is no longer a change. The
      inbox shows which worktrees have answers.
- [x] Reply to an answer, and hold comments back to send them together.
- [x] Edit a comment until an agent has seen it.
- [x] An answer that needs the user stands out, and so does a comment that no session will see by itself.
- [x] A comment wakes the session that opened the review after it stopped, and no other one. Tried with two real Claude
      Code sessions in one worktree.
- [x] See which session a review belongs to, and whether it is working, ready for comments, stopped or closed.
- [x] A tab for every review, so several sessions can be reviewed at the same time.
- [ ] Show when a session asks for permission. No hook tells when the answer was given.
- [x] Open the same tabs again after a restart, and a closed one with Ctrl+Shift+T.
- [x] Keep a comment at its place when the agent changes that very line.
- [x] An agent opens Offleash on a worktree, finds other worktrees and switches between them.
- [x] An agent makes, names and reorders the groups of a review, with a note for each.
- [ ] `submit_plan`, `submit_walkthrough` and `find_usages`.

## 5. Several repos in one review

One ticket reads from database script to screen.

## Later

Posting comments to a pull request and approving it.

Looking at more than code, such as games, 3D models and APIs in both versions: [docs/future-views.md](docs/future-views.md),
with the issues in [#130](https://github.com/JtdeGraaf/offleash/issues/130).
