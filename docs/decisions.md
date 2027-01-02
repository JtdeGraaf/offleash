# Decisions

Settled choices and why, so they aren't reopened by accident. Newest first. To change one, add a new entry that
replaces it instead of editing the old one.

## 2027-01-02 · Any program with a window can be used in both versions, through Windows itself

Offleash sends a desktop program the messages of a mouse and a keyboard, and asks Windows for a picture of its windows.
The program stays as it is. How to build and start a kind of program is in the settings. Each version gets an empty
folder of the user.
**Why:** Jan wants to review Offleash with Offleash, and the same for every other program. A script for each window
library would be endless work. Without their own folder, both versions would write in the real settings. It needs unsafe
calls in one place, because no library offers them.

## 2027-01-01 · Release notes are files that come with the pull request

Each pull request that users notice adds a small file to `changelog/unreleased`, with lines that start with New, Better or
Fixed. The release moves the files to a folder with its version and makes its text from them. The titles of all pull
requests are folded below. Two small scripts do it, not a tool of others such as Changie or Towncrier. `main` is not locked
during a release.
**Why:** a list of titles says what changed in the code, not what users can do now. One file for each pull request gives no
conflicts. A lock needs a token that can change the rules of the repository, and isn't needed: what is merged during a
release is not in it, and its note stays in `unreleased`. That works because `README.md` always stays there.

## 2026-12-29 · One button makes a release

Jan starts the Release pipeline and chooses patch, minor or major. The pipeline sets the version itself, and pushes it to
`main` together with the tag, only after the tests and the packing. It is the only thing that pushes to `main` without a
pull request. Pushing a tag by hand no longer makes a release. For major, Jan also types the new version.
**Why:** changing the version, merging, waiting and then tagging took four steps, and 0.3.0 was lost to a mistake in them.
## 2027-01-01 · One look for everything, and nothing told twice

- **Headings** are stronger than what is below them, with room above and no line. Lines only separate parts of the window.
- **Tabs:** those of the window have a background, also the inbox. Tabs inside a page have a line below them.
- **Rows** in both lists of the inbox have two lines: what it is with its state, and below it what tells it apart.
- **Lists with columns** are all the same grid: the names of the columns above it, and quiet lines between rows and columns.
- **Numbers** look like "Answers · 2", so they read well for one too. How far the review is, is on the overview and beside each
  group, and no longer in the tabs as well.
- **Green and red words** are only for what passed or failed. Amber is for what needs the user.
- **Words** are short: "Mark reviewed", "Save as draft", "Update". The explanation is in the tooltip. Only what can run code or change
  someone else's work still has whole sentences.
- **Links** go somewhere. What opens more on the same page is a button.

"This is my own work" is in the menu of the pull request. That agents don't change someone else's work is said when it matters: with the
question whether it is the user's own.
This adds to "What is rarely needed is in a menu".
**Why:** Jan wants it to look professionally designed. Each part was fine, but they did not look like one program, and the same number
was on the screen up to five times.

## 2027-01-01 · Settings are a page in a tab, as in an editor

Parts on the left with a search above them, and one row for each setting: its name, one line about it, and the control on the
right. Notes, web apps, trusted repositories, the keys and the version are parts of it too, so the tab bar and the inbox have less
on them. What people change most is there; the rest stays in `settings.json`.
**Why:** the menu behind the gear had switches, a browser choice and three buttons to other pages in one small box. Developers know
settings as a page from VS Code and IntelliJ.

## 2027-01-01 · What is rarely needed is in a menu, always in the same place

"View" above the review has how to look at the code and where to go in it, with the keys. A file, a comment, a note and a web app
have three dots at the end of their row. In sight are only what most people do there, and what tells something: at most
two buttons for each. Nothing has two buttons on one screen, so what is in the list on the left is not above the code too.
"Follow agent" only has a button while it is on.
This adds to "One next step on each screen".
**Why:** Jan still saw too many buttons above the code. Icons without a word also said nothing to somebody new.

## 2026-12-31 · F8 also opens the next pull request

