# Guide

The basics are in the [README](../README.md). This is the rest.

## Keys

| Key | What it does |
| --- | --- |
| F7, Shift+F7 | Next and previous change. In long new code also the next method or type |
| Alt+Enter | Mark the group as reviewed, go to the next |
| Shift+Alt+Enter | Mark only this file as reviewed, go to the next change |
| Ctrl+Z | Take back the last mark |
| Alt+Up, Alt+Down | Previous and next group |
| Alt+Left, Alt+Right | Back and forward |
| Alt+C | Comment on this change or search result, or else on the first line you see. On the overview: on all changes |
| F4 | Open the line in your editor |
| Ctrl+F, then Enter or F3 | Search the changes |
| Ctrl+Shift+F | Search all files, also the ones without changes |
| Click on a method or a type | Show its code under the line. On the line that declares it: show where it is used |
| Ctrl+click on a method or a type | Go to its code |
| Click on a line number | Show the commits that changed the line |
| Shift+click on another line number | Select lines to comment on |
| Escape | Close what is open |
| F8 | Next question, answer, review or pull request that waits for you |
| Ctrl+Tab, Ctrl+Shift+Tab | Next and previous tab |
| Ctrl+W, Ctrl+Shift+T | Close a tab, open it again |

## The overview

A review opens with what to read first:

- **Summary:** what your agent wrote about the changes. Without one you see the titles of the commits. Choose "Explain with agent" behind
  the three dots to get one, with clearer groups when they are hard to follow. It says so when files changed after it.
  The names of files and code in it, and in the notes of the groups, are links.
- **Needs your answer:** questions from your agent. Click one to go to its line.
- **The code:** each group, with the types and methods that are new, changed or gone. Click one to go there.
- **Easy to miss:** settings and database changes, with the changed lines.

Pictures show how they were and how they are now. Of other files without text you see the size.

**How a file looks:** Blender, Godot and Edge or Chrome can make a picture of 3D models, Godot scenes and HTML pages, as they
were and as they are now. Click "Show how it looks" under the name of the file.

- They have to be on your PC. Offleash looks in the usual places. For another place, such as a Godot you unpacked, add its
  folder to `rendering.renderers.Godot.programs` in the settings file: `["godot", "C:/Users/you/tools"]`. Every Godot in it is
  found.
- **More than one Godot:** a project says which version it needs, and Offleash uses that one, for before and for now apart. So you
  can also review a change to another version. Without that version it uses the closest newer one, and tells you. Tried with Godot
  4.6 and 4.7. Godot 3 doesn't work.
- **More than one Blender:** the first one it finds is used, because Blender opens older files. Name the one you want first.
- Offleash asks first, because this can run code from the repository. You can say yes for one review, or for the whole repository.
  Work of others is asked for in every review.
- To take it back, click the gear at the top right.
- A Godot scene is shown with its scripts and autoloads, after a few frames. C# is built first, so the first picture takes
  longer. The game starts without saved games, and can't change yours in the usual places. For pictures without
  scripts, add `"*.gd"` and `"*.cs"` to `rendering.renderers.Godot.leaveOut`.
- **"Try both versions"** under the pictures of a Godot scene plays it, as it was and as it is now, next to each other. What you
  do with the mouse and keys happens in both. "Before", "Both" and "Now" choose which one you see, larger when it is alone. You can pause, start again with the newest code, and see the log of each version.
  To comment, click "Comment" and then what it is about; the name it has in the scene is filled in. There is no sound.
- **Desktop programs, on Windows:** the start page of a review has "Try ... in both versions" when the repository has a
  program with a window in Rust, .NET or Electron. Offleash builds the old and the new one and shows them next to each
  other, or one below the other when that is larger, and you use both at once. Click in one of them, and your mouse and keys
  go to both. Shift+Escape gives the keys back. Everything above about a scene also counts here, but Pause only holds
  the pictures still, and a comment starts with the name of the program. The first time builds everything, which can take minutes. Both start without your
  settings and files: AppData, Documents, Desktop and Downloads lead to an empty folder that is only for that version. This
  stops mistakes, not bad code. A program that looks for your real folder finds it (a .NET program does with
  `SpecialFolder.UserProfile`). The Windows registry and the clipboard are also your own, and so is everything while it
  builds. A WPF program has to be in C# and for .NET 5 or newer, or its window stays empty.
