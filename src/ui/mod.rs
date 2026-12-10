//! Everything drawn on screen. `root` lays out the window; the submodules fill
//! in the title bar, the sidebar and the content area.

mod content;
pub(crate) mod interactions;
mod search;
mod settings;
mod sidebar;
mod terminal;
pub mod titlebar;
mod widgets;

use eframe::egui::{
    self, Align, Align2, Area, CentralPanel, Color32, CornerRadius, Frame, Id, Layout, Margin,
    Modal, Order, Panel, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2,
};

use crate::app::{App, Cmd, GitRepo, Toast, ToastKind};
use crate::git::ChangeKind;
use crate::settings::{Settings, TerminalDock};
use crate::theme::{self, icon};
use crate::update::{self, Updater};
use crate::worker::Action;
use widgets::{ButtonKind, button, elided, paint_galley, paint_icon, paint_row_bg, popup_frame};

/// How narrow the terminal docked on the right may make the content beside it.
const MIN_CONTENT_WIDTH: f32 = 200.0;
/// The narrowest the terminal docked on the right gets before the sidebar
/// has to give way: room for its buttons and a tab.
const MIN_RIGHT_DOCK_WIDTH: f32 = 200.0;
const SIDEBAR_WIDTHS: std::ops::RangeInclusive<f32> = 208.0..=440.0;

/// The widths the sidebar may take out of `total`. With the terminal docked on
/// the right it stops where the content and the terminal would get too narrow.
fn sidebar_widths(total: f32, right_dock: bool) -> std::ops::RangeInclusive<f32> {
    let (least, most) = (*SIDEBAR_WIDTHS.start(), *SIDEBAR_WIDTHS.end());
    if !right_dock {
        return SIDEBAR_WIDTHS;
    }
    let room = total - MIN_CONTENT_WIDTH - MIN_RIGHT_DOCK_WIDTH;
    least..=room.clamp(least, most)
}

/// The starting width and the allowed widths of the terminal docked on the
/// right, given the width it shares with the content. The content keeps
/// [`MIN_CONTENT_WIDTH`] where it can; when even that is too much the two
/// share what there is, so neither disappears.
fn right_dock_size(available: f32) -> (f32, std::ops::RangeInclusive<f32>) {
    let content = MIN_CONTENT_WIDTH.min(available / 2.0);
    let most = (available - content).clamp(0.0, 1000.0);
    (440.0_f32.min(most), 260.0_f32.min(most)..=most)
}

