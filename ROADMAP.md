# Roadmap

The order comes from [docs/idea.md](docs/idea.md).

## 0. Feasibility test (next)

Prove the two least proven parts before building features: the light index and the GPUI window.

- [ ] Index huusplat (Java, TypeScript/TSX, SQL), slop-overflow (C#) and Offleash itself (Rust) with tree-sitter, with
      each language described in data files.
- [ ] Follow one call in huusplat from the frontend, through the endpoint, to the database script.
- [ ] Index the Spring Framework source to measure speed; huusplat is too small for that.
- [ ] One GPUI screen: a large diff with code colours, Ctrl+click and one comment box. Try GPUI Kit's own `Diff`
      component first.
- [ ] Try tree-sitter's PL/SQL support on real packages, once there are any to test with.
- [ ] Check that `notify` stops cleanly when a watched folder is deleted.
- [ ] Measure on Windows:

| Measure | Target | Result |
| --- | --- | --- |
| Memory with the window open | Under 300 MB | |
| First full index | Under 1 minute | |
| Update after saving a file | Under 1 second | |
| Ctrl+click on 50 sampled calls | At least 45 land right or show the right method in a short list | |
| Scrolling a 10,000-line diff | No visible stutter | |
| Claude edits, commits and deletes a watched worktree | No failed commands on Claude's side | |

If only the GPUI screen fails, build the same screen in Tauri and compare. If the index fails, rethink the
click-through first.

## 1. Inbox, live diffs and click-through

For local worktrees.

## 2. Pull requests

Bitbucket first, then GitHub. Read only.

## 3. Flow order

Worked out from the index. Before starting, write the order for one real ticket by hand and check that it makes the
review easier.

## 4. MCP control and comments

Including while an agent is building.

## 5. Several repos in one review

One ticket reads from database script to screen.

## Later

Posting comments to a pull request and approving it.
