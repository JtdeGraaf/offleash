# Product

<!-- impeccable:product-schema 1 -->

## Platform

adaptive

A native desktop app for Windows and Linux, not a website and not a mobile app. The schema has no value for desktop.

## Users

Jan first: a developer who runs several Claude sessions at once, across many worktrees and a few repos. Colleagues or
the public may follow later, so the app should be clean enough to share.

## Product Purpose

Follow and review code that agents write, without opening an IDE per worktree. Success is noticing a wrong turn while
the agent is still building, and reading a finished change without puzzling out what belongs together.

## Positioning

Changes appear live while they are being built, and for a review in groups of files that belong together, with callers
first. The groups come from git and from parsing the code; there is no AI in the program.

## Operating Context

Open all day next to running Claude sessions. Depending on the work, it sits in a narrow window beside a terminal or
IDE, or fills the screen for a review. Three views: inbox, live view and review view.

## Capabilities and Constraints

- Rust with GPUI Kit.
- Under 300 MB of memory with the window open, and no visible stutter in a 10,000-line diff.
- Languages: Java, TypeScript/TSX, C# and Rust, plus SQL and PL/SQL scripts.
- Watched worktrees are read only.
- Terms: worktree, ticket, group, comment, overview.
- Posting to and approving pull requests is out of scope for now.

## Evidence on Hand

The [demo](docs/images/demo.webp) and the screenshots in pull requests show the app. Example content for designs must be marked as made up.

## Product Principles

- Never get in the agent's way.
- Never hide a change: every changed file is in a group, and when in doubt it counts as code.
- Works at a glance and in depth, in a narrow window and full screen.
- Everything works by hand; AI control is an extra.
