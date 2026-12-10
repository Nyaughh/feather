//! The settings panel: appearance, editor behaviour and updates.

use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, Id, Layout, Margin, Modal, Rect, ScrollArea,
    Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::widgets::{ButtonKind, button, icon_button, popup_frame, segmented};
use crate::app::Cmd;
use crate::settings::{
    Accent, FONT_SIZES, REPO_DEPTHS, Settings, SoundPlay, TAB_SIZES, ThemeChoice, VOLUME_STEP,
    ZOOM_LEVELS,
};
use crate::theme::{self, icon};
use crate::theme_files::{Background, Library, Severity};
use crate::themes;
use crate::update::{self, Updater};

/// The themes from files, and what is wrong with any of them.
pub struct Themes<'a> {
    pub library: &'a Library,
    pub registry: &'a crate::theme_registry::Registry,
    /// Pictures of the theme in use that couldn't be shown.
    pub picture_errors: &'a [String],
}

const WIDTH: f32 = 540.0;
const CONTROL_COLUMN: f32 = 190.0;

pub fn show(
    ctx: &egui::Context,
    settings: &mut Settings,
    open: &mut bool,
    themes: &Themes<'_>,
    updater: &Updater,
    cmds: &mut Vec<Cmd>,
) {
    let mut close = false;
    let modal = Modal::new(Id::unique("settings"))
        .frame(popup_frame().inner_margin(Margin::ZERO))
        .backdrop_color(Color32::from_black_alpha(120))
        .show(ctx, |ui| {
            ui.set_width(WIDTH.min(ctx.content_rect().width() - 48.0));
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);

            // Header.
            let (header, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
            ui.painter().text(
                pos2(header.left() + 24.0, header.center().y),
                egui::Align2::LEFT_CENTER,
                "Settings",
                egui::FontId::new(15.0, theme::semibold()),
                theme::text(),
            );
            let slot = Rect::from_center_size(
                pos2(header.right() - 26.0, header.center().y),
                vec2(28.0, 28.0),
            );
            if icon_button(ui, slot, Id::unique("close_settings"), icon::CLOSE, "Close").clicked() {
                close = true;
            }
            ui.painter().hline(
                header.x_range(),
                header.bottom(),
                Stroke::new(1.0, theme::border()),
            );

            let max_height = (ctx.content_rect().height() - 160.0).max(200.0);
            ScrollArea::vertical()
                .max_height(max_height)
                .min_scrolled_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin {
                            left: 24,
                            right: 24,
                            top: 6,
                            bottom: 20,
                        })
                        .show(ui, |ui| body(ui, settings, themes, updater, cmds));
                });
        });
    if close || modal.should_close() {
        super::interactions::action(ctx, crate::sound::Cue::Back);
        *open = false;
    }
}