- What was built stays in the folder `programs` beside the settings file, so the next time is fast. It is deleted when you
  didn't try the program for `longestKeptDays`. Work of others is built apart from your own, in each worktree.
- For another program, or to start it in another way, add it to `rendering.desktop.programs` in the settings file.
  `startsWith` is a folder that each version gets as its folder of the user, such as one with
  `AppData/Roaming/Paint/settings.json`. Leave it out to start with nothing. Work of others
  always starts with nothing. `folder` is where the program is in the repository, `prepare` has the commands that build it,
  and `keptFolders` names the folders with what was built. `neededFolders` has the folders it still needs from your real
  one: the variable that tells where it is, and its usual place, such as `"CARGO_HOME": ".cargo"`. `{copy}` is the folder with the copy of the
  repository. For Offleash itself, a folder with `AppData/Roaming/Offleash/settings.json` that names a repository gives
  both versions something to review:

  ```json
  { "repository": "C:/code/paint", "folder": "", "startsWith": "C:/code/paint-example", "run": {
    "prepare": [["{copy}/gradlew.bat", "build"]], "start": ["java", "-jar", "build/libs/paint.jar"],
    "environment": {}, "keptFolders": ["build"], "neededFolders": {} } }
  ```
- When the code changes while it plays, "The code changed. Start again" appears above it.
- A scene of a whole game has the picture of the whole window. Of a loose part, such as a button, the empty edges are cut off.
- An HTML page gets no network.
- With `isOn` you turn one off. You can also add your own program there. When it opens a window, set `opensWindow`, so that it
  doesn't take your keyboard on Windows.
- For a program of your own that depends on the version, `versions` tells where a project names it: the files, a pattern to
  find it, and `answerHas`, a word that the program has to give in its answer, such as `mono` for a Godot with C#. Empty when
  any will do. `errorsIn` is a file in which it writes why the code doesn't build.

**Pages of a web app:** Offleash can start the old and the new version of a React app, or another web app, and show their pages
next to each other. A review of web code has "Pages" at the top of the list on the left. There you tell it once how your app
starts, or let your agent do that: "Set up this app in Offleash".

- The gear has "Web apps", with all of them: add, change, remove and test one. "Test" installs, builds and starts the app, and
  opens its first page. It asks you first, unless you trust the repository. When something fails, you see at which step,
  with what the program said.
- What an agent fills in waits until you read the commands and save it. Nothing runs before. An agent only gets the names in
  "Environment". The values are taken out of all text it reads, but not out of pictures. So use values for testing, never
  a real password.
- A value of several lines in "Environment" goes between double quotes, with `\"` for a quote inside it.
- "Build" is for an app that needs other packages of the same repository. It runs after installing, and again after a change in
  the files you name.
- You can choose a browser for each app.
- A change in this list counts right away.

All of it is in the settings file too:

```json
"rendering": {
  "web": {
    "apps": [{
      "repository": "C:/code/shop",
      "folder": "frontend",
      "install": ["npm", "install"],
      "installWhenChanged": ["package.json", "package-lock.json"],
      "build": ["npm", "run", "build:shared"],
      "buildWhenChanged": ["packages/shared/**"],
      "builtFolders": ["dist"],
      "start": ["npx", "vite", "--port", "{port}", "--strictPort"],
      "environment": { "VITE_API_URL": "https://dev.example.com" },
      "address": "http://localhost:5173",
      "pages": ["/", "/settings"]
    }]
  }
}
```

- `address` is where you normally open the app. Both versions have that address in the browser, so a sign-in and a backend for
  development keep working. Your own app can run at the same time.
- Open "Pages" in a review, and say yes to running the code. You see each step for both versions, with its time and what the
  program says, and you can stop it.