pub fn root(app: &mut App, ui: &mut Ui, cmds: &mut Vec<Cmd>) {
    let ctx = ui.ctx().clone();
    let esc_popup =
        egui::Popup::is_any_open(&ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    // A theme's background, under everything else.
    app.backdrop.paint(&ctx, ui.painter(), ctx.content_rect());
    titlebar::show(
        ui,
        app.repo.as_ref(),
        app.settings.sidebar_open,
        &app.settings.recent,
        &app.updater,
        &mut app.sound,
        cmds,
    );

    match &mut app.repo {
        None => welcome(ui, &app.settings, cmds),
        Some(repo) => {
            let dock = repo
                .terminals
                .startup_dock
                .unwrap_or(app.settings.terminal_dock);
            let sidebar_open = app.settings.sidebar_open;
            if sidebar_open {
                let right_dock = repo.terminals.open && dock == TerminalDock::Right;
                Panel::left("sidebar")
                    .resizable(true)
                    .default_size(264.0)
                    .size_range(sidebar_widths(ui.available_width(), right_dock))
                    .frame(Frame::new().fill(theme::shell_fill()))
                    .show_separator_line(false)
                    .show(ui, |ui| sidebar::show(ui, repo, &app.settings, cmds));
            }

            // The terminal goes under the content, or beside it on the right.
            // Each position remembers its own size.
            if repo.terminals.open {
                let panel = match dock {
                    TerminalDock::Bottom => Panel::bottom("terminal_panel")
                        .default_size(260.0)
                        .size_range(110.0..=640.0),
                    TerminalDock::Right => {
                        let (default, range) = right_dock_size(ui.available_width());
                        Panel::right("terminal_panel_right")
                            .default_size(default)
                            .size_range(range)
                    }
                };
                panel
                    .resizable(true)
                    .frame(Frame::new().fill(theme::gap_fill()).inner_margin(Margin {
                        left: if sidebar_open || dock == TerminalDock::Right {
                            0
                        } else {
                            8
                        },
                        right: 8,
                        top: 0,
                        bottom: 8,
                    }))
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        Frame::new()
                            .fill(theme::panel_fill())
                            .stroke(Stroke::new(1.0, theme::border()))
                            .corner_radius(CornerRadius::same(theme::panel_radius()))
                            .show(ui, |ui| {
                                ui.set_min_size(ui.available_size());
                                ui.shrink_clip_rect(ui.max_rect().shrink(1.0));
                                terminal::show(ui, repo, dock, cmds);
                            });
                    });
            } else {
                repo.terminals.focused = false;
            }

            // The content sits in a bordered, rounded panel inset from the shell.
            CentralPanel::default()
                .frame(Frame::new().fill(theme::gap_fill()).inner_margin(Margin {
                    left: if sidebar_open { 0 } else { 8 },
                    right: 8,
                    top: 0,
                    bottom: 8,
                }))
                .show(ui, |ui| {
                    Frame::new()
                        .fill(theme::panel_fill())
                        .stroke(Stroke::new(1.0, theme::border()))
                        .corner_radius(CornerRadius::same(theme::panel_radius()))
                        .show(ui, |ui| {
                            ui.set_min_size(ui.available_size());
                            // Keep content from painting over the rounded corners.
                            ui.shrink_clip_rect(ui.max_rect().shrink(1.0));
                            content::show(ui, repo, &app.settings, &mut app.markdown, cmds);
                        });
                });

            if let Some(git) = repo.git_mut() {
                discard_modal(&ctx, git, cmds);
                discard_all_modal(&ctx, git, cmds);
                drop_stash_modal(&ctx, git, cmds);
            }
            search::quick_open(&ctx, repo, cmds);
        }
    }

    if app.settings_open {
        settings::show(
            &ctx,
            &mut app.settings,
            &mut app.settings_open,
            &settings::Themes {
                library: &app.themes,
                registry: &app.registry,
                picture_errors: &app.backdrop.errors,
            },
            &app.updater,
            cmds,
        );
    }
    theme_import_modal(&ctx, app);
    leave_modal(&ctx, app, cmds);
    update_prompt(&ctx, &mut app.updater, cmds);
    toast_ui(&ctx, &mut app.toast);
    titlebar::frame(&ctx);
    if esc_popup && !egui::Popup::is_any_open(&ctx) {
        interactions::action(&ctx, crate::sound::Cue::Back);
    }
}

/// A scroll area that only lays out the rows currently on screen.
///
/// `add_row` receives each visible row's index and its full-width rectangle.
/// `content_width` is the minimum scrollable width (ignored unless
/// `horizontal`); `pad` is blank space above the first and below the last row.
#[allow(clippy::too_many_arguments)]
pub(crate) fn virtual_rows(
    ui: &mut Ui,
    id: Id,
    horizontal: bool,
    row_height: f32,
    count: usize,
    content_width: f32,
    pad: f32,
    add_row: impl FnMut(&mut Ui, usize, Rect),
) {
    virtual_rows_from(
        ui,
        id,
        horizontal,
        row_height,
        count,
        content_width,
        pad,
        None,
        add_row,
    );
}

