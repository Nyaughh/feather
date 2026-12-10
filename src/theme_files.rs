//! Themes kept as files, so people (and AI agents) can make their own.
//!
//! Each theme is a folder in Feather's themes folder holding a `theme.toml`
//! and any pictures it uses:
//!
//! ```text
//! themes/
//!   night-harbour/
//!     theme.toml
//!     background.jpg
//!     character.png
//! ```
//!
//! The manifest gives the theme's colors, as the same seed colors the
//! built-in themes are made from, and optionally a background (a picture, or
//! Feather's animated water), the user's own character picture in front of
//! it, how see-through the panels are, and a sound to play (only ever if the
//! user turns theme sounds on). `docs/themes.md` is the full reference.
//!
//! A thread watches the folder and reads it again a moment after anything in
//! it changes, so a new or edited theme shows up without a restart. Nothing
//! here ever stops the window: a theme that can't be read is reported, by
//! folder, in Settings.

use eframe::egui::{self, Color32};
use std::collections::HashSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

use crate::safe_fs;
use crate::theme::Palette;
use crate::themes::{self, SEED_COLORS, contrast, parse_color};

/// The manifest every theme folder has.
pub const MANIFEST: &str = "theme.toml";
/// Settings refer to a theme from the themes folder by its folder's name
/// after this.
pub const FILE_PREFIX: &str = "file:";
/// A manifest is a few hundred bytes; anything this big is something else.
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
/// The largest picture file a theme may use.
pub const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// SVGs are text and get slow to draw long before they get this big.
pub const MAX_SVG_BYTES: u64 = 5 * 1024 * 1024;
/// The largest sound file a theme may use. It is held in memory while it
/// plays, so this is kept small: a few minutes of compressed sound.
pub const MAX_SOUND_BYTES: u64 = 10 * 1024 * 1024;
/// The longest fade in or out, and the longest wait before playing, in
/// seconds.
pub const MAX_FADE: f32 = 30.0;
pub const MAX_DELAY: f32 = 60.0;
/// The widest or tallest a picture may be, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 8192;
/// How many theme folders are read; the rest are reported and skipped.
pub const MAX_THEMES: usize = 100;

/// The see-through-ness limits and defaults, as opacity from 0 to 1.
pub const MIN_PANEL_OPACITY: f32 = 0.5;
pub const DEFAULT_PANEL_OPACITY: f32 = 0.85;
pub const DEFAULT_SCRIM: f32 = 0.15;
pub const MAX_SCRIM: f32 = 0.9;
pub const DEFAULT_CHARACTER_HEIGHT: f32 = 0.85;

/// How often the folder is looked at. A change is read once the folder has
/// looked the same for one more look, so a theme being written in several
/// steps (or saved through a temporary file) is read once, when it is done.
const POLL: Duration = Duration::from_millis(500);
/// How long a new window waits for its first look at the folder, so a theme
/// from it is there from the first frame. Past this the window opens anyway.
const FIRST_SCAN_WAIT: Duration = Duration::from_millis(250);
/// Watching gives up counting past this many files, so a folder someone
/// filled with something else can't make it slow.
pub(crate) const MAX_WATCHED_ENTRIES: usize = 4000;

/// Instructions for an AI agent to make a theme, complete enough to paste
/// into any chat. The same text is on the website and is the body of the
/// `feather-theme` agent skill.
pub const AGENT_PROMPT: &str = include_str!("../docs/theme-agent-prompt.md");

/// The theme Feather ships as an example of a theme file.
pub const BUNDLED_ID: &str = "persona";
const BUNDLED: &str = include_str!("../assets/themes/persona/theme.toml");

/// Where theme folders go: `themes` beside the settings file.
pub fn themes_dir() -> Option<PathBuf> {
    crate::paths::data_dir().map(|dir| dir.join("themes"))
}

// ── What a theme file describes ────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct FileTheme {
    /// How settings refer to it: [`FILE_PREFIX`] and the folder's name, or
    /// [`BUNDLED_ID`].
    pub id: String,
    pub name: String,
    pub description: String,
    /// The theme's folder; `None` for the bundled theme.
    pub dir: Option<PathBuf>,
    pub dark: Palette,
    pub light: Palette,
    pub visuals: Visuals,
    /// What to play, if the theme has a sound and the user turns theme
    /// sounds on.
    pub sound: Option<Sound>,
    pub interaction: Interaction,
}

impl FileTheme {
    pub fn palette(&self, dark: bool) -> Palette {
        if dark { self.dark } else { self.light }
    }
}

/// What is drawn behind the panels, and how much of it shows through.
#[derive(Clone, Debug, PartialEq)]
pub struct Visuals {
    pub background: Background,
    pub character: Option<Character>,
    /// Opacity of the panels, from [`MIN_PANEL_OPACITY`] to 1.
    pub panel_opacity: f32,
    /// How much of the theme's shell color is laid over the background (and
    /// character) to quieten it, from 0 to [`MAX_SCRIM`].
    pub scrim: f32,
}

impl Visuals {
    pub const NONE: Self = Self {
        background: Background::None,
        character: None,
        panel_opacity: 1.0,
        scrim: 0.0,
    };

    /// Whether there is anything to draw behind the panels.
    pub fn is_visible(&self) -> bool {
        !matches!(self.background, Background::None) || self.character.is_some()
    }

    /// Identifies the pictures to load: changes when a different file is
    /// named, or the file itself changes.
    pub fn image_key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        if let Background::Image { file, .. } = &self.background {
            file.hash(&mut hasher);
        }
        self.character.as_ref().map(|c| &c.file).hash(&mut hasher);
        hasher.finish()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Background {
    None,
    Image { file: ImageFile, fit: Fit },
    Water(Water),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Fills the window, cropping what doesn't fit.
    Cover,
    /// Shows the whole picture, with the shell color around it.
    Contain,
}

/// Feather's animated water: a deep gradient with light rippling on the
/// surface and bubbles rising.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Water {
    /// The water just under the surface.
    pub top: Color32,
    /// The depths.
    pub bottom: Color32,
    /// The ripples of light.
    pub light: Color32,
    pub animate: bool,
}

impl Water {
    pub const DEEP: Self = Self {
        top: Color32::from_rgb(0x0e, 0xf0, 0xfc),
        bottom: Color32::from_rgb(0x00, 0x03, 0xad),
        light: Color32::from_rgb(0x8f, 0xfa, 0xff),
        animate: true,
    };
}

#[derive(Clone, Debug, PartialEq)]
pub struct Character {
    pub file: ImageFile,
    pub position: Position,
    /// Height as a share of the window's.
    pub height: f32,
    pub opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageKind {
    Svg,
    Raster,
}

/// A picture in a theme's folder, checked to exist and be within limits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageFile {
    /// The themes folder (trusted), and the picture's path from there: the
    /// theme's folder, then its name inside that. Always read through
    /// [`crate::safe_fs::open_inside`], which checks every step after the
    /// root again, never by `path` directly.
    pub root: PathBuf,
    pub relative: PathBuf,
    /// Where it is, for telling pictures apart.
    pub path: PathBuf,
    pub kind: ImageKind,
    /// Size and modification time, so an edited picture is loaded again.
    pub len: u64,
    pub modified: Option<SystemTime>,
}

/// When a theme's sound plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Play {
    /// Through once when Feather starts or the theme is chosen, then quiet.
    Once,
    /// Over and over.
    Loop,
    /// Not unless the user picks Once or Loop in Settings.
    Off,
}

/// Short interface sounds are independent of background playback.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Interaction {
    pub row_highlight: Option<Color32>,
    /// The welcome screen as a title menu: large capitals stacked against
    /// the right edge, each with a bar that runs off the window.
    pub title_menu: bool,
    pub hover: Option<CueFile>,
    pub activate: Option<CueFile>,
    pub back: Option<CueFile>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CueFile {
    Embedded(&'static [u8]),
    Local(SoundFile),
}

impl Interaction {
    pub fn has_cues(&self) -> bool {
        self.hover.is_some() || self.activate.is_some() || self.back.is_some()
    }
}

/// A theme's sound, as `[sound]` in the manifest describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub file: SoundFile,
    pub play: Play,
    /// From 0 to 1, multiplied by the user's own volume.
    pub volume: f32,
    /// Seconds to rise from silence when it starts (or comes back).
    pub fade_in: f32,
    /// Seconds to fall to silence at its end, or when it is stopped.
    pub fade_out: f32,
    /// Seconds to wait before it starts.
    pub delay: f32,
    /// A loop goes quiet while Feather isn't the active window (or is
    /// minimised), and carries on where it was when it is again.
    pub pause_unfocused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SoundKind {
    Ogg,
    Wav,
    Mp3,
    Flac,
}

impl SoundKind {
    /// The file extension, as a hint for the decoder.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Ogg => "ogg",
            Self::Wav => "wav",
            Self::Mp3 => "mp3",
            Self::Flac => "flac",
        }
    }
}

/// A sound file in a theme's folder, checked like an [`ImageFile`]: really
/// inside the folder, a regular file, within [`MAX_SOUND_BYTES`], and one
/// Feather can decode.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SoundFile {
    /// The themes folder, and the path from there. Read only through
    /// [`crate::safe_fs::open_inside`].
    pub root: PathBuf,
    pub relative: PathBuf,
    pub path: PathBuf,
    pub kind: SoundKind,
    /// Size and modification time, so an edited sound is played again.
    pub len: u64,
    pub modified: Option<SystemTime>,
}

/// Something wrong with a theme folder, for Settings to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The folder's name.
    pub folder: String,
    pub message: String,
    pub severity: Severity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The theme couldn't be loaded at all.
    NotLoaded,
    /// The theme loaded, but a picture or sound it names couldn't be used.
    Broken,
    /// The theme loaded as asked, but something in it deserves a look.
    Warning,
}

/// What reading a manifest gave.
#[derive(Debug)]
pub struct Parsed {
    pub theme: FileTheme,
    /// Pictures and sounds that couldn't be used. The theme works without
    /// them.
    pub broken: Vec<String>,
    pub warnings: Vec<String>,
}