fn body(
    ui: &mut Ui,
    settings: &mut Settings,
    themes: &Themes<'_>,
    updater: &Updater,
    cmds: &mut Vec<Cmd>,
) {
    section(ui, "Appearance");
    theme_grid(ui, settings, themes.library, cmds);
    theme_problems(ui, themes);
    row(
        ui,
        "Mode",
        "Each theme has a light and a dark side. System follows your computer.",
        |ui| {
            let choices = [ThemeChoice::System, ThemeChoice::Dark, ThemeChoice::Light];
            let selected = choices
                .iter()
                .position(|c| *c == settings.theme)
                .unwrap_or(0);
            if let Some(i) = segmented(
                ui,
                Id::unique("theme_choice"),
                &["System", "Dark", "Light"],
                selected,
            ) {
                settings.theme = choices[i];
            }
        },
    );
    accent_row(ui, &mut settings.accent);
    let backdrop = themes
        .library
        .find(&settings.theme_name)
        .is_some_and(|t| t.visuals.is_visible());
    row(
        ui,
        "Showcase",
        if backdrop {
            "Make the panels nearly clear to show off the theme's background. Text still \
             reads: it gets a soft strip under it where the background is too bright."
        } else {
            "Makes the panels nearly clear over a theme's background. This theme has none: \
             try Persona."
        },
        |ui| toggle(ui, "showcase", &mut settings.showcase),
    );
    sound_rows(ui, settings, cmds);
    row(
        ui,
        "Interface size",
        "Scales everything in the window.",
        |ui| {
            let i = ZOOM_LEVELS
                .iter()
                .position(|z| *z == settings.zoom)
                .unwrap_or(2);
            let label = format!("{:.0}%", settings.zoom * 100.0);
            if let Some(step) = stepper(ui, "zoom", &label, i > 0, i + 1 < ZOOM_LEVELS.len()) {
                settings.zoom = ZOOM_LEVELS[(i as i32 + step) as usize];
            }
        },
    );

    registry_section(ui, themes, cmds);

    section(ui, "Editor");
    row(
        ui,
        "Font size",
        "Size of code in the editor and in diffs.",
        |ui| {
            let (min, max) = (*FONT_SIZES.start(), *FONT_SIZES.end());
            let label = format!("{}", settings.font_size);
            let size = settings.font_size;
            if let Some(step) = stepper(ui, "font_size", &label, size > min, size < max) {
                settings.font_size = (size + step as f32 * 0.5).clamp(min, max);
            }
        },
    );
    row(
        ui,
        "Wrap long lines",
        "Fold lines at the window edge instead of scrolling sideways.",
        |ui| {
            toggle(ui, "line_wrap", &mut settings.line_wrap);
        },
    );
    row(ui, "Line numbers", "Show them beside the code.", |ui| {
        toggle(ui, "line_numbers", &mut settings.line_numbers);
    });
    row(
        ui,
        "Indent with spaces",
        "What the Tab key inserts. Off inserts a tab character.",
        |ui| {
            toggle(ui, "insert_spaces", &mut settings.insert_spaces);
        },
    );
    row(ui, "Indent width", "Spaces inserted per Tab.", |ui| {
        let selected = TAB_SIZES
            .iter()
            .position(|t| *t == settings.tab_size)
            .unwrap_or(1);
        if let Some(i) = segmented(ui, Id::unique("tab_size"), &["2", "4", "8"], selected) {
            settings.tab_size = TAB_SIZES[i];
        }
    });
    row(
        ui,
        "Auto save",
        "Save edits a moment after you stop typing.",
        |ui| {
            toggle(ui, "auto_save", &mut settings.auto_save);
        },
    );

    section(ui, "Terminal");
    row(
        ui,
        "Shell",
        "The program new terminals run, and its arguments. Put an argument with spaces in \
         double quotes. Leave empty for the usual one.",
        |ui| {
            egui::Frame::new()
                .fill(theme::bg_input())
                .stroke(Stroke::new(1.0, theme::border_strong()))
                .corner_radius(CornerRadius::same(theme::radius()))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut settings.shell)
                            .align(egui::Align2::LEFT_CENTER)
                            .hint_text(if cfg!(windows) {
                                "powershell.exe"
                            } else {
                                "Your login shell"
                            })
                            .desired_width(150.0)
                            .frame(egui::Frame::new()),
                    );
                });
        },
    );

    row(
        ui,
        "Run a terminal when Feather starts",
        "Open one interactive terminal on launch.",
        |ui| {
            toggle(
                ui,
                "startup_terminal_enabled",
                &mut settings.startup_terminal_enabled,
            );
        },
    );
    if settings.startup_terminal_enabled {
        row(
            ui,
            "Startup command",
            "Program and arguments. Use double quotes around spaces.",
            |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut settings.startup_terminal_command)
                        .hint_text("claude")
                        .desired_width(170.0),
                );
            },
        );
        let folder = settings
            .startup_terminal_folder
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "Opened project".to_owned());
        row(ui, "Working folder", &folder, |ui| {
            if button(ui, ButtonKind::Secondary, "Choose...", None, true).clicked() {
                cmds.push(Cmd::PickStartupFolder);
            }
            if settings.startup_terminal_folder.is_some()
                && button(ui, ButtonKind::Secondary, "Use project", None, true).clicked()
            {
                settings.startup_terminal_folder = None;
            }
        });
        row(
            ui,
            "Startup panel position",
            "Where the startup terminal opens.",
            |ui| {
                use crate::settings::TerminalDock::{Bottom, Right};
                if let Some(i) = segmented(
                    ui,
                    Id::unique("startup_dock"),
                    &["Right", "Bottom"],
                    usize::from(settings.startup_terminal_dock == Bottom),
                ) {
                    settings.startup_terminal_dock = [Right, Bottom][i];
                }
            },
        );
    }

    section(ui, "Git");
    row(
        ui,
        "Fetch automatically",
        "Check the remote every few minutes for new branches and commits.",
        |ui| toggle(ui, "auto_fetch", &mut settings.auto_fetch),
    );
    row(
        ui,
        "Show blame",
        "Beside the line the cursor is on: who last changed it, when, and why.",
        |ui| toggle(ui, "blame", &mut settings.blame),
    );
    row(
        ui,
        "Repositories in subfolders",
        "Find git repositories inside the open folder too, and show each in the Git tab.",
        |ui| toggle(ui, "nested_repos", &mut settings.nested_repos),
    );
    if settings.nested_repos {
        row(
            ui,
            "Folders deep",
            "How many levels of subfolders to look in for them.",
            |ui| {
                let selected = REPO_DEPTHS
                    .iter()
                    .position(|d| *d == settings.repo_depth)
                    .unwrap_or(1);
                let labels = ["1", "2", "3", "4"];
                if let Some(i) = segmented(ui, Id::unique("repo_depth"), &labels, selected) {
                    settings.repo_depth = REPO_DEPTHS[i];
                }
            },
        );
    }

    command_line(ui, cmds);

    section(ui, "Updates");
    row(
        ui,
        "Check automatically",
        "Look for a new version when Feather starts.",
        |ui| {
            toggle(ui, "auto_update", &mut settings.auto_update);
        },
    );
    let (status, action): (String, Option<(&str, Cmd)>) = match &updater.state {
        update::State::Checking => ("Checking for updates…".to_owned(), None),
        update::State::Available(release) if release.installable() => (
            format!("Version {} is available.", release.version),
            Some(("Update", Cmd::InstallUpdate)),
        ),
        update::State::Available(release) => (
            format!("Version {} is available.", release.version),
            Some(("Download", Cmd::OpenUrl(release.page.clone()))),
        ),
        update::State::Installing(release) => (
            format!(
                "Installing version {}. {}",
                release.version,
                updater.install_status()
            ),
            None,
        ),
        update::State::Ready(release) => (
            format!(
                "Version {} is installed. Restart to use it.",
                release.version
            ),
            Some(("Restart", Cmd::RestartToUpdate)),
        ),
        update::State::InstallFailed(_, error) => {
            (error.clone(), Some(("Try again", Cmd::InstallUpdate)))
        }
        update::State::CheckFailed(error) => {
            (error.clone(), Some(("Check again", Cmd::CheckForUpdates)))
        }
        update::State::UpToDate => (
            "You have the latest version.".to_owned(),
            Some(("Check again", Cmd::CheckForUpdates)),
        ),
        update::State::Idle => (
            String::new(),
            Some(("Check for updates", Cmd::CheckForUpdates)),
        ),
    };
    let title = format!("Feather {}", update::CURRENT_VERSION);
    row(ui, &title, &status, |ui| {
        if let Some((label, cmd)) = action {
            let kind = match cmd {
                Cmd::InstallUpdate | Cmd::RestartToUpdate => ButtonKind::Primary,
                _ => ButtonKind::Secondary,
            };
            if button(ui, kind, label, None, true).clicked() {
                cmds.push(cmd);
            }
        } else {
            ui.add(egui::Spinner::new().size(16.0).color(theme::text_muted()));
        }
    });
}