/// [`virtual_rows`], optionally scrolled to a vertical offset first.
#[allow(clippy::too_many_arguments)]
pub(crate) fn virtual_rows_from(
    ui: &mut Ui,
    id: Id,
    horizontal: bool,
    row_height: f32,
    count: usize,
    content_width: f32,
    pad: f32,
    scroll_to: Option<f32>,
    mut add_row: impl FnMut(&mut Ui, usize, Rect),
) {
    let mut area = ScrollArea::new([horizontal, true])
        .id_salt(id)
        .auto_shrink(false);
    if let Some(offset) = scroll_to {
        area = area.vertical_scroll_offset(offset);
    }
    area.show_viewport(ui, |ui, viewport| {
        let width = if horizontal {
            content_width.max(ui.available_width())
        } else {
            ui.available_width()
        };
        let height = pad * 2.0 + row_height * count as f32;
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());

        let first = ((viewport.min.y - pad) / row_height).floor().max(0.0) as usize;
        let last = (((viewport.max.y - pad) / row_height).ceil().max(0.0) as usize).min(count);
        for i in first..last {
            let top = rect.top() + pad + row_height * i as f32;
            let row = Rect::from_min_size(pos2(rect.left(), top), vec2(width, row_height));
            add_row(ui, i, row);
        }
    });
}

/// A folder's name, and the folder it is in, for lists of recent folders.
pub(crate) fn folder_label(path: &std::path::Path) -> (String, String) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let parent = path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    (name, parent)
}

// ── Welcome screen ─────────────────────────────────────────────────────────

/// Text grown by `radius` on every side, by stamping it around `pos`: under
/// the same text in another color it leaves an outline.
fn swollen_text(
    painter: &egui::Painter,
    pos: egui::Pos2,
    galley: &std::sync::Arc<egui::Galley>,
    radius: f32,
    color: Color32,
) {
    const AROUND: [(f32, f32); 9] = [
        (0.0, 0.0),
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (0.7, 0.7),
        (0.7, -0.7),
        (-0.7, 0.7),
        (-0.7, -0.7),
    ];
    for (x, y) in AROUND {
        painter.galley(pos + vec2(x, y) * radius, galley.clone(), color);
    }
}

/// How much of a title-menu label is drawn as outlines, as shares of its
/// width, `seconds` after the pointer reached it: solid, a wipe to outlines
/// from the left, a hold, then solid again from the left, on a loop.
fn title_wipe(seconds: f32) -> (f32, f32) {
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    match seconds % 2.6 {
        t if t < 0.15 => (0.0, 0.0),
        t if t < 0.55 => (0.0, ease((t - 0.15) / 0.4)),
        t if t < 1.15 => (0.0, 1.0),
        t if t < 1.5 => (ease((t - 1.15) / 0.35), 1.0),
        _ => (0.0, 0.0),
    }
}

