# Feather

A fast, lightweight IDE: an editor, files, search and a terminal, with Git
built in. Run Claude Code or Codex in the terminal beside your code, review what
changed and commit it.

**[feather.lh3k.dev](https://feather.lh3k.dev)** · **[Download](https://github.com/Nyaughh/feather/releases/latest)** for Windows, macOS and Linux

![Feather with src/terminal.rs open and Codex explaining its diff in the right-hand terminal](site/shots/agent.webp)

- **Editor**: syntax-highlighted source you can type in and save, rendered
  Markdown with a switch to the source, and image/SVG previews.
- **Files**: a lazy file tree with git status markers. Changes made outside
  Feather show up within a couple of seconds.
- **Search**: text across the folder (every repository in it), find in the open
  file, and quick open by file name.
- **Terminal**: tabbed terminals in the project folder, inside the window, for
  a shell, the dev server or an agent such as Claude Code or Codex (the Shell
  setting can start one directly, e.g. `claude "fix the tests"`). Split a tab
  to run shells side by side, and dock the panel at the bottom or on the right
  from its `...` menu. Drag to select output and keep dragging past the top
  or bottom edge, or use the wheel, to select across screens. Copy with
  Ctrl+C (Cmd+C on macOS), or choose **Copy all output** from `...` to copy
  the active pane's retained history and screen. Click an HTTP(S) URL or
  `localhost:port/path` to open or copy the link.
- **Git**: staged and unstaged changes, per-file diffs, stage / unstage / discard,
  commit, amend and undo the last commit, stash, and pull / push / fetch. Recent
  history with a branch graph; click a commit to see what it changed.
- **Several repositories in one folder**: Feather finds git repositories in the
  open folder's subfolders (two levels down by default, skipping `node_modules`
  and `target`), even when the folder itself isn't one. The Git tab has a
  searchable list of them with each one's branch and change count, and follows
  the repository of the file in the editor. The file tree marks each file from
  the repository it belongs to. Turn it off or change the depth in
  **Settings > Git**.
- **Branches and worktrees**: side by side at the bottom-left, each with a search
  field; click either to switch, or type a new name in the branch picker to
  create one. Branches that only exist on the remote are listed too, and Feather
  fetches every few minutes.
- **Windows**: open as many windows as you like, each with its own folder, tabs,
  terminals and git view. The File menu at the top left opens a new window, a
  folder, a file or a recent folder, and Close Folder goes back to the home
  screen and its list of recent folders. From a terminal, `feather .` opens the
  folder you're in (see [The `feather` command](#the-feather-command)).
