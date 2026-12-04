# Opening views at startup (for tests and screenshots)

`FEATHER_DEMO_VIEW` makes Feather open some of its views by itself when it
starts: terminals, a search, the Git tab, Settings or a sidebar picker. It's
for automated test and screenshot runs, which shouldn't click or type into
the window to get there. When it isn't set, Feather starts as usual.

Feather reads it once, when the window opens. A window started this way:

- opens **in the background**, without becoming the active window, so it
  doesn't take the keyboard from what you are using (see
  [Staying in the background](#staying-in-the-background));
- opens at the usual size (1180 × 760) rather than where the last window was,
  and doesn't save its size or place.

Pair it with `FEATHER_DATA_DIR` so the run has its own settings, themes and
windows (see the README's "Building from source"):

```sh
FEATHER_DATA_DIR=/tmp/feather-shots \
FEATHER_DEMO_VIEW="terminal=2;search=fn main" \
  feather --wait ~/code/my-repo
```

On Windows, in PowerShell:

```powershell
$env:FEATHER_DATA_DIR = "$env:TEMP\feather-shots"
$env:FEATHER_DEMO_VIEW = "git=history;picker=branch"
feather --wait C:\code\my-repo
```

## The value

A list of items separated by `;`. Each is a name, or `name=value`. Names and
the values other than search text can be in any case, and spaces around them
are ignored.

| Item | Opens |
|------|-------|
| `terminal` | The terminal panel with one terminal. |
| `terminal=N` | N terminals side by side in one tab (1 to 4). `terminal=2` is a two-way split. |
| `search=TEXT` | The Search tab with `TEXT` searched for, results showing. Everything after the first `=` is the text, so it may contain `=` (but not `;`). |
| `git` | The Git tab. |
| `git=history` | The Git tab with its history open. |
| `settings` | Settings, at the top (Appearance, with the theme list and **Copy for agents**). |
| `settings=SECTION` | Settings, scrolled to a section: `appearance`, `editor`, `terminal`, `git`, `command-line` or `updates`. |
| `picker=branch` | The branch picker at the bottom of the sidebar. |
| `picker=worktree` | The worktree picker. |

Items combine: `terminal=2;git=history;settings=appearance` starts two
terminals, shows the Git tab with its history and opens Settings on top. The
sidebar shows one tab, so of `search` and `git` the last one wins.

Everything except Settings needs a folder open: the one named on the command
line, or otherwise the last one Feather had open. The Git tab and the pickers
need that folder to be a Git repository.

Anything it doesn't understand, or can't open, is skipped with a line starting
`feather: FEATHER_DEMO_VIEW` on stderr, and the rest still opens. It never
stops Feather from starting.

Opening these is the same as clicking through to them, so Feather remembers
what it remembers after a click: that the sidebar is open and whether the Git
history is. With `FEATHER_DATA_DIR` set, that stays in the scratch folder.

## The terminals

Terminals run the shell from **Settings > Terminal > Shell** (`shell` in
`settings.json`), in the open folder, and the panel docks where the settings
say (`terminal_dock`: `"Bottom"` or `"Right"`). Every terminal it starts runs the
same command.

The shell setting is a program and its arguments, separated by spaces; put an
argument with spaces in double quotes. So it can start an agent with a prompt
straight away:

```json
{ "shell": "claude \"Explain what this repository does\"" }
```

or run a script of your own that does whatever the screenshot needs (a path
with spaces goes in quotes too):

```json
{ "shell": "\"C:\\Users\\me\\shots\\start agent.cmd\"" }
```

## Staying in the background

| System | What happens |
|--------|--------------|
| Windows | The window is shown without being activated, so the window you were using stays in front and keeps the keyboard. |
| macOS | Feather asks not to become the active app when it starts, and the window doesn't become the key window. |
| Linux | Neither X11 nor Wayland lets a program ask for this, so it's up to the window manager. Most don't give focus to a window that wasn't started from your own click, but some do. |