/// The welcome screen as a title menu: heavy capitals stacked against the
/// right edge, low in the window. The row under the pointer gets a bar that
/// runs off the right edge, and its label cycles between solid and outlined.
fn title_menu(ui: &mut Ui, settings: &Settings, cmds: &mut Vec<Cmd>, bar: Color32) {
    CentralPanel::default()
        .frame(Frame::new().fill(theme::shell_fill()))
        .show(ui, |ui| {
            let area = ui.max_rect();
            let (w, h) = (area.width(), area.height());
            let size = (h * 0.075).min(w * 0.07).clamp(24.0, 68.0);
            let pitch = (size * 0.94).round();
            let right = area.right() - (w * 0.1).round();
            let font = egui::FontId::new(size, theme::title());

            let mut items = vec![("OPEN REPOSITORY".to_owned(), Cmd::PickRepo)];
            for path in settings.recent.iter().take(4) {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_uppercase())
                    .unwrap_or_default();
                items.push((name, Cmd::OpenRepo(path.clone())));
            }
            items.push(("SETTINGS".to_owned(), Cmd::ToggleSettings));
            // The oldest recent folders give way when the window is short.
            let fits = ((h * 0.6 / pitch) as usize).max(2);
            while items.len() > fits {
                items.remove(items.len() - 2);
            }

            // The mark and name sit above the menu, on the same right edge.
            let top = area.top() + (h * 0.1).round();
            let mark = Rect::from_min_size(pos2(right - 44.0, top), vec2(44.0, 44.0));
            egui::Image::new(egui::include_image!("../../assets/brand/icon-48.svg"))
                .paint_at(ui, mark);
            ui.painter().text(
                pos2(right, top + 58.0),
                Align2::RIGHT_TOP,
                "Feather",
                egui::FontId::new(20.0, theme::semibold()),
                theme::text(),
            );
            ui.painter().text(
                pos2(right, top + 88.0),
                Align2::RIGHT_TOP,
                "Open a repository to browse, edit and commit.",
                theme::ui_font(13.0),
                theme::text_secondary(),
            );

            let first = area.bottom() - (h * 0.1).round() - pitch * items.len() as f32;
            let time = ui.input(|i| i.time);
            let mut rows = Vec::new();
            for (i, (label, cmd)) in items.into_iter().enumerate() {
                let mut job = egui::text::LayoutJob::simple_singleline(
                    label,
                    font.clone(),
                    Color32::PLACEHOLDER,
                );
                job.sections[0].format.extra_letter_spacing = -size * 0.045;
                job.wrap = egui::text::TextWrapping {
                    max_width: w * 0.7,
                    max_rows: 1,
                    break_anywhere: true,
                    overflow_character: Some('…'),
                };
                let galley = ui.painter().layout_job(job);
                let y = first + pitch * i as f32;
                let text = Rect::from_min_size(
                    pos2(right - galley.size().x, y + (pitch - galley.size().y) / 2.0).round(),
                    galley.size(),
                );
                let row = Rect::from_min_max(
                    pos2(text.left() - (size * 0.7).round(), y),
                    pos2(area.right(), y + pitch),
                );
                let id = Id::unique(("title_menu", i));
                let response = ui
                    .interact(row, id, Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                interactions::widget(&response);
                if response.clicked() {
                    cmds.push(cmd);
                }
                // When the pointer arrived, so the label's cycle starts there.
                let since = ui.data_mut(|d| {
                    if response.hovered() {
                        Some(*d.get_temp_mut_or_insert_with(id, || time))
                    } else {
                        d.remove::<f64>(id);
                        None
                    }
                });
                let ink = galley.mesh_bounds.translate(text.min.to_vec2());
                let mut bar_rect = widgets::highlight_rect(row, ink.center().y, ink.height());
                bar_rect.min.x = (ink.left() - ink.height() / 3.0).round();
                rows.push((galley, text, bar_rect, since));
            }

            // Draw the lowered bar first so adjacent lettering stays in front.
            let painter = ui.painter();
            for (_, _, bar_rect, since) in &rows {
                if since.is_some() {
                    painter.rect_filled(*bar_rect, 0, bar);
                }
            }
            let outline = (size * 0.022).max(1.0);
            for (galley, text, bar_rect, since) in &rows {
                painter.galley(text.min, galley.clone(), Color32::WHITE);
                let Some(since) = since else {
                    continue;
                };
                ui.ctx().request_repaint();
                let (from, to) = title_wipe((time - since) as f32);
                if to <= from {
                    continue;
                }
                // Inside the bar, so the rows above and below stay whole.
                let (left, width) = (
                    text.left() - outline - 2.0,
                    text.width() + 2.0 * (outline + 2.0),
                );
                let cut = Rect::from_min_max(
                    pos2(left + width * from, bar_rect.top()),
                    pos2(left + width * to, bar_rect.bottom()),
                );
                let painter = painter.with_clip_rect(cut);
                painter.rect_filled(cut, 0, bar);
                swollen_text(&painter, text.min, galley, outline, Color32::WHITE);
                painter.galley(text.min, galley.clone(), bar);
            }
        });
}

