# Making a theme for Feather

These instructions let you make, change or fix a theme for **Feather**, a
fast, lightweight IDE (editor, files, search and a terminal, with Git built
in), for the person you're helping. They are complete: you need nothing else,
no install, and no access to Feather's source.

A Feather theme is a **folder** containing a file called **`theme.toml`** and
any pictures (and sound) it names. Feather watches its themes folder while it runs: a new
or edited theme appears in **Settings > Appearance** within about a second, in
every open Feather window. Nobody needs to restart Feather.

## Rules

- Only create or change files **inside the one theme folder** you're working
  on. Don't touch other theme folders, Feather's `settings.json`, or anything
  else, and don't delete anything unless the person asks.
- Don't install, build, launch or restart Feather to test a theme. Feather
  checks themes itself and shows any problems in Settings (see "Checking it
  loaded").
- Check every colour before you hand it over: quoted, in one of the formats
  below, and with the contrast described under "Keeping text readable".
- **Don't invent, draw or generate pictures**: no characters, mascots,
  backgrounds or decorations of your own. Use only pictures the person gives
  you (and has the right to use), and make one only if they explicitly ask
  you to. Without a picture, leave `[character]` out and use the water or
  colours alone; they look complete without one. Don't fetch images from the
  web.
- The same goes for sound: add a `[sound]` section only with a sound file the
  person gives you. Don't make, synthesise, generate or download sounds.
- A picture you're given or asked to make must follow "Pictures" below. Don't
  create symbolic links or shortcuts in the theme folder.
- If the person's request is unclear (which mode, which colours, what
  picture), make a sensible choice, say what you chose, and offer to change it.

## Where themes go

| System  | Themes folder |
|---------|---------------|
| Windows | `%APPDATA%\feather\data\themes`, usually `C:\Users\<name>\AppData\Roaming\feather\data\themes` |
| macOS   | `~/Library/Application Support/feather/themes` |
| Linux   | `$XDG_DATA_HOME/feather/themes` when `XDG_DATA_HOME` is set to a full path, otherwise `~/.local/share/feather/themes` |

The folder may not exist yet; create it if you can write files. In Feather,
**Settings > Appearance > Open themes folder** opens it (creating it first),
and hovering that button shows the exact path.

On Windows, Feather asks Windows for the user's Roaming AppData folder rather
than reading the `APPDATA` variable, so a changed `APPDATA` doesn't move it.
If Feather was started with the `FEATHER_DATA_DIR` variable set (people do
this to test Feather), its themes folder is `themes` inside that folder
instead, on every system.

To print the path in a terminal:

- Windows PowerShell: `Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'feather\data\themes'`
- macOS: `echo "$HOME/Library/Application Support/feather/themes"`
- Linux: `echo "${XDG_DATA_HOME:-$HOME/.local/share}/feather/themes"`

Each theme is one folder inside it:

```text
themes/
  ocean-glass/         the folder name; use lowercase-with-dashes
    theme.toml         required
    background.jpg     optional: pictures the person supplied, that theme.toml names
    character.png
```

Folders whose names start with `.` are ignored, and so are files lying
directly in the themes folder except for Persona's local audio overrides. To change a theme, edit its `theme.toml` in
place. Feather reads a folder again once it has stopped changing for about
half a second, so writing several files one after another is fine.

## Handing the theme over

- **If you can write files** on the person's computer: create the folder and
  files in the themes folder for their system, then tell them the theme's name
  and where you put it.
- **If you can't** (in a chat, say): give each file in full, in its own code
  block, with its file name above it, then tell them exactly what to do:
  1. In Feather, open **Settings > Appearance** and click **Open themes
     folder**.
  2. Make a folder in it named after the theme, for example `ocean-glass`.
  3. Save each code block into that folder under the name shown (for example
     `theme.toml`), as plain text. On Windows, make sure the editor doesn't
     add `.txt` to the name.
  4. The theme appears in Settings > Appearance within a second or two; click
     it to use it.
- A picture you can't produce as text (a photo, say) is something the person
  adds themselves: tell them the file name to give it and where it goes.

## Importing and publishing themes

Publish only when the person asks to make the theme public and confirms redistribution rights for every file. Keep their edit token private.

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

## `theme.toml`

The file is TOML: `key = value` lines, grouped under `[section]` headings.
Text goes in double quotes; numbers and `true`/`false` don't. A line starting
with `#` is a comment.

### Top level

| Key           | Type | Required | Default | Notes |
|---------------|------|----------|---------|-------|
| `name`        | text | yes      |         | Shown in Settings. |
| `description` | text | no       | `""`    | Shown when the pointer rests on the theme. |
| `author`      | text | no       | `""`    | Not shown. |

### `[dark]` and `[light]`: the colours