- **A version that runs somewhere already**, such as in a test environment, can be one side. Fill in its address under "Advanced", or
  in the settings as below. Offleash opens it there and starts nothing for it. With both addresses nothing is copied, installed or
  started, and the commands can stay empty.

  ```json
  "deployed": { "before": "https://test.shop.example", "beforeName": "Test", "now": "", "commitPage": "/version.json" }
  ```

  - Give it a name if you like, such as "Test", beside its address or as `beforeName` and `nowName`. You see that name above the pages
    and in the pictures you copy. Without one it is called "Deployed version". Above the pages you also see its address.
  - It can have work of others, or miss work that is merged. When
    `commitPage` is a page that answers with the commit it runs, you see how far that is from where your branch started, or from your
    last commit. It can be JSON, text or a page, as long as the commit is in what the server sends. Otherwise its version is not known.
  - "Run the exact version instead" starts that side from the code, for this review, when the setup has the commands.
  - "Sign in…" beside its address opens a window of the browser at that address. You stay signed in there, for each address apart.
  - What you click and type there is real, so "Same in both" is off at first. An agent can look at it, and asks you before
    it clicks or types there. Your yes counts for this review.
  - It works best when both versions use the same backend, because otherwise you see other data too. Don't fill in the address
    that customers use.
- The whole page is compared, up to 12000 pixels down (`rendering.web.comparedHeight`). When the first change is further down,
  the pictures start there. What changed in a small box that scrolls is not seen.
- A page that looks the same as before is one line. When the app went to another page, such as to sign in, or the page has an error,
  you see that with the pictures. Above web code, such as `App.jsx`, is a link to the pages. Which files
  that are is in `rendering.web.pageCode`.
- Click the pictures, or "Open", to click, type and scroll in the old and the new version, next to each other. Copy, paste,
  the arrow keys and dropdowns work too.
- The bar above them is about the version with the coloured border, where you clicked last. You can go back (Alt+Left),
  load the page again with the newest code (F5). When the server has to start again for that, it does, and what you typed on
  the page is gone. `rendering.web.noRestartAfterChange` has the files that need no restart. You can also type which page to open in both.
- An error on the page, and a page that is still loading, is told below it.
- "Before", "Both" and "Now" choose what you see. "Width" makes the page as wide as on a phone, a tablet or a desktop. You can
  add your own in `rendering.web.liveWidths`.
- To comment on a page, click "Comment", and then on what it is about. The agent gets the page, which version it was, how
  wide it was, and what you clicked on. What was typed in a field is left out. Escape stops it.
- The last button opens the page in a window of your browser, such as for its developer tools. It is about the same version as
  the bar. Close the review, and the window closes too.
- With "Same in both", what you do in one version also happens in the other: pointing, clicking, dragging, scrolling and typing.
  A second pointer shows where. Offleash looks for the same button or field there by its name, label or text, and a line
  above the page says so when it is not sure which one it is. Then nothing is clicked, and you can click it there yourself. Both use the same backend, so something you save is saved twice.
- The camera (Ctrl+Shift+S) takes a picture of both versions as they are now, side by side and with open lists and dialogs. Copy it
  or save it, for a pull request. Choose what is on screen, the whole page or one element. The versions can also be above
  each other, on both sides of a line, see-through, or with only what differs. How sharp it is, is in
  `rendering.web.pictureSharpness`. For the whole page, the browser makes the page larger for a moment, and some pages close
  their lists then.
- When a browser doesn't answer, the next one is used, and the pages say so. The gear has a choice of browser. What a browser said
  is in `web`, in the data folder, in the files that end in `.log`.
- File uploads, date and colour pickers, and the right mouse button don't work in these pages.
- For pages behind a sign-in, click "Sign in" beside the title "Pages". When a page asks for it, Offleash says so. A browser window opens. Sign in, and close it. The browser remembers
  you, and Offleash never sees your password. Don't sign in on a page inside Offleash: what you type there goes through
  Offleash, and the browser forgets it afterwards. An app that forgets you when the browser closes can't be shown signed in.
- Ask your agent to show a page, and it opens there, before and now. It can also click, type and scroll in both, take a picture
  of them, and close them. It reads what is filled in on a page, but of a password or a card number only that something is filled in.
  You see what it does. Before the first time you still have to say yes yourself. Its pictures are in
  `agent-pictures`, in the data folder, for a day.
