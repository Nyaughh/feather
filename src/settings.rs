//! Everything the user can change, saved between runs.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThemeChoice {
    /// Follow the operating system's light/dark setting.
    #[default]
    System,
    Dark,
    Light,
}

/// The accent colour. The variants are saved by name, so existing ones keep
/// their names even where the label shown changed (Blue is "Deep blue", Green
/// is "Teal").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Accent {
    /// Whatever accent the chosen theme comes with. For Feather's own theme
    /// that is the brand's golden-hour blush.
    #[default]
    Theme,
    Blush,
    Mono,
    Blue,
    Green,
    Violet,
    Indigo,
    Orange,
    Pink,
}

impl Accent {
    pub const ALL: [Self; 9] = [
        Self::Theme,
        Self::Blush,
        Self::Mono,
        Self::Blue,
        Self::Green,
        Self::Violet,
        Self::Indigo,
        Self::Orange,
        Self::Pink,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Theme => "The theme's own",
            Self::Blush => "Golden-hour blush",
            Self::Mono => "Monochrome",
            Self::Blue => "Deep blue",
            Self::Green => "Teal",
            Self::Violet => "Soft violet",
            Self::Indigo => "Indigo",
            Self::Orange => "Orange",
            Self::Pink => "Pink",
        }
    }
}

/// Where the terminal panel sits in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TerminalDock {
    /// Under the content, across its full width.
    #[default]
    Bottom,
    /// Beside the content, down its full height.
    Right,
}

/// How a theme's sound plays, if theme sounds are on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SoundPlay {
    /// As the theme says in its `[sound]` section.
    #[default]
    Theme,
    /// Through once when Feather starts or the theme is chosen.
    Once,
    /// Over and over.
    Loop,
}

/// A theme the user imported, kept as the CSS it came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomTheme {
    pub name: String,
    pub css: String,
}

impl CustomTheme {
    /// How settings refer to this theme, distinct from any built-in one.
    pub fn id(&self) -> String {
        format!("custom:{}", self.name)
    }
}

pub const FONT_SIZES: std::ops::RangeInclusive<f32> = 10.0..=20.0;
pub const ZOOM_LEVELS: [f32; 6] = [0.8, 0.9, 1.0, 1.1, 1.25, 1.5];
pub const TAB_SIZES: [u8; 3] = [2, 4, 8];
/// Theme sound volume moves in steps of this much.
pub const VOLUME_STEP: f32 = 0.1;
/// How many recently opened folders are remembered.
pub const MAX_RECENT: usize = 8;
/// How many levels of subfolders can be looked in for repositories.
pub const REPO_DEPTHS: [u8; 4] = [1, 2, 3, 4];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Most recently opened first.
    pub recent: Vec<PathBuf>,
    pub sidebar_open: bool,

    /// Light, dark, or follow the system.
    pub theme: ThemeChoice,
    /// Which theme: a built-in one's id, or a custom theme's.
    pub theme_name: String,
    pub custom_themes: Vec<CustomTheme>,
    pub accent: Accent,
    /// Makes the panels nearly clear, to show off a theme's background.
    /// They never get clearer than keeps text readable.
    pub showcase: bool,
    /// Play the sound a theme comes with. Off unless the user turns it on.
    pub theme_sounds: bool,
    pub sound_effects: bool,
    /// Selected private music blobs, keyed by the stable theme ID.
    pub private_music: std::collections::BTreeMap<String, String>,
    /// From 0 to 1; multiplies the theme's own volume.
    pub sound_volume: f32,
    /// Once, loop, or as the theme says.
    pub sound_play: SoundPlay,
    /// Scale of the whole interface.
    pub zoom: f32,

    /// Size of code text, in points.
    pub font_size: f32,
    pub line_wrap: bool,
    pub line_numbers: bool,
    pub tab_size: u8,
    /// Insert spaces when Tab is pressed, rather than a tab character.
    pub insert_spaces: bool,
    /// Save edits automatically a moment after typing stops.
    pub auto_save: bool,

    /// The program new terminals run. Empty means the system's usual shell.
    pub shell: String,
    /// Where the terminal panel sits.
    pub terminal_dock: TerminalDock,
    // Separate profile keys let concurrent windows merge each change independently.
    pub startup_terminal_enabled: bool,
    pub startup_terminal_command: String,
    /// None uses the open project.
    pub startup_terminal_folder: Option<PathBuf>,
    pub startup_terminal_dock: TerminalDock,

    /// Fetch from the remote every few minutes, so new branches and commits
    /// show up without asking.
    pub auto_fetch: bool,

    /// Show who last changed the line the cursor is on.
    pub blame: bool,
    /// Find git repositories in the open folder's subfolders, as well as
    /// the folder's own.
    pub nested_repos: bool,
    /// How many levels of subfolders to look in for them.
    pub repo_depth: u8,
    /// The commit list in the Git tab is expanded.
    pub history_open: bool,

    /// Look for a new version on launch and every few hours.
    pub auto_update: bool,

    /// How many one-time changes to saved settings have been made. See
    /// [`Settings::migrate`].
    pub revision: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            recent: Vec::new(),
            sidebar_open: true,
            theme: ThemeChoice::System,
            theme_name: crate::themes::DEFAULT_THEME.to_owned(),
            custom_themes: Vec::new(),
            accent: Accent::Theme,
            showcase: false,
            theme_sounds: false,
            sound_effects: false,
            private_music: Default::default(),
            sound_volume: 0.5,
            sound_play: SoundPlay::Theme,
            zoom: 1.0,
            font_size: 12.5,
            line_wrap: false,
            line_numbers: true,
            tab_size: 4,
            insert_spaces: true,
            auto_save: false,
            shell: String::new(),
            terminal_dock: TerminalDock::Bottom,
            startup_terminal_enabled: false,
            startup_terminal_command: String::new(),
            startup_terminal_folder: None,
            startup_terminal_dock: TerminalDock::Right,
            auto_fetch: true,
            blame: true,
            nested_repos: true,
            repo_depth: 2,
            history_open: false,
            auto_update: true,
            revision: 0,
        }
    }
}

