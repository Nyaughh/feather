# Making a theme for Feather

These instructions let you make, change or fix a theme for **Feather**, a
fast, lightweight IDE (editor, files, search and a terminal, with Git built
in), for the person you're helping. They are complete: you need nothing else,
no install, and no access to Feather's source.

A Feather theme is a **folder** containing a file called **`theme.toml`** and
any pictures it names. Feather watches its themes folder while it runs: a new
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
- Only use pictures the person gave you, ones you draw yourself as SVG, or
  ones they confirm they have the right to use. Don't fetch images from the
  web without asking.
- SVGs you write must be self-contained: no links to other files or websites,
  no scripts. Don't create symbolic links or shortcuts in the theme folder.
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
    background.jpg     optional pictures that theme.toml names
    character.svg
```

Folders whose names start with `.` are ignored, and so are files lying
directly in the themes folder. To change a theme, edit its `theme.toml` in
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
| `type` | `"none"`, `"image"` or `"water"` | `"image"` when `image` is set, otherwise `"none"` | `"water"` is Feather's built-in animated underwater scene: a gradient, ripples of light, rising bubbles |
| `image` | text: a file in the theme's folder | required for `"image"` | The picture |
| `fit` | `"cover"` or `"contain"` | `"cover"` | `cover` fills the window and crops the edges; `contain` shows all of it, centred |
| `scrim` | number, 0 to 0.9 | `0.15` | How much of the `shell` colour is laid over the background and character, to quieten them |
| `animate` | `true` or `false` | `true` | Water only: whether it moves |
| `water_top` | colour | `"#0ef0fc"` | Water only: just under the surface |
| `water_bottom` | colour | `"#0003ad"` | Water only: the depths |
| `water_light` | colour | `"#8ffaff"` | Water only: the ripples of light |

The background, the character and `[panels]` are shared by both modes: there
is one set of water colours and one picture, and only the theme's colours
change between light and dark. In light mode Feather lays the light side's
`shell` colour over whatever is too dark for the text, so dark water or a dark
picture looks paler, like mist, behind a light theme. If the light side
matters, choose a background that works under both (mid-tone water, say), or
one that suits the mode the person uses most.

### `[character]` (optional)

A picture (a person, a mascot, a plant) standing on the bottom edge of the
window, in front of the background and behind the panels.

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

Menus, popups and dialogs are always solid. Feather also has a **Showcase**
switch, in **Settings > Appearance** under the themes, that makes the panels
nearly clear in every window, for whichever theme has a background. Neither it nor
`opacity` can make text hard to read: Feather dims, with the `shell` colour,
just the parts of the background and character that are too bright (or too
dark) for the text, so `text` reaches 4.5:1 and `text_secondary` 3:1
everywhere. A background that's too bright for the theme ends up dimmed
where it's bright.

Numbers outside their range are brought into it, and keys Feather doesn't
know are ignored; both are reported as warnings. A wrong type (a number in
quotes, say), a colour Feather can't read, a `type`, `fit` or `position` that
isn't one of the choices, or a missing `name`, `panel` or `text` stops the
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
  parts; a light theme wants a pale one. Parts that fight the theme (a white
  character behind a dark theme, say) are dimmed until text reads over them,
  so they won't look as bright as drawn.
- For a busy picture, raise `scrim` (0.3 to 0.5) rather than lowering the
  panels' opacity.
- Put a character on the right: the sidebar, full of names, is on the left.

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
   - **picture**: a picture is missing, too big or can't be read. The theme
     loads without it.
   - **check**: the theme loaded, with a warning: a key Feather doesn't know
     (a typo?), a number outside its range, or text that's hard to read.
3. If you can't see the screen, ask the person to read you what the Theme
   files box says. If you can run code, check the TOML parses (Python 3.11 or
   newer: `python -c "import tomllib, sys; tomllib.load(open(sys.argv[1], 'rb'))" theme.toml`),
   that `name` is there and each colour section has `panel` and `text`, and
   that every picture it names is in the folder.

## A complete example

A dark and a light side, animated water recoloured to violet, and a jellyfish
standing on the right. Save these two files in a folder named
`jellyfish-night` in the themes folder.

`theme.toml`:

```toml
name = "Jellyfish Night"
description = "Violet glass over dusky animated water, with a jellyfish drifting by."
author = "Feather example"

[dark]
shell = "#120a26"
panel = "#1a1033"
elevated = "#251846"
input = "#140c2b"
border = "#2c1f4f"
border_strong = "#3b2a66"
text = "#f3eaff"
text_secondary = "#cbb8ec"
text_muted = "#9c87c4"
text_faint = "#6c5994"
accent = "#e59cf2"
green = "#6fdcb0"
red = "#ff7a8a"
yellow = "#f5cd6a"
blue = "#82b4ff"
orange = "#ffa26b"
purple = "#c9a2ff"
teal = "#6fe0e0"
radius = 7

[light]
shell = "#ece4fa"
panel = "#fbf8ff"
text = "#24163f"
text_secondary = "#4f3d72"
accent = "#8a3fb8"

[background]
type = "water"
water_top = "#7f6bff"
water_bottom = "#120a3a"
water_light = "#d9c8ff"
scrim = 0.2

[character]
image = "character.svg"
position = "right"
height = 0.6
opacity = 0.95

[panels]
opacity = 0.82
```

`character.svg`:

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 640" width="400" height="640">
  <defs>
    <radialGradient id="bell" cx="0.5" cy="0.35" r="0.65">
      <stop offset="0" stop-color="#fde7ff"/>
      <stop offset="0.55" stop-color="#e59cf2"/>
      <stop offset="1" stop-color="#9a5fd8"/>
    </radialGradient>
  </defs>
  <g fill="none" stroke="#d9a6f5" stroke-width="7" stroke-linecap="round" opacity="0.85">
    <path d="M120 250 C 100 330, 150 380, 120 460 S 140 560, 110 620"/>
    <path d="M170 262 C 160 350, 200 400, 175 480 S 190 570, 170 630"/>
    <path d="M230 262 C 240 340, 205 410, 230 490 S 215 570, 235 630"/>
    <path d="M280 250 C 300 330, 255 390, 285 470 S 265 560, 295 620"/>
  </g>
  <g fill="none" stroke="#f6d3ff" stroke-width="3" stroke-linecap="round" opacity="0.7">
    <path d="M145 262 C 140 320, 170 360, 150 420"/>
    <path d="M255 262 C 262 320, 232 360, 250 420"/>
  </g>
  <path d="M60 250 C 60 110, 140 40, 200 40 C 260 40, 340 110, 340 250 C 320 236, 300 270, 270 254 C 245 276, 225 248, 200 266 C 175 248, 155 276, 130 254 C 100 270, 80 236, 60 250 Z" fill="url(#bell)"/>
  <ellipse cx="160" cy="120" rx="34" ry="18" fill="#ffffff" opacity="0.55" transform="rotate(-25 160 120)"/>
</svg>
```

A theme with colours only needs just `name` and a `[dark]` and/or `[light]`
section with `panel` and `text`. For a picture instead of water:

```toml
[background]
image = "background.jpg"
fit = "cover"
scrim = 0.25
```

## Steps

1. Find the themes folder for the person's system.
2. Choose a folder name (lowercase, with dashes) and write `theme.toml`, plus
   any SVG you draw. Give both `[dark]` and `[light]` unless asked for one.
3. Check the colours and their contrast.
4. Save the files there, or hand them over as described above.
5. Tell the person to pick the theme by its name in Settings > Appearance,
   that problems show in the Theme files box there, and that edits apply as
   soon as they're saved.