// ── Reading a manifest ─────────────────────────────────────────────────────

const TOP_KEYS: [&str; 10] = [
    "name",
    "description",
    "author",
    "dark",
    "light",
    "background",
    "character",
    "panels",
    "sound",
    "interaction",
];
const INTERACTION_KEYS: [&str; 5] = ["row_highlight", "title_menu", "hover", "activate", "back"];
const BACKGROUND_KEYS: [&str; 8] = [
    "type",
    "image",
    "fit",
    "scrim",
    "animate",
    "water_top",
    "water_bottom",
    "water_light",
];
const CHARACTER_KEYS: [&str; 4] = ["image", "position", "height", "opacity"];
const PANEL_KEYS: [&str; 1] = ["opacity"];
const SOUND_KEYS: [&str; 7] = [
    "file",
    "play",
    "volume",
    "fade_in",
    "fade_out",
    "delay",
    "pause_unfocused",
];

/// Where a setting is, the way the manifest spells it.
fn place(section: &str, key: &str) -> String {
    if section.is_empty() {
        format!("`{key}`")
    } else {
        format!("`[{section}] {key}`")
    }
}

fn value_kind(value: &toml::Value) -> &'static str {
    match value {
        toml::Value::String(_) => "text",
        toml::Value::Integer(_) | toml::Value::Float(_) => "a number",
        toml::Value::Boolean(_) => "true or false",
        toml::Value::Datetime(_) => "a date",
        toml::Value::Array(_) => "a list",
        toml::Value::Table(_) => "a section",
    }
}

/// Reads settings out of one section, collecting warnings as it goes.
struct Section<'a> {
    name: &'static str,
    table: &'a toml::Table,
    warnings: &'a mut Vec<String>,
}

impl<'a> Section<'a> {
    fn new(
        name: &'static str,
        table: &'a toml::Table,
        known: &[&str],
        warnings: &'a mut Vec<String>,
    ) -> Self {
        for key in table.keys() {
            if !known.contains(&key.as_str()) {
                warnings.push(format!(
                    "{} isn't a setting Feather knows, so it's ignored.",
                    place(name, key)
                ));
            }
        }
        Self {
            name,
            table,
            warnings,
        }
    }

    fn text(&self, key: &str) -> Result<Option<String>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(toml::Value::String(text)) => Ok(Some(text.clone())),
            Some(other) => Err(format!(
                "{} should be text in quotes, like {key} = \"...\", not {}.",
                place(self.name, key),
                value_kind(other)
            )),
        }
    }

    fn color(&self, key: &str) -> Result<Option<Color32>, String> {
        let Some(text) = self.text(key)? else {
            return Ok(None);
        };
        parse_color(&text).map(Some).ok_or_else(|| {
            format!(
                "{} is \"{text}\", which isn't a color Feather can read. Use #rrggbb (like \
                 \"#1e66f5\"), rgb(30 102 245), hsl(220 91% 54%) or oklch(0.55 0.2 260).",
                place(self.name, key)
            )
        })
    }

    fn flag(&self, key: &str) -> Result<Option<bool>, String> {
        match self.table.get(key) {
            None => Ok(None),
            Some(toml::Value::Boolean(on)) => Ok(Some(*on)),
            Some(other) => Err(format!(
                "{} should be true or false (without quotes), not {}.",
                place(self.name, key),
                value_kind(other)
            )),
        }
    }

    /// A number, brought into `range` with a warning if it is outside it.
    fn number(
        &mut self,
        key: &str,
        range: std::ops::RangeInclusive<f32>,
    ) -> Result<Option<f32>, String> {
        let value = match self.table.get(key) {
            None => return Ok(None),
            Some(toml::Value::Float(v)) => *v as f32,
            Some(toml::Value::Integer(v)) => *v as f32,
            Some(other) => {
                return Err(format!(
                    "{} should be a number (without quotes), not {}.",
                    place(self.name, key),
                    value_kind(other)
                ));
            }
        };
        if !value.is_finite() {
            return Err(format!("{} should be a number.", place(self.name, key)));
        }
        let clamped = value.clamp(*range.start(), *range.end());
        if clamped != value {
            self.warnings.push(format!(
                "{} is {value}, but it goes from {} to {}, so {clamped} is used.",
                place(self.name, key),
                range.start(),
                range.end()
            ));
        }
        Ok(Some(clamped))
    }

    fn choice<T: Copy>(&self, key: &str, choices: &[(&str, T)]) -> Result<Option<T>, String> {
        let Some(text) = self.text(key)? else {
            return Ok(None);
        };
        let wanted = text.trim().to_ascii_lowercase();
        choices
            .iter()
            .find(|(name, _)| *name == wanted)
            .map(|(_, value)| Some(*value))
            .ok_or_else(|| {
                let names: Vec<String> = choices.iter().map(|(n, _)| format!("\"{n}\"")).collect();
                format!(
                    "{} is \"{text}\"; it can be {}.",
                    place(self.name, key),
                    names.join(", ")
                )
            })
    }
}

/// A section of the manifest, if it has one.
fn table<'a>(root: &'a toml::Table, name: &str) -> Result<Option<&'a toml::Table>, String> {
    match root.get(name) {
        None => Ok(None),
        Some(toml::Value::Table(table)) => Ok(Some(table)),
        Some(other) => Err(format!(
            "`{name}` should be a section, written [{name}] on a line of its own, not {}.",
            value_kind(other)
        )),
    }
}

/// One half of the colors: a `[dark]` or `[light]` section.
fn read_palette(
    name: &'static str,
    table: &toml::Table,
    warnings: &mut Vec<String>,
    notices: &mut Vec<String>,
) -> Result<Palette, String> {
    let mut known: Vec<&str> = SEED_COLORS.to_vec();
    known.push("radius");
    let mut section = Section::new(name, table, &known, warnings);
    let mut colors = Vec::new();
    for key in SEED_COLORS {
        if let Some(color) = section.color(key)? {
            colors.push((key, color));
        }
    }
    let get = |key: &str| colors.iter().find(|(k, _)| *k == key).map(|(_, c)| *c);
    let missing = |key: &str| {
        format!(
            "`[{name}] {key}` is missing. Each [dark] or [light] section needs at least panel \
             (the main background) and text."
        )
    };
    let panel = get("panel").ok_or_else(|| missing("panel"))?;
    let text = get("text").ok_or_else(|| missing("text"))?;
    let radius = section
        .number("radius", 0.0..=12.0)?
        .map(|r| r.round() as u8);
    let seed = themes::complete_seed(panel, text, get, radius);
    let palette = seed.palette();
    let ratio = contrast(palette.text, palette.bg_panel);
    if ratio < 4.5 {
        notices.push(format!(
            "In [{name}], text on panel has a contrast of {ratio:.1}:1, which is hard to read. \
             Aim for at least 4.5:1."
        ));
    }
    Ok(palette)
}

/// The line and column of a byte offset, counting from 1.
fn line_and_column(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset.min(text.len())];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, column)
}

/// Reads a theme's manifest. `dir` is the theme's folder, where the
/// pictures it names are looked for; without one, a theme can't use any.
pub fn parse(text: &str, id: &str, dir: Option<&Path>) -> Result<Parsed, String> {
    let root: toml::Table = text.parse().map_err(|e: toml::de::Error| {
        let message = e.message().trim().trim_end_matches('.').to_owned();
        match e.span() {
            Some(span) => {
                let (line, column) = line_and_column(text, span.start);
                format!("{MANIFEST} line {line}, column {column}: {message}.")
            }
            None => format!("{MANIFEST}: {message}."),
        }
    })?;
    parse_table(&root, id, dir, false)
}

