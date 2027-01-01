<img src="crates/offleash-window/assets/icon/offleash.svg" alt="" width="72">

# Offleash

**Your agents write the code. You still read it.**

Offleash shows what coding agents change, while they work. You comment on a line, and the agent fixes it.

![An agent adds discount codes to a webshop while Offleash shows every file. A comment on a line is fixed and answered.](docs/images/demo.webp)

*A real session, redrawn from its own messages, with the waiting cut.*

## Who it is for

AI-first developers: agents write your code, and you check it.

Not for vibe coders. If you don't look at the code, you don't need this.

## Install

1. Download Offleash for Windows from the [releases](https://github.com/JtdeGraaf/offleash/releases). On Linux,
   [build it yourself](docs/guide.md#build-it-yourself). Linux is new and not tried on a real PC yet.
2. Follow the [install guide](docs/install.md). Your AI tool does most of it.
3. Start a new session.

## Use it

1. **Open.** Ask your agent: "open this in Offleash".
2. **Watch.** Choose "Follow agent" in the "View" menu to see every edit as it happens.
3. **Review.** Click "Start reviewing". Changes are in the order the code runs. Click a name to see its code.
4. **Comment.** Click the plus next to a line. Enter sends it. Ctrl+Enter keeps it until you send them all.
5. **Fix.** The agent changes the code and answers your comment.

More to ask:

- "show me the worktree of ABC-142"
- "group this review by feature"
- "review https://github.com/a/b/pull/7 in Offleash"

## Not only code

- **Pictures, 3D models, Godot scenes and HTML pages:** see how they were and how they are now. Play a
  Godot scene in both versions at once.
- **Web apps:** Offleash starts the old and the new version of your app, and shows which pages changed. Click and type in
  both, next to each other. Click "Comment" to tell your agent what is wrong on a page.

![A page of a webshop before and now, next to each other, with a comment on the button "Place order".](docs/images/pages.png)

Offleash uses the Blender, Godot and browser on your PC. It asks you first, because this can run code from the repository.
[How to set it up](docs/guide.md#the-start-page).

## How it works with your AI tool

- **MCP server:** lets it open reviews, and read and answer your comments. You need this.
- **Hooks:** bring your comments to it by themselves. Optional. Without them, say "handle my Offleash comments".

The install guide sets up both. [More about MCP and hooks](docs/guide.md#mcp-and-hooks).

In theory, any AI tool that supports MCP works. I have only used and tested it with Claude Code, and the hooks are made for
that one. [Set up another tool](docs/guide.md#other-ai-tools).

## Good to know

- There is no AI in Offleash, and it never changes your code.
- Clicking a name works in Java, TypeScript, C# and Rust. Other files show up too.
- It is a prototype. Something wrong? [Tell us](https://github.com/JtdeGraaf/offleash/issues/new/choose).

## Fork it, change it, make it yours

Please do. Use Offleash at home or at work, and change whatever you like. As long as you keep your version to yourself, you
don't have to share or ask anything.

I chose the GPL for one reason: I don't want someone to take Offleash, close it and sell it as their own. If you give your
version to others, give them its source too, under the same licence. Please also give it another name, so nobody mixes
them up.

This only explains why. The [licence](LICENSE) has the actual rules.

## More

[Guide](docs/guide.md) · [Idea](docs/idea.md) · [Architecture](docs/architecture.md) · [Decisions](docs/decisions.md) ·
[Roadmap](ROADMAP.md) · [GPL-3.0](LICENSE)