Only when no review here waits for the user. It takes the first one that needs their review, or that their agent calls ready, and
leaves out those with their newest code here already. This adds to "F8 goes through everything before it starts again".
**Why:** after a review, the user had to go back to the inbox and choose the next pull request there.

## 2026-12-31 · What is on a pull request has a page of its own

Its description, state and conversation are on "Pull request", above the overview. The start page, the code and the list of
comments only have what is of the user. A file only tells how much was said about it, and that leads to the page. The words differ
too: "comments" are the user's in Offleash, and a "conversation" is on the pull request. Someone else's pull request opens on
this page, and the user's own work on the overview.
This replaces that the start page shows the description and what others said, of "Offleash lists pull requests", and the marks
beside the code.
**Why:** both kinds of comments were on the same screens, and a colour was not enough to tell them apart.

## 2026-12-31 · One next step on each screen

Only one button on a screen is filled: the next step. A link goes somewhere, a button without a frame is for one row, and
a framed button is a second choice. The toolbar only has what works on the page below it, and what is rarely needed is in
a menu.
**Why:** every feature had added its own buttons, so nobody could see what to do next.

## 2026-12-31 · The user's agent says which pull requests are ready

Offleash has no rules for when a pull request is ready to review. The user gives them to their agent, which reads the list
through MCP and marks each one as ready or not, with a reason. A mark belongs to a commit, so it stops counting when there
are newer ones. It only changes the order in Offleash, and nothing on the pull request.
**Why:** everyone has other rules, often with a ticket system in them. Settings for that would never be enough, and an agent
can look anywhere.

## 2026-12-31 · Offleash lists pull requests, and gets their code after a click

The inbox lists the open pull requests of its repositories, and a review shows the description and what others said. Offleash
asks a program that is logged in already: `gh` for GitHub and Atlassian's `twg` for Bitbucket Cloud. It never sees a password or token.
Everything about one host is in one module, and the rest only knows a pull request host. It only reads there; agents
still post the comments.
After a click, Offleash itself fetches the code into a worktree without a branch, next to the repository. For that it may run
four git commands that change something: `fetch`, `worktree add --detach`, `checkout --detach` and `update-ref` for names
under `refs/offleash`, without any script of the repository. It stops when that would lose commits, edits, ignored files or
a rebase that is not finished. Only `pull_requests/setting_up.rs` can, and it never touches a branch or a worktree that someone works in. An
agent can still set one up from a link.
This replaces "Offleash has no list of pull requests" and "Bitbucket has no such program" of 2026-12-23. For these three
commands it also replaces that git only reads.
**Why:** Jan wants to start a review from one place instead of copying links, and to see the description and the comments with
the code. Fetching is always the same few steps. An agent would take a minute and cost tokens for it, and has to be open.

## 2026-12-31 · An agent reads what is filled in on a page, but no secrets

It gets the value of fields and which buttons are disabled. Of a password, a code that was sent to the user and the details of a
card, it only gets that something is filled in. This replaces that everything typed in a field was left out.
**Why:** an agent could only see in a picture that a date was not taken over. A field that a page doesn't mark as a password can
still show one, just as on screen.

## 2026-12-31 · A deployed app tells its commit on a page of its own

The setup names a page of the app, such as `/version.json`. Offleash reads it as the user who is signed in, and takes the first
commit in it that the repository has. It only says how far that is, and never refuses a version.
**Why:** every team tells its version in another way, and a pattern to find it is one more thing to fill in. A commit is easy to
recognize without one. Asking a deployment service would need a sign-in and code for each of them.

## 2026-12-31 · You sign in to a deployed app in the browser that Offleash already has

There is one browser memory for all versions of an app. "Sign in" opens the address of the version that asks for it.
**Why:** a browser keeps a sign-in for each address apart anyway, so a second memory adds nothing. When both versions
have the same address, one time is enough.

## 2026-12-31 · An agent needs a yes to click in a deployed app

For each address, and for one review. It can always look, scroll and go back. Loading a page again is not looking, because that can
send a form twice.
**Why:** others use that app too, and what is saved there stays. A version that Offleash started belongs to the user alone.

