# Architecture

```
crates/
  offleash-core/     everything the app knows and does; no window library
  offleash-window/   the GPUI window; builds the `offleash` program
```

- **`offleash-window` depends on `offleash-core`, never the other way round.** The core also runs without a window,
  for the MCP server and the hooks, and is tested without one.
- **The window only shows and forwards.** Rules, git, parsing, storage and MCP belong in the core.
- **`gpui-kit` is the only window library.** It brings the matching GPUI with it, so don't add `gpui` separately.
- **Nothing slow runs on the thread that draws the window.** Git, the database and files are read through
  `background.rs`. `screen_thread.rs` in the core stops a debug build, and so every test, that does it anyway.

## Rules that are checked

A rule that a program can check is a check that fails the build, not only a sentence here.

| Rule | Checked by |
| --- | --- |
| Modules at the top of a crate never need each other in a circle | `tests/architecture.rs` in the core |
| The core has no window library, and the window uses no other library than the ones listed | `tests/architecture.rs` |
| Every git command only reads, except the three that get the code of a pull request | Two lists in `git.rs`, checked in every test that runs git, and `tests/architecture.rs` |
| Only the module of a pull request host knows its name | `tests/architecture.rs` |
| Only `database.rs` opens the database, and only `program.rs` and `platform/` start programs | `tests/architecture.rs` |
| Only `platform.rs` knows whether it runs on Windows or Linux | `tests/architecture.rs` |
| The window reads no files, and has no colours in code | `tests/architecture.rs` |
| Only the start of the program looks for the user's data folder; the rest gets it passed in | `tests/architecture.rs` |
| Only `language.rs` names a language, and the limits of the groups are in the settings | `tests/architecture.rs` |
| Every setting is used | `tests/architecture.rs` |
| Pictures by other programs and pages of web apps don't know each other, in the core and in the window | `tests/architecture.rs` |
| Programs the user can use are all the same to `live_programs.rs` | `tests/architecture.rs` |
| No new file adds to the review itself; something new is a part of its own | `tests/architecture.rs` |
| Nothing slow on the thread that draws | `screen_thread.rs`, while any window test runs, and `clippy.toml` |
| A function has at most 80 lines | Clippy, with the limit in `clippy.toml` |
| A step of the database never changes, and old data survives all of them | Tests in `database.rs` |
| A query of a language only uses names the code reads | `Languages::load`, which every test of the index runs |
| Every text is written and used | A test in `error_text.rs` |

When a check stands in the way, change the code. Change the check only together with the rule, in
[decisions.md](decisions.md).

## Windows and Linux

`platform.rs` in the core has everything that differs, with one file for each system and the same functions in both. The
rest of the code calls those and never asks which system it is on. A new difference goes there too, in both files.

- What is only another name is data, not code: `assets/themes/fonts.json` lists fonts of both systems, and the first one
  on the PC is used. Programs are named without an ending, such as `code` and `gh`.
- `scripts/platform.sh` is the same for the scripts.
- `installing.rs` copies a program that was only unpacked to `~/.offleash`, with the guide, the hooks and the skill that are
  inside the program. After an update, the new version writes them again. `setup/installing.rs` offers it.
- `installation.rs` puts Offleash in the start menu. Windows writes the shortcut itself, because the libraries that write
  one by hand break on folder names with letters such as `ü`. The window offers it in `setup.rs`, and never in a debug build.
- `shell.rs` shows a title bar only when the desktop leaves that to the program, as GNOME does.

## Updates

`updates.rs` asks GitHub for the latest release and installs it, only after a click. `setup/updating.rs` in the window
shows it, and `shell.rs` starts the new version.

- Downloading and unpacking is done by `curl` and `tar`, which come with Windows and Linux. On Windows those in `System32`
  are used, because Git brings a `tar` that can't read zip files.
- The hash that GitHub gives for the file has to be right, and the new program has to tell its version on this PC, before
  anything is replaced.
- A program that runs can't be overwritten on Windows, so it gets another name, such as `offleash.exe.old0`. The window
  removes those when it opens.
- An MCP helper remembers its own path from the start, because on Linux a program that got another name would open the old
  version.

## Messages about Offleash itself