/// Registry imports reject unknown settings and out-of-range values. Local
/// editing retains the loader's forgiving behavior and shows its warnings.
pub(crate) fn parse_table(
    root: &toml::Table,
    id: &str,
    dir: Option<&Path>,
    strict: bool,
) -> Result<Parsed, String> {
    let mut warnings = Vec::new();
    let mut notices = Vec::new();
    let mut broken = Vec::new();
    let top = Section::new("", root, &TOP_KEYS, &mut warnings);
    let name = top
        .text("name")?
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| {
            "`name` is missing. Put a line like name = \"Night Harbour\" at the top of theme.toml."
                .to_owned()
        })?;
    let description = top.text("description")?.unwrap_or_default();
    top.text("author")?;

    let dark = table(root, "dark")?
        .map(|t| read_palette("dark", t, &mut warnings, &mut notices))
        .transpose()?;
    let light = table(root, "light")?
        .map(|t| read_palette("light", t, &mut warnings, &mut notices))
        .transpose()?;
    let (dark, light) = match (dark, light) {
        (Some(dark), Some(light)) => (dark, light),
        (Some(one), None) | (None, Some(one)) => (one, one),
        (None, None) => {
            return Err(
                "The theme has no colors. Add a [dark] or a [light] section (or both) \
                        with at least panel and text, like panel = \"#0b2259\"."
                    .to_owned(),
            );
        }
    };

    let mut visuals = Visuals {
        panel_opacity: DEFAULT_PANEL_OPACITY,
        scrim: DEFAULT_SCRIM,
        ..Visuals::NONE
    };
    if let Some(table) = table(root, "panels")? {
        let mut panels = Section::new("panels", table, &PANEL_KEYS, &mut warnings);
        if let Some(opacity) = panels.number("opacity", MIN_PANEL_OPACITY..=1.0)? {
            visuals.panel_opacity = opacity;
        }
    }
    if let Some(table) = table(root, "background")? {
        let mut section = Section::new("background", table, &BACKGROUND_KEYS, &mut warnings);
        let image = section.text("image")?;
        let kind = section
            .choice(
                "type",
                &[("none", "none"), ("image", "image"), ("water", "water")],
            )?
            .unwrap_or(if image.is_some() { "image" } else { "none" });
        if let Some(scrim) = section.number("scrim", 0.0..=MAX_SCRIM)? {
            visuals.scrim = scrim;
        }
        let fit = section.choice("fit", &[("cover", Fit::Cover), ("contain", Fit::Contain)])?;
        let animate = section.flag("animate")?;
        let water_colors = [
            section.color("water_top")?,
            section.color("water_bottom")?,
            section.color("water_light")?,
        ];
        let ignored =
            |key: &str, why: &str| format!("{} is ignored: {why}.", place("background", key));
        match kind {
            "image" => {
                let image = image.ok_or_else(|| {
                    "`[background] image` is missing. Name a picture in the theme's folder, \
                     like image = \"background.jpg\", or set type = \"water\"."
                        .to_owned()
                })?;
                if animate.is_some() || water_colors.iter().any(Option::is_some) {
                    notices.push(ignored(
                        "water_*/animate",
                        "they only apply to type = \"water\"",
                    ));
                }
                match image_file(dir, &image, "[background] image") {
                    Ok(file) => {
                        visuals.background = Background::Image {
                            file,
                            fit: fit.unwrap_or(Fit::Cover),
                        };
                    }
                    Err(e) => broken.push(e),
                }
            }
            "water" => {
                if image.is_some() {
                    notices.push(ignored("image", "the background is water"));
                }
                if fit.is_some() {
                    notices.push(ignored("fit", "the background is water"));
                }
                let [top_color, bottom, light] = water_colors;
                visuals.background = Background::Water(Water {
                    top: top_color.unwrap_or(Water::DEEP.top),
                    bottom: bottom.unwrap_or(Water::DEEP.bottom),
                    light: light.unwrap_or(Water::DEEP.light),
                    animate: animate.unwrap_or(true),
                });
            }
            _ => {}
        }
    }
    if let Some(table) = table(root, "character")? {
        let mut section = Section::new("character", table, &CHARACTER_KEYS, &mut warnings);
        let image = section.text("image")?.ok_or_else(|| {
            "`[character] image` is missing. Name an SVG or PNG in the theme's folder, like \
             image = \"character.svg\", or remove the [character] section."
                .to_owned()
        })?;
        let position = section
            .choice(
                "position",
                &[
                    ("left", Position::Left),
                    ("center", Position::Center),
                    ("right", Position::Right),
                ],
            )?
            .unwrap_or(Position::Right);
        let height = section
            .number("height", 0.2..=1.0)?
            .unwrap_or(DEFAULT_CHARACTER_HEIGHT);
        let opacity = section.number("opacity", 0.1..=1.0)?.unwrap_or(1.0);
        match image_file(dir, &image, "[character] image") {
            Ok(file) => {
                visuals.character = Some(Character {
                    file,
                    position,
                    height,
                    opacity,
                });
            }
            Err(e) => broken.push(e),
        }
    }
    let mut interaction = Interaction::default();
    if let Some(table) = table(root, "interaction")? {
        let section = Section::new("interaction", table, &INTERACTION_KEYS, &mut warnings);
        interaction.row_highlight = section.color("row_highlight")?;
        interaction.title_menu = section.flag("title_menu")?.unwrap_or(false);
        for (key, slot) in [
            ("hover", &mut interaction.hover),
            ("activate", &mut interaction.activate),
            ("back", &mut interaction.back),
        ] {
            let Some(name) = section.text(key)? else {
                continue;
            };
            if dir.is_none() && id == BUNDLED_ID {
                let bytes: &'static [u8] = match name.as_str() {
                    "hover.wav" => include_bytes!("../assets/themes/persona/hover.wav"),
                    "activate.wav" => include_bytes!("../assets/themes/persona/activate.wav"),
                    "back.wav" => include_bytes!("../assets/themes/persona/back.wav"),
                    _ => {
                        broken.push(format!("Unknown bundled cue {name}"));
                        continue;
                    }
                };
                *slot = Some(CueFile::Embedded(bytes));
            } else {
                match sound_file(dir, &name, &place("interaction", key)) {
                    Ok(file) => *slot = Some(CueFile::Local(file)),
                    Err(e) => broken.push(e),
                }
            }
        }
    }
    let mut sound = None;
    if let Some(table) = table(root, "sound")? {
        let mut section = Section::new("sound", table, &SOUND_KEYS, &mut warnings);
        let file = section.text("file")?.ok_or_else(|| {
            "`[sound] file` is missing. Name a sound in the theme's folder, like \
             file = \"water.ogg\", or remove the [sound] section."
                .to_owned()
        })?;
        let play = section
            .choice(
                "play",
                &[
                    ("once", Play::Once),
                    ("loop", Play::Loop),
                    ("off", Play::Off),
                ],
            )?
            .unwrap_or(Play::Once);
        let volume = section.number("volume", 0.0..=1.0)?.unwrap_or(1.0);
        let fade_in = section.number("fade_in", 0.0..=MAX_FADE)?.unwrap_or(0.0);
        let fade_out = section.number("fade_out", 0.0..=MAX_FADE)?.unwrap_or(0.0);
        let delay = section.number("delay", 0.0..=MAX_DELAY)?.unwrap_or(0.0);
        let pause_unfocused = section.flag("pause_unfocused")?;
        if play == Play::Once && pause_unfocused.is_some() {
            notices.push(format!(
                "{} is ignored: a sound played once always plays to its end. It applies to \
                 play = \"loop\".",
                place("sound", "pause_unfocused")
            ));
        }
        match sound_file(dir, &file, "[sound] file") {
            Ok(file) => {
                sound = Some(Sound {
                    file,
                    play,
                    volume,
                    fade_in,
                    fade_out,
                    delay,
                    pause_unfocused: pause_unfocused.unwrap_or(true),
                });
            }
            Err(e) => broken.push(e),
        }
    }
    if !visuals.is_visible() {
        // Nothing behind them, so nothing to see through to.
        visuals.panel_opacity = 1.0;
        visuals.scrim = 0.0;
    }

    if strict && let Some(problem) = warnings.first() {
        return Err(problem.clone());
    }
    warnings.extend(notices);
    Ok(Parsed {
        theme: FileTheme {
            id: id.to_owned(),
            name,
            description,
            dir: dir.map(Path::to_owned),
            dark,
            light,
            visuals,
            interaction,
            sound,
        },
        broken,
        warnings,
    })
}

/// How deep in a theme's folder its pictures may be: in the folder itself,
/// or in one folder inside it. Watching covers exactly that much.
pub const MAX_PICTURE_DEPTH: usize = 2;

/// The words a message about a file in a theme's folder uses.
struct FileWords {
    /// "pictures", "sounds".
    plural: &'static str,
    /// A file name, and one in a folder inside the theme's, to show.
    example: &'static str,
    nested: &'static str,
}

const PICTURE: FileWords = FileWords {
    plural: "pictures",
    example: "background.png",
    nested: "pictures/background.png",
};
const SOUND: FileWords = FileWords {
    plural: "sounds",
    example: "water.ogg",
    nested: "sounds/water.ogg",
};

/// A name a manifest gives for a file in the theme's folder, checked to be
/// plain names no deeper than [`MAX_PICTURE_DEPTH`]. Returns the theme's
/// folder and the path inside it.
fn relative_name<'a>(
    dir: Option<&'a Path>,
    name: &str,
    shown: &str,
    words: &FileWords,
) -> Result<(&'a Path, PathBuf), String> {
    let FileWords {
        plural,
        example,
        nested,
    } = words;
    let Some(dir) = dir else {
        return Err(format!(
            "{shown}: this theme has no folder to find {plural} in."
        ));
    };
    let mut relative = PathBuf::new();
    for component in Path::new(name.trim()).components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            _ => {
                return Err(format!(
                    "{shown}: give the name of a file in the theme's folder, like \
                     \"{example}\". Paths can't start at the drive or go up with \"..\"."
                ));
            }
        }
    }
    let depth = relative.components().count();
    if depth == 0 {
        return Err(format!(
            "{shown}: give the name of a file in the theme's folder, like \"{example}\"."
        ));
    }
    if depth > MAX_PICTURE_DEPTH {
        return Err(format!(
            "{shown}: {plural} go in the theme's folder or in one folder inside it, like \
             \"{nested}\"."
        ));
    }
    Ok((dir, relative))
}