- Files that git ignores, such as `.env`, are not copied. Put what the app needs in `environment`.
- Both versions use the same backend. When the API changed, the old page can show an error.
- The first time takes longer, because packages are installed for both versions. They stay in the folder `web` beside the
  settings file, and you can delete that folder when Offleash is closed.

Click any picture above a file to see it large. Escape closes it.

A Godot scene shows which nodes are new, changed, moved or gone, with the old and new values. Click a node to go to its line.

## The list of files

The button beside the search field changes how the files look, in "Review" and in "Files":

- **Files in folders** puts them under their folders. Click a folder to close it.
- **Colour by** gives the whole row of a file a colour for the kind of change, the type of file, or the repository. A kind of change also
  has a letter: A for new, M for changed, D for deleted and R for renamed.

Offleash remembers it, as `fileList` in `settings.json`.

## Work in more than one repository

When a ticket has work in more than one repository, such as a backend and a frontend, the inbox has "Open together" beside
that ticket. It opens all of it in one tab. An agent that worked in more than one can open them together too.

- The list on the left has the files of every repository. Groups with the same title become one group, and the names of the
  repositories are under it.
- You see the code of one repository at a time. The next group brings you to the other one by itself.
- Each repository keeps its own comments, marks and agent. An agent only gets the comments on the repository it opened.
- Alt+Left brings you back to the repository you came from. Ctrl+Z takes back your last mark, also in the other one.
- "Send comments" sends those of all repositories, each to its own agent. Search looks in the repository on screen.
- To split them, right-click the tab and choose "Show each repository in its own tab".

## Comments

- **On a line:** click the plus next to it.
- **On a whole file:** click the three dots above the file, and then "Comment on this file".
- **On a page of a web app:** open the page, and click "Comment" above it.
- **On all changes:** click the three dots at the top of the overview, and then "Comment on all changes".

An answer can have links to the lines the agent changed, such as `Cart.java:12`. Click one to go there.

When the agent changed something after your comments, "Changes since comments" appears at the top. It shows only what is new.
When you send a new comment, only the files that you marked as reviewed leave it.

When everything is reviewed, "Tell the agent" fills in a comment that says so. You can change it before you send it.

### Ask for something only once

Click the three dots on a comment, and then "Save as note". Your agent writes a note: what you want from now on, and a pattern that finds code that goes
against it. An agent also proposes one by itself, when a comment it handled is a rule for later work too. You see what it finds in
the repository, and decide:

- **Remember** saves it. It counts for this repository, unless you tick "Also in my other repositories".
- **Improve** sends your agent what has to be better, and it proposes another one.
- **Don't remember** drops it. An agent can't propose it again for that comment.
- **Change it myself** opens it in a form. The pattern is a regular expression that looks at one line at a time.

Nothing is remembered until you say so. The overview shows every proposal that waits for you. When your agent can't write a note,
you see why, and can ask again.

This also works on someone else's pull request. Your agent gets the question at once, with the text of that one comment. It is never
posted, and your comments still wait until you finish the review.

From then on an agent can look for your notes in its changes, and it is asked to when it opens a review without having done that.
In the review a note only shows at a new or changed line:

- **See that change** shows what came of your comment the last time. Only in the repository where that was.
- **Send as comment** asks your agent to change it here too.
- **Ignore here** hides the note for this code. After three times Offleash asks whether the pattern is right. That number is
  `notes.fineBeforeAsking` in `settings.json`.

When your agent says that a note doesn't fit, you see one line with its reason. The overview tells how the check went, and
whether the code changed after it. A note never stops you or your agent.

"Notes" behind the gear lists all of them, to change or delete. There you can also:

- choose which ones you see: all notes, those for all repositories, or those of one repository
- **Add note** without a comment. Your agent proposes how to find it after it opens a review, unless you fill in the pattern yourself. You see what it
  finds, and choose "Use it" or "Don't use it"
- **Export** the notes you see to a file. It has the names of your repositories, but not where they are on your PC
- **Import** a file, from the menu beside "Add note". You see every new note before it is saved, and what you have already is left out. With all notes on screen each
  one goes to your repository with the same name. Choose one repository, or all, to import everything into that

## What comes next