At least one of the two sections is required. When only one is given it is
used in both light and dark mode, so give both for a complete theme. Each
section **must** have `panel` and `text`; every other colour is worked out
from those two when it's left out.

Which side Feather shows is the person's choice, in **Settings > Appearance >
Mode**: **System** (the default) follows the computer's light or dark setting,
or they can pick **Dark** or **Light**. A theme can't choose the mode.

| Key | Required | Default when left out | Used for |
|-----|----------|-----------------------|----------|
| `panel` | yes | | The main background: editor, terminal, diffs |
| `text` | yes | | Body text |
| `shell` | no | `panel`, slightly darker | Title bar, sidebar, the window around the panels |
| `elevated` | no | `panel` (slightly lighter when dark) | Menus, popups, dialogs |
| `input` | no | `panel` (slightly darker when dark) | Text fields |
| `border` | no | 12% of the way from `panel` to `text` | Dividers |
| `border_strong` | no | `border`, a step towards `text` | Outlines of controls |
| `text_secondary` | no | 35% of the way from `text` to `panel` | Less important text |
| `text_muted` | no | between `text_secondary` and `panel` | Hints and labels |
| `text_faint` | no | nearer still to `panel` | The faintest marks |
| `accent` | no | Feather's accent | Buttons, selections, links |
| `green` | no | Feather's green, made readable on `panel` | Added lines; strings in code |
| `red` | no | Feather's red, likewise | Removed lines, errors; tags in code |
| `yellow` | no | Feather's yellow, likewise | Warnings; types in code |
| `blue` | no | Feather's blue, likewise | Functions in code |
| `orange` | no | Feather's orange, likewise | Numbers in code |
| `purple` | no | Feather's violet, likewise | Keywords in code |
| `teal` | no | Feather's teal, likewise | Escapes in code |
| `radius` | no | `6` | A number from 0 to 12: corner rounding, in points |

Colours are text in one of these forms: `"#rgb"`, `"#rrggbb"`
(`"#rrggbbaa"` is accepted, but the alpha is ignored), `"rgb(30 102 245)"`,
`"hsl(220 91% 54%)"` or `"oklch(0.55 0.2 260)"`. Whether a side counts as
dark depends on how dark its `panel` is, so `[dark]` needs a dark `panel` and
`[light]` a light one.

### `[background]` (optional)

| Key | Type | Default | Notes |
|-----|------|---------|-------|
| `type` | `"none"`, `"image"` or `"water"` | `"image"` when `image` is set, otherwise `"none"` | `"water"` is Feather's built-in animated underwater scene: a cyan-to-royal-blue gradient, ripples of light gathering under the surface, rising bubbles |
| `image` | text: a file in the theme's folder | required for `"image"` | The picture |
| `fit` | `"cover"` or `"contain"` | `"cover"` | `cover` fills the window and crops the edges; `contain` shows all of it, centred |
| `scrim` | number, 0 to 0.9 | `0.15` | How much of the `shell` colour (for water behind a dark theme, `water_bottom`) is laid evenly over the background and character, to quieten them |
| `animate` | `true` or `false` | `true` | Water only: whether it moves |
| `water_top` | colour | `"#0ef0fc"` | Water only: just under the surface |
| `water_bottom` | colour | `"#0003ad"` | Water only: the depths |
| `water_light` | colour | `"#8ffaff"` | Water only: the ripples of light |

The background, the character and `[panels]` are shared by both modes: there
is one set of water colours and one picture, and only the theme's colours
change between light and dark. In light mode, text over dark water or a dark
picture gets pale strips of the light side's `shell` colour under it (see
below), so a dark background behind a light theme ends up striped with them.
If the light side matters, choose a background that works under both
(mid-tone water, say), or one that suits the mode the person uses most.

### `[character]` (optional)

An empty slot for **the person's own picture** (a person, a mascot, a
plant) standing on the bottom edge of the window, in front of the background
and behind the panels. Feather ships no characters, and you shouldn't make
one: only add this section when the person gives you a picture, or explicitly
asks you to make one. Point `image` at their file.

| Key | Type | Default | Notes |
|-----|------|---------|-------|
| `image` | text: a file in the theme's folder | required in this section | An SVG or a PNG with a transparent background |
| `position` | `"left"`, `"center"` or `"right"` | `"right"` | Where along the bottom edge it stands |
| `height` | number, 0.2 to 1 | `0.85` | Its height as a share of the window's: `0.2` is a fifth of it (a small mascot in the corner), `0.85` most of it. See below for its width |
| `opacity` | number, 0.1 to 1 | `1` | |