fn extension(relative: &Path) -> String {
    relative
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Opens a file in a theme's folder the safe way. Returns the themes folder,
/// the path from it, the file and its size.
fn open_in_theme(
    dir: &Path,
    relative: &Path,
    shown: &str,
) -> Result<(PathBuf, PathBuf, fs::File, u64), String> {
    let (Some(root), Some(folder)) = (dir.parent(), dir.file_name()) else {
        return Err(format!("{shown}: the theme's folder can't be found."));
    };
    let from_root = Path::new(folder).join(relative);
    let (file, len) =
        safe_fs::open_inside(root, &from_root).map_err(|e| format!("{shown} {e}."))?;
    Ok((root.to_owned(), from_root, file, len))
}

/// Checks a picture a manifest names: really inside the theme's folder (no
/// links), a regular file of a kind Feather draws, and within the limits.
fn image_file(dir: Option<&Path>, name: &str, setting: &str) -> Result<ImageFile, String> {
    let shown = format!("{setting} \"{name}\"");
    let (dir, relative) = relative_name(dir, name, &shown, &PICTURE)?;
    let kind = match extension(&relative).as_str() {
        "svg" => ImageKind::Svg,
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => ImageKind::Raster,
        _ => {
            return Err(format!(
                "{shown} isn't a kind of picture Feather can show. Use SVG, PNG, JPEG or WebP."
            ));
        }
    };
    let (root, from_root, file, len) = open_in_theme(dir, &relative, &shown)?;
    let limit = match kind {
        ImageKind::Svg => MAX_SVG_BYTES,
        ImageKind::Raster => MAX_IMAGE_BYTES,
    };
    if len > limit {
        return Err(format!(
            "{shown} is {}; {} files can be up to {}.",
            megabytes(len),
            if kind == ImageKind::Svg {
                "SVG"
            } else {
                "picture"
            },
            megabytes(limit)
        ));
    }
    let modified = file.metadata().ok().and_then(|m| m.modified().ok());
    if kind == ImageKind::Raster {
        // Just the header, from the file already opened, so this stays quick
        // however big the picture is.
        let reader = std::io::BufReader::new(file.take(limit));
        let dimensions = image::ImageReader::new(reader)
            .with_guessed_format()
            .map_err(|e| e.to_string())
            .and_then(|r| r.into_dimensions().map_err(|e| e.to_string()));
        match dimensions {
            Ok((w, h)) if w.max(h) > MAX_IMAGE_SIDE => {
                return Err(format!(
                    "{shown} is {w} × {h} pixels; pictures can be up to {MAX_IMAGE_SIDE} pixels \
                     on a side. 2560 × 1440 is plenty for a background."
                ));
            }
            Ok(_) => {}
            Err(e) => return Err(format!("{shown} couldn't be read as a picture: {e}.")),
        }
    }
    Ok(ImageFile {
        root,
        path: dir.join(&relative),
        relative: from_root,
        kind,
        len,
        modified,
    })
}

/// Checks a sound a manifest names, as [`image_file`] does a picture, and
/// that it starts like a sound Feather can play (only the start is read).
fn sound_file(dir: Option<&Path>, name: &str, setting: &str) -> Result<SoundFile, String> {
    let shown = format!("{setting} \"{name}\"");
    let (dir, relative) = relative_name(dir, name, &shown, &SOUND)?;
    let (Some(root), Some(folder)) = (dir.parent(), dir.file_name()) else {
        return Err(format!("{shown}: the theme's folder can't be found."));
    };
    checked_sound(root, Path::new(folder).join(relative), &shown)
}

pub(crate) fn checked_sound(
    root: &Path,
    relative: PathBuf,
    shown: &str,
) -> Result<SoundFile, String> {
    let kind = match extension(&relative).as_str() {
        "ogg" | "oga" => SoundKind::Ogg,
        "wav" => SoundKind::Wav,
        "mp3" => SoundKind::Mp3,
        "flac" => SoundKind::Flac,
        _ => {
            return Err(format!(
                "{shown} isn't a kind of sound Feather can play. Use Ogg Vorbis (.ogg), WAV, \
                 MP3 or FLAC."
            ));
        }
    };
    let (file, len) = safe_fs::open_inside(root, &relative).map_err(|e| format!("{shown} {e}."))?;
    if len > MAX_SOUND_BYTES {
        return Err(format!(
            "{shown} is {}; sound files can be up to {}. A short loop is plenty.",
            megabytes(len),
            megabytes(MAX_SOUND_BYTES)
        ));
    }
    let modified = file.metadata().ok().and_then(|m| m.modified().ok());
    crate::sound::probe(file, len, kind)
        .map_err(|e| format!("{shown} couldn't be read as a sound: {e}."))?;
    Ok(SoundFile {
        path: root.join(&relative),
        root: root.to_owned(),
        relative,
        kind,
        len,
        modified,
    })
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

/// The theme Feather ships, read from the same kind of file.
pub fn bundled() -> &'static FileTheme {
    static THEME: std::sync::OnceLock<FileTheme> = std::sync::OnceLock::new();
    THEME.get_or_init(|| match parse(BUNDLED, BUNDLED_ID, None) {
        Ok(parsed) => parsed.theme,
        // Checked by a test; never expected.
        Err(_) => FileTheme {
            id: BUNDLED_ID.to_owned(),
            name: "Persona".to_owned(),
            description: String::new(),
            dir: None,
            dark: themes::FEATHER_DARK,
            light: themes::FEATHER_LIGHT,
            visuals: Visuals::NONE,
            sound: None,
            interaction: Interaction::default(),
        },
    })
}

// ── Reading the folder ─────────────────────────────────────────────────────

/// Files placed directly in the themes folder that the bundled theme plays:
/// the lobby track, then the hover, activate and back cues.
const PERSONA_SLOTS: [&str; 4] = ["lobby", "hover", "activate", "back"];

/// Which slot `persona-<slot>.<mp3|ogg|flac|wav>` names, if any.
fn persona_slot(name: &str) -> Option<usize> {
    let name = name.to_ascii_lowercase();
    let (stem, extension) = name.strip_prefix("persona-")?.rsplit_once('.')?;
    matches!(extension, "mp3" | "ogg" | "flac" | "wav")
        .then(|| PERSONA_SLOTS.iter().position(|slot| *slot == stem))?
}

/// Every theme in the themes folder, and what is wrong with any of them.
#[derive(Debug, Default)]
pub struct Scan {
    persona_music: Option<SoundFile>,
    /// Hover, activate and back recordings placed beside the lobby track.
    persona_cues: [Option<SoundFile>; 3],
    pub themes: Vec<FileTheme>,
    pub problems: Vec<Problem>,
}

/// Reads every theme folder in `dir`. Never fails: whatever can't be read
/// becomes a [`Problem`].
pub fn scan(dir: &Path) -> Scan {
    let mut out = Scan::default();
    let Ok(entries) = fs::read_dir(dir) else {
        // No folder yet (or none that can be read): no themes from it.
        return out;
    };
    let mut slot_files: [Vec<String>; 4] = Default::default();
    let mut folders: Vec<(String, PathBuf)> = Vec::new();
    // Looked through one at a time, up to a limit, so a folder someone
    // filled with something else can't make this slow.
    for (seen, entry) in entries.flatten().enumerate() {
        if seen >= MAX_WATCHED_ENTRIES {
            out.problems.push(Problem {
                folder: "(themes folder)".to_owned(),
                message: format!(
                    "The themes folder has more than {MAX_WATCHED_ENTRIES} entries; only the \
                     first are looked at. Keep only theme folders in it."
                ),
                severity: Severity::Warning,
            });
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // Not following links: a link to a folder is reported, not read.
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => folders.push((name, entry.path())),
            Ok(kind) if kind.is_file() => {
                if let Some(slot) = persona_slot(&name) {
                    slot_files[slot].push(name);
                }
            }
            Ok(kind) if kind.is_symlink() => out.problems.push(Problem {
                folder: name,
                message: "This is a link to another folder. Themes have to be real folders \
                          inside the themes folder."
                    .to_owned(),
                severity: Severity::NotLoaded,
            }),
            _ => {}
        }
    }
    for (slot, mut files) in slot_files.into_iter().enumerate() {
        files.sort();
        let Some(name) = files.first() else {
            continue;
        };
        match checked_sound(dir, PathBuf::from(name), name) {
            Ok(file) if slot == 0 => out.persona_music = Some(file),
            Ok(file) => out.persona_cues[slot - 1] = Some(file),
            Err(message) => out.problems.push(Problem {
                folder: "Persona".into(),
                severity: Severity::Broken,
                message,
            }),
        }
        if files.len() > 1 {
            out.problems.push(Problem {
                folder: "Persona".into(),
                severity: Severity::Warning,
                message: format!(
                    "Multiple {} recordings found. Selected {name} alphabetically.",
                    PERSONA_SLOTS[slot]
                ),
            });
        }
    }
    folders.sort();
    if folders.len() > MAX_THEMES {
        for (name, _) in folders.drain(MAX_THEMES..) {
            out.problems.push(Problem {
                folder: name,
                message: format!("Only the first {MAX_THEMES} theme folders are read."),
                severity: Severity::NotLoaded,
            });
        }
    }
    for (folder, path) in folders {
        let problem = |message: String| Problem {
            folder: folder.clone(),
            message,
            severity: Severity::NotLoaded,
        };
        let text = match read_manifest(&path) {
            Ok(text) => text,
            Err(message) => {
                out.problems.push(problem(message));
                continue;
            }
        };
        let id = format!("{FILE_PREFIX}{folder}");
        match parse(text.trim_start_matches('\u{feff}'), &id, Some(&path)) {
            Ok(parsed) => {
                for message in parsed.broken {
                    out.problems.push(Problem {
                        severity: Severity::Broken,
                        ..problem(message)
                    });
                }
                for message in parsed.warnings {
                    out.problems.push(Problem {
                        severity: Severity::Warning,
                        ..problem(message)
                    });
                }
                out.themes.push(parsed.theme);
            }
            Err(message) => out.problems.push(problem(message)),
        }
    }
    out.themes.sort_by_key(|t| t.name.to_lowercase());
    out
}

/// A theme folder's manifest, read safely: from a regular file really in
/// the folder, and no more of it than a manifest can be.
fn read_manifest(theme: &Path) -> Result<String, String> {
    let (Some(root), Some(folder)) = (theme.parent(), theme.file_name()) else {
        return Err(format!("{MANIFEST} can't be found."));
    };
    let (file, len) = match safe_fs::open_inside(root, &Path::new(folder).join(MANIFEST)) {
        Ok(opened) => opened,
        Err(safe_fs::OpenError::Missing) => {
            return Err(format!(
                "There's no {MANIFEST} in this folder, so it isn't a theme yet."
            ));
        }
        Err(e) => return Err(format!("{MANIFEST} {e}.")),
    };
    let too_big = |len: u64| {
        format!(
            "{MANIFEST} is {}, far too big for a theme manifest (the most is {} KB).",
            megabytes(len),
            MAX_MANIFEST_BYTES / 1024
        )
    };
    if len > MAX_MANIFEST_BYTES {
        return Err(too_big(len));
    }
    // The limit applies to what is read, in case the file grows meanwhile.
    let bytes = match safe_fs::read_bounded(file, MAX_MANIFEST_BYTES) {
        Ok(bytes) => bytes,
        Err(safe_fs::ReadError::TooBig) => return Err(too_big(MAX_MANIFEST_BYTES + 1)),
        Err(safe_fs::ReadError::Io(e)) => return Err(format!("{MANIFEST} can't be read: {e}.")),
    };
    String::from_utf8(bytes).map_err(|_| format!("{MANIFEST} isn't UTF-8 text."))
}

/// Sums up what is in the themes folder, so watching it only has to compare
/// one number: the names, and the sizes and times of files, down to where
/// pictures can be (a theme folder and one folder inside it). Links aren't
/// followed. Entries are looked at one at a time, at most
/// [`MAX_WATCHED_ENTRIES`] of them, and combined in a way that doesn't
/// depend on the order the system lists them in.
pub fn fingerprint(dir: &Path) -> u64 {
    // The themes folder is level 0; theme folders 1; their files 2; files
    // in a folder inside a theme 3.
    const DEEPEST: usize = MAX_PICTURE_DEPTH + 1;
    fn walk(path: &Path, level: usize, budget: &mut usize, sum: &mut u64) {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let path = entry.path();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            path.hash(&mut hasher);
            match entry.file_type() {
                Ok(kind) if kind.is_symlink() => "link".hash(&mut hasher),
                Ok(kind) if kind.is_dir() => {
                    "folder".hash(&mut hasher);
                    if level < DEEPEST {
                        walk(&path, level + 1, budget, sum);
                    }
                }
                Ok(_) => {
                    // From the file itself, not following links: on Windows
                    // the folder's listing of sizes and times can lag behind.
                    if let Ok(meta) = fs::symlink_metadata(&path) {
                        meta.len().hash(&mut hasher);
                        meta.modified().ok().hash(&mut hasher);
                    }
                }
                Err(_) => {}
            }
            *sum = sum.wrapping_add(hasher.finish());
        }
    }
    let mut budget = MAX_WATCHED_ENTRIES;
    let mut sum = u64::from(dir.exists());
    walk(dir, 1, &mut budget, &mut sum);
    sum
}