## 2026-12-31 · Work in several repositories is several reviews in one tab

They share the tab and the list of files, and groups with the same title become one group. Each review keeps its own comments,
marks, base and agent, and one repository's code is on screen at a time.
**Why:** all that is saved belongs to one worktree with its branch. One review over several would need another kind of key
everywhere, and an agent that works in one repository would get comments on another. The user follows the change through both, which is what
counts.

## 2026-12-30 · A comment can become a note with a pattern

A note finds one line at a time with a regular expression, in the files the user chooses. An agent writes the text and
the pattern, also without being asked, and the user accepts, declines or improves them. What the user declined is not proposed
again. Only the user changes or deletes a note. It counts for one repository or for all, but the earlier fix is only
shown in the repository where it was made.
**Why:** Jan writes the same comment again and again. A pattern can be tried and read, so nobody has to trust that a program
understood the comment, and Offleash stays without AI. Jan doesn't want to write patterns, only to decide about them. Code of one employer must not show up in the work for another.

## 2026-12-30 · An agent is asked to check the notes, and never has to

`open_review` asks an agent that said nothing about its matches to check them. No hook stops it, and a note never blocks a review.
A match is gone only when the code no longer has it. What an agent says does not fit stays in the review, folded, with its reason.
**Why:** a pattern is sometimes wrong, and an agent that must reach zero would change good code. Jan has to see what it left.

## 2026-12-28 · GPL-3.0 instead of Apache 2.0

Offleash is under version 3 of the GPL. What was published before stays under Apache 2.0, because that can't be taken back.
**Why:** anyone may use and change it, also at work, but nobody can sell a closed version of it. A licence that forbids
competing isn't open source, and trust matters more now. Jan can still sell it under another licence, as long as others who
add code agree to that.
## 2026-12-29 · A scene that starts again only builds what changed

Offleash keeps the copies and what was built in them until the scene is closed. Files that it added to a copy are put back first.
**Why:** "Start again" built a whole game again to show the same code, so nobody would use it to try something twice.

## 2026-12-29 · The setup of a web app asks five things

The other fields are under "More". Every mistake is told at its own field, all at once.
**Why:** eleven empty fields scared people away, and most apps need only a command and an address.

## 2026-12-29 · An app starts again when the user asks for its new code

"The code changed" and F5 start the server again when a file changed that it doesn't read again by itself. Which files those are
is in the settings. It keeps its port. While the user works on a page, nothing restarts without asking.
**Why:** an app without its own reloading kept showing the old code, and nothing told.

## 2026-12-28 · A project chooses the version of the program

A project file says which Godot it needs, and Offleash uses that one, or the closest newer one with a line that tells so. Before and
now each choose. Where the version is written is in the settings, not in code.
**Why:** a newer Godot changes how a scene looks, and that would seem to be a change of the agent.

## 2026-12-28 · Two versions of a game go on in steps

Offleash sends both what the user did, and each goes on by the same amount and answers with a picture.
**Why:** two games that run by themselves drift apart, so a difference would say nothing about the code.

## 2026-12-28 · An agent uses the pages in Offleash, and never approves for the user

An agent can fill in how a web app runs, and open, use and close its pages. The user reads the commands and saves them, and
says yes to running them, just as without an agent. An agent gets the names in the environment, never the values.
**Why:** an agent can find the commands in the repository faster than Jan can type them, but text in that repository can also
mislead it. What it opens is in the window and not only in a tool, because Jan has to see it too.

## 2026-12-28 · Another browser is used when the first one doesn't answer

Offleash goes on with the next browser in the settings, for both versions at once, and says so with the reason. The user can
choose which one comes first. What a browser says goes to a file in the data folder.
**Why:** Edge never answered on one PC while it worked outside Offleash, and nothing told why. A page in another browser is
better than none, but Jan has to know, because a sign-in from the first browser may be gone.

## 2026-12-28 · A branch below that goes on is still the one below

