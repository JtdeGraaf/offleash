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