fn welcome(ui: &mut Ui, settings: &Settings, cmds: &mut Vec<Cmd>) {
    if let Some(bar) = theme::title_menu() {
        return title_menu(ui, settings, cmds, bar);
    }
    CentralPanel::default()
        .frame(Frame::new().fill(theme::shell_fill()))
        .show(ui, |ui| {
            let width = 360.0_f32.min(ui.available_width() - 48.0);
            let recent: Vec<_> = settings.recent.iter().take(6).collect();
            let height =
                190.0 + recent.len() as f32 * 34.0 + if recent.is_empty() { 0.0 } else { 44.0 };
            let top = ((ui.available_height() - height) / 2.0).max(24.0);
            ui.add_space(top);
            ui.vertical_centered(|ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;

                // The app icon, drawn from its SVG so it is sharp at any scale.
                let (mark, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                egui::Image::new(egui::include_image!("../../assets/brand/icon-48.svg"))
                    .paint_at(ui, mark);

                ui.add_space(18.0);
                ui.label(
                    egui::RichText::new("Feather")
                        .font(egui::FontId::new(20.0, theme::semibold()))
                        .color(theme::text()),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Open a repository to browse, edit and commit.")
                        .color(theme::text_secondary()),
                );
                ui.add_space(22.0);
                let open = if theme::row_highlight().is_some() {
                    widgets::menu_item(ui, Some(icon::FOLDER), "Open repository", None, false)
                } else {
                    button(ui, ButtonKind::Primary, "Open repository", None, true)
                };
                if open.clicked() {
                    cmds.push(Cmd::PickRepo);
                }
                ui.add_space(8.0);
                let shortcut = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::O,
                ));
                ui.label(
                    egui::RichText::new(shortcut)
                        .size(11.5)
                        .color(theme::text_muted()),
                );

                if !recent.is_empty() {
                    ui.add_space(28.0);
                    let (label, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
                    ui.painter().text(
                        pos2(label.left() + 10.0, label.center().y),
                        Align2::LEFT_CENTER,
                        "Recent",
                        theme::medium_font(11.5),
                        theme::text_muted(),
                    );
                    for path in recent {
                        let (rect, response) =
                            ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        interactions::widget(&response);
                        paint_row_bg(ui, rect.shrink2(vec2(0.0, 1.0)), response.hovered(), false);
                        let mid = rect.center().y;
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let name = elided(
                            ui,
                            &name,
                            theme::medium_font(13.0),
                            theme::text(),
                            width * 0.5,
                        );
                        let x = rect.left() + 10.0;
                        let w = paint_galley(ui, x, mid, name);
                        let parent = path
                            .parent()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default();
                        let parent = elided(
                            ui,
                            &parent,
                            theme::ui_font(12.0),
                            theme::text_muted(),
                            rect.right() - 10.0 - (x + w + 10.0),
                        );
                        paint_galley(ui, x + w + 10.0, mid, parent);
                        if response.clicked() {
                            cmds.push(Cmd::OpenRepo(path.clone()));
                        }
                    }
                }
            });
        });
}

// ── Dialogs ────────────────────────────────────────────────────────────────

fn dialog_title(ui: &mut Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .font(egui::FontId::new(15.0, theme::semibold()))
            .color(theme::text()),
    );
    ui.add_space(8.0);
}

fn dialog_body(ui: &mut Ui, text: String) {
    ui.label(egui::RichText::new(text).color(theme::text_secondary()));
    ui.add_space(20.0);
}

fn dialog(ctx: &egui::Context, name: &str, add: impl FnOnce(&mut Ui)) -> bool {
    let dismissed = Modal::new(Id::unique(name))
        .frame(popup_frame().inner_margin(Margin::same(20)))
        .backdrop_color(Color32::from_black_alpha(140))
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        })
        .should_close();
    if dismissed {
        interactions::action(ctx, crate::sound::Cue::Back);
    }
    dismissed
}

fn discard_modal(ctx: &egui::Context, repo: &mut GitRepo, cmds: &mut Vec<Cmd>) {
    let Some(change) = repo.confirm_discard.clone() else {
        return;
    };
    let mut close = false;
    let dismissed = dialog(ctx, "discard_modal", |ui| {
        let untracked = change.kind == ChangeKind::Untracked;
        dialog_title(
            ui,
            if untracked {
                "Delete untracked file?"
            } else {
                "Discard changes?"
            },
        );
        dialog_body(
            ui,
            if untracked {
                format!(
                    "{} isn't tracked by git, so discarding it deletes the file. This can't be undone.",
                    change.path
                )
            } else {
                format!(
                    "Your unstaged edits to {} will be lost. This can't be undone.",
                    change.path
                )
            },
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let label = if untracked { "Delete file" } else { "Discard" };
            if button(ui, ButtonKind::Danger, label, None, true).clicked() {
                cmds.push(Cmd::Act(Action::Discard(change.clone())));
                close = true;
            }
            if button(ui, ButtonKind::Back, "Cancel", None, true).clicked() {
                close = true;
            }
        });
    });
    if close || dismissed {
        repo.confirm_discard = None;
    }
}