A branch stays compared with the one it was made on, when that one gets newer commits. The changes start at the commit where
they split. Git does not write down which branch a branch was made on, so this counts only when that commit was once the
last one of the branch below, in git's own history of it on this PC.
**Why:** the review went on to the branch below that one, and showed its work a second time without a word.

## 2026-12-28 · The groups of an agent belong to a branch

Groups are saved for a worktree and its branch, as the summary and the comments are. After an update, groups that were
there go to the branch that was on screen last.
**Why:** an agent that starts the next branch in the same worktree left the old titles and notes on files they are not about.

## 2026-12-28 · Search all files is a list, not a page

Ctrl+Shift+F shows every line with the text in a list below the changes, up to `mostLinesFound`. A click shows the code there.
Ctrl+F stays about the changes.
**Why:** "does this exist already?" is a question reviewers of agent code ask all day, and the answer is never in the
changes. A list keeps their place in the review.

## 2026-12-28 · A merge that stopped halfway is told

A file with a conflict puts the review under "Needs you" when the agent is not working, and the review names the files.
**Why:** a tester saw `<<<<<<<` as ordinary new code, and the inbox said that all was well.

## 2026-12-27 · The names in a note are links

A note or summary of an agent links to the files, methods and types it names. A word without backticks is only a link when
it looks like code, and a name that fits more than one place is no link. `set_groups` tells the agent which names it could
not find.
**Why:** testers read "look at `find_type_at`" and then had to search for it.

## 2026-12-27 · Files are only read inside the worktree

`disk.rs` in the core reads the files of a worktree. For a link it gives the path the link leads to, as git does, and never
the file there.
**Why:** a branch of somebody else can have a link to a private file. Offleash showed what was in it, and an agent could
be sent there.

## 2026-12-27 · F8 goes through everything before it starts again

F8 goes to every question and answer in the open review first, then to the other reviews that wait, and then to each one
that is ready. A comment that waits for an agent no longer hides a review with files left to read. When the agent
stopped before it saw a comment, the review is under "Needs you".
**Why:** F8 went back and forth between two reviews and never reached a third. Two testers thought they were done.

## 2026-12-27 · Marking as reviewed can be undone

Shift+Alt+Enter marks one file, and Ctrl+Z takes back the last mark. The bar above the code shows how many files it was.
**Why:** a tester pressed Alt+Enter after a search and marked five files they had never read, without a word about it.

## 2026-12-27 · New code is read with the keys too

F7 also stops at each new method and type when it is at least `linesBetweenStops` lines further. Alt+C always has a line to
comment on: the change, the search result, or else the first line on screen.
**Why:** a new file was one change, so F7 skipped all of it. Agents write a lot of new files.

## 2026-12-27 · Types are links too, and a guess says that it is one

A click on a type shows its declaration, and a click on a declaration shows where the type is used. Each language says in
`symbols.scm` where a type can be mentioned (`@mention`). When only the name of a method fits, Offleash shows the places
and says it isn't sure, also when there is one.
**Why:** a tester clicked `problems.is_empty()` and got `Inbox::is_empty`, without a word that it was a guess. Reading new
code also starts with its types, and those could not be clicked.

## 2026-12-27 · F8 goes to what comes next, also when nobody asks for the user

F8 goes to a question, then to an answer, and then to the next review that is ready. It opens at the comment itself.
A review that is finished has a button for it.
**Why:** F8 only knew comments. A tester who had finished one review had to look for the next one in the inbox.

## 2026-12-27 · The agent groups, names and explains its own changes

When an agent opens a review of five files or more, the answer of `open_review` asks it for groups, names and a summary.
It stops asking when every file has a group. Offleash's own groups are what the user sees until then, or without an agent.
The user can turn it off, because it costs the agent some work. There is still no AI in the program.
**Why:** Jan says that ideally an agent groups and names the changes. It could do that already, but only did when Jan
asked for it. File names say little to someone who doesn't know the code.

## 2026-12-27 · The inbox is in the order of what comes next

