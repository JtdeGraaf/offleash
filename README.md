<img src="crates/offleash-window/assets/icon/offleash.svg" alt="" width="72">

# Offleash

**Your agents write the code. You still read it.**

Offleash shows what coding agents change, while they work. You comment on a line, and the agent fixes it.

![Claude Code adds discount codes to a webshop while Offleash shows every file. A comment on a line is fixed and answered.](docs/images/demo.webp)

*A real session, redrawn from its own messages, with the waiting cut.*

## Who it is for

AI-first developers: agents write your code, and you check it.

Not for vibe coders. If you don't look at the code, you don't need this.

## Install

1. Download Offleash for Windows from the [releases](https://github.com/JtdeGraaf/offleash/releases). On Linux,
   [build it yourself](docs/guide.md#build-it-yourself). Linux is new and not tried on a real PC yet.
2. Follow the [install guide](docs/install.md). Claude Code does most of it.
3. Start a new Claude session.

## Use it

1. **Open.** Ask Claude: "open this in Offleash".
2. **Watch.** Click "Follow" to see every edit as it happens.
3. **Review.** Click "Start reviewing". Changes are in the order the code runs. Click a name to see its code.
4. **Comment.** Click the plus next to a line. Enter sends it. Ctrl+Enter keeps it until you send them all.
5. **Fix.** Claude changes the code and answers your comment.

More to ask Claude:

- "show me the worktree of ABC-142"
- "group this review by feature"
- "review https://github.com/a/b/pull/7 in Offleash"

## How it works with Claude Code

- **MCP server:** lets Claude open reviews, and read and answer your comments. You need this.
- **Hooks:** bring your comments to Claude by themselves. Optional. Without them, say "handle my Offleash comments".

The install guide sets up both. [More about MCP and hooks](docs/guide.md#mcp-and-hooks).

**Another AI tool?** In theory, any tool that supports MCP works. I have only used and tested Offleash with Claude Code. The
hooks are only for Claude Code, so tell another tool yourself to handle your comments.
[Set up another tool](docs/guide.md#other-ai-tools).

## Good to know

- There is no AI in Offleash, and it never changes your code.
- Clicking a name works in Java, TypeScript, C# and Rust. Other files show up too.
- It is a prototype.

## More

[Guide](docs/guide.md) · [Idea](docs/idea.md) · [Architecture](docs/architecture.md) · [Decisions](docs/decisions.md) ·
[Roadmap](ROADMAP.md) · [Apache License 2.0](LICENSE)
