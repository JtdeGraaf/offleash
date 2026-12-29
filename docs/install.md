# Install Offleash

For a 64-bit Intel or AMD PC with git and an AI tool that supports MCP. Only Claude Code is tested. Rust is not needed.

- **Windows** 10 or 11, with [Git for Windows](https://git-scm.com/download/win).
- **Linux** with a desktop: Ubuntu 22.04, Red Hat 9, or newer. It needs `libxkbcommon-x11` and a graphics driver with
  Vulkan or OpenGL, which most desktops have. **Linux support is new and was not tried on a real PC yet.**

**WSL:** not supported yet. An AI tool that runs inside WSL can't use the Offleash on Windows.

## Do this yourself

1. Download `offleash-<version>-windows-x64.zip`, or `offleash-<version>-linux-x64.tar.gz`, from the
   [releases](https://github.com/JtdeGraaf/offleash/releases) and unpack it.
2. Start `offleash.exe` with a double click, or `./offleash` on Linux from a terminal. The program is not signed, so
   Windows can warn about it. If your company blocks it, ask your IT department; don't work around it.
3. Click "Install". Offleash puts itself in `.offleash` in your user folder, and in the start menu.
4. Click "Copy what to ask it", paste it in your AI tool and send it. The tool connects itself to Offleash and tells you
   what it changed.
5. Start a new session in one of your repositories and ask: "open this in Offleash".

You can delete the download after that. Do steps 2 and 3 yourself: a folder that an AI tool makes can be one that only that
tool sees, as in the Claude desktop app.

## For the AI tool

The paths are those of Windows. On Linux the program is `offleash` without `.exe`, and the data is in
`~/.local/share/Offleash` instead of `%APPDATA%/Offleash`.

The user asked you to connect Offleash. Change only what is described here. When something is different from what you
read here, stop and ask.

This guide, `hooks.json` and `skills` are in `~/.offleash`.

1. Check that `~/.offleash/offleash.exe` and `%APPDATA%/Offleash` exist, and that `git --version` works. When one is
   missing, ask the user to do the steps above first. Don't start the program or make the folder yourself.
2. Add an MCP server with the name `offleash` to your own settings, for all projects. Its command is the full path of the
   program, with the argument `mcp`. In Claude Code:
   `claude mcp add --scope user offleash -- C:/Users/<you>/.offleash/offleash.exe mcp`.
   Examples for other tools are in the [guide](https://github.com/JtdeGraaf/offleash/blob/main/docs/guide.md#other-ai-tools).
   When `claude` is not a command here, give the user this line to run in a terminal.
3. When you support skills, copy the folder `skills/offleash-pr` to where yours are. In Claude Code that is
   `~/.claude/skills/offleash-pr`.
4. Only in Claude Code, because the hooks are made for it. In another tool, tell the user to say "handle my Offleash
   comments". Show the user what the hooks in `hooks.json` do, and ask whether they want them: you then get new comments by
   themselves, in every project, and a comment wakes a session that stopped. Without them, the user says "handle my Offleash
   comments". On a yes:
   - Copy `~/.claude/settings.json` to `settings.json.before-offleash` beside it.
   - Add each hook from `hooks.json` to the list of the same event. Keep every hook and setting that is there. When a
     hook for Offleash is there already, replace only that one.
   - Check that the file is still valid JSON.
5. Check that `offleash` is connected. In Claude Code, `claude mcp list` shows it.
6. Tell the user what you changed, and that sessions that are open now have to be started again.

## Good to know

- Offleash never changes your code, and sends nothing about you or your code over the internet. At the start and once a day
  it asks GitHub for the newest version of Offleash. When the [GitHub CLI](https://cli.github.com) is installed, it also asks that for the
  status of pull requests. Comments go to your
  AI tool, which sends them to its maker like everything else you ask it.
- Your comments and settings are in `%APPDATA%\Offleash`, or on Linux in `~/.local/share/Offleash`.
- When Offleash crashes, it saves what went wrong in `crash.txt` in that same folder. It sends it nowhere. There can be names
  of your folders in it, so read it before you share it.
- Repositories come into the inbox when you add them there, or when your AI tool opens one.
- Without GitHub, everything works except the status of pull requests. For a pull request on Bitbucket, your AI tool
  needs its own way to read it, or you give it the branch: "open branch X against develop in Offleash".
- F4 opens Visual Studio Code. For another editor, see "Your editor" in the [guide](https://github.com/JtdeGraaf/offleash/blob/main/docs/guide.md#your-editor). For IntelliJ, add this to
  `%APPDATA%\Offleash\settings.json`, with your own path:

  ```json
  "editor": {
    "program": "C:/Program Files/JetBrains/IntelliJ IDEA 2026.1/bin/idea64.exe",
    "arguments": ["--line", "{line}", "{path}"]
  }
  ```

- On Linux, new edits don't show in a very large repository when the system watches too few folders. Raise
  `fs.inotify.max_user_watches` then.

## Update

Offleash tells you when there is a new version. Click "Update": it downloads the version, checks it, replaces itself and
starts again. Your comments stay, and so does the old version when something goes wrong.

- Sessions that are open keep the old version. When they can't read your comments any more, start them again.
- The skill is updated too, unless you changed it.
- Offleash never changes the settings of your AI tool. It tells you when there are new hooks. Then let the tool do step 4
  of "For the AI tool" in `~/.offleash/INSTALL.md` again.
- To never look for a new version, click the gear at the top right and turn off "Look for new versions".

Version 0.1.0 can't do this yet. Close Offleash and all sessions, and install the new version as above.

## Remove

1. Take the MCP server `offleash` out of your AI tool. In Claude Code: `claude mcp remove --scope user offleash`
2. In Claude Code, take the hooks for Offleash out of `~/.claude/settings.json`.
3. Delete the skill (in Claude Code `~/.claude/skills/offleash-pr`), `~/.offleash` and `%APPDATA%\Offleash`. The last one has your comments.
4. Take it out of the start menu: delete `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Offleash.lnk`, or on Linux
   `offleash.desktop` and `offleash.svg` in `~/.local/share/applications`.