Its sections are "Needs you", "Ready to review", "With an agent" and "Nothing to do". `next_step.rs` in the core decides
which one, and each row says how big the change is before it is opened.
**Why:** two reviewers could not tell where to start. A finished review nobody had opened was in fourth place.

## 2026-12-27 · A review starts with the code, not with the settings

Changed settings come after the code in the order to read, as on the start page. Tests in a `tests.rs` beside Rust code
count as tests. The button that asked an agent for a summary now asks for clear groups too.
**Why:** reviewers of 190 files clicked "Start reviewing" and got an issue template, and then 860 lines of tests. Naming
groups after their methods instead of their files was tried on two real changes, and gave names such as `render`, `text`
and `new`.

## 2026-12-27 · Pictures and web pages are parts of their own

Pictures by other programs, such as Godot and Blender, and the pages of web apps each have their own module in the core and
in the window. They share only how a program is started on a copy (`running.rs`) and the question whether that may
(`other_programs.rs`). The review gives them what they need and hears back what happened. A test keeps them apart, and no new
file may add to the type of the review.
**Why:** Both had grown into the review, so a change to web pages could break pictures, or the review itself. The test for
circles only looked at modules at the top of a crate, and missed it. They stay in the same program, because plug-ins would need
a fixed way to talk to each other, and nobody asks for them yet.

## 2026-12-27 · Pages are used inside Offleash, with the browser of the user

The browser of the user runs without a window. Offleash shows its pictures and passes on clicks and keys. "Do the same in both"
finds the same button in the other version by its name or text, not by its place.
**Why:** Chrome and Edge are there already, so the app stays small, and one way works for Windows and Linux. An embedded engine
such as WebView2 would be Edge only, and Linux needs another one. The layouts of two versions differ, so the same place can be
another button. Windows needs two unsafe calls for a pipe that only the browser gets, because no library offers it.

## 2026-12-27 · Pages of a web app are shown before and now, with one backend

Offleash runs the old and the new version of an app next to each other. How to start it is in the settings of the user, never
in the repository. Both use the backend that the settings name, such as a shared one for development. The user signs in once in
a browser window, and Offleash never sees the password.
**Why:** Only the difference tells what a change did. Most frontend work uses a backend that already runs, and starting two of
them would also need two databases. When the API changes in a way the old version can't handle, its picture can be wrong. If
that happens often, the old version can get an environment of its own.

## 2026-12-27 · Godot runs the scripts of a scene

A scene is shown with its scripts and autoloads, and C# is built first. The user agreed to run code from the repository, and
the question says so.
**Why:** Many scenes are filled by their scripts, and are almost empty without them.

## 2026-12-27 · Other programs can make pictures, after the user trusts the code

Blender, Godot and a browser on the PC can show how a file looks. It is off until the user says yes for a repository, and
work of others needs a yes in each review. Programs are described in the settings, and only get a copy of the files.
**Why:** A change you see is quicker to review than one you read. But a file from a stranger can attack the program that
opens it, so opening a pull request must never start one by itself.

## 2026-12-27 · A type of file is one function, and there are few ways to show one

A type of file has a function that reads one version of it, and gives a picture or a tree of parts. Comparing, drawing,
limits and memory are the same for all types. Godot scenes are the first tree. They are read as text, without Godot.
**Why:** Jan wants to add types such as sounds and 3D objects without changing much code. It doesn't have to look exact,
as long as a change can be reviewed.

## 2026-12-26 · The start page shows what changed, with a summary by the agent

The start page shows the new, changed and gone types and methods of each group, questions from an agent, and changed
pictures. The code comes before the settings. Offleash finds those itself. An agent can add a short summary through MCP. It is always marked as written by the
agent, says when files changed after it, and hides nothing. There is still no AI in the program.
**Why:** the start page only had names of files and counts, which the side panel shows too. Jan wants to see things worth
reading there, with a short summary as an option. On a real change of 142 files, settings filled the whole first screen.

## 2026-12-25 · Offleash installs itself, without a separate installer