/// The `feather` terminal command, and putting it on the PATH.
fn command_line(ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    use crate::shell_command::{self, Status};
    section(ui, "Command line");
    let link = shell_command::link_path().map(|p| p.display().to_string());
    let (description, action) = match shell_command::status() {
        Status::Installer => (
            "Type feather . or feather main.rs in a terminal to open it here. The \
             installer puts the command on your PATH."
                .to_owned(),
            None,
        ),
        Status::Installed => (
            format!(
                "Installed as {}. Type feather . or feather main.rs in a terminal to open it here.",
                link.unwrap_or_default()
            ),
            Some(("Remove", Cmd::RemoveCommand)),
        ),
        Status::Missing | Status::Stale(_) => (
            format!(
                "Open files and folders from a terminal with feather . or feather main.rs. \
                 Installing links {} to Feather.",
                link.unwrap_or_default()
            ),
            Some(("Install", Cmd::InstallCommand)),
        ),
        Status::Taken(path) => (
            format!("{} belongs to another program.", path.display()),
            None,
        ),
    };
    row(ui, "The feather command", &description, |ui| {
        if let Some((label, cmd)) = action
            && button(ui, ButtonKind::Secondary, label, None, true).clicked()
        {
            cmds.push(cmd);
        }
    });
}

fn registry_section(ui: &mut Ui, themes: &Themes<'_>, cmds: &mut Vec<Cmd>) {
    use crate::theme_registry::{PUBLISH, Request};
    section(ui, "Themes");
    let registry = themes.registry;
    let can_install = !registry.busy() && themes.library.dir.is_some();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        for (label, enabled, cmd) in [
            (
                "Browse registry",
                !registry.busy(),
                Cmd::ThemeRegistry(Request::Browse(0)),
            ),
            ("Import .feathertheme", can_install, Cmd::PickThemeBundle),
            ("Publish a theme", true, Cmd::OpenUrl(PUBLISH.into())),
        ] {
            if button(ui, ButtonKind::Secondary, label, None, enabled).clicked() {
                cmds.push(cmd);
            }
        }
    });
    if !registry.message.is_empty() {
        ui.add_space(6.0);
        ui.label(&registry.message);
    }
    if registry.page() > 0 || registry.next_cursor.is_some() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let ready = !registry.busy();
            if button(
                ui,
                ButtonKind::Secondary,
                "Previous page",
                None,
                ready && registry.page() > 0,
            )
            .clicked()
            {
                cmds.push(Cmd::ThemeRegistry(Request::Browse(registry.page() - 1)));
            }
            ui.label(format!("Page {}", registry.page() + 1));
            if button(
                ui,
                ButtonKind::Secondary,
                "Next page",
                None,
                ready && registry.next_cursor.is_some(),
            )
            .clicked()
            {
                cmds.push(Cmd::ThemeRegistry(Request::Browse(registry.page() + 1)));
            }
        });
    }
    if !registry.entries.is_empty() {
        ScrollArea::vertical()
            .id_salt(("theme_registry", registry.page()))
            .max_height(260.0)
            .show(ui, |ui| {
                for entry in &registry.entries {
                    row(
                        ui,
                        &entry.name,
                        &format!("{} · Version {}", entry.slug, entry.version),
                        |ui| {
                            if button(ui, ButtonKind::Secondary, "Install", None, can_install)
                                .clicked()
                            {
                                cmds.push(Cmd::ThemeRegistry(Request::Download(
                                    entry.slug.clone(),
                                )));
                            }
                        },
                    );
                }
            });
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(18.0);
    ui.label(
        egui::RichText::new(title)
            .font(theme::medium_font(11.5))
            .color(theme::text_muted()),
    );
    ui.add_space(4.0);
}