fn discard_all_modal(ctx: &egui::Context, repo: &mut GitRepo, cmds: &mut Vec<Cmd>) {
    if !repo.confirm_discard_all {
        return;
    }
    let changes = &repo.status.unstaged;
    let untracked = changes
        .iter()
        .filter(|c| c.kind == ChangeKind::Untracked)
        .count();
    let edited = changes.len() - untracked;
    let files = |n: usize| if n == 1 { "file" } else { "files" };
    let mut parts = Vec::new();
    if edited > 0 {
        parts.push(format!("Edits to {edited} {} will be lost", files(edited)));
    }
    if untracked > 0 {
        parts.push(format!(
            "{untracked} untracked {} will be deleted",
            files(untracked)
        ));
    }
    let mut close = false;
    let dismissed = dialog(ctx, "discard_all_modal", |ui| {
        dialog_title(ui, "Discard all changes?");
        dialog_body(
            ui,
            format!(
                "{}. Staged changes are kept. This can't be undone.",
                parts.join(", and ")
            ),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, ButtonKind::Danger, "Discard all", None, true).clicked() {
                cmds.push(Cmd::Act(Action::DiscardAll));
                close = true;
            }
            if button(ui, ButtonKind::Back, "Cancel", None, true).clicked() {
                close = true;
            }
        });
    });
    if close || dismissed || changes.is_empty() {
        repo.confirm_discard_all = false;
    }
}

fn drop_stash_modal(ctx: &egui::Context, repo: &mut GitRepo, cmds: &mut Vec<Cmd>) {
    let Some(stash) = &repo.confirm_drop_stash else {
        return;
    };
    let mut close = false;
    let dismissed = dialog(ctx, "drop_stash_modal", |ui| {
        dialog_title(ui, "Delete this stash?");
        dialog_body(
            ui,
            format!(
                "\"{}\" will be deleted without being applied. This can't be undone.",
                stash.label
            ),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, ButtonKind::Danger, "Delete", None, true).clicked() {
                cmds.push(Cmd::Act(Action::StashDrop(stash.index)));
                close = true;
            }
            if button(ui, ButtonKind::Back, "Cancel", None, true).clicked() {
                close = true;
            }
        });
    });
    // The list moved under the dialog: what it names may no longer be there.
    let gone = !repo.stashes.contains(stash);
    if close || dismissed || gone {
        repo.confirm_drop_stash = None;
    }
}

/// "Save your changes first?", shown before anything that would drop them.
fn leave_modal(ctx: &egui::Context, app: &App, cmds: &mut Vec<Cmd>) {
    if app.confirm_leave.is_none() {
        return;
    }
    let file = match app.repo.as_ref().map(|r| &r.view) {
        Some(crate::app::View::File(view)) => view.rel.clone(),
        _ => "this file".to_owned(),
    };
    let dismissed = dialog(ctx, "leave_modal", |ui| {
        dialog_title(ui, "Save your changes?");
        dialog_body(
            ui,
            format!(
                "{file} has edits that haven't been saved. They will be lost if you don't save them."
            ),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, ButtonKind::Primary, "Save", None, true).clicked() {
                cmds.push(Cmd::LeaveSaving);
            }
            if button(ui, ButtonKind::Secondary, "Don't save", None, true).clicked() {
                cmds.push(Cmd::LeaveDiscarding);
            }
            if button(ui, ButtonKind::Back, "Cancel", None, true).clicked() {
                cmds.push(Cmd::LeaveCancelled);
            }
        });
    });
    if dismissed {
        cmds.push(Cmd::LeaveCancelled);
    }
}