An unpacked program offers to copy itself to `~/.offleash`. Connecting the AI tool stays a text that the user gives to
it; Offleash never changes the settings of another program.
**Why:** one program and one way of working for Windows and Linux, without administrator rights. An installer would be one
more thing to build, and Windows warns about it just the same while nothing is signed.

## 2026-12-25 · Updates with one click, from GitHub

Offleash looks for a new version when it opens and once a day, and installs it only after a click. It needs no login and
sends nothing about the user. The hash from GitHub is checked, but releases are not signed with a key of our own.
**Why:** Jan wants updates without a new install each time. The program isn't signed, so replacing it without asking could
alarm Windows or a company's IT department. The hash catches a broken download, not a GitHub account that was taken over;
that needs a key that has to be kept safe. winget only works on Windows, and can't replace a program that Claude sessions
are using.

## 2026-12-25 · Linux as well, from one program for all of it

Offleash also runs on Linux. The release has one Linux program, built on AlmaLinux 9, for Red Hat 9, Ubuntu 22.04 and
anything newer. There are no `.deb` and `.rpm` packages. Red Hat 8 is too old.
**Why:** Jan asked for Linux. A program runs on the system it was built on and on newer ones, so one built on the oldest
is enough. Packages for each kind of Linux are extra work that a prototype doesn't need.

## 2026-12-23 · Architecture rules are checks that fail the build