`setup.rs` shows them as pop-ups in the lower right. They stay until the user closes them. `setup/history.rs` keeps each of
them behind the bell in the tab bar, through `messages.rs` in the core. An outdated version stays in sight in the tab bar.

## Settings

`settings_page.rs` is the page behind the gear, in a tab of its own. `settings_page/setting.rs` has every setting on it: its text,
its part of the page, and how it is read and saved. A new one is a line in each of those. Notes and web apps are parts of the page
with their own view. All other settings are in the file, which the page opens. `SettingsFile` changes one value and leaves the rest of the file as the user wrote it.

## Notifications

`news.rs` in the core compares the comments and sessions with the last time it looked, and `notifying.rs` in the window
shows what is new through the system. Nothing is shown while Offleash is in front. A click asks for the worktree, the same
way an AI tool does.

## Crashes

`crashes.rs` saves a crash of any command of the program in the data folder, and the window tells about it the next time it
opens (`setup/crash.rs`). Only mistakes in Rust code leave a file, not a crash inside a graphics driver.

## The review screen

The inbox opens it, or `offleash open <folder> [<base branch or commit>]`. `shell.rs` switches between the two.

- `review.rs` is the tab around a review: it opens one, and shows what went wrong. `review/loaded.rs` is a review that
  has its data, so nothing in it has to ask whether it is there yet, and it takes over new edits. What to read, and when
  to read again, is in `look.rs` in the core.
- In `review/`, `bar.rs` draws the top bar, `live.rs` has the data, `groups.rs` which page is on screen, `arranging.rs` works out the groups again, `overview.rs` the start
  page with `summary.rs` and `outline.rs`, `previews.rs` and `parts.rs` what a file shows besides its lines, `enlarging.rs` a picture on the whole page, `navigation.rs` links and going back, `stepping.rs` the way from change to change, `searching.rs` the search in
  the code, `past.rs` and `moved.rs` what is told about lines, and `view.rs` the drawing.
- **Something new in a review is a part of its own**, outside `review/`. It gets what it needs when it is made, tells what
  happened with an event, and never knows the review. `rendering.rs` (pictures by other programs), `web_pages.rs` and
  `comments.rs` work this way. `other_programs.rs` asks once whether other programs may open the code, for all parts.
- A review opens on the start page. A group is one page with its whole files. The Changes tab and Follow show all
  changes in one page, the latest edit on top.
- A file that changed again after its review shows only what is new since then, in its group. Its old lines are those
  of the review, so comments on lines of the base go to the top of the file. The reader can switch to the whole change.
- "Changes since comments" is a page of its own (`review/since_comments.rs`). `commented.rs` in the core keeps every change as it
  was when the user sent a comment. Another comment replaces that only when the agent has none left to do, or the first
  fix would disappear from the page. A reply never replaces it, and neither does asking for a summary.
- A link keeps the reader at their place: what it leads to opens under the line. It opens in a panel below the page when
  there is no such line, such as for a file from the explorer. Comments and AI tools go to the group of the file.