Its width follows the picture's own shape: an SVG's `width` and `height` (or its
`viewBox`), a PNG's size in pixels. So crop it close, or empty space counts
towards its size. If it would be wider than half the window, the whole
character is shrunk, keeping its shape, until it's half the window wide. It
stands a small gap (2% of the window's width, at most 24 points) from the left
or right edge.

### `[panels]` (optional)

| Key | Type | Default | Notes |
|-----|------|---------|-------|
| `opacity` | number, 0.5 to 1 | `0.85` | How solid the title bar, sidebar, editor and terminal are over the background; `1` is solid. Ignored when there's no background or character. |

Menus, popups and dialogs are always solid. Over water, the panels act as
frosted glass: the ripples and bubbles behind them are softened. Feather also
has a **Showcase** switch, in **Settings > Appearance** under the themes, that
makes the panels nearly clear (12% solid) and the water sharp, in every
window, for whichever theme has a background. Neither it nor `opacity` can
make text hard to read, and neither dims the background: it shows at the
`scrim` and `opacity` the theme asks for. Where a line of text sits over a
part of the background or character that's too bright (or too dark) for it,
Feather lays a soft strip of the `shell` colour just under that line, as
strong as that part needs, so `text` reaches 4.5:1 and `text_secondary` 3:1
everywhere. Text on buttons, fields and dialogs is on something solid and
gets none.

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

### `[sound]` (optional)

A sound the theme plays. **Only add this section when the person gives you a
sound file** (that they have the right to use) or asks for one they name.
Don't make, synthesise or generate sounds, and don't fetch them from the web.
Enable **Theme music** in Settings to listen, adjust the volume or choose Once or Loop.

| Key | Type | Default | Notes |
|-----|------|---------|-------|
| `file` | text: a file in the theme's folder | required in this section | Ogg Vorbis (`.ogg`), WAV, MP3 or FLAC, at most 10 MB, in the folder or one folder inside it, like the pictures |
| `play` | `"once"`, `"loop"` or `"off"` | `"once"` | `"once"`: through once when Feather starts and when the theme is chosen, then quiet. `"loop"`: over and over, with no gap. `"off"`: not unless the person picks Once or Loop in Settings |
| `volume` | number, 0 to 1 | `1` | Multiplied by the person's volume in Settings |
| `fade_in` | seconds, 0 to 30 | `0` | Rising from silence when it starts, and when a loop comes back |
| `fade_out` | seconds, 0 to 30 | `0` | Falling to silence at the end of a sound played once, and when it is stopped or a loop pauses |
| `delay` | seconds, 0 to 60 | `0` | Wait before it starts |
| `pause_unfocused` | `true` or `false` | `true` | For a loop: quiet while Feather isn't the window in use (or is minimised), carrying on where it was after. A sound played once always plays to its end, so leave this out for `"once"` |

For an ambient loop, `play = "loop"`, `volume = 0.4`, `fade_in = 2` and
`fade_out = 1` are gentle. With several Feather windows open only one plays
at a time, and a sound played once plays when the first window opens, not
each one. A file Feather can't use is reported (see "Checking it loaded") and
the theme loads without its sound.

Numbers outside their range are brought into it, and keys Feather doesn't
know are ignored; both are reported as warnings. A wrong type (a number in
quotes, say), a colour Feather can't read, a `type`, `fit`, `position` or
`play` that isn't one of the choices, a `[sound]` section without `file`, or a missing `name`, `panel` or `text` stops the
theme from loading until it's fixed.

## Pictures

- Formats: SVG or PNG (with transparency) for characters. PNG, JPEG, WebP,
  GIF (first frame only), BMP or SVG for backgrounds.
- Largest file: 20 MB, or 5 MB for an SVG. Largest size: 8192 pixels on
  either side. Feather keeps backgrounds at most 3840 pixels and characters at
  most 2048 pixels on their longer side, so bigger files only load slower.
- Recommended: backgrounds 2560 × 1440 (16:9, since windows are usually
  wide); characters about 1200 to 1600 pixels tall, cropped close, with a
  transparent background, facing into the window (for `"right"`, facing left).
- Names are relative to the theme's folder: a picture goes in the folder
  itself (`"background.jpg"`) or in one folder inside it
  (`"pictures/background.jpg"`), no deeper. Names can't start at a drive or a
  `/`, or go up with `..`.
- Everything must really be in the folder: Feather refuses symbolic links,
  Windows junctions and anything that isn't a regular file, whether it's the
  theme folder, `theme.toml` or a picture.
- SVGs are drawn with only what is inside them. An SVG that links to another
  file or a web address is reported as a problem, not drawn. Embedded
  pictures (`data:` URLs) must be PNG, JPEG, GIF or WebP, at most 4096 pixels
  on a side; an SVG inside an SVG isn't drawn. Compressed `.svgz` files aren't
  supported. Text in an SVG may not show; draw it as paths. Give the SVG a
  `viewBox`, a `width` and a `height`, leave its background transparent, and
  keep it simple (at most a few hundred shapes).

## Keeping text readable

Contrast is the WCAG ratio between two colours, from 1:1 to 21:1.

- `text` on `panel`: 7:1 or more if you can (Feather warns under 4.5:1).
  `text_secondary` on `panel`: 4.5:1 or more. `text_muted`: 3:1 or more.
- `accent` on `panel`: 3:1 or more. Feather picks black or white text for
  accent-coloured buttons by itself.
- `green`, `red`, `yellow`, `blue`, `orange`, `purple` and `teal` colour code
  as well as status, so give each 3:1 or more on `panel`.
- Keep `shell` close to `panel` (a few percent darker in a dark theme), make
  `border` subtle and `border_strong` a step stronger.
- A dark theme wants a background that is mostly dark with small bright
  parts; a light theme wants a pale one. Text over parts that fight the
  theme (a white character behind a dark theme, say) gets strips under it.
- For a busy picture, raise `scrim` (0.3 to 0.5) rather than lowering the
  panels' opacity.
- If the person gives you a character, put it on the right: the sidebar,
  full of names, is on the left.

To work out a contrast ratio (Python, if you can run code):

```python
def luminance(hex_color):
    h = hex_color.lstrip("#")
    channels = [int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    linear = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in channels]
    return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]

def contrast(a, b):
    hi, lo = sorted([luminance(a), luminance(b)], reverse=True)
    return (hi + 0.05) / (lo + 0.05)

print(round(contrast("#f3eaff", "#1a1033"), 1))  # text on panel
```

## Checking it loaded

1. In Feather, open **Settings** (`Ctrl+,`, or `Cmd+,` on a Mac) and look
   under **Appearance**. The theme is in the grid under its `name`; themes
   with a background show a small picture mark. Click it to use it.
2. Problems are listed just below the grid, in a **Theme files** box, by
   folder name:
   - **not loaded**: `theme.toml` can't be used. The message gives the line
     and column (`theme.toml line 4, column 9: ...`) or the setting
     (`` `[dark] panel` is "#12zz45", which isn't a color ... ``). If the
     theme loaded before, Feather keeps showing that version until it's fixed.
   - **file**: a picture or sound is missing, too big or can't be read. The
     theme loads without it.
   - **check**: the theme loaded, with a warning: a key Feather doesn't know
     (a typo?), a number outside its range, or text that's hard to read.
3. If you can't see the screen, ask the person to read you what the Theme
   files box says. If you can run code, check the TOML parses (Python 3.11 or
   newer: `python -c "import tomllib, sys; tomllib.load(open(sys.argv[1], 'rb'))" theme.toml`),
   that `name` is there and each colour section has `panel` and `text`, and
   that every picture (and sound) it names is in the folder.

## A complete example

A dark and a light side, animated water recoloured to a night-time teal, and
square corners. There's no character: it's a slot for the person's own
picture. Save this file as `theme.toml` in a folder named `night-harbour` in
the themes folder.

`theme.toml`:

```toml
name = "Night Harbour"
description = "Teal glass over night-time water, with square corners."
author = "Feather example"

[dark]
shell = "#061a22"
panel = "#0a2530"
elevated = "#10323f"
input = "#071e27"
border = "#173f4d"
border_strong = "#25606f"
text = "#e8fbff"
text_secondary = "#bfe3ea"
text_muted = "#8fbcc6"
text_faint = "#5f8c97"
accent = "#3fe0c8"
green = "#6fe0a0"
red = "#ff7f86"
yellow = "#f2cf6a"
blue = "#7cc4ff"
orange = "#ffa36b"
purple = "#b9a2ff"
teal = "#5fe6e0"
radius = 0

[light]
shell = "#e2f3f5"
panel = "#f6fdfe"
text = "#0b2a33"
text_secondary = "#33545d"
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

If the person gives you a picture of their own to stand in front of the
water, save it in the same folder and add a `[character]` section pointing
at it, for example:

```toml
[character]
image = "their-picture.png"
position = "right"
height = 0.6
```

A theme with colours only needs just `name` and a `[dark]` and/or `[light]`
section with `panel` and `text`. For the person's own picture instead of
water:

```toml
[background]
image = "background.jpg"
fit = "cover"
scrim = 0.25
```

Feather comes with a theme like this called **Persona**: dark only, the
default water, navy glass at `opacity = 0.55`, square corners and a cyan
accent.

## Steps

1. Find the themes folder for the person's system.
2. Choose a folder name (lowercase, with dashes) and write `theme.toml`, plus
   any pictures the person gave you. Give both `[dark]` and `[light]` unless
   asked for one.
3. Check the colours and their contrast.
4. Save the files there, or hand them over as described above.
5. Tell the person to pick the theme by its name in Settings > Appearance,
   that problems show in the Theme files box there, and that edits apply as
   soon as they're saved.