/// Decides when the folder should be read again: when it differs from what
/// was last read and has stopped changing.
#[derive(Default)]
pub struct Debounce {
    /// The fingerprint of what was last read.
    loaded: Option<u64>,
    /// The fingerprint at the last look.
    last: Option<u64>,
}

impl Debounce {
    /// Takes the latest fingerprint; true if the folder should be read now.
    pub fn observe(&mut self, print: u64) -> bool {
        let settled = self.last == Some(print);
        self.last = Some(print);
        let read = self.loaded.is_none() || (self.loaded != Some(print) && settled);
        if read {
            self.loaded = Some(print);
        }
        read
    }

    /// Read again at the next look, whatever it finds.
    pub fn force(&mut self) {
        self.loaded = None;
    }
}

// ── Watching ───────────────────────────────────────────────────────────────

/// The themes the window can use from files, kept up to date by a thread
/// that watches the themes folder.
pub struct Library {
    pub dir: Option<PathBuf>,
    /// The bundled theme first, then the folder's, by name.
    pub themes: Vec<FileTheme>,
    pub problems: Vec<Problem>,
    /// Goes up whenever `themes` changes.
    pub generation: u64,
    scans: Option<Receiver<Scan>>,
    rescan: Option<Sender<()>>,
}

impl Library {
    /// The bundled theme alone, with nothing watched.
    pub fn bundled_only() -> Self {
        Self {
            dir: None,
            themes: vec![bundled().clone()],
            problems: Vec::new(),
            generation: 0,
            scans: None,
            rescan: None,
        }
    }

    /// Starts watching `dir` and waits a moment for the first look at it.
    pub fn watch(dir: Option<PathBuf>, ctx: &egui::Context) -> Self {
        let mut library = Self::bundled_only();
        let Some(dir) = dir else {
            return library;
        };
        library.dir = Some(dir.clone());
        let (scan_tx, scan_rx) = mpsc::channel();
        let (rescan_tx, rescan_rx) = mpsc::channel();
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("feather-themes".to_owned())
            .spawn(move || watch_folder(&dir, &scan_tx, &rescan_rx, &ctx));
        if started.is_err() {
            return library;
        }
        if let Ok(scan) = scan_rx.recv_timeout(FIRST_SCAN_WAIT) {
            library.take(scan);
        }
        library.scans = Some(scan_rx);
        library.rescan = Some(rescan_tx);
        library
    }

    /// Picks up a fresh look at the folder, if there is one. Returns whether
    /// anything changed.
    pub fn poll(&mut self) -> bool {
        let mut latest = None;
        if let Some(scans) = &self.scans {
            while let Ok(scan) = scans.try_recv() {
                latest = Some(scan);
            }
        }
        match latest {
            Some(scan) => self.take(scan),
            None => false,
        }
    }

    /// Reads the folder again now (after making it, say).
    pub fn rescan(&self) {
        if let Some(rescan) = &self.rescan {
            let _ = rescan.send(());
        }
    }

    pub fn find(&self, id: &str) -> Option<&FileTheme> {
        self.themes.iter().find(|t| t.id == id)
    }

    fn take(&mut self, scan: Scan) -> bool {
        let (themes, problems) = merge(&self.themes, scan);
        let changed = themes != self.themes || problems != self.problems;
        if changed {
            self.themes = themes;
            self.problems = problems;
            self.generation += 1;
        }
        changed
    }
}

/// The themes to use after a fresh look at the folder. A theme that loaded
/// before but whose manifest is now broken (half way through an edit, say)
/// stays as it last loaded, with the problem shown, so the window doesn't
/// flick back to the default while someone types.
pub fn merge(previous: &[FileTheme], scan: Scan) -> (Vec<FileTheme>, Vec<Problem>) {
    let mut persona = bundled().clone();
    persona.sound = scan.persona_music.map(|file| Sound {
        file,
        play: Play::Loop,
        volume: 0.4,
        fade_in: 0.5,
        fade_out: 0.5,
        delay: 0.0,
        pause_unfocused: true,
    });
    let [hover, activate, back] = scan.persona_cues;
    for (slot, file) in [
        (&mut persona.interaction.hover, hover),
        (&mut persona.interaction.activate, activate),
        (&mut persona.interaction.back, back),
    ] {
        if let Some(file) = file {
            *slot = Some(CueFile::Local(file));
        }
    }
    let mut themes = vec![persona];
    let mut ids: HashSet<String> = HashSet::new();
    for theme in scan.themes {
        ids.insert(theme.id.clone());
        themes.push(theme);
    }
    let mut problems = scan.problems;
    for problem in &mut problems {
        let id = format!("{FILE_PREFIX}{}", problem.folder);
        if problem.severity != Severity::NotLoaded || ids.contains(&id) {
            continue;
        }
        if let Some(old) = previous.iter().find(|t| t.id == id) {
            ids.insert(id);
            themes.push(old.clone());
            problem
                .message
                .push_str(" Showing the version that last loaded until it's fixed.");
        }
    }
    themes[1..].sort_by_key(|t| t.name.to_lowercase());
    problems.sort_by(|a, b| (&a.folder, a.severity).cmp(&(&b.folder, b.severity)));
    (themes, problems)
}