The inbox is in the order of what to do: what needs you, what is ready to review, what an agent is working on, and the rest.
F8 first goes through every question and answer in the review you have open. Then it goes to the other reviews with a
question, an answer or comments you did not send, and then to each review that is ready. When none is left, it opens the first pull
request that needs your review and has code you did not open yet. After that it starts again.

When an agent stopped before it saw your comments, the inbox says so. Tell the agent to go on.

## Settings

Click the gear at the top right, or press Ctrl+Comma. The settings open in a tab of their own, with the parts on the left and a
search above them. What you change counts at once, without saving.

- **Editor:** the command that F4 starts, such as `rider --line {line} {path}`.
- **Main branches** and **Days in the inbox.**
- **Explain changes.** An agent that opens a review with five files or more groups them, gives the groups
  names and writes a summary. This costs the agent some extra work. You choose how many files there have to be.
- **Look for new versions.** Off means Offleash never asks for one.
- **Notifications.** You get one when an agent answers, needs you or stops, while you are in another program. That an
  agent stopped is only told after a minute of work, unless you choose another time.

Your notes, web apps and trusted repositories are there too, and so are all keys.
"Open settings.json" is for everything else.

## MCP and hooks

Your AI tool starts the MCP server itself, with `offleash mcp`. Your agent then has these tools:

| Tool | What it does |
| --- | --- |
| `open_review` | Opens a worktree or pull request, or work in several repositories together |
| `list_worktrees` | Finds a worktree by ticket, branch or repository |
| `get_comments` | Reads your comments |
| `resolve_comment` | Answers a comment |
| `get_groups`, `set_groups` | Reads and changes the groups of a review |
| `set_summary` | Puts a short summary above the review |
| `list_pull_requests`, `mark_pull_requests` | Lists your open pull requests, and says which are ready for you |
| `set_pull_request_comments` | Shows comments from the pull request as notes |
| `propose_pattern` | Proposes what to look for, for a note you wrote without a pattern |
| `get_notes`, `check_notes`, `answer_note` | Reads what you asked to change before, looks for it in the changes, and says why a note doesn't fit |
| `propose_note` | Proposes a note to remember a comment, for you to accept, decline or improve |
| `get_web_app`, `propose_web_app`, `test_web_app` | Reads how a web app runs, fills it in for you to approve, and tests it |
| `open_pages`, `close_pages` | Shows you the pages of a web app, before and now, and closes them |
| `look_at_pages`, `use_pages` | Reads what is on those pages and lists what can be clicked, and clicks, types and scrolls there |
| `take_picture_of_pages` | Shows the agent a picture of both versions next to each other, of one version or of one part of the page, and saves it |

A hook is a command that Claude Code runs at a fixed moment:

| Hook | What it does |
| --- | --- |
| `UserPromptSubmit`, `PostToolBatch` | Gives the agent new comments while it works |
| `Stop` | Gives new comments when the agent is done, and wakes it up for later ones, for a week at most |
| `StopFailure`, `Interrupt`, `SessionEnd` | Updates the status in the tab |

To check them: `claude mcp list` shows `offleash` as connected, and `/hooks` in Claude lists the hooks. Restart sessions
that were already open.

### Other AI tools

In theory, any AI tool that supports MCP works, but only Claude Code is tested. The hooks don't work there, so say "handle
my Offleash comments" yourself. Most tools need something like this:

```json
{ "mcpServers": { "offleash": { "command": "C:/Users/<you>/.offleash/offleash.exe", "args": ["mcp"] } } }
```

## Who gets a comment

The session that opened the review. If there is none, the next session that works in that worktree.

With the hooks, the tab shows what the session does:

| Status | Your comment |
| --- | --- |
| working | The agent gets it at its next step |
| ready | It wakes the agent up |
| stopped | The agent gets it when you tell it to go on |
| closed | It waits until the session is opened again, or another agent opens the review |

An answer in orange needs you. Click the status to open the session. This works with the Claude app. If it is busy in a terminal, stop
it there first. That link is not documented by Claude. If it changes, change `sessionLink` in `settings.json`.

## Pull requests

"Pull requests" at the top of the inbox lists the open ones of your repositories, with those that need your review first. Click one to
review it. Offleash gets the code in a worktree of its own, next to your repository. Your branches stay as they are. Your
own pull request opens where its branch is checked out.