/// One setting: its name and a line of explanation on the left, the control
/// on the right.
fn row(ui: &mut Ui, title: &str, description: &str, control: impl FnOnce(&mut Ui)) {
    let width = ui.available_width();
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(width - CONTROL_COLUMN);
            ui.label(
                egui::RichText::new(title)
                    .font(theme::ui_font(13.0))
                    .color(theme::text()),
            );
            if !description.is_empty() {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(description)
                            .size(12.0)
                            .color(theme::text_muted()),
                    )
                    .wrap(),
                );
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    ui.add_space(10.0);
    let line = ui.available_rect_before_wrap();
    ui.painter().hline(
        line.x_range(),
        line.top(),
        Stroke::new(1.0, theme::border()),
    );
}

/// An on/off switch.
fn toggle(ui: &mut Ui, name: &str, on: &mut bool) {
    let (rect, response) = ui.allocate_exact_size(vec2(34.0, 20.0), Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    super::interactions::widget(&response);
    if response.clicked() {
        *on = !*on;
    }
    let hovered = response.hovered();
    let t = ui
        .ctx()
        .animate_bool_with_time(Id::unique(("toggle", name)), *on, 0.1);
    let track = if *on {
        theme::accent()
    } else {
        theme::overlay(if hovered { 44 } else { 30 })
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), track);
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, t);
    // On a pale accent (the blush, monochrome) a white knob would vanish.
    let knob = if *on {
        theme::on_accent()
    } else {
        Color32::WHITE
    };
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 7.0, knob);
}

/// `− value +`. Returns -1 or 1 when a button is pressed.
fn stepper(
    ui: &mut Ui,
    name: &str,
    value: &str,
    can_decrease: bool,
    can_increase: bool,
) -> Option<i32> {
    let (rect, _) = ui.allocate_exact_size(vec2(112.0, 28.0), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(theme::radius()),
        theme::overlay(8),
        Stroke::new(1.0, theme::border_strong()),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        value,
        theme::medium_font(12.5),
        theme::text(),
    );
    let mut step = None;
    for (glyph, x, enabled, delta, tip) in [
        (icon::MINUS, rect.left() + 15.0, can_decrease, -1, "Smaller"),
        (icon::PLUS, rect.right() - 15.0, can_increase, 1, "Larger"),
    ] {
        let slot = Rect::from_center_size(pos2(x, rect.center().y), vec2(24.0, 22.0));
        if enabled {
            if icon_button(ui, slot, Id::unique((name, delta)), glyph, tip).clicked() {
                step = Some(delta);
            }
        } else {
            super::widgets::paint_icon(ui, slot.center(), glyph, 14.0, theme::text_faint());
        }
    }
    step
}

