# Offleash

A light Windows desktop app that shows code changes in the order the code runs: live while an agent builds them, and
again when they are ready for review. It opens local worktrees and pull requests from Bitbucket and GitHub.

There is no AI in the program. AI tools can control it from outside through MCP.

**Status:** foundation only. The app opens an empty window. Next is the feasibility test in [ROADMAP.md](ROADMAP.md).

## Build and run

You need git, [Rust](https://rustup.rs/) and the Visual Studio Build Tools with the "Desktop development with C++"
workload. `rust-toolchain.toml` picks the Rust version.

```
cargo run
cargo test --workspace
```

The first build compiles GPUI and takes a while.

## Documents

- [The idea and tech stack](docs/idea.md)
- [Product](PRODUCT.md) and [design](DESIGN.md)
- [Architecture](docs/architecture.md)
- [Decisions](docs/decisions.md)
- [Roadmap](ROADMAP.md)

## Connect Claude Code

Build the app first with `cargo build --release`. Then add the MCP server, so Claude can read your comments and mark
them as handled:

```
claude mcp add --scope user --transport http offleash http://127.0.0.1:47615/mcp
```

That is enough: ask Claude to "handle my Offleash comments" whenever you like.

Optional: to hand new comments to Claude by themselves while it is still working, add these hooks to `~/.claude/settings.json`, next to any
hooks that are already there. Use the full path to the program:

```json
{
  "hooks": {
    "PostToolBatch": [
      { "hooks": [{ "type": "command", "command": "C:/path/to/offleash.exe", "args": ["hook"], "timeout": 10 }] }
    ],
    "Stop": [
      { "hooks": [{ "type": "command", "command": "C:/path/to/offleash.exe", "args": ["hook"], "timeout": 10 }] }
    ]
  }
}
```

The first hook runs after every step Claude takes, the second when it is about to stop. Claude does not wake up for a
comment you write after that: ask it to read your Offleash comments.