- A picture, or what changed in a scene, is shown under the header of its file. See [File types](#file-types).
- An answer can have the lines an agent changed for it. `answers.rs` checks that they exist, and `comments/places.rs`
  shows them as links that stay with their code.
- `peek.rs` is what a link leads to. `comments.rs` holds the comments, and `comments/line.rs` keeps
  each one at its line. `side_panel.rs` lists groups, changes and files, and only tells the review what was chosen.
  Reviews that are together share one. Each review fills its own `ListedReview`, `side_panel/rows.rs` makes one list of them, and
  what the user chooses goes to the review it is about.
  `history.rs` remembers places to go back to. `editor.rs` in the core opens a line in the editor from the settings. GPUI Kit's `Diff` draws all code, also unchanged code.

## File types

Some files show more than their lines. Reading a type of file is apart from showing it, so a new type needs no change in
the window:

1. A module in `previews/` in the core, with one function that reads **one version** of the file.
2. A line in `FILE_TYPES` in `previews.rs`.
3. Its patterns and largest size in the settings, under `previews.types`. A test fails when one of these is missing.

The function gives one of two things, or null when it can't read the file:

- A **picture**. The old and the new one are next to each other, and on the start page. It can also be drawn by the
  function, such as the wave of a sound.
- A **tree** of parts with a name, a type, properties and a line. `previews/tree.rs` finds which parts are new, changed,
  moved or gone, and `review/parts.rs` draws them. The lines of the file stay below it.

`previews/content.rs` reads the files from git and from disk, only when they come on screen. The function gets the content,
so it needs no git, no files and no window. Another way to show something is a new kind of `Reader` and `Preview`, and then
the compiler tells where the window has to draw it.

## Pictures made by other programs

Blender, Godot and a browser can show how a file looks, before and now. `rendering.rs` in the core runs them, and
`rendering.rs` in the window shows the pictures.

- `running.rs` starts programs and servers on a copy of the code, and has the errors of that. It doesn't know what they are for.
- **A renderer is only data**, under `rendering.renderers` in the settings: the program, the files, what to copy and what to
  ask. The user can add one without code. A program that needs to be told how to make a picture gets a script from
  `renderers/`.
- **A project can say which version of the program it needs.** `versions` in the settings of a renderer has where that is written,
  and how to ask a program for its own version. `running/versions.rs` chooses, after the copy is made, so before and now can
  use another one. When a version breaks something, only the settings and the script have to change.
- **A program only gets a copy.** `running/copies.rs` makes one of the old version from git and one of the files on disk,
  outside the worktree, because many programs write next to what they open. Links and names that lead out of the copy are
  left out. The copies go away when the review closes. After a crash, they go away with the first
  picture after a week.
- **Nothing is opened without a yes of the user.** `trust.rs` is asked before every picture, in the core, so the window can't
  forget it. Trust is for a repository, and is saved in the settings of the user, never in the repository. Work of others, so
  someone else's pull request or a commit with another email that is not in the main branch yet, needs a yes in each review. That
  commit can also be in a branch below the one you look at.
- Trust is what protects the user. Godot runs the scripts of a scene, because without them many scenes are empty. Blender
  runs none and the browser gets no network, but a file can still attack the program that opens it. Someone can also commit with the email of the user.
- **A program can get an empty folder**, `{emptyFolder}`, for what it saves. It is emptied each time, so the old and the new
  version don't see each other's saves, and those of the user stay as they are.
- **A program that opens a window never takes the keyboard**, when its settings say so with `opensWindow`. `out_of_sight` in
  `platform/` changes the command for it. On Windows the program then runs on a desktop that is never on screen. Rust can't
  start a program there, so Offleash starts itself in between. On Linux the window still opens as always.
- One picture is made at a time, only for what is on screen. What came from git is made once.

## Pages of web apps

This is apart from the pictures above: neither knows the other, and both use `running.rs`. A test keeps it so. `web_pages.rs`
in the window shows them, on a page of the review of their own: `pictures.rs` the pictures, `using.rs` and `live_page.rs` a page
that the user uses, and `app_list.rs` how the apps are set up.

- **A web app runs in two versions at once.** `web_apps.rs` starts both from a copy, each on its own port. The browser is
  told to find both at the address the app normally has, because a sign-in and a backend often only accept that one. Both use
  the same backend.
- **A version can be deployed instead.** `web_apps/deployed.rs` has its address (`Site`) and finds the commit it runs. It has no copy, no
  server and no trust question, and only opens the address in the user's settings. `WebApp::with_code_of` makes the app without
  that address, for a review in which the user wants the exact version. `web_pages/deployed.rs` in the window shows all of it,
  and asks the user before an agent clicks there. When nobody answers at the address, that is told for that side alone.
- **A page the user can use** runs in a browser without a window. `web_apps/live.rs` gets its pictures and passes on what
  the user does. They talk over a pipe that no other program can use, because the user is signed in there. The old and the new
  version each have a browser with a copy of the profile, because one profile can't be open twice.
- `web_apps/starting.rs` starts the browser, and keeps what it says in a `.log` beside its profile, with its process and
  how it stopped. A browser that stopped is noticed right away, not after the longest wait.
- `web_apps/trying.rs` goes on with the next browser of the settings when one doesn't answer. Both versions always get the
  same one, because two browsers draw a page differently. The window tells which one was skipped and why.
- `web_apps/setup.rs` reads what the user wrote in the form, and checks it. What an agent fills in is checked there too. The
  settings file is not: a mistake in that shows when the app starts.
- **A test of a setup needs the same yes as the pages.** `web_apps.rs` asks `trust.rs` for each of them, and the window only shows
  the question.
- The server gets the same port when it starts again, so open pages still find it. New code only restarts it when the user asks
  (`may_restart`), and only for files that are not in `noRestartAfterChange`.
- Everything an app says goes to an agent between `<from_app>`, in one place (`page_requests/answers.rs`), so it never looks like
  our own words.
- A change in the start command, the environment or the built folders starts the app again, and the environment also counts for
  installing and building. When the port is taken, open pages stop with their server, because their browser only knows that one.
- Values of the environment are taken out where a log or an error is read (`WebApp::hide_values`), with the app it belongs to, and
  once more from everything an agent gets (`page_requests/answers.rs`).
- When a page doesn't open, the browser itself gets an easy question. Without an answer, the next browser is used. With one,
  the server takes long. The page can't be asked, because it is silent in both cases.
- `running/progress.rs` has the steps of an app that starts, with a log for each version. The thread that starts the app writes
  it, and `web_pages/following.rs` only looks. Stopping is asked for there too, because that thread is busy.
- The settings of an app are read again each time its pages are made or opened (`web_pages/asked_app.rs`).
- The pictures of a page are as sharp as the screen only when the browser starts with that sharpness. After another size it has
  to start sending pictures again.
- **Pictures of pages** come from such a browser too, one for each version (`web_apps/pictures.rs`). The page gets a clock of
  the browser and its animations are stopped, because two pictures of the same page have to be exactly the same.
  Two pictures of a sign-in page or of an error are the same too, so each page also tells how it ended (`PageProblem`).
  `compare.rs` finds the first row that differs, and only the part around it goes to the window.
- A page can also open in a window of the browser. That is another browser with a copy of the profile, for one version, and it
  stops with the server of that version.
- A comment on a page has the page, the version, the width and the element the user clicked on. `page.js` describes the element
  in one line, and never tells what was typed in a field.
- `web_apps/page.js` and `web_apps/agent.js` are the only code that runs inside a page. The first one tells what the user points at, and finds the same thing
  in the other version.
- "Same in both" passes on the whole gesture of the mouse (`Gesture` in `web_apps/elements.rs`). Each one has the element
  under the mouse and the place inside of it. The other version finds its own element first, and uses the same place in
  that. A press is only done when it is sure which one it is; then a release always follows, and otherwise never.
  `live_page/pointer.rs` draws the second pointer, which is not a part of the page.
- Pictures for others (`web_apps/shots.rs`) are made by the browser, not from what is on screen. The page doesn't notice
  it, because many pages close their lists when their size changes. Only a part that is larger than the screen can't be made
  without that. `comparison.html` puts both versions in one picture, in a page of its own without cookies.
- An app runs for one review at a time (`AppInReview`), because all worktrees of a repository share its copies. The next review
  that asks for it stops the servers and pages of the one before.
- **An agent uses the pages through the window**, so the user sees all of it. Its tools (`mcp/pages.rs`) save a request in the
  database, and the review of that worktree does it and answers (`page_requests.rs`, `web_pages/using/agents.rs`). A request
  nobody took in time is dropped. An agent names a button by its text (`web_apps/acting.rs`), and two with the same text are no
  answer. Then it gets an id for each, made of the role, the name and the text around it. So the same button has the same id in
  both versions, and an id never comes to mean another button.
- **An agent reads what is new, not everything again** (`page_requests/changes.rs`). The same text in both versions is told once,
  and a dialog comes without the page behind it. `web_apps/agent.js` reads the page and finds what the agent names. It uses the
  functions of `page.js`, and never gives back a secret that is filled in.
- An agent gets a page when it is ready (`web_apps/looking.rs`): nothing changes, and no request is open. `web_apps/happening.rs`
  follows the requests. It also leaves out errors of extensions and of the browser itself, which say nothing about the app.
- **An agent never lets something run that the user didn't approve.** The setup it fills in is kept apart from the settings
  until the user saves it, with every command in sight. Running still needs the same yes as when the user does it. Values of
  the environment are taken out of everything it gets (`WebApp::hide_values`).
- The copies of an app are in `web` in the data folder and stay there, because installing its packages takes long. Its servers
  stop with the review. `Family` in `platform/` stops a program with everything it started.

## Programs the user can use

`live_programs.rs` runs any other program, such as a game, in more than one version at once.

- **It knows no kind of program.** What is different for each kind is a script in `renderers/` and how it is started. A test
  keeps it so.
- **Everything goes in steps.** Offleash sends all versions what the user did, and each goes on a little and answers with a
  picture. So they show the same moment, also when one is slower.
- The script talks over a port on this PC, and has to send a secret that only it was given. A game can't use the pipes of a
  browser. Both systems have ports, so this part is the same on Windows and Linux.
- **A renderer can also be used live**, with `live` in its settings: how to start it, and which files to add to the copy.
  `rendering/live.rs` opens both versions of a file with it, each in its own copy, after the same yes as for a picture. When one
  version stops, the other goes on.
- "Start again" keeps the copies (`Copies` in `rendering/live.rs`), and only builds a version when its files or the program are
  others. What was added to a copy is taken out first, or it would be in there twice.
- `live_file.rs` in the window shows both, also for a desktop program (`live_file/to_try.rs`), and `live_file/input.rs`
  passes on the mouse and the keys to both. Keys that mean something in Offleash go to the program while it has the focus.
- Both stand still while nobody sees them, such as when another tab is open. Of a desktop program only the picture does, and
  the program itself goes on.
- `finish_last_work` in `background.rs` waits when Offleash closes, so the programs are stopped and their copies deleted.
- `godot_live.gd` is the script for Godot. It is added to the copy of a game with `godot_live.cfg`, and the game stays as it is.

### Programs with an ordinary window

A desktop program has no script inside of it, so Offleash starts itself once more in between (`live_programs/in_between.rs`).
That one starts the program, uses its windows, and talks to Offleash in the same steps as a script.

- `platform/program_windows.rs` finds the windows and draws them in one picture, and its `input.rs` sends them the
  messages that a mouse and a keyboard would have caused. After a click on a title or a menu, Windows follows the real
  mouse. So those never get the click: a button of a title does what it means, and a menu gets keys (`menus.rs`). It works for every program, and only on Windows. The program
  is on a desktop that is never on screen, so the user keeps their own mouse and keyboard.
- Windows keeps for each thread which keys are down. The program shares that with ours, or Shift and dragging would not work.
  Every key waits until the program handled the one before, because a slow program would read it too late.
- A second window is put in the middle of the main one. Windows would choose another place in each version, and then one click
  would not hit the same thing in both.
- The main window gets the size of its place in Offleash, so text is sharp, but not smaller than `smallestWindow`.
- A program goes on by itself between two steps, so two versions can be a moment apart. A picture is only sent when
  something changed.
- A program that asks Windows itself where the mouse is, such as many games, hears about the real one. A window without a frame
  that fades has black around it.
- WPF draws nothing with the graphics card on such a desktop, and asks where the mouse is. So the build of a WPF program gets
  `renderers/wpf.cs` added, through `wpf.targets`. The code in the copy stays as it is.
- `rendering/desktop.rs` finds the programs of a repository, and builds and opens both versions. How to find and start a
  kind of program is data, under `rendering.desktop.kinds`. A new kind needs no code.
- What was built stays in `programs` in the data folder, for all worktrees of a repository. Work of others gets a place of
  its own, because what it leaves behind would run again with the code of the user. Old ones are deleted by themselves.
- **Each version has a folder of the user of its own**, which is empty at every start. `USERPROFILE` leads to it,
  because Windows looks at that when a program asks where to keep its data. What the program still needs from the real
  one is in `neededFolders`.
- The copies with what was built are in `programs` in the data folder and stay there, because building everything again
  takes long. One review uses them at a time.

`cargo run -p offleash-core --release --example windows_trial -- <what to do> <folder for pictures> <program>` uses any program.

`cargo run -p offleash-core --release --example live_trial -- <godot program> <copy of a game> <another copy>` plays one.

## Comments and AI tools

Offleash passes comments on. It never starts an AI or chats with one. It wakes only the session that opened the review.

- `database.rs` opens `offleash.db` in the app's own data folder. A change to its tables is a new step in `database/`,
  with a line in the tests of `database.rs` for what the user would miss. The window, the MCP helper and the hook are separate
  programs that each open it. The window notices what the others save by asking SQLite for its data version.
- `offleash mcp` is the MCP server. An AI tool starts one for each session and talks to it over standard input and
  output, so there is no port, and it works while the window is closed.
- `window.rs` is how others reach the window: they save a request, and start the program when nobody holds
  `window.lock`. Requests wait in line, so two sessions can both open a review while the window still starts. While the user reads a review in Offleash itself, another one opens in a tab behind it.
- `offleash hook` answers a Claude Code hook with the comments Claude has not seen yet. Every comment is handed over
  once, and never to a subagent.
- `sessions.rs` knows which session a review belongs to: the last one that opened it, through `open_review` or
  `offleash open`. Its comments go to no other session, and another one that reads them
  with `get_comments` doesn't make them count as seen. Without one, they go to any session that works in the worktree.
- `offleash wait` runs in the background after a session stopped. A comment ends it with exit code 2, which wakes that
  session. A later wait of the same session replaces it, and it ends when nobody reads its output any more or when the session
  is closed. A session only counts as ready while this program runs.
- The hooks also tell what a session does. A session whose program is gone counts as closed, whatever it said last.
- `shell.rs` has a tab for each open review, and `shell/tabs.rs` knows which one is on screen, and
  `shell/tab_strip.rs` draws them. A tab belongs to a worktree with its branch, and moves along to another branch. A review in another tab stays alive, with
  its unsaved comment.
- `shell/together.rs` puts reviews in one tab, for a ticket with work in more than one repository. They stay separate reviews, each
  with its own comments, marks, base and session. The ones with the same number in `Tabs` are together, whatever their title. The shell keeps
  the list they share by that number, and each review keeps one of its own for when it is alone again.
- `pull_requests.rs` has what a pull request is, and the trait `PullRequestHost`: list them, read one and read what was said.
  Each host is a module (`github.rs`, `bitbucket.rs`) and a line in `HOSTS`. It asks a program that is logged in
  already. Never handle a token here. What a host can't tell is in the types, such as `CommentCount::All`, so the window never
  asks which host it is. `find_host` picks it by the server of the remote, or by `pullRequestHosts` in the settings.
- `pull_requests/marks.rs` has what the user's agent says about a pull request, saved by `mcp/pull_requests.rs`. The rules
  for it are never in Offleash. A mark counts for one commit.
- `pull_requests/setting_up.rs` gets the code after a click, with `set_up_with_git`. Hooks are off there, and names from the host
  have to be names of a branch. A worktree that someone works in is an error, never something to clean up.
- `pull_requests/reading.rs` reads the one of an open review, and saves what others said through `discussions.rs`. In the window,
  `pull_requests/list.rs` is the list in the inbox, and `pull_requests/in_review.rs` has the description and state. Both only ask
  the host while they are on screen. `review/conversation.rs` is the page of the pull request, with a type of its own. It is the
  only place that shows what others said, so nobody takes it for a comment of the user. Show their text with `show_written`: it
  never loads pictures, and only opens `https` links.
- A reply keeps what was said before in the table `exchanges`; the comment itself has the last words. Held comments are
  left out of everything an AI tool reads.
- `needs_user` on a comment is what the agent says about its own answer. Offleash never guesses it from the text.
- The table `pull_request_reviews` has the worktrees with someone else's pull request. `CommentStore` itself holds every
  comment there until the user sends them all, so neither the window nor an AI tool can forget to. An AI tool can start
  such a review through `open_review`; only the window can end it. The comments come with other instructions,
  `pull-request-comments.md`. The skill in `skills/offleash-pr` sets up the worktree and posts. Offleash itself posts
  nothing.
- `discussions.rs` has what others said on the pull request before. `pull_requests/reading.rs` keeps it up to date. For
  another host, an AI tool puts it in a file and `set_pull_request_comments` saves it for the branch that is checked out. It is apart from the comments, so it can never
  become work for an agent. In the window, `comments/discussions.rs` finds its lines, for the code that the page of the
  pull request shows with it.
- `review_progress` has how far each review was when it was last on screen, so not for an edit in a tab behind
  it. The inbox compares it with the last edit.
- The table `open_tabs` has the reviews in the tabs. `shell/restoring.rs` opens them again at the start, and saves them
  after every change. What an AI tool asked for goes before what was on screen the last time.
- A comment is about lines, a whole file or everything (`About` in `comments.rs`). Only one about lines has code to find
  again after an edit.
- Hiding changes in spaces is only a way of looking (`without_spaces` in `review/live.rs`). Groups, marks, comments and
  AI tools keep the whole change.
- `notes.rs` remembers what the user asked to change before. A note has a regular expression for one line
  (`notes/patterns.rs`), and `notes/matching.rs` looks for it in new and changed lines only. Offleash never guesses what a
  comment means: a pattern comes from an agent or the user, and counts only after the user approved it. `notes/checks.rs`
  counts a match as fixed when the code no longer has it, whatever an agent says. It only counts compared with the same base. `notes/fixes.rs` keeps the change that
  came of a comment, and shows it only in the repository where it was made.
  `notes/sharing.rs` writes notes to a file and reads them. A note can be without a pattern: it finds nothing until the user
  accepts the pattern an agent proposes for it.
  The tools for it are in `mcp/notes.rs`, and `open_review` asks an agent to look at what it said nothing about.
  `resolve_comment` asks an agent whether the comment is a rule for later, once for each comment that the user did not decide about.
  In the window, `notes.rs` has the notes of one review and gives the review what to show between the code. The comments don't
  know about notes: they only get what to do after a click on "Save as note", and for which comments that is done or going on.
- What the user asks an agent with a button is a comment with `is_request`. It is for the agent, so it is never held back or
  posted on a pull request, and `describe` in `agent.rs` keeps it apart from what is. With `asks_about` it is shown at the
  comment that it is about, not on the start page.
- What an AI tool reads is in `crates/offleash-core/agent-texts` and the tool descriptions in `mcp.rs` and `mcp/`.

## Using the window from a script

Build with `--features driver` and set `GPUI_KIT_DRIVER=stdin`. The window then takes commands such as `click`,
`scroll` and `screenshot`, one per line. Set `OFFLEASH_DATA` to a test folder to
keep your own settings out of it. With this
feature every frame draws everything again, so timings come out slower than in the real program. Never ship a build with this feature: any program of the same user could
control it.

## Data files

If something can be data, it is data. Code holds the rules and reads the values.

| What | Where |
| --- | --- |
| Colours, fonts, corner radius, code colours | `crates/offleash-window/assets/themes/*.json`, in GPUI Kit's theme format |
| The icon | `crates/offleash-window/assets/icon`. The `.ico` has `offleash-small.svg` up to 24 pixels and `offleash.svg` above that, so make it again after a change |
| Text the user reads | `crates/offleash-window/locales/*.yml` |
| Languages | One folder per language in `crates/offleash-core/languages`: file extensions, naming habits, how constructors are called and test file patterns, and tree-sitter queries that find methods, calls and variables, and code that needs no careful reading |
| Settings and limits | Defaults in `crates/offleash-core/default-settings.json`; the user's own values win one by one, also inside a group, from `%APPDATA%\Offleash\settings.json` |

A new language needs its parser crate added and registered, plus its data folder. The index and the groups must never
name a language.

Data files are built into the program. Each one has a test that fails on a mistake in the file, because GPUI Kit
silently skips theme settings it doesn't know.

## The code index

`symbols.rs` reads one file: its types, methods, calls and the types of its variables. `index.rs` combines the files of
a repository and works out where a call leads:

1. A new object leads to its constructor, or to the class when it has none.
2. A call on the object itself leads to its own class, then to the same file.
3. A call on a variable leads to the type of that variable. A type from a library leads nowhere.
4. Anything else gives every method with that name, as a list to choose from.

A type without the method itself passes the call on to the closest type it extends or implements. Usages of a method
include calls through those types, and through types that override it.

While a worktree is open, the index reads every file that changed on disk again, not only the changed files on screen:
a merge also moves code the links lead to.

`cargo run -p offleash-core --release --example index_trial -- <folder>` measures it on a real repository and shows 50 calls to judge.

## Groups to review

`groups/joined.rs` puts groups with the same title in several repositories together. It changes nothing in the groups themselves.

`groups.rs` splits the changes into a handful of groups of whole files, only from the code index and the patches. Every
changed file is in exactly one group.

1. `groups/changed_file.rs` tells what kind of file each one is, by the patterns in the settings.
2. `groups/quiet.rs` takes out files with nothing to follow: only comments, imports or layout, or the same small edit in
   several files. Outside tests only a true rename counts as such: the new name exists and the old one is gone.
3. `groups/mentions.rs` finds which files use each other, by the names they declare and by calls that surely go there.
4. `groups/cluster.rs` keeps files together that are never read apart, such as a test and its code, and joins them while
   they are alike and the group stays small enough. Its limits are in the settings, under `grouping`.
5. `groups/order.rs` puts what uses something before it, finishes the frontend before the backend, and does not depend
   on what was edited last.

The start page also shows the first changed lines of what is easy to miss: settings, and changes to a database, which
stay in the group of their code.

It also shows what changed in each group. `outline.rs` in the core compares the types and methods of the old and the new
code, both taken from the patch, and tells which are new, changed or gone. Tests are left out. An AI tool can put a short
text above it with `set_summary` (`summary.rs`). Without one the titles of the commits are there (`commits.rs`).

An AI tool can arrange the groups with `set_groups`; `arrangement.rs` checks and saves them. Files it left out, and files
that changed later, still get groups of our own, so no change gets lost. What is easy to miss is always worked out by
Offleash. The window shows new groups at once (`review/arranging.rs`), and the reader can switch to Offleash's own.

Hiding a real change is worse than showing a dull one, so when in doubt a file counts as code. Reviewed marks belong to
files, not groups, because an edit can change the groups. Groups are worked out in the background after every edit.

`cargo run -p offleash-core --release --example groups_trial -- <folder> <base>` prints the groups of a real change, to judge by hand.

## Which branches are compared

- `version.rs` is the code to look at: the files in a worktree, or a branch as git has it. Everything that reads code
  goes through it. A branch that has a worktree always opens there, because only a worktree shows edits live.
- `stacks.rs` finds what a branch is stacked on: the closest branch with a part of its work since the main branch.
  That is what it is compared with, unless the reader picks another one (`review/comparing.rs`).
- Reviewed marks belong to one comparison, because the same file has another change in each. The very same change stays
  reviewed when the branch gets another base. Comments are kept with the worktree they were written in, and name the
  branch they are about.
- `standing.rs` notices a commit, another branch or a deleted base without asking git. The review then moves along.
- `shell.rs` remembers what was last chosen for each worktree, until Offleash closes.

## What is told about a change

- `origin.rs` finds the commit a line comes from with `git blame`, and the older ones with `git log -L`, only when the
  reader clicks its number. Removed lines are looked up where the branch left its base.
- `companions.rs` reads which files changed together in the last commits, once when a worktree opens. A file is named
  when it nearly always changes along with a changed one and didn't this time. Generated files, documentation and very
  large commits don't count.
- `moved.rs` pairs removed lines with the same added lines, in all changed files at once and without looking at
  indentation. Every line moves only once. Code that only got another indentation in its place doesn't count as moved.

Their limits are in the settings, under `history` and `movedCode`.
`cargo run -p offleash-core --release --example moved_trial -- <folder> <base>` prints the moved code of a real change.

## Reading worktrees

An agent may be working in any worktree the app watches, so:

- Every git command goes through `read_git` in `crates/offleash-core/src/git.rs`, which adds `--no-optional-locks`
  and turns off what else can lock the index, start a program or ask for a password. A command that is not in its list of
  reading commands fails the tests.
- Read a file and close it at once.
- `watch.rs` waits for a short pause in the edits before anything is read. While files are only being deleted it keeps
  waiting, because a git command running in a folder stops Windows from deleting it.
- After a change here, run `cargo run -p offleash-core --release --example watch_trial -- inbox`. No command may fail.
- Stop watching a folder as soon as it is gone.
- Comments, marks and settings live in the app's own data folder. The index is only in memory.

## Errors and texts

- An error in the core has an English message for AI tools and the terminal. The window never shows that one:
  `error_text.rs` gives every error its text from the text file.
- A test fails when a text is used but not written, or written but not used.
- Typed text and closed comments are never lost in one click. The reader gets a warning or an undo.

## Tests

`shell/tests.rs` opens the whole window without a screen: it clicks, types and looks at what is shown, with real
repositories and a real database. A change to what the window does gets a test there.

Core tests run the real `git` on temporary repositories. Fake only what is outside this PC, like the Bitbucket and
GitHub APIs.
