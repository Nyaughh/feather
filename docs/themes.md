# Theme files

A Feather theme can be a folder of files: a `theme.toml` that gives its colours,
and, if you like, a background picture (or Feather's animated water), your
own character picture in front of it, how see-through the panels are, and a
sound to play (only if you enable Theme music). Feather watches the
themes folder, so a theme appears in **Settings > Appearance** as soon as it's
saved, and changes to it show up a moment later in every open window.

Themes pasted in from tweakcn still work as before. Theme files are a second
way, made to be easy to write by hand or by an AI agent.

To have an AI agent make one, use **Copy for agents** next to **Open themes
folder** in Settings (or on the website). It copies
[theme-agent-prompt.md](theme-agent-prompt.md), a self-contained version of
this page written for agents: paste it into any agent's chat, then describe the
theme you want. It tells agents not to invent, draw or generate characters or
other pictures: they use only pictures you give them, and make one only if you
explicitly ask.

## Where themes go

Each theme is a folder inside the themes folder. **Settings > Appearance > Open
themes folder** opens it (and makes it, the first time).

| System  | Themes folder                                                    |
|---------|------------------------------------------------------------------|
| Windows | `%APPDATA%\feather\data\themes`                                  |
| macOS   | `~/Library/Application Support/feather/themes`                   |
| Linux   | `$XDG_DATA_HOME/feather/themes`, usually `~/.local/share/feather/themes` |

```text
themes/
  night-harbour/       the folder's name is the theme's id
    theme.toml         required
    background.jpg     your own pictures, if the manifest names any
    character.png
```

On Windows the folder is found through Windows (the user's Roaming AppData
known folder), not the `APPDATA` variable, so changing that variable doesn't
move it. With `FEATHER_DATA_DIR` set (see the README's "Building from source"),
the themes folder is `themes` inside that folder, on every system.

Folders whose names start with `.` are skipped. Pick a theme by clicking it in
Settings; Feather remembers it as `file:<folder name>`.

## Importing and publishing themes

In Settings, choose **Browse registry** to load the first page. Use **Next page** and
**Previous page** to browse, or choose **Browse registry** again to refresh.

You can also download a
`<slug>.feathertheme` file from the [theme directory](https://feather.lh3k.dev/themes/).
In Feather's Settings, choose **Import .feathertheme** and open the download.
Feather selects the installed theme. Importing a changed version preserves the older folder and its edits.

To share a theme, open **Publish a theme** in the directory. Pick a slug such as
`night-harbour` (1–64 lowercase ASCII letters or digits, with single hyphens between groups).
Include only work you own or have permission to redistribute. Exclude commercial recordings,
private music and local overrides. Confirm the rights declaration for the files you submit.
Save the private edit token returned on first publish. Use the same slug and token to
publish an update or choose **Remove a theme**. Removed slugs stay reserved.
Avoid Windows device names when choosing a slug. Anyone can use **Report** on a listing.
The site sends the version displayed on that listing. For moderator removal, enter the
integer version you inspected in the **Reviewed version** field. If the theme has
changed, refresh the directory and review the new version before acting again.

### Files accepted by the registry

- Include one UTF-8 `theme.toml` of at most 256 KiB. A bundle holds at most 40 files,
  including the manifest, and at most 2 MiB of decoded data across all files combined.
  Give the theme a name of 1–120 Unicode code points after trimming, without control
  characters. Use recognised keys and values within their documented ranges.
- Put every file at the top level. Use 1–128 ASCII characters per filename.
  Start with a letter or digit and use only letters, digits, dots, underscores and hyphens.
  Avoid trailing dots and Windows device names such as `CON.png`. Names must be unique
  even when compared without case.
- Include only images or audio named in the active `background.image`, `character.image`,
  `sound.file` or `interaction.hover`, `interaction.activate` and `interaction.back` fields.
  Match filenames exactly, including case. Use PNG or JPEG for images and MP3, Ogg Vorbis,
  FLAC or WAV for audio. Keep images within 8192 pixels on each side.
  Some formats and subfolders that work locally cannot be published.
- Keep Persona's local override files (`persona-lobby.*`, `persona-hover.*`, `persona-activate.*`
  and `persona-back.*`) out of the bundle. Never export tracks from Feather's private music folder.

### Registry API

Send requests to [the theme API](https://feather.lh3k.dev/api/themes).
A bundle is a JSON object with a `files` array. Each entry has a `name` and a `data`
string containing the file bytes in standard padded base64.

Listings return up to 100 themes per page, sorted by slug in ascending ASCII order.
When the response includes `nextCursor`, request the next page with `?after=<nextCursor>`.
The last page omits the cursor. To refresh the directory, start again with a plain GET.

| Request | Result |
|---|---|
| GET | `{"themes":[{"slug":"night-harbour","name":"Night Harbour","version":1}]}` |
| GET with `?slug=night-harbour` | The bundle, ready to save as `night-harbour.feathertheme`. |
| POST JSON with `action` set to `publish`, plus `slug`, `bundle` and `rights: true` | Returns `slug` and `version`, plus a private `token` on first publish. Supply the token when updating. |
| POST JSON with `action` set to `report`, plus `slug` and the displayed integer `version` | Records a report for that version. If the listing has changed, returns HTTP 409. |
| POST JSON with `action` set to `remove`, plus `slug`, `token` and the reviewed integer `version` | Requires `version` for moderator removal. Owners can omit it when using their edit token. If a supplied version differs from the current one, returns HTTP 409 and keeps the listing. |

For hosting, storage and moderation, see [Registry operations](registry-operations.md).

## A complete example

```toml
name = "Night Harbour"
description = "Teal glass over night-time water, with square corners."

[dark]
shell = "#061a22"
panel = "#0a2530"
text = "#e8fbff"
text_secondary = "#bfe3ea"
accent = "#3fe0c8"
radius = 0

[light]
panel = "#f6fdfe"
text = "#0b2a33"
accent = "#0a7c70"

[background]
type = "water"
water_top = "#2fd8c8"
water_bottom = "#032a4a"
water_light = "#b8fff4"
scrim = 0.1

[panels]
opacity = 0.6
```

To stand your own picture in front of the water, put it in the folder and add:

```toml
[character]
image = "character.png"
position = "right"
height = 0.6
```

Feather ships one theme written this way, **Persona**
([`assets/themes/persona/theme.toml`](../assets/themes/persona/theme.toml)):
deep-blue animated water behind navy glass, square corners and a cyan accent,
dark only, with no character. It is inspired by Kueori/Persona-Theme
(<https://github.com/Kueori/Persona-Theme>): the water, its colours and timing,
and the panels' transparency follow that theme's look, redrawn in Feather's own
code with none of its files or artwork.

## The manifest, `theme.toml`

[TOML](https://toml.io): `key = value` lines, grouped under `[section]`
headings. Text goes in double quotes; numbers and `true`/`false` don't.

### Top level

| Key           | Type | Default  | Meaning                                      |
|---------------|------|----------|----------------------------------------------|
| `name`        | text | required | The name shown in Settings.                  |
| `description` | text | `""`     | Shown when the pointer rests on the theme.   |
| `author`      | text | `""`     | Who made it. Not shown; for your own notes.  |

### `[dark]` and `[light]`

The colours for each mode. Give at least one of the two sections; if there's
only one, it's used in both modes. Each section needs `panel` and `text`; every
other colour is worked out from those two when it's left out.

| Key              | Default when left out                      | Used for                                  |
|------------------|--------------------------------------------|-------------------------------------------|
| `panel`          | required                                   | The main background: editor, terminal.    |
| `text`           | required                                   | Body text.                                |
| `shell`          | `panel`, a little darker                   | Title bar, sidebar, the window around the panels. |
| `elevated`       | `panel` (a touch lighter when dark)        | Menus, popups and dialogs.                |
| `input`          | `panel` (a little darker when dark)        | Text fields.                              |
| `border`         | `panel` 12% of the way to `text`           | Dividers and outlines.                    |
| `border_strong`  | `border`, a step towards `text`            | Outlines of controls.                     |
| `text_secondary` | `text` 35% of the way to `panel`           | Less important text.                      |
| `text_muted`     | between `text_secondary` and `panel`       | Hints and labels.                         |
| `text_faint`     | closer still to `panel`                    | The faintest marks.                       |
| `accent`         | Feather's accent                           | Buttons, selections, links.               |
| `green`          | Feather's, made readable on `panel`        | Added lines, strings in code.             |
| `red`            | likewise                                   | Removed lines, errors, tags in code.      |
| `yellow`         | likewise                                   | Warnings, types in code.                  |
| `blue`           | likewise                                   | Functions in code.                        |
| `orange`         | likewise                                   | Numbers in code.                          |
| `purple`         | likewise                                   | Keywords in code.                         |
| `teal`           | likewise                                   | Escapes in code.                          |
| `radius`         | `6` (a number from 0 to 12)                | Corner rounding of buttons and rows, in points. |

Whether a side counts as dark is decided by how dark its `panel` is, not by the
section's name. Which side is shown is the user's choice, in **Settings >
Appearance > Mode**: System (the default, following the computer's light or
dark setting), Dark or Light.

Colours can be written as `"#rgb"`, `"#rrggbb"` (an `#rrggbbaa` alpha is
ignored), `"rgb(30 102 245)"`, `"hsl(220 91% 54%)"` or
`"oklch(0.55 0.2 260)"`.

The **Accent colour** setting still applies over a theme file's accent, as it
does for every theme.

### `[background]`

| Key            | Type                              | Default                       | Meaning |
|----------------|-----------------------------------|-------------------------------|---------|
| `type`         | `"none"`, `"image"` or `"water"`  | `"image"` if `image` is set, otherwise `"none"` | What is drawn behind the panels. |
| `image`        | text: a file in the theme's folder | required for `"image"`       | The picture. |
| `fit`          | `"cover"` or `"contain"`          | `"cover"`                     | `cover` fills the window and crops the picture's edges; `contain` shows all of it, centred, with the shell colour around it. |
| `scrim`        | number, 0 to 0.9                  | `0.15`                        | How much of the shell colour (for water behind a dark theme, `water_bottom`) is laid evenly over the background and character, to quieten them. |
| `animate`      | `true` or `false`                 | `true`                        | Water only: whether it moves. |
| `water_top`    | colour                            | `"#0ef0fc"`                   | Water only: just under the surface. |
| `water_bottom` | colour                            | `"#0003ad"`                   | Water only: the depths. |
| `water_light`  | colour                            | `"#8ffaff"`                   | Water only: the ripples of light. |

The background, the character and `[panels]` are the same in both modes; only
the colours change. In light mode, text over dark water or a dark picture gets
pale strips of the light side's `shell` colour under it (see Showcase, below).
Pick a background that works under both if both matter.

The water moves at a few frames a second while the window has focus and
someone is using it. It stands still when the window is in the background or
minimised, or after 30 seconds without input, so it costs next to nothing; the
next key press or pointer movement starts it again.

### `[character]`

Your own picture (a person, a mascot, a plant) standing on the bottom edge of
the window, over the background and under the panels. It's an empty slot:
Feather ships no characters, and the themes it comes with have none.

| Key        | Type                                | Default    | Meaning |
|------------|-------------------------------------|------------|---------|
| `image`    | text: a file in the theme's folder  | required   | SVG or PNG with a transparent background (JPEG and WebP work too, but have no transparency). |
| `position` | `"left"`, `"center"` or `"right"`   | `"right"`  | Where along the bottom edge it stands. |
| `height`   | number, 0.2 to 1                    | `0.85`     | Its height as a share of the window's: `0.2` is a fifth of it, a small mascot. |
| `opacity`  | number, 0.1 to 1                    | `1`        | How solid it is. |

Its width follows the picture's own shape (an SVG's `width` and `height`, a PNG's size),
so crop it close. If that would make it wider than half the window, the whole
character is shrunk, keeping its shape, to half the window's width. It stands
2% of the window's width (at most 24 points) in from the left or right edge.

### `[panels]`

| Key       | Type             | Default | Meaning |
|-----------|------------------|---------|---------|
| `opacity` | number, 0.5 to 1 | `0.85`  | How solid the title bar, sidebar, editor and terminal are over the background. `1` is solid. Ignored when there's no background or character. |

Menus, popups and dialogs are always solid. Over water, the panels act as
frosted glass: the ripples and bubbles behind them are softened.

### `[interaction]`

All five keys are optional. `row_highlight` takes a color and paints hovered rows with one solid, square-cornered bar across the row. The bar sits slightly below the lettering, so the tops of the letters rise above its upper edge. Choose a fill that keeps both text and muted shortcuts legible. The row keeps its original hit area.

`title_menu`, when `true` (it needs `row_highlight`), lays the welcome screen out as a title menu: Open repository, your recent folders and Settings in heavy capitals against the right edge, low in the window. The row under the pointer gets a `row_highlight` bar that runs off the right edge, and its label cycles between solid and outlined letters.

Turn on **Sound effects** to hear the theme's menu cues. Moving onto an item plays
`hover`, choosing it plays `activate`, and dismissing a menu or dialog with Escape
plays `back`. Each key names a short file with the same local format, size and path
limits as `[sound]`. The cues and music share a volume setting. You can leave cues
on while music is off, or play music with silent menus.

### Private music for any theme

Select the theme, choose **Use my own music…** in Settings and pick an MP3,
Ogg Vorbis, FLAC or WAV file. Feather copies it into `private-music` beside
the themes folder and remembers it for that theme. Enable **Theme music** to
listen. Your track loops by default, and you can choose Once in Settings.
**Use theme track** returns playback to the theme's own music.

Persona includes three original CC0 menu cues. Existing local overrides still
work directly inside the themes folder. Use `persona-lobby` for music or
`persona-hover`, `persona-activate` and `persona-back` for cues, followed by
`.mp3`, `.ogg`, `.flac` or `.wav`. These files stay on your computer.

### `[sound]`

A sound the theme plays: a gentle chime when Feather starts, say, or
water lapping in a loop. Enable **Theme music** in Settings to listen, adjust the volume or choose Once or Loop.

| Key               | Type                                     | Default   | Meaning |
|-------------------|------------------------------------------|-----------|---------|
| `file`            | text: a file in the theme's folder       | required  | Ogg Vorbis (`.ogg`), WAV, MP3 or FLAC, at most 10 MB. |
| `play`            | `"once"`, `"loop"` or `"off"`            | `"once"`  | `"once"` plays it through when Feather starts and when the theme is chosen, then stops. `"loop"` repeats it with no gap. `"off"` plays nothing unless the person picks Once or Loop in Settings. |
| `volume`          | number, 0 to 1                           | `1`       | Multiplied by the volume in Settings. |
| `fade_in`         | number of seconds, 0 to 30               | `0`       | How long it takes to rise from silence when it starts (and when a loop comes back). |
| `fade_out`        | number of seconds, 0 to 30               | `0`       | How long it takes to fall to silence: at the end of a sound played once, and when a sound is stopped or a loop pauses. |
| `delay`           | number of seconds, 0 to 60               | `0`       | How long to wait before it starts. |
| `pause_unfocused` | `true` or `false`                        | `true`    | For a loop: go quiet while Feather isn't the window you're using (or is minimised), and carry on where it was when it is again. A sound played once always plays to its end. |

Even with no fades, starting and stopping take a twentieth of a second, so
they never click.

With several Feather windows open, only one plays at a time. A sound played
once plays when the first window opens, not when more do, and when the theme
is chosen or its sound changes in the window you're using. A loop plays in the
window you're using (or, with `pause_unfocused = false`, in one window, even
in the background). If the computer has no sound device, Feather says so once
in its log and carries on silently.

Edits to `[sound]` or to the sound file apply as soon as they're saved, like
the rest of the theme: a loop starts again with the new sound, and a sound
played once plays again if Feather is the window you're using.

## Showcase

**Settings > Appearance > Showcase** makes the panels nearly clear (12% solid)
and the water sharp, to show the background off. It is shared by every window
and applies to whichever theme has a background.

Neither `opacity` nor Showcase can make text hard to read, and neither dims
the background: it shows at the `scrim` and `opacity` the theme asks for (the
`scrim` is the shell colour, or for water behind a dark theme the water's own
`water_bottom`, laid evenly over it). Instead, Feather looks at everything
behind the panels, the background and the character, part by part, and where
a line of text sits over a part that's too bright (or, for a light theme, too
dark) for it, lays a soft strip of the shell colour just under that line, as
strong as that part needs. So `text` has at least a 4.5:1 contrast and
`text_secondary` 3:1 everywhere, and a bright picture under a dark theme stays
bright away from the text. Text on buttons, fields and dialogs is on something
solid and gets no strip.

## Pictures

| | Backgrounds | Characters |
|---|---|---|
| Formats | PNG, JPEG, WebP, GIF (first frame), BMP, SVG | SVG or PNG, with transparency |
| Largest file | 20 MB (SVG: 5 MB) | 20 MB (SVG: 5 MB) |
| Largest size | 8192 pixels on a side | 8192 pixels on a side |
| Recommended | 2560 × 1440 (16:9), or larger for 4K screens | about 1200–1600 pixels tall |
| Kept at most | 3840 pixels on the longer side | 2048 pixels on the longer side |

Picture names are relative to the theme's folder. A picture can be in the
folder itself or in one folder inside it (`"pictures/bg.png"`), not deeper,
and names can't start at a drive or go up with `..`. The theme folder, its
manifest and its pictures must really be there: symbolic links and Windows
junctions are refused, as are files that aren't regular files.

SVGs are drawn with only what is inside them. One that links to another file
or a web address is reported rather than drawn, so embed what it uses. Embedded
pictures must be PNG, JPEG, GIF or WebP, at most 4096 pixels on a side; an SVG
inside an SVG isn't drawn. Compressed SVGs (`.svgz`) aren't supported; save
them as plain SVG. Pictures are decoded away from the window, and only for the
theme in use.

## Keeping text readable

- Keep `text` on `panel` at 7:1 or more and `text_secondary` at 4.5:1 or more.
  Feather warns below 4.5:1.
- A dark theme wants a background whose busy, bright parts are small; a light
  theme wants a pale one. Text over parts that fight the theme (a white
  character behind a dark theme, say) gets strips under it.
- Raise `scrim` (0.3 to 0.5) to calm a busy picture rather than lowering the
  panels' opacity.
- Put a character on the side away from the sidebar (`"right"`), where there's
  usually code rather than lists of names.

## When something is wrong

Problems show in **Settings > Appearance**, under the themes, in a **Theme
files** box, by folder:

- **not loaded**: the manifest can't be used (bad TOML, a missing `name`,
  `panel` or `text`, a colour Feather can't read, a value of the wrong type).
  The message says which line or setting. If the theme loaded before, Feather
  keeps showing that version until the file is fixed.
- **file**: a picture or sound is missing, too big, or can't be read. The
  theme loads without it.
- **check**: the theme loaded, but something deserves a look: a setting
  Feather doesn't know (a typo?), a number outside its range (Feather uses the
  nearest allowed value), or text that's hard to read on its panel.

Feather reads the folder again about half a second after it stops changing, so
saving through a temporary file, or writing several files one after another, is
fine.