/// Paste-in dialog for a theme from tweakcn (or any shadcn/ui theme).
fn theme_import_modal(ctx: &egui::Context, app: &mut App) {
    let Some(draft) = &mut app.theme_import else {
        return;
    };
    let mut import = false;
    let mut cancel = false;
    let dismissed = Modal::new(Id::unique("theme_import"))
        .frame(popup_frame().inner_margin(Margin::same(20)))
        .backdrop_color(Color32::from_black_alpha(140))
        .show(ctx, |ui| {
            ui.set_width(460.0_f32.min(ctx.content_rect().width() - 80.0));
            ui.spacing_mut().item_spacing.y = 0.0;
            dialog_title(ui, "Import a theme");
            ui.label(
                egui::RichText::new(
                    "On tweakcn.com, pick or build a theme, press Code and copy the CSS. Paste it \
                     below. Any shadcn/ui theme works the same way.",
                )
                .color(theme::text_secondary()),
            );
            ui.add_space(14.0);
            let field = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
                Frame::new()
                    .fill(theme::bg_input())
                    .stroke(Stroke::new(1.0, theme::border_strong()))
                    .corner_radius(CornerRadius::same(theme::radius()))
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| add(ui));
            };
            field(ui, &mut |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut draft.name)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text("Name, for example Sunset")
                        .desired_width(f32::INFINITY)
                        .frame(Frame::new()),
                );
            });
            ui.add_space(8.0);
            field(ui, &mut |ui| {
                ScrollArea::vertical()
                    .id_salt("theme_css")
                    .max_height(220.0)
                    .min_scrolled_height(220.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut draft.css)
                                .hint_text(":root {\n  --background: oklch(1 0 0);\n  ...\n}")
                                .font(egui::TextStyle::Monospace)
                                .desired_rows(10)
                                .desired_width(f32::INFINITY)
                                .frame(Frame::new()),
                        );
                    });
            });
            if let Some(error) = &draft.error {
                ui.add_space(10.0);
                ui.add(egui::Label::new(egui::RichText::new(error).color(theme::red())).wrap());
            }
            ui.add_space(18.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ready = !draft.css.trim().is_empty();
                if button(ui, ButtonKind::Primary, "Import", None, ready).clicked() {
                    import = true;
                }
                if button(ui, ButtonKind::Back, "Cancel", None, true).clicked() {
                    cancel = true;
                }
            });
        })
        .should_close();

    if import {
        match crate::themes::import_css(&draft.css) {
            Ok(_) => {
                let name = match draft.name.trim() {
                    "" => format!("Imported {}", app.settings.custom_themes.len() + 1),
                    name => name.to_owned(),
                };
                let imported = crate::settings::CustomTheme {
                    name,
                    css: draft.css.clone(),
                };
                // Importing under an existing name replaces that theme.
                app.settings
                    .custom_themes
                    .retain(|t| t.name != imported.name);
                app.settings.theme_name = imported.id();
                app.settings.custom_themes.push(imported);
                app.theme_import = None;
            }
            Err(error) => draft.error = Some(error),
        }
    } else if cancel || dismissed {
        interactions::action(ctx, crate::sound::Cue::Back);
        app.theme_import = None;
    }
}

// ── Floating cards ─────────────────────────────────────────────────────────