Module circles, slow work on the thread that draws, limits in code, unused settings, long functions and changed database
steps all fail a test or the linter. The list is in [architecture.md](architecture.md#rules-that-are-checked).
**Why:** Jan asked for rules that make violations less likely to happen again. Most code here is written by agents, and
a written rule alone was broken more than once.

## 2026-12-23 · One window, with a tab for each review

Not a window for each AI session. A review an agent opens never takes the place of what Jan is reading.
**Why:** several agents work at the same time. Tabs with the name and status of each session show all of them in one
place, while windows have to be searched for. The price: every open tab keeps its worktree up to date in the background.

## 2026-12-23 · A comment wakes the session that opened the review, and no other

A review belongs to the last AI session that opened it, and shows its name. Only that session gets the comments, also
after it stopped. Offleash still never starts a session or chats with one. Replaces the part of "Offleash passes on
comments, and never chats" that said it never prompts one.
**Why:** Jan had to tell a stopped session to look at the comments, and with several sessions the wrong one could take
them. Claude Code's own hook wakes a session that is still open. Continuing one from outside could give two copies of it
that both edit the worktree.

## 2026-12-23 · GitHub goes through the GitHub CLI

Offleash runs `gh`, and only to read. It has no login of its own and never sees a token. Replaces the plan in the idea
to keep GitHub tokens in Windows Credential Manager; Bitbucket has no such program, so that is still open.
**Why:** Jan is logged in there already, and doesn't want to manage credentials in Offleash.

## 2026-12-23 · Claude sets up pull requests and posts the comments, not Offleash

Jan gives Claude a link. A skill fetches it into a worktree without a branch, and opens it. On someone else's pull
request, comments are held until Jan finishes the review. Claude then checks them, posts the right ones as they were
written, and comes back with the ones it doubts. Offleash has no list of pull requests, and no code for hosts beyond the
status of a branch.
**Why:** Claude can fetch, and works with every host, while a list repeats what the host's own page does. A comment on
someone else's work must never turn into a change to it.

## 2026-12-23 · An answered comment gets a reply, and is not reopened

A reply goes back to the agent with everything that was said before. There is no button that only reopens a comment.
**Why:** reopening threw the answer away and didn't tell the agent what was still wrong, so it could only guess.

## 2026-12-23 · Comments and marks belong to a branch, and the review moves along

A comment is about the branch it was written on, and shows only there. When a worktree gets another branch while it is
open, the review goes to that branch, after unsaved text is saved or cancelled.
**Why:** agents switch branches in one worktree while they build a stack. Before, comments ended up on code they were not
about, and the review kept showing a branch that was gone.

## 2026-12-23 · A branch is compared with the one it is stacked on

Not with the main branch, unless there is nothing in between. Which one that is comes from git alone, and the reader can
pick another one. A branch without a worktree can be reviewed too, read from git.
**Why:** Jan reviews stacks of pull requests, and wants to see each one as GitHub shows it. For a stack of ten in
slop-overflow, every changed file count was the same as on GitHub. Asking GitHub itself would need a login and a
connection. The price: a branch left behind on an older commit of the same work also counts as a step in the stack.

## 2026-12-23 · Git's history only speaks up when it has something to say

A line's commit shows after a click on its number, and a group page names files that usually change along but didn't
this time. There are no marks for files that changed often, and no review commit by commit.
**Why:** Jan wants to use the history without it being in your face. A file that changes often is not a problem by
itself, while a forgotten companion can be. On 243 past commits of slop-overflow and huusplat, 54 would have had such a
line, and 42 of the 108 named files did change shortly after.

## 2026-12-23 · An AI tool may arrange the groups, but not hide anything

Through MCP it can make, name, reorder and explain groups. Files it leaves out keep a group of Offleash's own, "Easy to
miss" stays Offleash's own choice, and one click shows Offleash's groups instead. There is still no AI in the program.
**Why:** Jan wants Claude to be able to create and reorder groups. The agent that made a change knows its story, but
must not decide what Jan gets to see.

## 2026-12-23 · No "uses" lines between groups

The start page no longer says what a group uses from another one. The order of the groups still follows from it.
**Why:** a reviewer found some of them wrong, because names in comments and attributes counted too, and Jan agreed.

## 2026-12-23 · Review groups of whole files, not one method at a time

A review starts with a page that shows changed settings and 5 to 12 groups of files. A group is one page with its whole
files, tests beside their code and callers first. Files with only small repeated edits, comments or imports are apart.
Replaces the flow order from [idea.md](idea.md#flow-order-without-ai), including the marks for callers and missing tests.
**Why:** on a real change of 59 files the flow gave 90 steps and 23 leftover files, so the reader saw each file in
pieces and never the whole. Grouping gave 7 groups and 5 small ones. Jan did not find the marks useful.

## 2026-12-22 · AI tools start their own MCP helper, no local web server

`offleash mcp` talks over standard input and output, and shares the database with the window. Replaces the MCP server
over local HTTP from [idea.md](idea.md#tech-stack).
**Why:** Jan wants Claude to open Offleash, which a server inside a closed app can't do. Without a port there is also
nothing for a website or another program to connect to.

## 2026-12-22 · Offleash passes on comments, and never chats

It may hand comments to an AI tool, but never starts, prompts or chats with one.
**Why:** a chat would make it a second Claude Desktop, which solves none of the problems Offleash is for.

## 2026-12-22 · GPUI, without a fallback

The window is built with GPUI Kit. Tauri with React is no longer an option to compare with, so a part that falls short
of its target gets fixed in GPUI. Replaces "Rust with GPUI, Tauri as the fallback".
**Why:** Jan: "skip React and go GPUI". GPUI Kit's `Diff` already has code colours, clickable text and room for
comments between lines.

## 2026-12-22 · Everything that can be data is data

Colours, fonts, text, settings, limits and what the app knows about a language live in data files. Code reads them and
never repeats a value. Details: [architecture.md](architecture.md#data-files).
**Why:** Jan: "if something can be data driven it must be data driven". Changing the look or adding a language
shouldn't mean changing the program's logic.

## 2026-12-22 · The standard dark review tool, without a twist

Offleash looks like a calm dark code review tool, with IntelliJ and Rider as the bar for finish. See
[DESIGN.md](../DESIGN.md).
**Why:** Jan compared seven styles, including three small twists on the standard, and chose the plain standard.

## 2026-12-22 · Java, TypeScript, C# and Rust

Click-through and flow order support Java, TypeScript/TSX, C# and Rust, next to SQL and PL/SQL scripts. The
feasibility test uses huusplat (Java, TypeScript, SQL), slop-overflow (C#), Offleash itself (Rust) and the Spring
Framework source for indexing speed.
**Why:** Jan works in all of these, and one ticket can cross several.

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
