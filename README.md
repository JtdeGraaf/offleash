<img src="crates/offleash-window/assets/icon/offleash.svg" alt="" width="72">

# Offleash

**Your agents write the code. You still read it.**

Offleash shows what coding agents change, while they work: the code, and how the app looks before and now. You comment on a
line or a button, and the agent fixes it.

![The review of discount codes in a webshop. Below the line of an expired code is the comment "Refuse it, and say why", and the answer of the agent that fixed it.](docs/images/review.png)

## Who it is for

AI-first developers: agents write your code, and you check it. Both your own work and the pull requests of others.

**And vibe coders?** Probably not. You can skip the code, and only compare the pages of your web app and comment on what
looks wrong. But most of Offleash is about reading code. If you never do that, you don't need it.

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
6. **Next.** F8 goes to what waits for you: a question, an answer, or the next review.

More to ask:

- "show me the worktree of ABC-142"
- "group this review by feature"
- "review https://github.com/a/b/pull/7 in Offleash"

## See how it looks

**Web apps:** Offleash starts the old and the new version of your app, and shows which pages changed. Click and type in both, next
to each other. Click "Comment", and then the button or text that is wrong. A version that already runs somewhere, such as
in a test environment, can be one of the two.

![A page of a webshop before and now, next to each other, with a comment on the button "Place order".](docs/images/pages.png)

**Pictures, 3D models, Godot scenes and HTML pages:** see how they were and how they are now. Play a Godot scene in both
versions at once.

Offleash uses the Blender, Godot and browser on your PC. It asks you first, because this can run code from the repository.
[How to set it up](docs/guide.md#the-overview).

## Review pull requests

The inbox lists the open pull requests of your repositories on GitHub and Bitbucket Cloud, with those that need your review
first. Click one to read its description, checks and conversation, and then its code.

![A pull request with its checks, its description, and the conversation with the code it is about.](docs/images/pull-request.png)

Your comments stay on your PC until you send them to your agent. It checks them, and posts the good ones from your account.
Offleash never approves or merges. [How to connect GitHub or Bitbucket](docs/guide.md#pull-requests).

## Also good at

- **Work in several repositories:** review the backend and the frontend of one ticket
  [in one tab](docs/guide.md#work-in-more-than-one-repository).
- **Asking only once:** save a comment as a note, and your agent checks later changes for the same thing. It proposes what to
  look for, and [you decide](docs/guide.md#ask-for-something-only-once).

## How it works with your AI tool

- **MCP server:** lets it open reviews, read and answer your comments, and use the pages of your web app. You need this.
- **Hooks:** bring your comments to it by themselves. Optional. Without them, say "handle my Offleash comments".

The install guide sets up both. [More about MCP and hooks](docs/guide.md#mcp-and-hooks).

In theory, any AI tool that supports MCP works. I have only used and tested it with Claude Code, and the hooks are made for
that one. [Set up another tool](docs/guide.md#other-ai-tools).

## Good to know

- There is no AI in Offleash, and it never changes your code.
- It sends nothing about you or your code over the internet. Your AI tool does get your comments.
  [What it does ask online](docs/install.md#good-to-know).
- Clicking a name works in Java, TypeScript, C# and Rust. Other files show up too.
- It is a prototype. Something wrong? [Tell us](https://github.com/JtdeGraaf/offleash/issues/new/choose).

## Yes, I see the irony

I vibe coded this in my own time, so I can review code more easily at my day job.

Not sure if it's true vibe coding though, more like a lite version. Agents wrote the code, but I kept the architecture
decisions and the creative control to myself. I would never have found the time to build this otherwise.

And no, I haven't read all the code thoroughly. If it looked semi okay at first glance, it was good enough for me here. I
wouldn't do that with payments or people's personal info, but this app doesn't do anything with those, so I feel fine about it.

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