/// Theme sounds: off unless turned on, and then how loud and how they play.
fn sound_rows(ui: &mut Ui, settings: &mut Settings, cmds: &mut Vec<Cmd>) {
    row(
        ui,
        "Sound effects",
        "Play this theme's interaction sounds.",
        |ui| toggle(ui, "sound_effects", &mut settings.sound_effects),
    );
    row(
        ui,
        "Theme music",
        "Play this theme's background track.",
        |ui| toggle(ui, "theme_music", &mut settings.theme_sounds),
    );
    row(
        ui,
        "Music file",
        "Your copy stays private to Feather.",
        |ui| {
            if button(ui, ButtonKind::Secondary, "Use my own music…", None, true).clicked() {
                cmds.push(Cmd::PickMusic);
            }
        },
    );
    if settings.private_music.contains_key(&settings.theme_name) {
        row(
            ui,
            "Selected track",
            "Using your own music for this theme.",
            |ui| {
                if button(ui, ButtonKind::Secondary, "Use theme track", None, true).clicked() {
                    settings.private_music.remove(&settings.theme_name);
                }
            },
        );
    }
    if !settings.theme_sounds && !settings.sound_effects {
        return;
    }
    row(
        ui,
        "Sound volume",
        "How loud, on top of the theme's own volume.",
        |ui| {
            let steps = (settings.sound_volume / VOLUME_STEP).round() as i32;
            let label = format!("{}%", steps * 10);
            if let Some(step) = stepper(ui, "sound_volume", &label, steps > 0, steps < 10) {
                settings.sound_volume = ((steps + step) as f32 * VOLUME_STEP).clamp(0.0, 1.0);
            }
        },
    );
    if !settings.theme_sounds {
        return;
    }
    row(
        ui,
        "Play sound",
        "Theme does as the theme says. Once plays it through when Feather starts or you \
         pick the theme; Loop repeats it.",
        |ui| {
            let choices = [SoundPlay::Theme, SoundPlay::Once, SoundPlay::Loop];
            let selected = choices
                .iter()
                .position(|c| *c == settings.sound_play)
                .unwrap_or(0);
            if let Some(i) = segmented(
                ui,
                Id::unique("sound_play"),
                &["Theme", "Once", "Loop"],
                selected,
            ) {
                settings.sound_play = choices[i];
            }
        },
    );
}

/// Like [`row`], but with the swatches on their own line under the text: there
/// are too many to fit beside it.
fn accent_row(ui: &mut Ui, accent: &mut Accent) {
    ui.add_space(10.0);
    ui.label(
        egui::RichText::new("Accent colour")
            .font(theme::ui_font(13.0))
            .color(theme::text()),
    );
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(
                "Used for buttons and selections. The first keeps the theme's own, which \
                 for Feather is the golden-hour blush of its icon.",
            )
            .size(12.0)
            .color(theme::text_muted()),
        )
        .wrap(),
    );
    ui.add_space(10.0);
    ui.horizontal(|ui| accent_picker(ui, accent));
    ui.add_space(10.0);
    let line = ui.available_rect_before_wrap();
    ui.painter().hline(
        line.x_range(),
        line.top(),
        Stroke::new(1.0, theme::border()),
    );
}

fn accent_picker(ui: &mut Ui, accent: &mut Accent) {
    ui.spacing_mut().item_spacing.x = 6.0;
    let dark = theme::is_dark();
    for choice in Accent::ALL {
        let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
        let response = response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(choice.name());
        match theme::accent_swatch(choice, dark) {
            Some(color) => {
                ui.painter().circle_filled(rect.center(), 8.0, color);
            }
            // "The theme's own": an outlined dot rather than a fixed color.
            None => {
                ui.painter().circle_stroke(
                    rect.center(),
                    7.25,
                    Stroke::new(1.5, theme::text_secondary()),
                );
            }
        }
        if *accent == choice {
            ui.painter()
                .circle_stroke(rect.center(), 10.5, Stroke::new(1.5, theme::text()));
        } else if response.hovered() {
            ui.painter()
                .circle_stroke(rect.center(), 10.5, Stroke::new(1.0, theme::text_muted()));
        }
        if response.clicked() {
            *accent = choice;
        }
    }
    ui.add_space(6.0);
    ui.label(
        egui::RichText::new(accent.name())
            .size(12.0)
            .color(theme::text_secondary()),
    );
}