fn watch_folder(dir: &Path, scans: &Sender<Scan>, rescan: &Receiver<()>, ctx: &egui::Context) {
    let mut debounce = Debounce::default();
    loop {
        if debounce.observe(fingerprint(dir)) {
            if scans.send(scan(dir)).is_err() {
                return;
            }
            ctx.request_repaint();
        }
        match rescan.recv_timeout(POLL) {
            Ok(()) => debounce.force(),
            Err(RecvTimeoutError::Timeout) => {}
            // The window is gone.
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Makes the themes folder if need be and shows it in the system's file
/// manager.
pub fn open_folder(dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("Could not make the themes folder {}: {e}", dir.display()))?;
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut child = std::process::Command::new(program)
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not open {}: {e}", dir.display()))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "feather-themes-{name}-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const MINIMAL: &str = "name = \"Ink\"\n[dark]\npanel = \"#101010\"\ntext = \"#eeeeee\"\n";

    fn parse_ok(text: &str) -> Parsed {
        parse(text, "file:test", None).unwrap()
    }

    fn parse_err(text: &str) -> String {
        parse(text, "file:test", None).unwrap_err()
    }

    /// A small PNG of the given size.
    fn png(path: &Path, w: u32, h: u32) {
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn a_minimal_theme_fills_in_the_rest() {
        let parsed = parse_ok(MINIMAL);
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        let theme = parsed.theme;
        assert_eq!(theme.name, "Ink");
        assert_eq!(theme.dark.bg_panel, Color32::from_rgb(0x10, 0x10, 0x10));
        assert_eq!(theme.dark.text, Color32::from_rgb(0xee, 0xee, 0xee));
        assert!(theme.dark.dark);
        // One side given: it serves for both.
        assert_eq!(theme.light, theme.dark);
        // No background: the panels stay solid.
        assert_eq!(theme.visuals, Visuals::NONE);
        assert_eq!(theme.dark.radius, 6);
        // Derived colors read on the panel.
        for color in [theme.dark.red, theme.dark.green, theme.dark.blue] {
            assert!(contrast(color, theme.dark.bg_panel) >= 3.0);
        }
    }

    #[test]
    fn every_seed_color_can_be_set() {
        let mut text = String::from("name = \"All\"\n[light]\n");
        for (i, key) in SEED_COLORS.iter().enumerate() {
            let shade = if *key == "panel" || *key == "shell" {
                0xf0
            } else {
                i as u8 * 5
            };
            text.push_str(&format!("{key} = \"#{shade:02x}{shade:02x}{shade:02x}\"\n"));
        }
        text.push_str("radius = 9\n");
        let theme = parse_ok(&text).theme;
        assert_eq!(theme.light.bg_panel, Color32::from_gray(0xf0));
        assert_eq!(theme.light.border_strong, Color32::from_gray(25));
        assert_eq!(theme.light.radius, 9);
        assert!(!theme.light.dark);
    }

    #[test]
    fn colors_in_every_notation_are_read() {
        let theme = parse_ok(
            "name = \"N\"\n[dark]\npanel = \"rgb(16 16 16)\"\ntext = \"oklch(0.95 0 0)\"\n\
             accent = \"hsl(220 91% 54%)\"\nred = \"#f00\"\n",
        )
        .theme;
        assert_eq!(theme.dark.bg_panel, Color32::from_gray(16));
        assert_eq!(theme.dark.red, Color32::from_rgb(255, 0, 0));
    }

    #[test]
    fn mistakes_get_specific_messages() {
        let cases: &[(&str, &str)] = &[
            (
                "[dark]\npanel = \"#111\"\ntext = \"#eee\"\n",
                "`name` is missing",
            ),
            ("name = \"X\"\n", "no colors"),
            (
                "name = \"X\"\n[dark]\npanel = \"#111\"\n",
                "`[dark] text` is missing",
            ),
            (
                "name = \"X\"\n[dark]\npanel = \"#12zz45\"\ntext = \"#eee\"\n",
                "`[dark] panel` is \"#12zz45\", which isn't a color",
            ),
            (
                "name = \"X\"\n[light]\npanel = 5\ntext = \"#111\"\n",
                "`[light] panel` should be text in quotes",
            ),
            ("name = \"X\"\ndark = 3\n", "`dark` should be a section"),
            ("name = \"X\n", "theme.toml line 1, column"),
            (
                &format!("{MINIMAL}[background]\ntype = \"lava\"\n"),
                "`[background] type` is \"lava\"; it can be \"none\", \"image\", \"water\"",
            ),
            (
                &format!("{MINIMAL}[background]\ntype = \"image\"\n"),
                "`[background] image` is missing",
            ),
            (
                &format!("{MINIMAL}[character]\nposition = \"left\"\n"),
                "`[character] image` is missing",
            ),
            (
                &format!("{MINIMAL}[panels]\nopacity = \"half\"\n"),
                "`[panels] opacity` should be a number",
            ),
            (
                &format!("{MINIMAL}[background]\ntype = \"water\"\nanimate = \"yes\"\n"),
                "`[background] animate` should be true or false",
            ),
        ];
        for (text, expected) in cases {
            let error = parse_err(text);
            assert!(error.contains(expected), "{error:?} lacks {expected:?}");
        }
    }

    #[test]
    fn odd_values_are_warned_about_not_refused() {
        let parsed = parse_ok(&format!(
            "{MINIMAL}colour = \"red\"\n[panels]\nopacity = 0.1\n\
             [background]\ntype = \"water\"\nscrim = 2\n"
        ));
        let all = parsed.warnings.join("\n");
        // Unknown keys are listed where they are; this one sits in [dark].
        assert!(all.contains("`[dark] colour` isn't a setting"), "{all}");
        assert!(all.contains("`[panels] opacity` is 0.1"), "{all}");
        assert!(all.contains("`[background] scrim` is 2"), "{all}");
        let visuals = parsed.theme.visuals;
        assert_eq!(visuals.panel_opacity, MIN_PANEL_OPACITY);
        assert_eq!(visuals.scrim, MAX_SCRIM);

        let low = parse_ok("name = \"L\"\n[dark]\npanel = \"#222\"\ntext = \"#333\"\n");
        assert!(
            low.warnings[0].contains("contrast of 1.3:1"),
            "{:?}",
            low.warnings
        );
    }

    #[test]
    fn water_has_defaults_and_can_be_recolored() {
        let theme = parse_ok(&format!("{MINIMAL}[background]\ntype = \"water\"\n")).theme;
        assert_eq!(theme.visuals.background, Background::Water(Water::DEEP));
        assert_eq!(theme.visuals.panel_opacity, DEFAULT_PANEL_OPACITY);
        assert_eq!(theme.visuals.scrim, DEFAULT_SCRIM);
        let theme = parse_ok(&format!(
            "{MINIMAL}[background]\ntype = \"water\"\nwater_top = \"#00ff00\"\nanimate = false\n"
        ))
        .theme;
        let Background::Water(water) = theme.visuals.background else {
            panic!("not water");
        };
        assert_eq!(water.top, Color32::from_rgb(0, 255, 0));
        assert_eq!(water.bottom, Water::DEEP.bottom);
        assert!(!water.animate);
    }

    #[test]
    fn pictures_are_checked() {
        let dir = temp_dir("pictures");
        png(&dir.join("bg.png"), 4, 3);
        fs::write(
            dir.join("me.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        )
        .unwrap();
        fs::write(dir.join("notes.txt"), "hi").unwrap();
        fs::write(dir.join("fake.png"), "not a picture").unwrap();
        let theme = |background: &str, character: &str| {
            parse(
                &format!(
                    "{MINIMAL}[background]\nimage = \"{background}\"\n[character]\nimage = \"{character}\"\n"
                ),
                "file:t",
                Some(&dir),
            )
            .unwrap()
        };

        let good = theme("bg.png", "me.svg");
        assert!(good.broken.is_empty(), "{:?}", good.broken);
        let visuals = &good.theme.visuals;
        let Background::Image { file, fit } = &visuals.background else {
            panic!("no image");
        };
        assert_eq!(file.kind, ImageKind::Raster);
        assert_eq!(*fit, Fit::Cover);
        let character = visuals.character.as_ref().unwrap();
        assert_eq!(character.file.kind, ImageKind::Svg);
        assert_eq!(character.position, Position::Right);
        assert_eq!(character.height, DEFAULT_CHARACTER_HEIGHT);

        for (background, expected) in [
            ("missing.png", "\"missing.png\" isn't in the theme's folder"),
            ("notes.txt", "isn't a kind of picture"),
            ("fake.png", "couldn't be read as a picture"),
            ("../bg.png", "can't start at the drive or go up"),
        ] {
            let parsed = theme(background, "me.svg");
            assert!(
                parsed.broken[0].contains(expected),
                "{:?} lacks {expected:?}",
                parsed.broken
            );
            // The theme still loads, without the picture.
            assert_eq!(parsed.theme.visuals.background, Background::None);
            assert!(parsed.theme.visuals.character.is_some());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// A theme folder with `manifest` and a second and a half of silence as
    /// water.wav.
    fn sound_theme(name: &str, manifest: &str) -> (PathBuf, Parsed) {
        let dir = temp_dir(name);
        let theme = dir.join("sea");
        fs::create_dir_all(theme.join("sounds")).unwrap();
        fs::write(
            theme.join("water.wav"),
            crate::sound::tests::silent_wav(1.5),
        )
        .unwrap();
        let parsed = parse(&format!("{MINIMAL}{manifest}"), "file:sea", Some(&theme));
        (dir, parsed.unwrap())
    }

    #[test]
    fn persona_local_lobby_slot_loads_loops_and_clears_on_removal() {
        let dir = temp_dir("persona-lobby");
        let track = dir.join("persona-lobby.wav");
        fs::write(&track, crate::sound::tests::silent_wav(0.5)).unwrap();
        let mut library = Library::bundled_only();
        assert!(library.take(scan(&dir)));
        assert!(library.problems.is_empty());
        let persona = library.find(BUNDLED_ID).unwrap();
        assert!(persona.interaction.has_cues());
        let sound = persona.sound.as_ref().unwrap();
        assert_eq!(sound.file.path, track);
        assert_eq!(sound.play, Play::Loop);
        fs::remove_file(track).unwrap();
        assert!(library.take(scan(&dir)));
        assert!(library.find(BUNDLED_ID).unwrap().sound.is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn local_interaction_files_use_the_same_checks_as_music() {
        let (dir, parsed) = sound_theme(
            "ui-cues",
            "[interaction]\nhover = \"water.wav\"\nactivate = \"../elsewhere.wav\"\nback = \"missing.wav\"\n",
        );
        assert!(matches!(
            parsed.theme.interaction.hover,
            Some(CueFile::Local(_))
        ));
        assert!(parsed.theme.interaction.activate.is_none());
        assert!(parsed.theme.interaction.back.is_none());
        assert_eq!(parsed.broken.len(), 2);
        assert!(parsed.theme.sound.is_none());
        assert_eq!(parse_ok(MINIMAL).theme.interaction, Interaction::default());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_sound_is_read_with_its_defaults() {
        let (dir, parsed) = sound_theme("sound-defaults", "[sound]\nfile = \"water.wav\"\n");
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        assert!(parsed.broken.is_empty(), "{:?}", parsed.broken);
        let sound = parsed.theme.sound.unwrap();
        assert_eq!(sound.play, Play::Once);
        assert_eq!(sound.volume, 1.0);
        assert_eq!(
            (sound.fade_in, sound.fade_out, sound.delay),
            (0.0, 0.0, 0.0)
        );
        assert!(sound.pause_unfocused);
        assert_eq!(sound.file.kind, SoundKind::Wav);
        assert_eq!(sound.file.relative, Path::new("sea").join("water.wav"));
        // No sound section, no sound.
        assert!(parse_ok(MINIMAL).theme.sound.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_sound_setting_is_read() {
        let (dir, parsed) = sound_theme(
            "sound-all",
            "[sound]\nfile = \"./water.wav\"\nplay = \"Loop\"\nvolume = 0.4\nfade_in = 2\n\
             fade_out = 1.5\ndelay = 0.5\npause_unfocused = false\n",
        );
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        let sound = parsed.theme.sound.unwrap();
        assert_eq!(sound.play, Play::Loop);
        assert_eq!(sound.volume, 0.4);
        assert_eq!(
            (sound.fade_in, sound.fade_out, sound.delay),
            (2.0, 1.5, 0.5)
        );
        assert!(!sound.pause_unfocused);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sound_mistakes_are_reported_not_crashed_on() {
        // Wrong shapes stop the theme loading, with where and what.
        let missing = parse_err(&format!("{MINIMAL}[sound]\nplay = \"loop\"\n"));
        assert!(missing.contains("`[sound] file` is missing"), "{missing}");
        let (dir, _) = sound_theme("sound-mistakes", "");
        let theme = dir.join("sea");
        let err = parse(
            &format!("{MINIMAL}[sound]\nfile = \"water.wav\"\nplay = \"twice\"\n"),
            "file:sea",
            Some(&theme),
        )
        .unwrap_err();
        assert!(err.contains("\"once\", \"loop\", \"off\""), "{err}");
        let err = parse(
            &format!("{MINIMAL}[sound]\nfile = \"water.wav\"\nvolume = \"loud\"\n"),
            "file:sea",
            Some(&theme),
        )
        .unwrap_err();
        assert!(err.contains("`[sound] volume` should be a number"), "{err}");
        let err = parse(
            &format!("sound = \"water.wav\"\n{MINIMAL}"),
            "file:sea",
            Some(&theme),
        )
        .unwrap_err();
        assert!(err.contains("`sound` should be a section"), "{err}");

        // Odd values and unknown keys are warned about.
        let parsed = parse(
            &format!(
                "{MINIMAL}[sound]\nfile = \"water.wav\"\nvolume = 3\nfade_in = 99\n\
                 pause_unfocused = true\nrepeat = 2\n"
            ),
            "file:sea",
            Some(&theme),
        )
        .unwrap();
        let warnings = parsed.warnings.join("\n");
        assert!(warnings.contains("`[sound] volume` is 3"), "{warnings}");
        assert!(warnings.contains("`[sound] fade_in` is 99"), "{warnings}");
        assert!(
            warnings.contains("`[sound] pause_unfocused` is ignored"),
            "{warnings}"
        );
        assert!(
            warnings.contains("`[sound] repeat` isn't a setting"),
            "{warnings}"
        );
        let sound = parsed.theme.sound.unwrap();
        assert_eq!((sound.volume, sound.fade_in), (1.0, MAX_FADE));

        // A file that can't be used: the theme still loads, without sound.
        fs::write(theme.join("noise.ogg"), vec![7u8; 4096]).unwrap();
        fs::write(theme.join("tune.mid"), b"MThd").unwrap();
        for (file, expected) in [
            ("../water.wav", "can't start at the drive or go up"),
            (
                "a/b/water.wav",
                "sounds go in the theme's folder or in one folder inside it",
            ),
            ("tune.mid", "isn't a kind of sound Feather can play"),
            ("gone.ogg", "isn't in the theme's folder"),
            ("noise.ogg", "couldn't be read as a sound"),
        ] {
            let parsed = parse(
                &format!("{MINIMAL}[sound]\nfile = \"{file}\"\n"),
                "file:sea",
                Some(&theme),
            )
            .unwrap();
            assert!(parsed.theme.sound.is_none(), "{file}");
            // Messages read as one sentence, without gaps from line breaks.
            assert!(!parsed.broken[0].contains("  "), "{:?}", parsed.broken);
            assert!(
                parsed.broken[0].contains(expected),
                "{file}: {:?}",
                parsed.broken
            );
        }
        // Without a folder (the bundled theme) there is nowhere to find one.
        let parsed = parse_ok(&format!("{MINIMAL}[sound]\nfile = \"water.wav\"\n"));
        assert!(
            parsed.broken[0].contains("no folder to find sounds in"),
            "{:?}",
            parsed.broken
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_sounds_are_refused() {
        let (dir, _) = sound_theme("sound-big", "");
        let theme = dir.join("sea");
        let big = fs::File::create(theme.join("big.wav")).unwrap();
        big.set_len(MAX_SOUND_BYTES + 1).unwrap();
        drop(big);
        let parsed = parse(
            &format!("{MINIMAL}[sound]\nfile = \"big.wav\"\n"),
            "file:sea",
            Some(&theme),
        )
        .unwrap();
        assert!(
            parsed.broken[0].contains("sound files can be up to 10.0 MB"),
            "{:?}",
            parsed.broken
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// Editing the sound (or the file) is seen by the folder watcher, so it
    /// is picked up without a restart.
    #[test]
    fn an_edited_sound_is_noticed() {
        let (dir, _) = sound_theme("sound-edit", "");
        let theme = dir.join("sea");
        fs::write(
            theme.join(MANIFEST),
            format!("{MINIMAL}[sound]\nfile = \"sounds/water.wav\"\n"),
        )
        .unwrap();
        fs::write(
            theme.join("sounds").join("water.wav"),
            crate::sound::tests::silent_wav(1.0),
        )
        .unwrap();
        let before = fingerprint(&dir);
        let first = scan(&dir).themes[0].sound.clone().unwrap();
        fs::write(
            theme.join("sounds").join("water.wav"),
            crate::sound::tests::silent_wav(2.0),
        )
        .unwrap();
        assert_ne!(fingerprint(&dir), before);
        let second = scan(&dir).themes[0].sound.clone().unwrap();
        assert_ne!(first.file, second.file);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_pictures_are_refused() {
        let dir = temp_dir("big");
        png(&dir.join("huge.png"), MAX_IMAGE_SIDE + 1, 1);
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><!--{}--></svg>",
            "x".repeat(MAX_SVG_BYTES as usize)
        );
        fs::write(dir.join("heavy.svg"), svg).unwrap();
        let parsed = parse(
            &format!(
                "{MINIMAL}[background]\nimage = \"huge.png\"\n[character]\nimage = \"heavy.svg\"\n"
            ),
            "file:t",
            Some(&dir),
        )
        .unwrap();
        assert!(
            parsed.broken[0].contains("8193 × 1 pixels"),
            "{:?}",
            parsed.broken
        );
        assert!(
            parsed.broken[1].contains("SVG files can be up to 5.0 MB"),
            "{:?}",
            parsed.broken
        );
        assert!(!parsed.theme.visuals.is_visible());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_bundled_theme_is_a_valid_file() {
        let parsed = parse(BUNDLED, BUNDLED_ID, None).unwrap();
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
        assert!(parsed.broken.is_empty(), "{:?}", parsed.broken);
        assert!(matches!(
            parsed.theme.visuals.background,
            Background::Water(_)
        ));
        // Dark in both modes, like the theme it follows, and with no
        // character: that slot is for the user's own picture.
        assert!(parsed.theme.dark.dark && parsed.theme.light.dark);
        assert!(parsed.theme.visuals.character.is_none());
        assert_eq!(parsed.theme.dark.radius, 0);
        assert_eq!(bundled(), &parsed.theme);
    }

    #[test]
    fn a_folder_of_themes_is_read_with_its_problems() {
        let dir = temp_dir("scan");
        let theme = |folder: &str, text: &str| {
            fs::create_dir_all(dir.join(folder)).unwrap();
            fs::write(dir.join(folder).join(MANIFEST), text).unwrap();
        };
        theme("ink", MINIMAL);
        theme("zebra", &MINIMAL.replace("Ink", "Alpha"));
        theme("broken", "name = ");
        fs::create_dir_all(dir.join("empty")).unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join("README.md"), "not a theme").unwrap();

        let scan = scan(&dir);
        let names: Vec<&str> = scan.themes.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Ink"]);
        assert_eq!(scan.themes[1].id, "file:ink");
        assert_eq!(
            scan.themes[1].dir.as_deref(),
            Some(dir.join("ink").as_path())
        );
        let folders: Vec<&str> = scan.problems.iter().map(|p| p.folder.as_str()).collect();
        assert_eq!(folders, ["broken", "empty"]);
        assert!(scan.problems[0].message.starts_with("theme.toml line 1"));
        assert!(scan.problems[1].message.contains("no theme.toml"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_theme_broken_mid_edit_keeps_its_last_good_version() {
        let good = parse_ok(MINIMAL).theme;
        let good = FileTheme {
            id: "file:ink".to_owned(),
            ..good
        };
        let scan = Scan {
            persona_music: None,
            persona_cues: Default::default(),
            themes: Vec::new(),
            problems: vec![Problem {
                folder: "ink".to_owned(),
                message: "theme.toml line 2, column 1: oops.".to_owned(),
                severity: Severity::NotLoaded,
            }],
        };
        let previous = vec![bundled().clone(), good.clone()];
        let (themes, problems) = merge(&previous, scan);
        assert_eq!(themes, previous);
        assert!(problems[0].message.ends_with("until it's fixed."));

        // A folder that is gone takes its theme with it.
        let (themes, problems) = merge(&previous, Scan::default());
        assert_eq!(themes, vec![bundled().clone()]);
        assert!(problems.is_empty());
    }

    #[test]
    fn changes_are_read_once_they_settle() {
        let mut debounce = Debounce::default();
        assert!(debounce.observe(1), "the first look always reads");
        assert!(!debounce.observe(1));
        // Something is being written: wait until it stops changing.
        assert!(!debounce.observe(2));
        assert!(!debounce.observe(3));
        assert!(debounce.observe(3));
        assert!(!debounce.observe(3));
        // A temporary file that comes and goes changes nothing in the end.
        assert!(!debounce.observe(4));
        assert!(!debounce.observe(3));
        assert!(!debounce.observe(3));
        debounce.force();
        assert!(debounce.observe(3));
    }

    #[test]
    fn the_fingerprint_follows_edits_renames_and_new_files() {
        let dir = temp_dir("print");
        let empty = fingerprint(&dir);
        fs::create_dir_all(dir.join("a")).unwrap();
        let folder = fingerprint(&dir);
        assert_ne!(empty, folder);
        fs::write(dir.join("a").join(MANIFEST), "name = \"A\"").unwrap();
        let written = fingerprint(&dir);
        assert_ne!(folder, written);
        assert_eq!(written, fingerprint(&dir), "stable while nothing changes");
        // An editor saving through a temporary file and a rename.
        fs::write(dir.join("a").join("theme.toml.tmp"), "name = \"Bee\"").unwrap();
        fs::rename(
            dir.join("a").join("theme.toml.tmp"),
            dir.join("a").join(MANIFEST),
        )
        .unwrap();
        assert_ne!(written, fingerprint(&dir));
        let _ = fs::remove_dir_all(&dir);
        assert_ne!(fingerprint(&dir), written, "a folder that went away");
    }

    #[test]
    fn the_library_watches_the_folder() {
        let dir = temp_dir("watch");
        let ctx = egui::Context::default();
        let mut library = Library::watch(Some(dir.clone()), &ctx);
        assert_eq!(library.themes.len(), 1, "just the bundled theme");
        fs::create_dir_all(dir.join("ink")).unwrap();
        fs::write(dir.join("ink").join(MANIFEST), MINIMAL).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while library.find("file:ink").is_none() {
            assert!(std::time::Instant::now() < deadline, "never picked up");
            std::thread::sleep(Duration::from_millis(50));
            library.poll();
        }
        assert_eq!(library.find("file:ink").unwrap().name, "Ink");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Nothing in a theme folder can lead Feather to files outside it, or
    /// make it wait.
    #[test]
    fn links_and_odd_files_are_refused() {
        use crate::safe_fs::tests::{link_file, link_folder};
        let outside = temp_dir("outside");
        png(&outside.join("bg.png"), 4, 4);
        fs::write(outside.join(MANIFEST), MINIMAL).unwrap();
        let dir = temp_dir("links");
        let theme = dir.join("ink");
        fs::create_dir_all(&theme).unwrap();
        fs::write(
            theme.join(MANIFEST),
            format!("{MINIMAL}[background]\nimage = \"pictures/bg.png\"\n"),
        )
        .unwrap();

        // A theme folder that is a link to one elsewhere.
        if link_folder(&outside, &dir.join("elsewhere")) {
            let scan = scan(&dir);
            let problem = scan
                .problems
                .iter()
                .find(|p| p.folder == "elsewhere")
                .unwrap();
            assert!(
                problem.message.contains("link to another folder"),
                "{problem:?}"
            );
            assert!(scan.themes.iter().all(|t| t.id != "file:elsewhere"));
            fs::remove_dir(dir.join("elsewhere"))
                .or_else(|_| fs::remove_file(dir.join("elsewhere")))
                .unwrap();
        }
        // A picture reached through a linked folder inside the theme.
        if link_folder(&outside, &theme.join("pictures")) {
            let scan = scan(&dir);
            let problem = scan.problems.iter().find(|p| p.folder == "ink").unwrap();
            assert_eq!(problem.severity, Severity::Broken);
            assert!(
                problem
                    .message
                    .contains("goes through a link (\"ink/pictures\")"),
                "{problem:?}"
            );
            assert_eq!(scan.themes[0].visuals.background, Background::None);
        }
        // A manifest that is a link to one elsewhere.
        let linked = dir.join("linked");
        fs::create_dir_all(&linked).unwrap();
        if link_file(&outside.join(MANIFEST), &linked.join(MANIFEST)) {
            let scan = scan(&dir);
            let problem = scan.problems.iter().find(|p| p.folder == "linked").unwrap();
            assert!(
                problem.message.contains("goes through a link"),
                "{problem:?}"
            );
        }
        // A manifest that is a folder.
        let odd = dir.join("odd");
        fs::create_dir_all(odd.join(MANIFEST)).unwrap();
        let scan = scan(&dir);
        let problem = scan.problems.iter().find(|p| p.folder == "odd").unwrap();
        assert!(
            problem.message.contains("isn't a regular file"),
            "{problem:?}"
        );

        // Pictures deeper than the one folder watching covers.
        fs::create_dir_all(dir.join("deep").join("a").join("b")).unwrap();
        let parsed = parse(
            &format!("{MINIMAL}[background]\nimage = \"a/b/bg.png\"\n"),
            "file:deep",
            Some(&dir.join("deep")),
        )
        .unwrap();
        assert!(
            parsed.broken[0].contains("one folder inside it"),
            "{:?}",
            parsed.broken
        );
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    /// A FIFO in place of a manifest or picture is reported at once; the
    /// folder is still read.
    #[cfg(unix)]
    #[test]
    fn a_fifo_never_stalls_reading_the_folder() {
        let dir = temp_dir("fifo");
        for (folder, file, text) in [
            ("pipe", MANIFEST, None),
            (
                "picture",
                "bg.png",
                Some(format!("{MINIMAL}[background]\nimage = \"bg.png\"\n")),
            ),
        ] {
            let theme = dir.join(folder);
            fs::create_dir_all(&theme).unwrap();
            if let Some(text) = text {
                fs::write(theme.join(MANIFEST), text).unwrap();
            }
            let name = std::ffi::CString::new(theme.join(file).to_str().unwrap()).unwrap();
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        }
        let (tx, rx) = mpsc::channel();
        let inside = dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send(scan(&inside));
        });
        let scan = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("reading stalled on a FIFO");
        let messages: Vec<&str> = scan.problems.iter().map(|p| p.message.as_str()).collect();
        assert!(
            messages
                .iter()
                .any(|m| m.contains("theme.toml isn't a regular file")),
            "{messages:?}"
        );
        assert!(
            messages
                .iter()
                .any(|m| m.contains("\"bg.png\" isn't a regular file")),
            "{messages:?}"
        );
        assert_eq!(scan.themes.len(), 1, "the other theme still loads");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_manifest_that_is_too_big_is_refused_by_what_is_read() {
        let dir = temp_dir("big-manifest");
        let theme = dir.join("big");
        fs::create_dir_all(&theme).unwrap();
        let mut text = MINIMAL.to_owned();
        text.push_str(&"# padding\n".repeat((MAX_MANIFEST_BYTES / 10 + 1) as usize));
        fs::write(theme.join(MANIFEST), text).unwrap();
        let error = read_manifest(&theme).unwrap_err();
        assert!(error.contains("far too big"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn watching_covers_where_pictures_can_be_and_no_further() {
        use crate::safe_fs::tests::link_folder;
        let dir = temp_dir("watch-depth");
        let pictures = dir.join("ink").join("pictures");
        fs::create_dir_all(&pictures).unwrap();
        fs::write(pictures.join("bg.png"), b"one").unwrap();
        let before = fingerprint(&dir);
        // An edit to a picture one folder down is seen.
        fs::write(pictures.join("bg.png"), b"two!").unwrap();
        let edited = fingerprint(&dir);
        assert_ne!(before, edited);
        // Deeper than pictures can be isn't watched (nor read).
        fs::create_dir_all(pictures.join("deeper")).unwrap();
        let with_folder = fingerprint(&dir);
        fs::write(pictures.join("deeper").join("x.png"), b"x").unwrap();
        assert_eq!(with_folder, fingerprint(&dir));
        // A linked folder is noticed, but what it links to isn't followed.
        let outside = temp_dir("watch-outside");
        if link_folder(&outside, &dir.join("ink").join("linked")) {
            let linked = fingerprint(&dir);
            fs::write(outside.join("file.png"), b"x").unwrap();
            assert_eq!(linked, fingerprint(&dir));
        }
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn a_crowded_folder_is_looked_at_only_so_far() {
        let dir = temp_dir("crowded");
        for i in 0..MAX_WATCHED_ENTRIES + 20 {
            fs::write(dir.join(format!("file-{i}.txt")), b"").unwrap();
        }
        fs::create_dir_all(dir.join("ink")).unwrap();
        fs::write(dir.join("ink").join(MANIFEST), MINIMAL).unwrap();
        let started = std::time::Instant::now();
        let print = fingerprint(&dir);
        assert_eq!(print, fingerprint(&dir), "stable while nothing changes");
        let scan = scan(&dir);
        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(
            scan.problems
                .iter()
                .any(|p| p.message.contains("more than 4000 entries")),
            "{:?}",
            scan.problems
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// The code block after `label` in the agent prompt.
    fn prompt_block(label: &str, fence: &str) -> String {
        // Checked out with Windows line endings, on Windows.
        let prompt = AGENT_PROMPT.replace("\r\n", "\n");
        let after = &prompt[prompt.find(label).unwrap()..];
        let start = after.find(&format!("```{fence}\n")).unwrap() + fence.len() + 4;
        let end = start + after[start..].find("\n```").unwrap();
        format!("{}\n", &after[start..end])
    }

    #[test]
    fn the_agent_prompts_example_theme_loads() {
        let dir = temp_dir("prompt");
        let theme_dir = dir.join("night-harbour");
        fs::create_dir_all(&theme_dir).unwrap();
        fs::write(
            theme_dir.join(MANIFEST),
            prompt_block("`theme.toml`:", "toml"),
        )
        .unwrap();
        let scan = scan(&dir);
        assert!(scan.problems.is_empty(), "{:?}", scan.problems);
        let theme = &scan.themes[0];
        assert_eq!(theme.name, "Night Harbour");
        assert!(matches!(theme.visuals.background, Background::Water(_)));
        // The example has no character: that slot is for the user's own.
        assert!(theme.visuals.character.is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Agents are told not to make pictures up, and shown none to copy.
    #[test]
    fn the_agent_prompt_asks_for_no_made_up_pictures() {
        assert!(AGENT_PROMPT.contains("Don't invent, draw or generate pictures"));
        assert!(!AGENT_PROMPT.contains("```svg"));
        assert!(!AGENT_PROMPT.contains("<svg"));
    }

    #[test]
    fn the_agent_prompt_covers_every_setting() {
        let keys = TOP_KEYS
            .iter()
            .chain(&BACKGROUND_KEYS)
            .chain(&CHARACTER_KEYS)
            .chain(&PANEL_KEYS)
            .chain(&SOUND_KEYS)
            .chain(&INTERACTION_KEYS)
            .chain(&SEED_COLORS)
            .chain(&["radius"]);
        for key in keys {
            let described = AGENT_PROMPT.contains(&format!("`{key}`"))
                || AGENT_PROMPT.contains(&format!("[{key}]"));
            assert!(described, "{key} isn't described");
        }
        for limit in [
            "20 MB", "5 MB", "10 MB", "8192", "3840", "2048", "0.85", "0.15",
        ] {
            assert!(AGENT_PROMPT.contains(limit), "{limit}");
        }
        assert_eq!(MAX_IMAGE_SIDE, 8192);
        assert_eq!(MAX_IMAGE_BYTES, 20 * 1024 * 1024);
        assert_eq!(MAX_SVG_BYTES, 5 * 1024 * 1024);
        assert_eq!(MAX_SOUND_BYTES, 10 * 1024 * 1024);
    }

    /// The agent skill on this computer, if there is one, is the prompt with
    /// a header: they mustn't drift apart. (Nothing to check where the skill
    /// isn't installed, as on the build machines.)
    #[test]
    fn the_installed_agent_skill_matches_the_prompt() {
        let skill = std::env::var_os("FEATHER_THEME_SKILL")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::home_dir().map(|home| home.join(".agents/skills/feather-theme/SKILL.md"))
            });
        let Some(text) = skill.and_then(|path| fs::read_to_string(path).ok()) else {
            return;
        };
        let text = text.replace("\r\n", "\n");
        let body = text
            .strip_prefix("---\n")
            .and_then(|rest| rest.split_once("\n---\n"))
            .map(|(header, body)| {
                assert!(header.contains("name: feather-theme"), "{header}");
                assert!(header.contains("description:"), "{header}");
                body.trim_start_matches('\n')
            })
            .expect("SKILL.md starts with a --- header");
        assert!(
            body == AGENT_PROMPT.replace("\r\n", "\n"),
            "SKILL.md's body differs from docs/theme-agent-prompt.md"
        );
    }
}
