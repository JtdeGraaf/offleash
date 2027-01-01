# Offleash

A light Windows desktop app that shows code changes in the order the code runs, live and in review. Rust, with GPUI
Kit for the window.

## Read before working

1. [docs/idea.md](docs/idea.md): what the app is and why.
2. [docs/architecture.md](docs/architecture.md): layout and rules. **Follow it.**
3. [docs/decisions.md](docs/decisions.md): settled choices. Don't reopen them; propose a new entry instead.
4. [DESIGN.md](DESIGN.md) and [PRODUCT.md](PRODUCT.md) before any work on the window.
5. [ROADMAP.md](ROADMAP.md) and the GitHub issue you were given.

## Rules

Jt's **`house-style`** skill from the `JtdeGraaf/agents` marketplace always applies. On top of that:

- **No AI in the program.** No model, prompts, AI keys or calls to an AI service.
- **Data-driven wherever possible.** Colours, fonts, text, settings, limits and language knowledge live in data files,
  never in code. If a value could move to a data file, move it. See `docs/architecture.md`.
- **Never disturb a watched worktree.** No writes, no git locks, no files kept open. Run git through `read_git`.
- **Rules live in `offleash-core`.** The window only shows and forwards input.
- **Don't guess GPUI Kit's API.** It is newer than your training data. Look it up in the pinned version's source or on
  <https://gpui-kit.com/llms.txt>.
- **Don't upgrade `gpui-kit` as part of other work.**
- Access tokens go in Windows Credential Manager, never in a file or a log.
- The MCP server accepts connections from this PC only and rejects requests from websites.

## Commands

```
cargo run
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

## Workflow

- **Agents open pull requests; only Jan merges.** Never push to `main`.
- One branch per PR, named after the issue: `feat/12-inbox`. PRs follow the PR template.
- At most 400 changed lines and 20 files per PR; docs and `Cargo.lock` don't count. Never add the `size-exception`
  label yourself; only Jan does.
- Review your own full diff before opening the PR.
- A `feat` or `fix` has a release note for users: a file in `changelog/unreleased`, as its
  [README](changelog/unreleased/README.md) says.
- Commits and PR titles are conventional: `feat:`, `fix:`, `refactor:`, `docs:`, `test:`, `chore:`.

## Done means

Format, lint and tests green, new core rules tested, and the app actually run when the window changed, with
screenshots in the PR.