Offleash asks a program that you are logged in to, and never sees your password:

| Host | Program | Log in once with |
| --- | --- | --- |
| GitHub | [GitHub CLI](https://cli.github.com) | `gh auth login` |
| Bitbucket Cloud | [Teamwork Graph CLI](https://developer.atlassian.com/cloud/twg-cli/) | `twg login`, then `twg setup bitbucket` |

Do you have a server of your own? Say in `settings.json` which host it is:

```json
"pullRequestHosts": { "git.example.com": "github" }
```

"Pull request", above the overview, has everything that is on the pull request itself: the description, the checks, who approved
it, and the conversation with the code it is about. Click a file name there to go to that code. In the code, the speech
bubble above a file leads back to what was said about it. Everywhere else, comments are your own. The page also says when there are
newer commits, and "Update" brings the code up to date.

Do you have your own rules for when a pull request is ready for you? Give them to your agent, such as:

> Check my pull requests in Offleash. One is ready for me when the build is green, someone else approved it and its ticket is
> "In review". Mark the others as not ready, and say why.

The ready ones then come first, with the reason below them. The number at the top counts only those. A mark no longer counts
when there are newer commits. Ask your agent again, or let it look every so often. Nothing changes on the pull request itself.

You can also give your agent the link of a pull request. It then sets it up for you, also on another host.

For someone else's pull request:

- Your agent gets your comments only after you click "Send comments". When no agent is connected to the review, what to ask
  is copied, so you can paste it to yours.
- It checks them, and posts the good ones from your account. It answers the ones it doubts. To post one anyway, reply
  "post it anyway" and send it to your agent again.
- It is told not to change the code, and never to approve or ask for changes.
- Is it your own work after all? Click the three dots on its page, and then "This is my own work".

## Branches

At the top you choose the branch, and what to compare it with. A stacked branch is compared with the one below it, also
when that one has newer commits by now. A branch without a worktree works too, but is not live.

## Your editor

F4 opens Visual Studio Code. For another editor, change `settings.json` in `%APPDATA%\Offleash`, or on Linux in
`~/.local/share/Offleash`. For Rider:

```json
"editor": {
  "program": "C:/Program Files/JetBrains/JetBrains Rider 2026.1/bin/rider64.exe",
  "arguments": ["--line", "{line}", "{path}"]
}
```

## From a terminal

- `offleash` opens the inbox.
- `offleash open <worktree folder> [<base branch or commit>]` opens a worktree.

## Build it yourself

You need git and [Rust](https://rustup.rs/).

- **Windows:** also the Visual Studio Build Tools, with "Desktop development with C++".
- **Linux:** also a C compiler, and the libraries in `.github/workflows/ci.yml`.

```
cargo run
cargo test --workspace
```

The first build takes a while. To install your build and connect it to Claude Code:

```
bash scripts/install.sh
claude mcp add --scope user offleash -- C:/Users/<you>/.cargo/bin/offleash.exe mcp
```

On Linux the path is `/home/<you>/.cargo/bin/offleash`. For the hooks, copy the `hooks` part of `.claude/settings.json`
to `~/.claude/settings.json`.

## Make a release

On GitHub, open **Actions > Release > Run workflow** and choose which number goes up:

- `patch`: 0.4.0 becomes 0.4.1. For fixes.
- `minor`: 0.4.0 becomes 0.5.0. For new things.
- `major`: 0.4.0 becomes 1.0.0. Also type the new version, or it stops. So a wrong choice can't release it.

GitHub tests and packs the program for Windows and Linux. Only when that worked, it puts the new version on `main`, tags
it and makes the release. When it fails earlier, nothing has changed and you can start it again. When only the last job
fails, the version is already on `main`: choose **Re-run failed jobs**, not a new release.

The release notes come from the files in `changelog/unreleased`, which each pull request adds to. To see what the next release
will say, run `bash scripts/release-notes.sh unreleased`. You can change those files until you start the release. It moves
them to a folder with its version. The note of a pull request that is merged during a release waits for the next one.

Don't change the version, push a tag or make a release by hand. Releases are immutable: one made on the website gets no
downloads, and its version number can't be used again, even after you delete it.

`bash scripts/package.sh` packs the program for your own system.