- **Themes**: nine built in, each light and dark, and any tweakcn or shadcn/ui
  theme can be pasted in. Plus accent colour, font size, line wrap and indentation.
  A theme can also be a folder of files with a background picture or animated
  water behind see-through panels, and an optional sound; see
  [Theme files](#theme-files).
- **Blame**: who last changed the current line, beside the line and in the status
  bar. It can be turned off in Settings.
- **Updates**: Feather checks for new releases and can install them itself,
  showing how far a download has got.

Feather is written in Rust with [egui](https://github.com/emilk/egui). It ships as a
single native binary, only repaints when something changes, and does all disk and
git work off the UI thread.

## Run a terminal on launch

In **Settings > Terminal**, turn on **Run a terminal when Feather starts** and
enter a program such as `claude` or `codex`. Install the program first. Choose
the opened project or pick a fixed working folder. If Feather would otherwise
open its home screen, it opens that fixed folder as the project. The startup
panel opens on the right by default. Its position is separate from the dock
you use for manual terminals.

Use a program name on PATH or an absolute executable path, followed by optional
arguments. Double quotes group whitespace, `""` passes an empty argument, and
backslashes are literal. For example, `codex "explain the tests"` passes one
argument. The working folder goes in the folder picker. Feather passes the
arguments directly, so shell variables, pipelines and redirects stay literal.
The command field does not support literal double quotes. On Windows, select a
native `.exe`. For a tool installed as a script, specify its installed
interpreter and the absolute script path as separate arguments.

Feather uses your local profile's `settings.json` and starts the program in
its interactive terminal when Feather is running as an ordinary user. Claude Code and
Codex handle their own trust and approval prompts. Feather excludes relative
PATH entries, the launch directory, and directories inside the project,
working folder or their Git checkouts from automatic program lookup. Project
files, themes and window state cannot enable the command.

A cold launch can reopen the last project and start one terminal. New windows,
opening another folder, changing settings and restarting for an update do not
run it again. If the command or folder is unavailable, Feather shows an error.
Correct the setting and relaunch Feather to try again. The switch is off by
default.

## Install

**macOS** - paste this into Terminal:

```sh
curl -fsSL https://feather.lh3k.dev/install.sh | bash
```

It downloads the newest release, checks it against the published checksum and
puts Feather in Applications, with no password and no settings changed. Feather
isn't notarized by Apple, and macOS refuses to open such an app when a browser
downloaded it; a copy fetched this way isn't held back. This is not
notarization, and the rest of macOS's protections still apply. You can read
[the script](site/install.sh) first.

Or download `feather-macos-universal.zip` from the
[latest release](https://github.com/Nyaughh/feather/releases/latest) and drag
Feather into Applications. If macOS blocks it, open System Settings > Privacy &
Security > Open Anyway.

**Windows** - run `feather-windows-x86_64-setup.exe` from the
[latest release](https://github.com/Nyaughh/feather/releases/latest).

**Linux** - unpack `feather-linux-x86_64.tar.gz` from the
[latest release](https://github.com/Nyaughh/feather/releases/latest) and run
`./feather`.

The [website](https://feather.lh3k.dev/#install) has the steps for each system.
Feather needs `git` on your `PATH`, and keeps itself up to date after that.

## The `feather` command

Open files and folders from a terminal, the way `code` works with VS Code:

```sh
feather .              # this folder as the workspace
feather t2chat         # another folder
feather src/main.rs    # a file, in the repository it belongs to
feather notes.md       # a file that doesn't exist yet: opens empty, created on save
feather                # just start Feather (it reopens the last repository)
```

Paths are relative to the terminal's current folder, and the command returns
to the prompt straight away. If a Feather window already shows that folder (or
the repository a file is in), that window comes to the front and opens it; a
window with nothing open is reused too. Otherwise a new window opens.

| Option               | Effect                                              |
|----------------------|-----------------------------------------------------|
| `-n`, `--new-window`   | Always open a new window                            |
| `-r`, `--reuse-window` | Open in the most recent window, replacing its folder |
| `-w`, `--wait`         | Open a new window and return when it closes         |
| `-h`, `--help`         | Show the options                                    |
| `-v`, `--version`      | Show the version                                    |

Putting the command on your `PATH`:

- **Windows**: the installer does it (the *Add the "feather" command to PATH*
  option, on by default). Open a new terminal afterwards. It works in
  PowerShell, Command Prompt and Git Bash, and the uninstaller removes it.
  The command is `bin\feather.exe`, a small console program (built from
  `src/bin/feather-launcher.rs`) that runs Feather with the same arguments.
- **macOS**: in Feather, open Settings > Command line > **Install**. This links
  `/usr/local/bin/feather` to the app, asking for your password if that folder
  needs it.
- **Linux**: Settings > Command line > **Install** links `~/.local/bin/feather`
  to the program. Most distributions already have `~/.local/bin` on `PATH`;
  Feather says so if yours doesn't.

## Building from source

You need a [Rust toolchain](https://rustup.rs).

```sh
cargo run --release            # reopens the last repository
cargo run --release -- ~/code/my-repo
```

The optimized binary is written to `target/release/feather`. A build only hands
paths to windows of the same program file, so one built from source and an
installed Feather keep to their own windows. Debug builds stay attached to the
terminal instead of returning to the prompt, so their output stays visible.

To run a build without touching your own settings, set `FEATHER_DATA_DIR` to
a folder. Everything Feather keeps per user then goes there: `settings.json`,
eframe's saved window state (`app.ron`), the themes folder, and the registry
its windows use to find each other, so it also keeps to its own windows.

```sh
FEATHER_DATA_DIR=/tmp/feather-try cargo run --release
```

(On Windows, changing `APPDATA` isn't enough: Feather asks Windows where that
folder is rather than reading the variable.)

## Theme files

Besides the built-in themes and ones pasted in from tweakcn, a theme can be a
folder with a `theme.toml` in it: its colours, and optionally a background (a
picture, or Feather's animated water), your own character picture in front of
it, and how see-through the panels are. **Settings > Appearance > Open themes folder**
shows where these folders go. Feather notices new and changed themes while it
runs, in every window, and lists anything wrong with them under the themes in
Settings. The **Showcase** switch there makes the panels nearly clear to show a
background off, while keeping text readable.

Browse the [theme directory](https://feather.lh3k.dev/themes/), download a
`.feathertheme` file and choose **Import .feathertheme** in Settings. Use
**Publish a theme** in the directory to share a manifest and assets you have
permission to redistribute. Exclude commercial recordings. The [theme guide](docs/themes.md#importing-and-publishing-themes)
covers bundle limits, updates, reports and removal.

In Settings, **Sound effects** controls menu cues and **Theme music** controls
the background track. To pair any theme with music from your computer, select
the theme and choose **Use my own music…**. That track stays private.

Persona, one of the built-in themes, is written this way: deep-blue animated
water behind navy glass, with square corners. Its look is inspired by
[Kueori/Persona-Theme](https://github.com/Kueori/Persona-Theme). The format is
described in full in [docs/themes.md](docs/themes.md).

An AI agent can make one for you. **Copy for agents**, next to Open themes
folder in Settings (and on the website), copies a set of instructions
([docs/theme-agent-prompt.md](docs/theme-agent-prompt.md)) that you can paste
into Claude, ChatGPT, Codex or any other agent before describing the theme you
want. They cover where the files go, the whole format and how to check the
result, and work whether or not the agent can write files itself.

## Shortcuts

`Ctrl` is `Cmd` on macOS.

| Shortcut         | Action                         |
|------------------|--------------------------------|
| `Ctrl+Shift+N`   | New window                     |
| `Ctrl+O`         | Open a folder                  |
| `Ctrl+Shift+O`   | Open a file                    |
| `Ctrl+Shift+W`   | Close the window               |
| `Ctrl+P`         | Go to file                     |
| `Ctrl+Shift+F`   | Search in files                |
| `Ctrl+F`         | Find in the open file          |
| `Ctrl+S`         | Save the file being edited     |
| `` Ctrl+` ``     | Show or hide the terminal      |
| `` Ctrl+Shift+` `` | New terminal                 |
| `Ctrl+Shift+5`   | Split the terminal (`Cmd+\` on macOS) |
| `Ctrl+Alt+Left` `Right` | Previous or next split  |
| `Ctrl+1` `2` `3` | Files, Search and Git tabs     |
| `Ctrl+Enter`     | Commit (in the Git tab)        |
| `Ctrl+B`         | Hide or show the sidebar       |
| `Ctrl+,`         | Settings                       |
| `Ctrl+R`         | Refresh from disk              |

## How it works

| Module        | Role                                                                 |
|---------------|----------------------------------------------------------------------|
| `git.rs`      | Runs the `git` CLI: status, diff, branches, search (grep), blame.    |
| `worker.rs`   | Background threads; results come back to the UI as events.           |
| `document.rs` | Loads files and syntax-highlights them.                              |
| `diff.rs`     | Parses unified diffs into rows.                                      |
| `graph.rs`    | Lays out the lines of the commit graph.                              |
| `tree.rs`     | The lazily-read file tree.                                           |
| `app.rs`      | Application state; applies UI commands and worker events.            |
| `ui/`         | Drawing: title bar, sidebar, editor and diffs, settings, widgets.    |
| `theme.rs`    | The current colors, fonts and metrics.                               |
| `themes.rs`   | The built-in themes, and importing one from tweakcn / shadcn CSS.    |
| `theme_files.rs` | Themes as folders of files: reading them, and watching the folder. |
| `backdrop.rs` | A theme's background and character, and how clear the panels are.   |
| `water.rs`    | The animated water background.                                       |
| `terminal.rs` | Shells running in pseudo-terminals, and their screen state.          |
| `images.rs`   | Finds and decodes every image shown, including README badges.        |
| `markdown.rs` | Turns the HTML in a README into Markdown the viewer can show.        |
| `settings.rs` | Everything the user can change, saved between runs.                  |
| `store.rs`    | The settings file every window shares, merged so none undo another.  |
| `update.rs`   | Checks GitHub for a newer release and installs it.                   |

Each window is its own process, so closing one leaves the rest running and
quitting the last one quits Feather. The windows share one settings file: a
window writes only the settings it changed and picks up the others' changes,
including the list of recent folders. Starting Feather with no folder reopens
the folder of the window closed last, unless another window already shows it, in
which case it starts on the home screen.

Feather shells out to `git` rather than linking a git library, so commits use your
hooks, signing and credential helpers exactly as they do in a terminal.

A background thread per repository re-checks git status and the open diff every
two seconds while the window is focused (and immediately when it regains focus);
repositories other than the one the Git tab shows check every six seconds and
leave their branches and history alone until they are picked. Another thread
watches the open file and looks for repositories added to or removed from the
folder. The window is only redrawn when something actually changed.

## Releasing

1. Set the new version in `Cargo.toml` and add a `## <version>` section to
   `CHANGELOG.md`; that section becomes the release notes.
2. Run the **Release** workflow from the Actions tab with that version. It
   builds the three downloads, then creates the tag and the GitHub release.

The website (`site/`, deployed by Vercel) reads releases from GitHub when it
loads, so it picks up a new one without a redeploy. Installed copies find the
release the same way and offer to update, which relies on the download names
(`feather-windows-x86_64.exe` and so on) and `SHA256SUMS.txt` staying the same.

## Tests

```sh
cargo test
```

## Brand

The mark is a single feather, from a sheet of options drawn for Feather by a
designer: a solid vane, notched twice on its leading edge, with the shaft cut
through it and curling away as the quill. It was picked from that sheet because
it is one shape that still reads as a feather at 16 px, and its tall, diagonal
build fills a square icon.

| | |
|---|---|
| **Mark** | `assets/brand/feather-black.svg` and `feather-white.svg`, the one-colour versions for anything that isn't the icon |
| **Blush** `#FAF5EF` → `#EFC3AE` | Golden-hour blush, the brand colour: a cream tile warming to a soft rose-peach from the quill to the tip, like a feather in low sun |
| **Brown** `#35261F` | The mark on the tile |
| **Tile** | The blush gradient in a rounded square, with a thin warm edge (`#5E3A2A` at 24%) so it keeps its outline on white. Corner radius 22.5% of the tile, mark about 64% of the canvas height. Below 64 px the tile fills the square, the mark grows to 72-80% and the edge thickens, so it stays legible. macOS uses Apple's grid (an 824 px tile on 1024) with a soft warm shadow |
| **Accent** `#EFBFA8` | The blush as a single colour: the website's accent (with `#2A1E19` text) and the app's default accent in dark mode. Light mode uses `#A9563F`, the terracotta it deepens to, because the blush is too pale to stand out on white |

The app's default accent is the brand's: Feather's own theme uses the blush,
and Settings > Accent colour offers it alongside Monochrome, Deep blue, Teal,
Soft violet, Indigo, Orange and Pink. Each preset has a dark and a light shade
chosen so that it stands out from the panels (3:1 or better) and the text on
it reads (4.5:1 or better); a test checks both. Don't recolour the mark, add
outlines or effects, or rotate it.

Every icon is generated from the black mark. After changing it or the colours,
run `pip install pillow resvg-py` once, then `python tools/build-icons.py`, and
commit what it writes: the white mark and the tile SVGs in `assets/brand/`,
`assets/icon.ico`, `icon.png` and `icon-1024.png` (the macOS bundle's source),
and the favicons, header logo, icon and social card in `site/`. The social card
is `assets/brand/og-base.png` (a screenshot of the site) with the tile added.

## Fonts

The bundled [Inter](https://rsms.me/inter/) and
[Montserrat](https://github.com/JulietaUla/Montserrat) (both SIL Open Font
License) and [Phosphor Icons](https://phosphoricons.com) (MIT) fonts are in
`assets/fonts` alongside their licenses.