/// The update card in the bottom-right corner.
fn update_prompt(ctx: &egui::Context, updater: &mut Updater, cmds: &mut Vec<Cmd>) {
    use update::State;
    if updater.dismissed {
        return;
    }
    let (title, detail): (String, String) = match &updater.state {
        State::Available(release) => (
            format!("Feather {} is available", release.version),
            format!("You have {}.", update::CURRENT_VERSION),
        ),
        State::Installing(release) => (
            format!("Updating to Feather {}…", release.version),
            updater.install_status(),
        ),
        State::Ready(release) => (
            format!("Feather {} is installed", release.version),
            "Restart to start using it.".to_owned(),
        ),
        State::InstallFailed(_, error) => ("The update didn't install".to_owned(), error.clone()),
        _ => return,
    };

    let mut dismiss = false;
    Area::new(Id::unique("update_prompt"))
        .order(Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -20.0))
        .show(ctx, |ui| {
            popup_frame().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(300.0);
                ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                ui.label(
                    egui::RichText::new(title)
                        .font(theme::medium_font(13.5))
                        .color(theme::text()),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(egui::RichText::new(detail).color(theme::text_secondary()))
                        .wrap(),
                );
                if matches!(updater.state, State::Installing(_)) {
                    ui.add_space(12.0);
                    ui.add(egui::Spinner::new().size(16.0).color(theme::text_muted()));
                    return;
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| match &updater.state {
                    State::Available(release) => {
                        if release.installable() {
                            if button(ui, ButtonKind::Primary, "Update", None, true).clicked() {
                                cmds.push(Cmd::InstallUpdate);
                            }
                        } else if button(ui, ButtonKind::Primary, "Download", None, true).clicked()
                        {
                            cmds.push(Cmd::OpenUrl(release.page.clone()));
                        }
                        if button(ui, ButtonKind::Secondary, "Later", None, true).clicked() {
                            dismiss = true;
                        }
                    }
                    State::Ready(_) => {
                        if button(ui, ButtonKind::Primary, "Restart now", None, true).clicked() {
                            cmds.push(Cmd::RestartToUpdate);
                        }
                        if button(ui, ButtonKind::Secondary, "Later", None, true).clicked() {
                            dismiss = true;
                        }
                    }
                    State::InstallFailed(release, _) => {
                        if button(ui, ButtonKind::Primary, "Try again", None, true).clicked() {
                            cmds.push(Cmd::InstallUpdate);
                        }
                        if button(ui, ButtonKind::Secondary, "Download", None, true).clicked() {
                            cmds.push(Cmd::OpenUrl(release.page.clone()));
                        }
                        if button(ui, ButtonKind::Secondary, "Close", None, true).clicked() {
                            dismiss = true;
                        }
                    }
                    _ => {}
                });
            });
        });
    if dismiss {
        updater.dismissed = true;
    }
}

fn toast_ui(ctx: &egui::Context, toast: &mut Option<Toast>) {
    let Some(current) = toast else { return };
    let mut dismiss = false;
    Area::new(Id::unique("toast"))
        .order(Order::Tooltip)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -24.0))
        .show(ctx, |ui| {
            let response = popup_frame()
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_max_width(420.0);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (slot, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                        let (glyph, color) = match current.kind {
                            ToastKind::Error => (icon::WARNING, theme::red()),
                            ToastKind::Info => (icon::INFO, theme::text_secondary()),
                        };
                        paint_icon(ui, slot.center(), glyph, 16.0, color);
                        // Git errors can run long; show the start of them.
                        let text: String = current.text.chars().take(600).collect();
                        ui.add(
                            egui::Label::new(egui::RichText::new(text).color(theme::text())).wrap(),
                        );
                    });
                })
                .response;
            if response.interact(Sense::click()).clicked() {
                dismiss = true;
            }
        });
    if dismiss {
        *toast = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_dock_leaves_room_for_the_content() {
        // A roomy window: the usual sizes, sidebar included.
        assert_eq!(right_dock_size(1400.0), (440.0, 260.0..=1000.0));
        assert_eq!(sidebar_widths(1400.0, true), SIDEBAR_WIDTHS);
        let (default, range) = right_dock_size(600.0);
        assert_eq!((default, range), (400.0, 260.0..=400.0));
        // Docked at the bottom, the sidebar is as free as ever.
        assert_eq!(sidebar_widths(640.0, false), SIDEBAR_WIDTHS);

        // The smallest window, 640 wide, with the sidebar as wide as it will
        // go: the content and the terminal both keep their minimum.
        let sidebar = sidebar_widths(640.0, true);
        assert_eq!(sidebar, 208.0..=240.0);
        for width in [*sidebar.start(), *sidebar.end()] {
            let available = 640.0 - width;
            let (default, range) = right_dock_size(available);
            assert!(*range.start() >= MIN_RIGHT_DOCK_WIDTH, "{width}: {range:?}");
            assert!(default >= MIN_RIGHT_DOCK_WIDTH);
            assert!(available - range.end() >= MIN_CONTENT_WIDTH);
        }

        // Smaller still (a zoomed-in interface): the two share what is left.
        let (default, range) = right_dock_size(220.0);
        assert_eq!((default, range), (110.0, 110.0..=110.0));
        assert_eq!(right_dock_size(0.0), (0.0, 0.0..=0.0));
    }
}