/// The themes, two to a row, each drawn in its own colors.
fn theme_grid(ui: &mut Ui, settings: &mut Settings, library: &Library, cmds: &mut Vec<Cmd>) {
    const HEIGHT: f32 = 44.0;
    const GAP: f32 = 8.0;
    let dark = theme::is_dark();

    let mut cards: Vec<Card> = themes::presets()
        .iter()
        .map(|p| Card {
            id: p.id.to_owned(),
            name: p.name.to_owned(),
            palette: if dark { p.dark } else { p.light },
            removable: false,
            backdrop: None,
            about: None,
        })
        .collect();
    for file in &library.themes {
        let mut about = file.description.clone();
        if let Some(dir) = &file.dir {
            if !about.is_empty() {
                about.push_str("\n\n");
            }
            about.push_str(&format!("From {}", dir.display()));
        }
        let palette = file.palette(dark);
        cards.push(Card {
            id: file.id.clone(),
            name: file.name.clone(),
            palette,
            removable: false,
            backdrop: match &file.visuals.background {
                Background::Water(water) => Some(water.top),
                Background::Image { .. } => Some(palette.text_muted),
                Background::None => file.visuals.character.as_ref().map(|_| palette.text_muted),
            },
            about: Some(about).filter(|a| !a.is_empty()),
        });
    }
    for custom in &settings.custom_themes {
        if let Some(palette) = themes::import_css(&custom.css)
            .ok()
            .and_then(|t| t.pick(dark))
        {
            cards.push(Card {
                id: custom.id(),
                name: custom.name.clone(),
                palette,
                removable: true,
                backdrop: None,
                about: None,
            });
        }
    }

    ui.add_space(8.0);
    let width = (ui.available_width() - GAP) / 2.0;
    let mut remove = None;
    for pair in cards.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for card in pair {
                let Card {
                    id,
                    name,
                    palette,
                    removable: custom,
                    backdrop,
                    about,
                } = card;
                let (rect, response) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::click());
                let mut response = response.on_hover_cursor(CursorIcon::PointingHand);
                if let Some(about) = about {
                    response = response.on_hover_text(about);
                }
                let selected = settings.theme_name == *id;
                let outline = if selected {
                    Stroke::new(2.0, theme::accent())
                } else if response.hovered() {
                    Stroke::new(1.0, theme::text_muted())
                } else {
                    Stroke::new(1.0, theme::border_strong())
                };
                let painter = ui.painter();
                painter.rect(
                    rect,
                    CornerRadius::same(theme::panel_radius()),
                    palette.bg_panel,
                    outline,
                    StrokeKind::Inside,
                );
                let name_rect = painter.text(
                    pos2(rect.left() + 14.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    name,
                    theme::medium_font(13.0),
                    palette.text,
                );
                // Themes with a background get a small picture mark.
                if let Some(color) = backdrop {
                    super::widgets::paint_icon(
                        ui,
                        pos2(name_rect.right() + 12.0, rect.center().y),
                        icon::FILE_IMAGE,
                        12.0,
                        *color,
                    );
                }
                let mut x = rect.right() - if *custom { 40.0 } else { 16.0 };
                for color in [palette.red, palette.green, palette.blue, palette.accent] {
                    painter.circle_filled(pos2(x, rect.center().y), 5.0, color);
                    x -= 14.0;
                }
                if response.clicked() {
                    settings.theme_name.clone_from(id);
                }
                if *custom {
                    let slot = Rect::from_center_size(
                        pos2(rect.right() - 16.0, rect.center().y),
                        vec2(22.0, 22.0),
                    );
                    let close = ui
                        .interact(slot, Id::unique(("remove_theme", id)), Sense::click())
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text("Remove this theme");
                    let color = if close.hovered() {
                        palette.text
                    } else {
                        palette.text_muted
                    };
                    super::widgets::paint_icon(ui, slot.center(), icon::CLOSE, 12.0, color);
                    if close.clicked() {
                        remove = Some(id.clone());
                    }
                }
            }
        });
        ui.add_space(GAP);
    }
    if let Some(id) = remove {
        settings.custom_themes.retain(|t| t.id() != id);
        if settings.theme_name == id {
            settings.theme_name = themes::DEFAULT_THEME.to_owned();
        }
    }
    // Three buttons of one width under the grid, lining up with its edges:
    // side by side when they fit, otherwise one above another.
    let folder = library.dir.as_ref().map_or_else(
        || "There is nowhere to keep theme files on this system".to_owned(),
        |dir| {
            format!(
                "A folder per theme, with a theme.toml and its pictures. Feather picks up \
                 changes as they're saved.\n\n{}",
                dir.display()
            )
        },
    );
    let buttons = [
        (
            "Import a theme",
            "Paste a theme from tweakcn.com or any shadcn/ui theme".to_owned(),
            true,
            Cmd::ImportTheme,
        ),
        (
            "Open themes folder",
            folder,
            library.dir.is_some(),
            Cmd::OpenThemesFolder,
        ),
        (
            "Copy for agents",
            "Copies instructions that let any AI agent (Claude, ChatGPT, Codex...) make a \
             theme for you: paste them into its chat and describe the theme you want."
                .to_owned(),
            true,
            Cmd::CopyThemePrompt,
        ),
    ];
    let widest = buttons
        .iter()
        .map(|(label, ..)| {
            ui.painter()
                .layout_no_wrap(
                    (*label).to_owned(),
                    theme::medium_font(13.0),
                    Color32::PLACEHOLDER,
                )
                .size()
                .x
        })
        .fold(0.0, f32::max)
        + 24.0;
    let (across, width) = button_row(ui.available_width(), widest, buttons.len(), GAP);
    let show = |ui: &mut Ui| {
        for (label, hint, enabled, cmd) in buttons {
            if button(ui, ButtonKind::Secondary, label, Some(width), enabled)
                .on_hover_text(hint)
                .clicked()
            {
                cmds.push(cmd);
            }
        }
    };
    if across {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            show(ui);
        });
    } else {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = GAP;
            show(ui);
        });
    }
    ui.add_space(6.0);
}

