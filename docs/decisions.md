# Decisions

Settled choices and why, so they aren't reopened by accident. Newest first. To change one, add a new entry that
replaces it instead of editing the old one.

## 2026-12-22 · Exact versions for GPUI Kit and Rust

`gpui-kit` is pinned to `=1.1.0` and Rust to the version in `rust-toolchain.toml`. Dependabot skips `gpui-kit`.
**Why:** GPUI has many breaking changes, and GPUI Kit's minor releases can pass them on. Upgrades happen on purpose.

## 2026-12-22 · Rust with GPUI, Tauri as the fallback

One language for the whole app, with GPUI Kit for the window. The feasibility test decides whether the window stays.
**Why:** the app stays open all day next to several Claude sessions, so it has to be light. See
[idea.md](idea.md#tech-stack) for the alternatives.

## 2026-12-22 · No AI in the program

No model, prompts or AI keys, and no calls to an AI service. AI tools connect from outside through MCP, and every
feature also works by hand.

## 2026-12-22 · Watched worktrees are read only

The app never changes a worktree's files, branch or staging area, and never takes a git lock in it.
**Why:** in a trial, checking a worktree with plain git commands made 13 of 25 commits fail. With
`--no-optional-locks`, all 25 succeeded.
