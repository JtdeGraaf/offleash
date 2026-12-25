# Install Offleash

For a 64-bit Intel or AMD PC with git and Claude Code. Rust is not needed.

- **Windows** 10 or 11, with [Git for Windows](https://git-scm.com/download/win).
- **Linux** with a desktop: Ubuntu 22.04, Red Hat 9, or newer. It needs `libxkbcommon-x11` and a graphics driver with
  Vulkan or OpenGL, which most desktops have. **Linux support is new and was not tried on a real PC yet.**

## Do this yourself

1. Download `offleash-<version>-windows-x64.zip`, or `offleash-<version>-linux-x64.tar.gz`, from the
   [releases](https://github.com/JtdeGraaf/offleash/releases) and unpack it.
2. Copy `offleash.exe` to a new folder `.offleash` in your user folder: `C:\Users\<you>\.offleash\offleash.exe`.
   On Linux that is `~/.offleash/offleash`.
3. Start it once with a double click, or on Linux from a terminal, and leave it open. The
   program is not signed, so Windows can warn about it. If your company blocks it, ask your IT department; don't work
   around it.
4. Give Claude Code this prompt, with the right folder:

```
Connect Offleash to Claude Code on this PC. I unpacked it in <the unpacked folder>.
Read INSTALL.md there, do the part "For Claude", and tell me what you changed.
```

5. Start a new Claude session in one of your repositories and ask: "open this in Offleash".

Start it yourself in step 3, before Claude does. In the Claude desktop app, a data folder that Claude makes first can be
one that only that app sees.

## For Claude

The paths are those of Windows. On Linux the program is `offleash` without `.exe`, and the data is in
`~/.local/share/Offleash` instead of `%APPDATA%/Offleash`.

The user asked you to connect Offleash. Change only what is described here. When something is different from what you
read here, stop and ask.

1. Check that `~/.offleash/offleash.exe` and `%APPDATA%/Offleash` exist, and that `git --version` works. When one is
   missing, ask the user to do the steps above first. Don't start the program or make the folder yourself.
2. Add the MCP server for all projects, with the full path:
   `claude mcp add --scope user offleash -- C:/Users/<you>/.offleash/offleash.exe mcp`.
   When `claude` is not a command here, give the user this line to run in a terminal.
3. Copy the folder `skills/offleash-pr` to `~/.claude/skills/offleash-pr`.
4. Show the user what the hooks in `hooks.json` do, and ask whether they want them: Claude then gets new comments by
   itself, in every project, and a comment wakes a session that stopped. Without them, the user says "handle my Offleash
   comments". On a yes:
   - Copy `~/.claude/settings.json` to `settings.json.before-offleash` beside it.
   - Add each hook from `hooks.json` to the list of the same event. Keep every hook and setting that is there. When a
     hook for Offleash is there already, replace only that one.
   - Check that the file is still valid JSON.
5. Only on Linux: put Offleash in the menu. Copy `offleash.svg` to `~/.offleash`, and `offleash.desktop` to
   `~/.local/share/applications` with the full path of the home folder instead of `HOME`.
6. Check it: `claude mcp list` shows `offleash` as connected.
7. Tell the user what you changed, and that sessions that are open now have to be started again.

## Good to know

- Offleash itself sends nothing over the internet, and never changes your code. Only when the
  [GitHub CLI](https://cli.github.com) is installed does it ask that for the status of pull requests. Comments go to Claude
  Code, which sends them to Anthropic like everything else you ask it.
- Your comments and settings are in `%APPDATA%\Offleash`, or on Linux in `~/.local/share/Offleash`.
- Repositories come into the inbox when you add them there, or when Claude opens one.
- Without GitHub, everything works except the status of pull requests. For a pull request on Bitbucket, Claude needs
  its own way to read it, or you give it the branch: "open branch X against develop in Offleash".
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

Unpack the new version, close Offleash and all Claude sessions, and replace `offleash.exe` and the skill. Your comments
stay.

## Remove

1. `claude mcp remove --scope user offleash`
2. Take the hooks for Offleash out of `~/.claude/settings.json`.
3. Delete `~/.claude/skills/offleash-pr`, `~/.offleash` and `%APPDATA%\Offleash`. The last one has your comments. On
   Linux also delete `~/.local/share/applications/offleash.desktop`.