/// How `count` buttons of one width fill `available` (the grid's width)
/// with `gap` between them: side by side if each can be at least `widest`
/// (`true`), otherwise one above another, each the full width (`false`).
/// Returns that, and the buttons' width.
fn button_row(available: f32, widest: f32, count: usize, gap: f32) -> (bool, f32) {
    let count = count.max(1) as f32;
    let across = (available - gap * (count - 1.0)) / count;
    if across >= widest {
        (true, across)
    } else {
        (false, available.max(0.0))
    }
}

/// A theme in the grid.
struct Card {
    id: String,
    name: String,
    palette: theme::Palette,
    /// An imported theme, which can be removed here. Theme files are removed
    /// by deleting their folder.
    removable: bool,
    /// The color of the mark for a theme with a background.
    backdrop: Option<Color32>,
    /// Shown on hover.
    about: Option<String>,
}

/// What is wrong with the theme files, by folder, so whoever is making one
/// can see why it doesn't look as expected.
fn theme_problems(ui: &mut Ui, themes: &Themes<'_>) {
    let problems = &themes.library.problems;
    if problems.is_empty() && themes.picture_errors.is_empty() {
        return;
    }
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(theme::overlay(6))
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(CornerRadius::same(theme::radius()))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(
                egui::RichText::new("Theme files")
                    .font(theme::medium_font(12.5))
                    .color(theme::text()),
            );
            let line = |ui: &mut Ui, color: Color32, label: &str, text: &str| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        egui::RichText::new(label)
                            .font(theme::medium_font(12.0))
                            .color(color),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(text)
                                .size(12.0)
                                .color(theme::text_secondary()),
                        )
                        .wrap(),
                    );
                });
            };
            // A runaway folder could list hundreds; the first few say enough.
            for problem in problems.iter().take(30) {
                let (color, what) = match problem.severity {
                    Severity::NotLoaded => (theme::red(), "not loaded"),
                    // A picture or a sound it names.
                    Severity::Broken => (theme::red(), "file"),
                    Severity::Warning => (theme::yellow(), "check"),
                };
                line(
                    ui,
                    color,
                    &format!("{} ({what})", problem.folder),
                    &problem.message,
                );
            }
            if problems.len() > 30 {
                line(
                    ui,
                    theme::text_muted(),
                    "…",
                    &format!("and {} more", problems.len() - 30),
                );
            }
            for error in themes.picture_errors {
                line(ui, theme::red(), "picture", error);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::button_row;

    /// Settings > Appearance as the real app draws it, without a window,
    /// with theme sounds off and on, saved as PNGs to look at. Ignored by
    /// default; it only runs with `FEATHER_DATA_DIR` set to a scratch folder,
    /// so it never reads or writes the real settings:
    /// `FEATHER_DATA_DIR=... FEATHER_SNAPSHOT_DIR=... cargo test
    /// settings_with_theme_sounds -- --ignored`.
    #[test]
    #[ignore]
    fn settings_with_theme_sounds_render() {
        use eframe::App as _;
        use eframe::egui::{Color32, Rect, pos2};
        assert!(
            std::env::var_os(crate::paths::DATA_DIR_VAR).is_some(),
            "set FEATHER_DATA_DIR to a scratch folder"
        );
        let ctx = eframe::egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = crate::app::App::new(
            &cc,
            crate::app::Startup {
                target: None,
                new_window: true,
                error: None,
                owns_window_state: false,
                user_launch: false,
            },
        );
        // No network from a test.
        app.settings.auto_update = false;
        app.settings_open = true;
        let mut frame = eframe::Frame::_new_kittest();
        let mut renderer = crate::offscreen::Renderer::default();
        let (w, h) = (760usize, 1000usize);
        for (on, name) in [(false, "off"), (true, "on")] {
            app.settings.theme_sounds = on;
            let mut shot = None;
            // A few frames: text is laid out, then the dialog settles.
            for _ in 0..4 {
                shot = Some(renderer.frame(&ctx, w, h, Color32::BLACK, |ui| {
                    app.ui(ui, &mut frame);
                }));
            }
            let shot = shot.unwrap();
            shot.snapshot(&format!("theme-sounds-settings-{name}"));
            // Something was drawn where the dialog is.
            let middle = shot.average(Rect::from_min_max(pos2(200.0, 200.0), pos2(560.0, 800.0)));
            assert_ne!(middle, Color32::BLACK);
        }
    }

    /// Settings > Git as the real app draws it, with repositories in
    /// subfolders on (and its depth row) and off. Ignored like the one
    /// above, and for the same reason: `FEATHER_DATA_DIR=...
    /// FEATHER_SNAPSHOT_DIR=... cargo test settings_git_rows -- --ignored`.
    #[test]
    #[ignore]
    fn settings_git_rows_render() {
        use eframe::App as _;
        use eframe::egui::{Color32, Event, MouseWheelUnit, pos2, vec2};
        assert!(
            std::env::var_os(crate::paths::DATA_DIR_VAR).is_some(),
            "set FEATHER_DATA_DIR to a scratch folder"
        );
        let ctx = eframe::egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut app = crate::app::App::new(
            &cc,
            crate::app::Startup {
                target: None,
                new_window: true,
                error: None,
                owns_window_state: false,
                user_launch: false,
            },
        );
        app.settings.auto_update = false;
        app.settings_open = true;
        let mut frame = eframe::Frame::_new_kittest();
        let mut renderer = crate::offscreen::Renderer::default();
        let (w, h) = (760usize, 1000usize);
        for (on, name) in [(true, "on"), (false, "off")] {
            app.settings.nested_repos = on;
            let mut shot = None;
            for i in 0..12 {
                // Scroll the dialog down to the Git section, inside this
                // context only.
                let events = if (2..8).contains(&i) {
                    vec![
                        Event::PointerMoved(pos2(380.0, 500.0)),
                        Event::MouseWheel {
                            unit: MouseWheelUnit::Point,
                            delta: vec2(0.0, -400.0),
                            phase: eframe::egui::TouchPhase::Move,
                            source: eframe::egui::MouseWheelSource::Wheel,
                            modifiers: eframe::egui::Modifiers::NONE,
                        },
                    ]
                } else {
                    Vec::new()
                };
                shot = Some(
                    renderer.frame_with(&ctx, w, h, Color32::BLACK, events, |ui| {
                        app.ui(ui, &mut frame);
                    }),
                );
            }
            shot.unwrap()
                .snapshot(&format!("multi-repo-settings-git-{name}"));
        }
        assert!(!app.settings.nested_repos);
    }

    #[test]
    fn theme_buttons_share_the_grids_width() {
        // Wide: three equal buttons that, with the gaps, fill the grid.
        let (across, width) = button_row(600.0, 150.0, 3, 8.0);
        assert!(across);
        assert!((width * 3.0 + 16.0 - 600.0).abs() < 1e-3);
        // Too narrow for the widest label: one above another, each the
        // grid's full width, never overflowing or ragged.
        assert_eq!(button_row(400.0, 150.0, 3, 8.0), (false, 400.0));
        // Exactly enough is enough.
        assert!(button_row(466.0, 150.0, 3, 8.0).0);
    }
}