impl Settings {
    /// Applies one-time corrections to settings saved by an older version.
    pub fn migrate(&mut self) {
        // 2: version 0.4.0 made a theme it called Clay the default and moved
        // everyone on Feather over to it. That was a mistake: Feather is the
        // default, and the other theme is now called Claude. Put them back.
        if self.revision < 2 && self.theme_name == "clay" {
            self.theme_name = crate::themes::DEFAULT_THEME.to_owned();
        }
        if self.revision < 3 {
            self.sound_effects = self.theme_sounds;
            self.revision = 3;
        }
    }

    /// Brings values loaded from disk back into their valid ranges.
    pub fn sanitize(&mut self) {
        self.font_size = self.font_size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
        if !ZOOM_LEVELS.contains(&self.zoom) {
            self.zoom = 1.0;
        }
        if !TAB_SIZES.contains(&self.tab_size) {
            self.tab_size = 4;
        }
        self.sound_volume = if self.sound_volume.is_finite() {
            // On a step, so the stepper shows whole percentages.
            ((self.sound_volume.clamp(0.0, 1.0) / VOLUME_STEP).round() * VOLUME_STEP).min(1.0)
        } else {
            0.5
        };
        if !REPO_DEPTHS.contains(&self.repo_depth) {
            self.repo_depth = 2;
        }
    }

    /// Where to look for repositories in an open folder.
    pub fn scan(&self) -> crate::repos::Scan {
        crate::repos::Scan {
            nested: self.nested_repos,
            depth: self.repo_depth,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings saved by 0.6.3, before themes could be files: everything
    /// still reads, and the new switch starts off.
    #[test]
    fn settings_saved_before_theme_files_still_load() {
        let saved = r#"{
            "recent": ["/code/feather"],
            "sidebar_open": true,
            "theme": "Dark",
            "theme_name": "custom:Sunset",
            "custom_themes": [{"name": "Sunset", "css": ":root { --background: #fff; --foreground: #111; }"}],
            "accent": "Violet",
            "zoom": 1.1,
            "font_size": 14.0,
            "terminal_dock": "Right",
            "revision": 2
        }"#;
        let settings: Settings = serde_json::from_str(saved).unwrap();
        assert_eq!(settings.theme_name, "custom:Sunset");
        assert_eq!(settings.custom_themes[0].name, "Sunset");
        assert_eq!(settings.accent, Accent::Violet);
        assert_eq!(settings.theme, ThemeChoice::Dark);
        assert!(!settings.showcase);
        // Nobody gets sound they didn't ask for.
        assert!(!settings.theme_sounds);
        assert_eq!(settings.sound_play, SoundPlay::Theme);
        // Repositories in subfolders are found, two levels down.
        assert!(settings.nested_repos);
        assert_eq!(settings.repo_depth, 2);
        // And a theme from a file is remembered like any other.
        let mut settings = settings;
        settings.theme_name = "file:night-harbour".to_owned();
        settings.showcase = true;
        let again: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(again, settings);
    }

    #[test]
    fn sound_settings_round_trip_and_stay_in_range() {
        let mut settings = Settings {
            theme_sounds: true,
            sound_volume: 0.7,
            sound_play: SoundPlay::Loop,
            ..Settings::default()
        };
        let again: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(again, settings);
        for (saved, expected) in [(3.0, 1.0), (-1.0, 0.0), (0.33, 0.3), (f32::NAN, 0.5)] {
            settings.sound_volume = saved;
            settings.sanitize();
            assert!((settings.sound_volume - expected).abs() < 1e-6, "{saved}");
        }
    }
}
