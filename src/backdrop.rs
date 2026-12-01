//! What is drawn behind the panels when a theme has a background: its
//! picture or the animated water, its character, and a scrim over them.
//!
//! Pictures are decoded off the UI thread, scaled down to a sensible size,
//! and kept as textures only while their theme is in use. The water is
//! drawn a few times a second while the window has focus and can be seen,
//! and not at all otherwise, so an idle Feather stays idle.
//!
//! The panels are as see-through as the theme asks (or clearer, in
//! showcase mode), and the backdrop shows through them at full strength
//! apart from the theme's own scrim. Text stays readable anyway: where what
//! is behind a line of text would be too bright (or too dark) for it, a soft
//! strip of the shell color is laid just under that line (see
//! [`Backdrop::back_text`]), rather than dimming the whole window.

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Painter, Pos2, Rect, TextureHandle, TextureOptions,
    load::SizeHint, pos2, vec2,
};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use crate::safe_fs;
use crate::theme::{self, Palette, Surface};
use crate::theme_files::{
    Background, FileTheme, Fit, ImageFile, ImageKind, MAX_IMAGE_BYTES, MAX_IMAGE_SIDE,
    MAX_SVG_BYTES, Position, Visuals,
};
use crate::themes::{contrast, luminance, mix};
use crate::water;

/// How often the water is redrawn while it moves.
pub const ANIMATION_FPS: f32 = 8.0;
/// The water stops moving this long after the last input (a key, the
/// pointer, a scroll, the window gaining focus), so a window left alone
/// stops redrawing. The next input starts it again.
pub const IDLE_AFTER: f64 = 30.0;
/// How solid the panels are in showcase mode. Text over parts that are too
/// bright gets a strip of its own (see [`Backdrop::back_text`]).
pub const SHOWCASE_OPACITY: f32 = 0.12;
/// How much the water's ripples and bubbles fade behind the panels, as if
/// seen through frosted glass. In showcase mode they're shown sharp.
pub const GLASS_FROST: f32 = 0.4;
/// The largest a background is kept, in pixels on its longer side.
const BACKGROUND_SIDE: u32 = 3840;
/// The largest a character is kept.
const CHARACTER_SIDE: u32 = 2048;
/// Decoding a picture never takes more memory than this.
const DECODE_MEMORY: u64 = 512 * 1024 * 1024;
/// The most cells a picture's [`Extremes`] has on a side.
const EXTREMES_SIDE: usize = 64;
/// The window is judged for readability in this many cells.
const SCRIM_COLUMNS: usize = 48;
const SCRIM_ROWS: usize = 27;
/// The contrast text must have over whatever is behind it, with a little to
/// spare for rounding when it is drawn.
const TEXT_CONTRAST: f32 = 4.6;
const SECONDARY_CONTRAST: f32 = 3.1;

/// A picture ready to be made into a texture.
struct Picture {
    image: ColorImage,
    extremes: Extremes,
}

/// The lightest and darkest colors in each part of a picture, so the parts
/// that would be too bright (or too dark) behind text can be found.
#[derive(Clone, Debug)]
pub struct Extremes {
    columns: usize,
    rows: usize,
    /// Per cell: the lightest and darkest color in it, each with the most
    /// opaque alpha found there (so a cell is never judged fainter than it
    /// can look). Fully see-through cells have alpha 0.
    light: Vec<Color32>,
    dark: Vec<Color32>,
}

impl Extremes {
    pub fn of(image: &ColorImage) -> Self {
        let [w, h] = image.size;
        let columns = w.clamp(1, EXTREMES_SIDE);
        let rows = h.clamp(1, EXTREMES_SIDE);
        let mut light = vec![(f32::MIN, [0u8; 3]); columns * rows];
        let mut dark = vec![(f32::MAX, [0u8; 3]); columns * rows];
        let mut alpha = vec![0u8; columns * rows];
        for y in 0..h {
            for x in 0..w {
                let [r, g, b, a] = image.pixels[y * w + x].to_srgba_unmultiplied();
                if a == 0 {
                    continue;
                }
                let cell = (y * rows / h) * columns + x * columns / w;
                let lum = luminance(Color32::from_rgb(r, g, b));
                if lum > light[cell].0 {
                    light[cell] = (lum, [r, g, b]);
                }
                if lum < dark[cell].0 {
                    dark[cell] = (lum, [r, g, b]);
                }
                alpha[cell] = alpha[cell].max(a);
            }
        }
        let color =
            |(_, [r, g, b]): (f32, [u8; 3]), a: u8| Color32::from_rgba_unmultiplied(r, g, b, a);
        Self {
            columns,
            rows,
            light: light
                .iter()
                .zip(&alpha)
                .map(|(l, a)| color(*l, *a))
                .collect(),
            dark: dark
                .iter()
                .zip(&alpha)
                .map(|(d, a)| color(*d, *a))
                .collect(),
        }
    }

    /// The lightest and darkest colors anywhere in the part of the picture
    /// `uv` covers (0 to 1 across), or `None` if it is all see-through there.
    pub fn within(&self, uv: Rect) -> Option<(Color32, Color32)> {
        let span = |from: f32, to: f32, n: usize| {
            let first = ((from.clamp(0.0, 1.0) * n as f32).floor() as usize).min(n - 1);
            let last = ((to.clamp(0.0, 1.0) * n as f32).ceil() as usize).clamp(first + 1, n);
            first..last
        };
        let mut found: Option<(Color32, Color32, u8)> = None;
        for row in span(uv.top(), uv.bottom(), self.rows) {
            for column in span(uv.left(), uv.right(), self.columns) {
                let cell = row * self.columns + column;
                let (l, d) = (self.light[cell], self.dark[cell]);
                if l.a() == 0 {
                    continue;
                }
                let opaque = |c: Color32| Color32::from_rgb(c.r(), c.g(), c.b());
                found = Some(match found {
                    None => (l, d, l.a()),
                    Some((fl, fd, fa)) => (
                        if luminance(opaque(l)) > luminance(opaque(fl)) {
                            l
                        } else {
                            fl
                        },
                        if luminance(opaque(d)) < luminance(opaque(fd)) {
                            d
                        } else {
                            fd
                        },
                        fa.max(l.a()),
                    ),
                });
            }
        }
        found.map(|(l, d, a)| {
            let with = |c: Color32| Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a);
            (with(l), with(d))
        })
    }
}

/// What a decoding thread sends back.
struct Decoded {
    key: u64,
    background: Option<(PathBuf, Result<Picture, String>)>,
    character: Option<(PathBuf, Result<Picture, String>)>,
}

/// A texture, and the file it came from.
struct Loaded {
    path: PathBuf,
    texture: TextureHandle,
    extremes: Extremes,
}

/// How strong a strip text needs under it, place by place, to read over
/// the backdrop: worked out from the lightest and darkest the background
/// and character can be in each cell of the window.
struct ScrimPlan {
    signature: u64,
    rect: Rect,
    /// Per cell, row by row: how much of the shell color a strip under text
    /// there must lay over what's behind, from 0 (none needed) to 1.
    backing: Vec<f32>,
    /// Roughly what shows through the panels.
    behind: Color32,
}

pub struct Backdrop {
    /// The pictures last asked for (see [`Visuals::image_key`]).
    key: Option<u64>,
    background: Option<Loaded>,
    character: Option<Loaded>,
    /// Pictures of the theme in use that couldn't be decoded.
    pub errors: Vec<String>,
    results: (Sender<Decoded>, Receiver<Decoded>),
    /// What is drawn this frame: the theme's visuals, the color it's
    /// dimmed with (see [`dim_color`]) and how frosted the water is.
    active: Option<(Visuals, Color32, f32)>,
    plan: Option<ScrimPlan>,
    /// How much scrim each color needs, kept between plans (resizing the
    /// window asks again about mostly the same colors), for the palette,
    /// opacity and base scrim in the key.
    needs: (u64, std::collections::HashMap<Color32, f32>),
    /// When the window last had input, in egui's time.
    last_input: Option<f64>,
    /// The moment the water shows: it moves on only while the water is
    /// allowed to move, so a window repainted for something else while in
    /// the background or idle shows the water exactly as it was.
    water_time: f64,
    /// When the backdrop was last painted, in egui's time.
    last_paint: Option<f64>,
}

impl Backdrop {
    pub fn new() -> Self {
        Self {
            key: None,
            background: None,
            character: None,
            errors: Vec::new(),
            results: mpsc::channel(),
            active: None,
            plan: None,
            needs: (0, Default::default()),
            last_input: None,
            water_time: 0.0,
            last_paint: None,
        }
    }

    /// Gets ready to draw `theme`'s visuals this frame: starts loading its
    /// pictures if they aren't yet, picks up any that have loaded, and sets
    /// how see-through the panels are.
    pub fn prepare(&mut self, ctx: &egui::Context, theme: Option<&FileTheme>, showcase: bool) {
        while let Ok(decoded) = self.results.1.try_recv() {
            self.take(ctx, decoded);
        }
        let Some(visuals) = theme.map(|t| &t.visuals).filter(|v| v.is_visible()) else {
            self.active = None;
            self.key = None;
            // Freed as soon as the theme stops using them.
            self.background = None;
            self.character = None;
            self.errors.clear();
            self.plan = None;
            theme::set_surface(Surface::SOLID);
            return;
        };
        let key = visuals.image_key();
        if self.key != Some(key) {
            self.key = Some(key);
            self.errors.clear();
            self.load(ctx, key, visuals);
        }
        let palette = theme::current();
        let (opacity, frost) = if showcase {
            (SHOWCASE_OPACITY, 0.0)
        } else {
            (visuals.panel_opacity, GLASS_FROST)
        };
        self.active = Some((visuals.clone(), dim_color(visuals, &palette), frost));
        let behind = self.plan(ctx.content_rect(), visuals, &palette, opacity, frost);
        theme::set_surface(Surface { opacity, behind });
    }

    fn load(&mut self, ctx: &egui::Context, key: u64, visuals: &Visuals) {
        let background = match &visuals.background {
            Background::Image { file, .. } => Some(file.clone()),
            _ => None,
        };
        let character = visuals.character.as_ref().map(|c| c.file.clone());
        // A texture from another file isn't wanted any more.
        if self.background.as_ref().map(|l| &l.path) != background.as_ref().map(|f| &f.path) {
            self.background = None;
        }
        if self.character.as_ref().map(|l| &l.path) != character.as_ref().map(|f| &f.path) {
            self.character = None;
        }
        if background.is_none() && character.is_none() {
            return;
        }
        let gpu_side = ctx.input(|i| i.max_texture_side) as u32;
        let tx = self.results.0.clone();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("feather-theme-pictures".to_owned())
            .spawn(move || {
                let decode = |file: ImageFile, side: u32| {
                    let side = side.min(gpu_side.max(256));
                    let result = decode(&file, side).map_err(|e| {
                        let name = file
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        format!("\"{name}\" couldn't be shown: {e}")
                    });
                    (file.path, result)
                };
                let decoded = Decoded {
                    key,
                    background: background.map(|f| decode(f, BACKGROUND_SIDE)),
                    character: character.map(|f| decode(f, CHARACTER_SIDE)),
                };
                if tx.send(decoded).is_ok() {
                    ctx.request_repaint();
                }
            });
        if let Err(e) = spawned {
            self.errors
                .push(format!("The theme's pictures couldn't be loaded: {e}"));
        }
    }

    fn take(&mut self, ctx: &egui::Context, decoded: Decoded) {
        if Some(decoded.key) != self.key {
            return;
        }
        let mut upload = |name: &str, result: Option<(PathBuf, Result<Picture, String>)>| {
            let (path, result) = result?;
            match result {
                Ok(picture) => Some(Loaded {
                    texture: ctx.load_texture(name, picture.image, TextureOptions::LINEAR),
                    path,
                    extremes: picture.extremes,
                }),
                Err(e) => {
                    self.errors.push(e);
                    None
                }
            }
        };
        let background = upload("feather-theme-background", decoded.background);
        let character = upload("feather-theme-character", decoded.character);
        self.background = background;
        self.character = character;
        // What is behind the panels changed.
        self.plan = None;
    }

    /// Works out (or reuses) how much to dim the backdrop in each part of
    /// `rect` so text on panels of `opacity` over it reads, and returns
    /// roughly what shows through.
    fn plan(
        &mut self,
        rect: Rect,
        visuals: &Visuals,
        palette: &Palette,
        opacity: f32,
        frost: f32,
    ) -> Color32 {
        let water = match &visuals.background {
            Background::Water(w) => Some([w.top, w.bottom, w.light]),
            _ => None,
        };
        let loaded = |l: &Option<Loaded>| l.as_ref().map(|l| (l.path.clone(), l.texture.size()));
        // Everything the answer depends on; checked every frame, so no more
        // than a hash.
        let signature = egui::util::hash((
            [rect.width().to_bits(), rect.height().to_bits()],
            visuals.image_key(),
            [
                visuals.panel_opacity.to_bits(),
                visuals.scrim.to_bits(),
                opacity.to_bits(),
                frost.to_bits(),
            ],
            water,
            visuals
                .character
                .as_ref()
                .map(|c| (c.position as u8, c.height.to_bits(), c.opacity.to_bits())),
            match &visuals.background {
                Background::Image { fit, .. } => Some(*fit as u8),
                _ => None,
            },
            [
                palette.bg_panel,
                palette.bg_shell,
                palette.text,
                palette.text_secondary,
            ],
            loaded(&self.background),
            loaded(&self.character),
        ));
        if let Some(plan) = &self.plan
            && plan.signature == signature
        {
            return plan.behind;
        }
        let needs_key = egui::util::hash((
            [
                palette.bg_panel,
                palette.bg_shell,
                palette.text,
                palette.text_secondary,
            ],
            [opacity.to_bits(), visuals.scrim.to_bits()],
            dim_color(visuals, palette),
        ));
        if self.needs.0 != needs_key {
            self.needs = (needs_key, Default::default());
        }
        let plan = ScrimPlan::work_out(
            &mut self.needs.1,
            signature,
            rect,
            visuals,
            palette,
            opacity,
            frost,
            self.background.as_ref(),
            self.character.as_ref(),
        );
        let behind = plan.behind;
        self.plan = Some(plan);
        behind
    }

    /// Draws the backdrop over `rect`, under everything else, and asks for
    /// the next frame of the water if it is moving and can be seen.
    pub fn paint(&mut self, ctx: &egui::Context, painter: &Painter, rect: Rect) {
        let (time, awake, input) = ctx.input(|i| {
            let viewport = i.viewport();
            let hidden = viewport.minimized == Some(true) || viewport.occluded == Some(true);
            // Frames the water asks for itself come with no events, so they
            // never count as input.
            (i.time, i.focused && !hidden, !i.raw.events.is_empty())
        });
        if input || self.last_input.is_none() {
            self.last_input = Some(time);
        }
        let last_input = self.last_input.unwrap_or(time);
        let last_paint = self.last_paint.replace(time);
        let Some((visuals, dim, frost)) = &self.active else {
            return;
        };
        match &visuals.background {
            Background::Water(water) => {
                let moving = animating(water.animate, awake, time, last_input);
                // Time passes for the water only while it may move: a
                // repaint for something else leaves it where it was.
                let since = last_paint.map_or(0.0, |last| (time - last).clamp(0.0, 0.25));
                if moving {
                    self.water_time += since;
                }
                let at = if water.animate { self.water_time } else { 0.0 };
                painter.extend(water::shapes(rect, at, water, *frost));
                if moving {
                    ctx.request_repaint_after(Duration::from_secs_f32(1.0 / ANIMATION_FPS));
                }
            }
            Background::Image { file, fit } => {
                if let Some(loaded) = self.background.as_ref().filter(|l| l.path == file.path) {
                    let size = loaded.texture.size_vec2();
                    let (shown, uv) = place_background(rect, size, *fit);
                    painter.image(loaded.texture.id(), shown, uv, Color32::WHITE);
                }
            }
            Background::None => {}
        }
        if let Some(character) = &visuals.character
            && let Some(loaded) = self
                .character
                .as_ref()
                .filter(|l| l.path == character.file.path)
        {
            let shown = place_character(
                rect,
                loaded.texture.size_vec2(),
                character.position,
                character.height,
            );
            painter.image(
                loaded.texture.id(),
                shown,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE.gamma_multiply(character.opacity),
            );
        }
        // The theme's own scrim, evenly. Text gets what more it needs from
        // strips just under it (see `back_text`).
        if visuals.scrim > 0.0 {
            painter.rect_filled(rect, CornerRadius::ZERO, dim.gamma_multiply(visuals.scrim));
        }
    }

    /// Lays a soft strip of the shell color under each line of text on
    /// `layer` (the window's own) where what's behind it is too bright (or
    /// too dark) for it to read, as strong as that place needs. Call once
    /// everything is drawn. Text on something solid (a button, a field, a
    /// dialog) is left alone.
    pub fn back_text(&self, ctx: &egui::Context, layer: egui::LayerId) {
        let Some(plan) = &self.plan else {
            return;
        };
        if self.active.is_none() || plan.backing.iter().all(|a| *a <= 0.0) {
            return;
        }
        let window = ctx.content_rect();
        let strip = theme::current().bg_shell;
        ctx.graphics_mut(|graphics| {
            let Some(list) = graphics.get_mut(layer) else {
                return;
            };
            // Every line of text not on something solid, with the shape it's
            // in and that shape's clip.
            let mut lines: Vec<Line> = Vec::new();
            let mut solid: Vec<Rect> = Vec::new();
            for (index, clipped) in list.all_entries().enumerate() {
                find_lines(
                    &clipped.shape,
                    clipped.clip_rect,
                    index,
                    &mut solid,
                    &mut lines,
                );
            }
            // Pieces of text side by side on one line (the words of a line
            // of code, say) share one even strip.
            lines.sort_by(|a, b| {
                (a.clip.min.y, a.clip.min.x, a.rect.top(), a.rect.left())
                    .partial_cmp(&(b.clip.min.y, b.clip.min.x, b.rect.top(), b.rect.left()))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut spans: Vec<Line> = Vec::new();
            for line in lines {
                match spans.last_mut() {
                    Some(span)
                        if span.clip == line.clip
                            && (span.rect.top() - line.rect.top()).abs() < 2.0
                            && (span.rect.bottom() - line.rect.bottom()).abs() < 2.0
                            && line.rect.left() <= span.rect.right() + 12.0 =>
                    {
                        span.rect = span.rect.union(line.rect);
                        span.shape = span.shape.min(line.shape);
                    }
                    _ => spans.push(line),
                }
            }
            for span in spans {
                let need = plan.backing_over(window, span.rect);
                if need <= 0.0 {
                    continue;
                }
                // A soft edge, then the strip itself: together they lay
                // exactly `need` over the line.
                let edge = need * 0.5;
                let inner = 1.0 - (1.0 - need) / (1.0 - edge);
                let strips = [
                    egui::Shape::rect_filled(
                        span.rect.expand2(vec2(5.0, 2.0)),
                        CornerRadius::same(4),
                        strip.gamma_multiply(edge),
                    ),
                    egui::Shape::rect_filled(
                        span.rect.expand2(vec2(2.0, 0.0)),
                        CornerRadius::same(2),
                        strip.gamma_multiply(inner),
                    ),
                ];
                list.mutate_shape(egui::layers::ShapeIdx(span.shape), |clipped| {
                    let shape = std::mem::replace(&mut clipped.shape, egui::Shape::Noop);
                    let mut shapes = strips.to_vec();
                    shapes.push(shape);
                    clipped.shape = egui::Shape::Vec(shapes);
                });
            }
        });
    }
}

impl ScrimPlan {
    #[allow(clippy::too_many_arguments)]
    fn work_out(
        known: &mut std::collections::HashMap<Color32, f32>,
        signature: u64,
        rect: Rect,
        visuals: &Visuals,
        palette: &Palette,
        opacity: f32,
        frost: f32,
        background: Option<&Loaded>,
        character: Option<&Loaded>,
    ) -> Self {
        let shell = palette.bg_shell;
        let dim = dim_color(visuals, palette);
        let base = visuals.scrim;
        // Many cells share colors (whole rows of water, say).
        let mut need = |color: Color32| -> f32 {
            *known
                .entry(color)
                .or_insert_with(|| backing_needed(color, palette, opacity))
        };
        let placed_background = match (&visuals.background, background) {
            (Background::Image { file, fit }, Some(loaded)) if loaded.path == file.path => {
                let (shown, uv) = place_background(rect, loaded.texture.size_vec2(), *fit);
                Some((loaded, shown, uv))
            }
            _ => None,
        };
        let placed_character = visuals.character.as_ref().and_then(|c| {
            let loaded = character.filter(|l| l.path == c.file.path)?;
            let shown = place_character(rect, loaded.texture.size_vec2(), c.position, c.height);
            Some((loaded, shown, c.opacity))
        });
        let cell_size = vec2(
            rect.width() / SCRIM_COLUMNS as f32,
            rect.height() / SCRIM_ROWS as f32,
        );
        let mut cells = vec![0.0; SCRIM_COLUMNS * SCRIM_ROWS];
        let mut seen = Vec::new();
        for row in 0..SCRIM_ROWS {
            for column in 0..SCRIM_COLUMNS {
                let cell = Rect::from_min_size(
                    rect.min + vec2(column as f32 * cell_size.x, row as f32 * cell_size.y),
                    cell_size,
                );
                // The lightest and darkest the background can be here.
                let mut under: Vec<Color32> = match &visuals.background {
                    Background::Water(water) => {
                        let (light, dark) = water::extremes(rect, cell.y_range(), water, frost);
                        vec![light, dark]
                    }
                    Background::Image { .. } => match placed_background {
                        Some((loaded, shown, uv)) => {
                            let mut colors = Vec::new();
                            let inside = cell.intersect(shown);
                            if inside.is_positive()
                                && let Some((light, dark)) =
                                    loaded.extremes.within(sub_uv(inside, shown, uv))
                            {
                                colors.push(over(light, shell));
                                colors.push(over(dark, shell));
                            }
                            if !shown.contains_rect(cell) || colors.is_empty() {
                                colors.push(shell);
                            }
                            colors
                        }
                        // Not loaded yet: nothing drawn but the shell.
                        None => vec![shell],
                    },
                    Background::None => vec![shell],
                };
                // The character over it, at its own opacity.
                if let Some((loaded, shown, character_opacity)) = placed_character {
                    let inside = cell.intersect(shown);
                    if inside.is_positive()
                        && let Some((light, dark)) = loaded.extremes.within(sub_uv(
                            inside,
                            shown,
                            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                        ))
                    {
                        let faded = |c: Color32| {
                            let alpha = (f32::from(c.a()) * character_opacity).round() as u8;
                            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
                        };
                        let backgrounds = under.clone();
                        for b in backgrounds {
                            under.push(over(faded(light), b));
                            under.push(over(faded(dark), b));
                        }
                    }
                }
                // What shows, once the theme's own scrim is over it.
                let scrimmed: Vec<Color32> = under.into_iter().map(|c| mix(c, dim, base)).collect();
                cells[row * SCRIM_COLUMNS + column] =
                    scrimmed.iter().map(|c| need(*c)).fold(0.0, f32::max);
                seen.extend(scrimmed);
            }
        }
        Self {
            signature,
            rect,
            backing: cells,
            behind: average(&seen),
        }
    }

    /// How strong a strip `part` of the window needs: the most any cell it
    /// touches needs. If the window has changed size since the plan was
    /// made, the most any cell needs.
    fn backing_over(&self, window: Rect, part: Rect) -> f32 {
        if window.size() != self.rect.size() {
            return self.backing.iter().copied().fold(0.0, f32::max);
        }
        let part = part.intersect(window);
        if !part.is_positive() {
            return 0.0;
        }
        let cell = vec2(
            window.width() / SCRIM_COLUMNS as f32,
            window.height() / SCRIM_ROWS as f32,
        );
        let index = |at: f32, from: f32, size: f32, count: usize| {
            (((at - from) / size).floor().max(0.0) as usize).min(count - 1)
        };
        let columns = index(part.left(), window.left(), cell.x, SCRIM_COLUMNS)
            ..=index(part.right(), window.left(), cell.x, SCRIM_COLUMNS);
        let rows = index(part.top(), window.top(), cell.y, SCRIM_ROWS)
            ..=index(part.bottom(), window.top(), cell.y, SCRIM_ROWS);
        let mut most: f32 = 0.0;
        for row in rows {
            for column in columns.clone() {
                most = most.max(self.backing[row * SCRIM_COLUMNS + column]);
            }
        }
        most
    }
}

/// The part of a picture (in `uv`, 0 to 1) that shows in `part` of the
/// rectangle `shown` it is drawn into.
fn sub_uv(part: Rect, shown: Rect, uv: Rect) -> Rect {
    let at = |p: Pos2| {
        pos2(
            uv.left() + (p.x - shown.left()) / shown.width() * uv.width(),
            uv.top() + (p.y - shown.top()) / shown.height() * uv.height(),
        )
    };
    Rect::from_min_max(at(part.min), at(part.max))
}

/// The color laid over the background where text needs it dimmed: the
/// shell's, or for water behind a dark theme the water's own depths, which
/// keep its bright ripples blue rather than turning them grey. Either way,
/// text reads on it at full strength.
pub fn dim_color(visuals: &Visuals, palette: &Palette) -> Color32 {
    if let Background::Water(water) = &visuals.background
        && palette.dark
        && contrast(palette.text, water.bottom) >= TEXT_CONTRAST
        && contrast(palette.text_secondary, water.bottom) >= SECONDARY_CONTRAST
    {
        return water.bottom;
    }
    palette.bg_shell
}

/// How much of the shell color a strip under text must lay over `under`
/// (what's behind a panel of `opacity`) for the text to read: body text at
/// 4.5:1 and secondary text at 3:1, on both the panel and the shell.
pub fn backing_needed(under: Color32, palette: &Palette, opacity: f32) -> f32 {
    let reads = |strip: f32| {
        [palette.bg_panel, palette.bg_shell].iter().all(|surface| {
            let seen = mix(mix(under, *surface, opacity), palette.bg_shell, strip);
            contrast(palette.text, seen) >= TEXT_CONTRAST
                && contrast(palette.text_secondary, seen) >= SECONDARY_CONTRAST
        })
    };
    if reads(0.0) {
        return 0.0;
    }
    if !reads(1.0) {
        return 1.0;
    }
    // The least that reads, to within 1/256, then a step more.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..8 {
        let mid = (low + high) / 2.0;
        if reads(mid) { high = mid } else { low = mid }
    }
    (high + 1.0 / 256.0).min(1.0)
}

/// A line of text that may need a strip under it.
struct Line {
    /// Where it is, within its clip.
    rect: Rect,
    clip: Rect,
    /// The index of the shape it's in, among the layer's shapes.
    shape: usize,
}

/// Finds the lines of text in `shape` (the layer's `index`th), noting
/// solid rectangles in `solid` as it goes so text on them is left out.
fn find_lines(
    shape: &egui::Shape,
    clip: Rect,
    index: usize,
    solid: &mut Vec<Rect>,
    lines: &mut Vec<Line>,
) {
    match shape {
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                find_lines(shape, clip, index, solid, lines);
            }
        }
        egui::Shape::Rect(r) if r.fill.a() == 255 => solid.push(r.rect.intersect(clip)),
        egui::Shape::Text(text) if text.angle == 0.0 => {
            for row in &text.galley.rows {
                if row.row.glyphs.is_empty() {
                    continue;
                }
                let rect = row.rect().translate(text.pos.to_vec2()).intersect(clip);
                if rect.is_positive() && !solid.iter().any(|s| s.contains_rect(rect)) {
                    lines.push(Line {
                        rect,
                        clip,
                        shape: index,
                    });
                }
            }
        }
        _ => {}
    }
}

/// Whether the water should keep moving: it is meant to, the window has
/// focus and can be seen, and someone has used it in the last
/// [`IDLE_AFTER`] seconds.
pub fn animating(animate: bool, awake: bool, now: f64, last_input: f64) -> bool {
    animate && awake && now - last_input < IDLE_AFTER
}

/// `color`, with its alpha, laid over solid `base`.
fn over(color: Color32, base: Color32) -> Color32 {
    let alpha = f32::from(color.a()) / 255.0;
    let opaque = Color32::from_rgb(color.r(), color.g(), color.b());
    mix(base, opaque, alpha)
}

fn average(colors: &[Color32]) -> Color32 {
    let n = colors.len().max(1) as f32;
    let sum = |get: fn(&Color32) -> u8| {
        (colors.iter().map(|c| f32::from(get(c))).sum::<f32>() / n).round() as u8
    };
    Color32::from_rgb(sum(Color32::r), sum(Color32::g), sum(Color32::b))
}

/// Where a background picture goes, and which part of it shows.
pub fn place_background(rect: Rect, size: egui::Vec2, fit: Fit) -> (Rect, Rect) {
    let full = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    if size.x <= 0.0 || size.y <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
        return (rect, full);
    }
    let picture = size.x / size.y;
    let window = rect.width() / rect.height();
    match fit {
        Fit::Cover => {
            // Crop the picture to the window's shape, keeping its middle.
            let uv = if picture > window {
                let w = window / picture;
                Rect::from_min_max(pos2(0.5 - w / 2.0, 0.0), pos2(0.5 + w / 2.0, 1.0))
            } else {
                let h = picture / window;
                Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0))
            };
            (rect, uv)
        }
        Fit::Contain => {
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            (Rect::from_center_size(rect.center(), size * scale), full)
        }
    }
}

/// Where the character goes: standing on the bottom edge, `height` of the
/// window tall, and never wider than half of it.
pub fn place_character(rect: Rect, size: egui::Vec2, position: Position, height: f32) -> Rect {
    if size.x <= 0.0 || size.y <= 0.0 {
        return Rect::NOTHING;
    }
    let mut shown = size * (rect.height() * height / size.y);
    let widest = rect.width() * 0.5;
    if shown.x > widest {
        shown *= widest / shown.x;
    }
    let margin = (rect.width() * 0.02).min(24.0);
    let x = match position {
        Position::Left => rect.left() + margin,
        Position::Center => rect.center().x - shown.x / 2.0,
        Position::Right => rect.right() - margin - shown.x,
    };
    Rect::from_min_size(pos2(x, rect.bottom() - shown.y), shown)
}

/// Reads a picture, no bigger than `side` pixels on its longer side.
fn decode(file: &ImageFile, side: u32) -> Result<Picture, String> {
    let limit = match file.kind {
        ImageKind::Svg => MAX_SVG_BYTES,
        ImageKind::Raster => MAX_IMAGE_BYTES,
    };
    // Opened again the safe way: the file may have changed since the theme
    // was read.
    let (handle, _) =
        safe_fs::open_inside(&file.root, &file.relative).map_err(|e| format!("it {e}"))?;
    let bytes = safe_fs::read_bounded(handle, limit).map_err(|e| match e {
        safe_fs::ReadError::TooBig => format!("it is bigger than {} MB", limit / (1024 * 1024)),
        safe_fs::ReadError::Io(e) => e.to_string(),
    })?;
    let image = match file.kind {
        ImageKind::Svg => rasterize_svg(&bytes, side)?,
        ImageKind::Raster => {
            let mut reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(MAX_IMAGE_SIDE);
            limits.max_image_height = Some(MAX_IMAGE_SIDE);
            limits.max_alloc = Some(DECODE_MEMORY);
            reader.limits(limits);
            let mut picture = reader.decode().map_err(|e| e.to_string())?;
            if picture.width().max(picture.height()) > side {
                picture = picture.resize(side, side, image::imageops::FilterType::Triangle);
            }
            let rgba = picture.to_rgba8();
            ColorImage::from_rgba_unmultiplied(
                [rgba.width() as usize, rgba.height() as usize],
                rgba.as_raw(),
            )
        }
    };
    let extremes = Extremes::of(&image);
    Ok(Picture { image, extremes })
}

/// The most elements an SVG may have (counted roughly, by its `<`s).
const MAX_SVG_ELEMENTS: usize = 200_000;
/// The largest picture an SVG may embed, in pixels on a side.
const MAX_EMBEDDED_SIDE: u32 = 4096;
/// The most pixels all of an SVG's embedded pictures may add up to.
const MAX_EMBEDDED_PIXELS: u64 = 32 * 1024 * 1024;

/// Draws an SVG no bigger than `side` pixels on its longer side, with only
/// what is inside it: links to other files or addresses aren't followed, a
/// compressed (`.svgz`) file isn't unpacked, and embedded pictures must be
/// PNG, JPEG, GIF or WebP within size limits. Anything else is an error
/// that says what was found.
fn rasterize_svg(bytes: &[u8], side: u32) -> Result<ColorImage, String> {
    use resvg::usvg::{ImageHrefResolver, ImageKind as Embedded, Options};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    if bytes.starts_with(&[0x1f, 0x8b]) {
        return Err("it is a compressed SVG (.svgz); save it as a plain SVG".to_owned());
    }
    if bytecount(bytes, b'<') > MAX_SVG_ELEMENTS {
        return Err(format!(
            "it has more than {MAX_SVG_ELEMENTS} elements; simplify it"
        ));
    }
    let problem: Arc<Mutex<Option<String>>> = Arc::default();
    let note = {
        let problem = problem.clone();
        move |message: String| {
            let mut slot = problem
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            slot.get_or_insert(message);
        }
    };
    let pixels = Arc::new(AtomicU64::new(0));
    let image_href_resolver = ImageHrefResolver {
        resolve_data: Box::new({
            let note = note.clone();
            move |_mime, data, _options| {
                let format = image::guess_format(&data).ok();
                let dimensions = image::ImageReader::new(std::io::Cursor::new(&data[..]))
                    .with_guessed_format()
                    .ok()
                    .and_then(|r| r.into_dimensions().ok());
                let kind = match format {
                    Some(image::ImageFormat::Png) => Embedded::PNG(data),
                    Some(image::ImageFormat::Jpeg) => Embedded::JPEG(data),
                    Some(image::ImageFormat::Gif) => Embedded::GIF(data),
                    Some(image::ImageFormat::WebP) => Embedded::WEBP(data),
                    _ => {
                        note(
                            "it embeds a picture that isn't PNG, JPEG, GIF or WebP (an SVG \
                             inside an SVG, say)"
                                .to_owned(),
                        );
                        return None;
                    }
                };
                let Some((w, h)) = dimensions else {
                    note("it embeds a picture that can't be read".to_owned());
                    return None;
                };
                if w.max(h) > MAX_EMBEDDED_SIDE {
                    note(format!(
                        "it embeds a {w} × {h} picture; embedded pictures can be up to \
                         {MAX_EMBEDDED_SIDE} pixels on a side"
                    ));
                    return None;
                }
                let total = pixels.fetch_add(u64::from(w) * u64::from(h), Ordering::Relaxed)
                    + u64::from(w) * u64::from(h);
                if total > MAX_EMBEDDED_PIXELS {
                    note("its embedded pictures are too big all together".to_owned());
                    return None;
                }
                Some(kind)
            }
        }),
        resolve_string: Box::new(move |href, _options| {
            let href: String = href.chars().take(80).collect();
            note(format!(
                "it links to \"{href}\"; an SVG in a theme can only show what is inside it, so \
                 embed pictures or draw them as shapes"
            ));
            None
        }),
    };
    let options = Options {
        image_href_resolver,
        ..Options::default()
    };
    let image = egui_extras::image::load_svg_bytes_with_size(
        bytes,
        SizeHint::Size {
            width: side,
            height: side,
            maintain_aspect_ratio: true,
        },
        &options,
    )?;
    let found = problem
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    match found {
        Some(problem) => Err(problem),
        None => Ok(image),
    }
}

fn bytecount(bytes: &[u8], byte: u8) -> usize {
    bytes.iter().filter(|b| **b == byte).count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_files::Water;
    use crate::themes::{FEATHER_DARK, FEATHER_LIGHT};

    fn rect(w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(w, h))
    }

    #[test]
    fn a_strip_makes_text_read_over_anything() {
        let rect = rect(1600.0, 900.0);
        for palette in [FEATHER_DARK, FEATHER_LIGHT] {
            let mut behind = vec![
                Color32::WHITE,
                Color32::BLACK,
                Color32::from_rgb(0xff, 0x00, 0xaa),
                Color32::from_rgb(0x80, 0x80, 0x80),
            ];
            for band in 0..9 {
                let rows = egui::Rangef::new(band as f32 * 100.0, band as f32 * 100.0 + 100.0);
                let (light, dark) = water::extremes(rect, rows, &Water::DEEP, 0.0);
                behind.extend([light, dark]);
            }
            for opacity in [SHOWCASE_OPACITY, 0.5, 0.85, 1.0] {
                for under in &behind {
                    let strip = backing_needed(*under, &palette, opacity);
                    for surface in [palette.bg_panel, palette.bg_shell] {
                        let seen = mix(mix(*under, surface, opacity), palette.bg_shell, strip);
                        assert!(contrast(palette.text, seen) >= 4.5, "{under:?} {opacity}");
                        assert!(contrast(palette.text_secondary, seen) >= 3.0);
                    }
                }
            }
            // What already reads needs no strip.
            assert_eq!(backing_needed(palette.bg_panel, &palette, 0.5), 0.0);
        }
        // Light text over white under a clear panel: a strong strip.
        assert!(backing_needed(Color32::WHITE, &FEATHER_DARK, SHOWCASE_OPACITY) > 0.6);
    }

    #[test]
    fn extremes_find_the_lightest_and_darkest_parts() {
        // Left half black, right half white, bottom row see-through.
        let mut image = ColorImage::filled([8, 4], Color32::BLACK);
        for y in 0..4 {
            for x in 4..8 {
                image.pixels[y * 8 + x] = Color32::WHITE;
            }
        }
        for x in 0..8 {
            image.pixels[3 * 8 + x] = Color32::TRANSPARENT;
        }
        let extremes = Extremes::of(&image);
        let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        assert_eq!(extremes.within(all), Some((Color32::WHITE, Color32::BLACK)));
        let left = Rect::from_min_max(Pos2::ZERO, pos2(0.4, 0.5));
        assert_eq!(
            extremes.within(left),
            Some((Color32::BLACK, Color32::BLACK))
        );
        let bottom = Rect::from_min_max(pos2(0.0, 0.8), pos2(1.0, 1.0));
        assert_eq!(
            extremes.within(bottom),
            None,
            "nothing but see-through there"
        );
    }

    #[test]
    fn backgrounds_cover_or_fit_the_window() {
        let window = rect(1600.0, 900.0);
        // A square picture covering a wide window: its middle band shows.
        let (shown, uv) = place_background(window, vec2(1000.0, 1000.0), Fit::Cover);
        assert_eq!(shown, window);
        assert!((uv.height() - 0.5625).abs() < 1e-4 && uv.width() == 1.0);
        assert!((uv.center().y - 0.5).abs() < 1e-4);
        // Contained, it's as tall as the window and centred.
        let (shown, uv) = place_background(window, vec2(1000.0, 1000.0), Fit::Contain);
        assert_eq!(
            shown,
            Rect::from_center_size(window.center(), vec2(900.0, 900.0))
        );
        assert_eq!(uv, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
        // A tall picture covering a wide window.
        let (_, uv) = place_background(window, vec2(500.0, 2000.0), Fit::Cover);
        assert!(uv.width() == 1.0 && uv.height() < 0.2);
    }

    #[test]
    fn characters_stand_on_the_bottom_edge() {
        let window = rect(1600.0, 900.0);
        let right = place_character(window, vec2(400.0, 800.0), Position::Right, 0.8);
        assert_eq!(right.bottom(), 900.0);
        assert_eq!(right.height(), 720.0);
        assert_eq!(right.width(), 360.0);
        assert!(right.right() <= 1600.0 && right.right() > 1550.0);
        let left = place_character(window, vec2(400.0, 800.0), Position::Left, 0.8);
        assert!(left.left() >= 0.0 && left.left() < 50.0);
        let center = place_character(window, vec2(400.0, 800.0), Position::Center, 0.8);
        assert_eq!(center.center().x, 800.0);
        // A very wide character is kept to half the window.
        let wide = place_character(window, vec2(4000.0, 1000.0), Position::Right, 1.0);
        assert_eq!(wide.width(), 800.0);
        assert_eq!(wide.bottom(), 900.0);
    }

    #[test]
    fn pictures_are_decoded_small_enough() {
        let dir = std::env::temp_dir().join(format!("feather-backdrop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("big.png");
        image::RgbaImage::from_pixel(3000, 1000, image::Rgba([10, 200, 30, 255]))
            .save(&png)
            .unwrap();
        let svg = dir.join("me.svg");
        std::fs::write(
            &svg,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"20\">\
             <rect width=\"10\" height=\"10\" fill=\"#f00\"/></svg>",
        )
        .unwrap();
        let file = |path: &std::path::Path, kind| ImageFile {
            root: path.parent().unwrap().to_owned(),
            relative: path.file_name().unwrap().into(),
            path: path.to_owned(),
            kind,
            len: 0,
            modified: None,
        };
        let picture = decode(&file(&png, ImageKind::Raster), 1500).unwrap();
        assert_eq!(picture.image.size, [1500, 500]);
        let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let green = Color32::from_rgb(10, 200, 30);
        assert_eq!(picture.extremes.within(all), Some((green, green)));

        let picture = decode(&file(&svg, ImageKind::Svg), 400).unwrap();
        assert_eq!(picture.image.size, [200, 400]);
        // The top is red, the bottom see-through.
        let red = Color32::from_rgb(255, 0, 0);
        assert_eq!(picture.extremes.within(all), Some((red, red)));
        let bottom = Rect::from_min_max(pos2(0.0, 0.6), pos2(1.0, 1.0));
        assert_eq!(picture.extremes.within(bottom), None);

        std::fs::write(&svg, "<svg").unwrap();
        assert!(decode(&file(&svg, ImageKind::Svg), 400).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Draws a small window the way Feather lays one out (a sidebar on the
    /// shell, an inset content panel) over the bundled water theme, without
    /// a window, and checks what shows through.
    #[test]
    fn panels_show_the_water_and_keep_text_readable() {
        use crate::settings::{Settings, ThemeChoice};
        use crate::theme_files::{BUNDLED_ID, Library};
        use eframe::egui::{CentralPanel, Frame, Margin, Panel, RichText, Stroke};

        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        let library = Library::bundled_only();
        let mut renderer = crate::offscreen::Renderer::default();
        let mut backdrop = Backdrop::new();
        let (w, h) = (480usize, 300usize);
        let mut shot = |dark: bool, showcase: bool, backdrop: &mut Backdrop| {
            let settings = Settings {
                theme_name: BUNDLED_ID.to_owned(),
                theme: if dark {
                    ThemeChoice::Dark
                } else {
                    ThemeChoice::Light
                },
                ..Settings::default()
            };
            let mut frame = None;
            // Twice: the first frame only lays text out.
            for _ in 0..2 {
                frame = Some(renderer.frame(&ctx, w, h, Color32::BLACK, |ui| {
                    theme::apply(ui.ctx(), &settings, &library);
                    backdrop.prepare(ui.ctx(), library.find(BUNDLED_ID), showcase);
                    backdrop.paint(ui.ctx(), ui.painter(), ui.ctx().content_rect());
                    Panel::left("sidebar")
                        .exact_size(150.0)
                        .frame(Frame::new().fill(theme::shell_fill()).inner_margin(12))
                        .show_separator_line(false)
                        .show(ui, |ui| {
                            for name in ["src", "app.rs", "theme.rs", "water.rs", "README.md"] {
                                ui.label(RichText::new(name).color(theme::text()));
                            }
                        });
                    CentralPanel::default()
                        .frame(
                            Frame::new()
                                .fill(theme::gap_fill())
                                .inner_margin(Margin::same(8)),
                        )
                        .show(ui, |ui| {
                            Frame::new()
                                .fill(theme::panel_fill())
                                .stroke(Stroke::new(1.0, theme::border()))
                                .corner_radius(CornerRadius::same(theme::panel_radius()))
                                .inner_margin(12)
                                .show(ui, |ui| {
                                    ui.set_min_size(ui.available_size());
                                    for line in ["fn main() {", "    let water = Water::DEEP;", "}"]
                                    {
                                        ui.label(
                                            RichText::new(line).monospace().color(theme::text()),
                                        );
                                    }
                                });
                        });
                    backdrop.back_text(ui.ctx(), ui.layer_id());
                }));
            }
            frame.unwrap()
        };

        for dark in [true, false] {
            let normal = shot(dark, false, &mut backdrop);
            let opacity = theme::surface().opacity;
            let showcase = shot(dark, true, &mut backdrop);
            let clearer = theme::surface().opacity;
            let mode = if dark { "dark" } else { "light" };
            normal.snapshot(&format!("panels-{mode}"));
            showcase.snapshot(&format!("panels-{mode}-showcase"));
            assert!(clearer <= opacity);

            let palette = theme::current();
            // An empty patch of the content panel, halfway down: the water
            // shows through, more so in showcase, and text still reads on it.
            let patch = Rect::from_min_size(pos2(300.0, 160.0), vec2(120.0, 60.0));
            let (seen, seen_showcase) = (normal.average(patch), showcase.average(patch));
            assert_ne!(seen, palette.bg_panel, "{mode}: nothing shows through");
            let distance = |a: Color32, b: Color32| {
                (i32::from(a.r()) - i32::from(b.r())).abs()
                    + (i32::from(a.g()) - i32::from(b.g())).abs()
                    + (i32::from(a.b()) - i32::from(b.b())).abs()
            };
            assert!(
                distance(seen_showcase, palette.bg_panel) >= distance(seen, palette.bg_panel),
                "{mode}: showcase isn't clearer"
            );
            for color in [seen, seen_showcase] {
                assert!(contrast(palette.text, color) >= 4.5, "{mode}: {color:?}");
            }
            // The gap between the sidebar and the panel is the water itself.
            let gap = normal.average(Rect::from_min_size(pos2(152.0, 150.0), vec2(4.0, 20.0)));
            assert!(gap.b() > gap.r() + 60, "{mode}: gap {gap:?}");
            // The bright surface shows at the top where there's no text:
            // it isn't dimmed for the text elsewhere.
            let top = showcase.average(Rect::from_min_size(pos2(420.0, 16.0), vec2(40.0, 16.0)));
            assert!(luminance(top) > 0.3, "{mode}: top {top:?}");
        }
    }

    /// Draws the bundled theme in a window-sized mock of Feather (title bar,
    /// sidebar, editor and terminal), normal and in showcase, and the water
    /// alone, into `$FEATHER_SNAPSHOT_DIR`, to look at. Text must still read.
    #[test]
    #[ignore = "makes pictures to look at; run with FEATHER_SNAPSHOT_DIR set"]
    fn the_bundled_theme_in_a_window() {
        use crate::settings::{Settings, ThemeChoice};
        use crate::theme_files::{BUNDLED_ID, Library};
        use eframe::egui::{
            Button, CentralPanel, CornerRadius, Frame, Margin, Panel, RichText, Stroke,
        };

        let (w, h) = (1280usize, 720usize);
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        let library = Library::bundled_only();
        let theme = library.find(BUNDLED_ID).unwrap();
        let mut renderer = crate::offscreen::Renderer::default();

        let water = renderer.frame(&ctx, w, h, Color32::BLACK, |ui| {
            let rect = ui.ctx().content_rect();
            let Background::Water(water) = theme.visuals.background else {
                panic!("the bundled theme has water");
            };
            ui.painter()
                .extend(crate::water::shapes(rect, 0.0, &water, 0.0));
        });
        water.snapshot("persona-water");

        let settings = Settings {
            theme_name: BUNDLED_ID.to_owned(),
            theme: ThemeChoice::Dark,
            ..Settings::default()
        };
        let code: [&[(&str, u8)]; 9] = [
            &[("use", 1), (" crate::theme_files::Water;", 0)],
            &[],
            &[("/// The sea, as the window shows it.", 5)],
            &[
                ("pub fn ", 1),
                ("depth", 3),
                ("(rows: ", 0),
                ("u32", 4),
                (") -> ", 0),
                ("f32", 4),
                (" {", 0),
            ],
            &[
                ("    let ", 1),
                ("surface", 0),
                (" = ", 0),
                ("0.15", 6),
                (";", 0),
            ],
            &[
                ("    let ", 1),
                ("name", 0),
                (" = ", 0),
                ("\"deep blue\"", 2),
                (";", 0),
            ],
            &[
                ("    rows ", 0),
                ("as ", 1),
                ("f32 ", 4),
                ("* ", 0),
                ("0.72", 6),
                (" + surface", 0),
            ],
            &[("}", 0)],
            &[],
        ];
        let color = |class: u8| {
            use theme::syntax;
            theme::syntax_color(match class {
                1 => syntax::KEYWORD,
                2 => syntax::STRING,
                3 => syntax::FUNCTION,
                4 => syntax::TYPE,
                5 => syntax::COMMENT,
                6 => syntax::NUMBER,
                _ => syntax::TEXT,
            })
        };
        let mut backdrop = Backdrop::new();
        for showcase in [false, true] {
            let mut frame = None;
            // Twice: the first frame only lays text out.
            for _ in 0..2 {
                frame = Some(renderer.frame(&ctx, w, h, Color32::BLACK, |ui| {
                    theme::apply(ui.ctx(), &settings, &library);
                    backdrop.prepare(ui.ctx(), Some(theme), showcase);
                    backdrop.paint(ui.ctx(), ui.painter(), ui.ctx().content_rect());
                    Panel::top("title")
                        .exact_size(36.0)
                        .frame(Frame::new().fill(theme::shell_fill()).inner_margin(8))
                        .show_separator_line(false)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Feather").strong().color(theme::text()));
                                ui.label(RichText::new("persona  ›  main").color(theme::text_secondary()));
                            });
                        });
                    Panel::left("sidebar")
                        .exact_size(240.0)
                        .frame(Frame::new().fill(theme::shell_fill()).inner_margin(12))
                        .show_separator_line(false)
                        .show(ui, |ui| {
                            ui.label(RichText::new("FILES").small().color(theme::text_muted()));
                            for (i, name) in ["src", "  app.rs", "  theme.rs", "  water.rs", "assets", "README.md", "Cargo.toml"]
                                .into_iter()
                                .enumerate()
                            {
                                let fill = if i == 3 { theme::selected_bg() } else { Color32::TRANSPARENT };
                                Frame::new().fill(fill).inner_margin(Margin::symmetric(6, 3)).show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(RichText::new(name).color(theme::text()));
                                });
                            }
                            ui.add_space(16.0);
                            ui.label(RichText::new("CHANGES").small().color(theme::text_muted()));
                            ui.label(RichText::new("M  water.rs").color(theme::yellow()));
                            ui.label(RichText::new("A  persona/theme.toml").color(theme::green()));
                            ui.add_space(8.0);
                            ui.add(
                                Button::new(RichText::new("Commit").strong().color(theme::on_accent()))
                                    .fill(theme::accent())
                                    .corner_radius(CornerRadius::same(theme::radius())),
                            );
                        });
                    CentralPanel::default()
                        .frame(Frame::new().fill(theme::gap_fill()).inner_margin(Margin::same(8)))
                        .show(ui, |ui| {
                            let pane = |ui: &mut egui::Ui, height: f32, body: &mut dyn FnMut(&mut egui::Ui)| {
                                Frame::new()
                                    .fill(theme::panel_fill())
                                    .stroke(Stroke::new(1.0, theme::border()))
                                    .corner_radius(CornerRadius::same(theme::panel_radius()))
                                    .inner_margin(12)
                                    .show(ui, |ui| {
                                        ui.set_min_size(egui::vec2(ui.available_width(), height));
                                        body(ui);
                                    });
                            };
                            pane(ui, 420.0, &mut |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new("water.rs").strong().color(theme::accent()));
                                    ui.label(RichText::new("theme.toml").color(theme::text_secondary()));
                                });
                                ui.add_space(8.0);
                                for (n, line) in code.iter().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 0.0;
                                        ui.label(RichText::new(format!("{:>3}   ", n + 1)).monospace().color(theme::text_faint()));
                                        for (text, class) in line.iter() {
                                            ui.label(RichText::new(*text).monospace().color(color(*class)));
                                        }
                                    });
                                }
                            });
                            ui.add_space(8.0);
                            pane(ui, 180.0, &mut |ui| {
                                ui.label(RichText::new("TERMINAL").small().color(theme::text_muted()));
                                ui.label(RichText::new("$ cargo test").monospace().color(theme::text()));
                                ui.label(RichText::new("test water::tests::the_water_moves ... ok").monospace().color(theme::text_secondary()));
                                ui.label(RichText::new("test result: ok. 165 passed").monospace().color(theme::green()));
                                ui.label(RichText::new("warning: 1 file changed").monospace().color(theme::yellow()));
                            });
                        });
                    backdrop.back_text(ui.ctx(), ui.layer_id());
                }));
            }
            let frame = frame.unwrap();
            frame.snapshot(if showcase {
                "persona-dark-showcase"
            } else {
                "persona-dark"
            });
            // The middle of the editor, below the code: water shows through
            // and text reads on it.
            let patch = frame.average(Rect::from_min_size(pos2(700.0, 330.0), vec2(300.0, 60.0)));
            assert!(
                contrast(theme::text(), patch) >= 4.5,
                "{showcase}: {patch:?}"
            );
        }
    }

    fn base64(bytes: &[u8]) -> String {
        const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = (u32::from(chunk[0]) << 16)
                | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                | u32::from(*chunk.get(2).unwrap_or(&0));
            for k in 0..4 {
                if k <= chunk.len() {
                    out.push(ABC[(n >> (18 - 6 * k) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 255, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    fn svg_with_image(href: &str) -> Vec<u8> {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" \
             width=\"20\" height=\"20\"><rect width=\"20\" height=\"10\" fill=\"#0f0\"/>\
             <image width=\"20\" height=\"10\" y=\"10\" xlink:href=\"{href}\"/></svg>"
        )
        .into_bytes()
    }

    /// An SVG only ever draws what is inside it, within limits.
    #[test]
    fn svgs_cant_reach_outside_or_around_the_limits() {
        // A small embedded PNG is fine.
        let small = format!("data:image/png;base64,{}", base64(&png_bytes(4, 4)));
        let image = rasterize_svg(&svg_with_image(&small), 40).unwrap();
        assert_eq!(image.size, [40, 40]);

        // A real file next door is never read.
        let dir = crate::safe_fs::tests::temp_dir("svg-href");
        std::fs::write(dir.join("secret.png"), png_bytes(4, 4)).unwrap();
        for href in [
            dir.join("secret.png").to_string_lossy().into_owned(),
            "secret.png".to_owned(),
            "https://example.com/a.png".to_owned(),
        ] {
            let error = rasterize_svg(&svg_with_image(&href), 40).unwrap_err();
            assert!(error.contains("it links to"), "{href}: {error}");
        }
        let _ = std::fs::remove_dir_all(&dir);

        // An embedded picture too big to decode safely.
        let huge = format!("data:image/png;base64,{}", base64(&png_bytes(5000, 1)));
        let error = rasterize_svg(&svg_with_image(&huge), 40).unwrap_err();
        assert!(error.contains("embeds a 5000 × 1 picture"), "{error}");

        // An SVG inside the SVG (which could itself be compressed).
        let inner = base64(b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>");
        let nested = format!("data:image/svg+xml;base64,{inner}");
        let error = rasterize_svg(&svg_with_image(&nested), 40).unwrap_err();
        assert!(error.contains("isn't PNG, JPEG, GIF or WebP"), "{error}");

        // A compressed SVG isn't unpacked.
        let error = rasterize_svg(&[0x1f, 0x8b, 8, 0, 0, 0], 40).unwrap_err();
        assert!(error.contains("compressed SVG"), "{error}");

        // Nor is one with an absurd number of elements drawn.
        let many = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\">{}</svg>",
            "<g/>".repeat(MAX_SVG_ELEMENTS + 1)
        );
        assert!(
            rasterize_svg(many.as_bytes(), 40)
                .unwrap_err()
                .contains("elements")
        );
    }

    /// Decoding goes through the same checks as reading the theme did: a
    /// picture swapped for a link afterwards isn't followed.
    #[test]
    fn decoding_refuses_a_picture_that_became_a_link() {
        let outside = crate::safe_fs::tests::temp_dir("decode-outside");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .save(outside.join("bg.png"))
            .unwrap();
        let dir = crate::safe_fs::tests::temp_dir("decode-link");
        if crate::safe_fs::tests::link_folder(&outside, &dir.join("pictures")) {
            let file = ImageFile {
                root: dir.clone(),
                relative: "pictures/bg.png".into(),
                path: dir.join("pictures/bg.png"),
                kind: ImageKind::Raster,
                len: 0,
                modified: None,
            };
            let error = decode(&file, 64).err().unwrap();
            assert!(error.contains("goes through a link"), "{error}");
        }
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
    }

    /// A theme folder swapped for a link after it was read (so the picture
    /// it named now lives elsewhere) isn't followed when the picture loads.
    #[test]
    fn a_theme_folder_swapped_for_a_link_isnt_followed() {
        use crate::safe_fs::tests::{link_folder, temp_dir};
        let root = temp_dir("swap-root");
        let theme = root.join("ink");
        std::fs::create_dir_all(&theme).unwrap();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .save(theme.join("bg.png"))
            .unwrap();
        let parsed = crate::theme_files::parse(
            "name = \"Ink\"\n[dark]\npanel = \"#101010\"\ntext = \"#eeeeee\"\n\
             [background]\nimage = \"bg.png\"\n",
            "file:ink",
            Some(&theme),
        )
        .unwrap();
        let Background::Image { file, .. } = parsed.theme.visuals.background else {
            panic!("no picture: {:?}", parsed.broken);
        };
        assert_eq!(file.root, root);
        assert!(decode(&file, 64).is_ok());

        let elsewhere = temp_dir("swap-elsewhere");
        std::fs::copy(theme.join("bg.png"), elsewhere.join("bg.png")).unwrap();
        std::fs::rename(&theme, root.join("ink-before")).unwrap();
        if link_folder(&elsewhere, &theme) {
            let error = decode(&file, 64).err().unwrap();
            assert!(error.contains("goes through a link (\"ink\")"), "{error}");
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&elsewhere);
    }

    #[test]
    fn the_water_moves_only_while_someone_is_there() {
        assert!(animating(true, true, 10.0, 0.0));
        assert!(!animating(true, true, IDLE_AFTER + 0.1, 0.0), "idle");
        assert!(!animating(true, false, 1.0, 0.0), "unfocused or hidden");
        assert!(!animating(false, true, 1.0, 0.0), "still water");
    }

    /// Through egui itself: a focused window left alone stops asking for
    /// frames, input starts the water again, and an unfocused one never asks.
    #[test]
    fn a_focused_window_left_idle_stops_redrawing() {
        use eframe::egui::{Event, ViewportId};
        let ctx = egui::Context::default();
        let theme = crate::theme_files::bundled();
        let mut backdrop = Backdrop::new();
        let mut frame = |time: f64, focused: bool, input: bool| -> Duration {
            let events = if input {
                vec![Event::PointerMoved(pos2(10.0, 10.0))]
            } else {
                Vec::new()
            };
            let raw = egui::RawInput {
                time: Some(time),
                focused,
                events,
                screen_rect: Some(rect(320.0, 200.0)),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                backdrop.prepare(ui.ctx(), Some(theme), false);
                backdrop.paint(ui.ctx(), ui.painter(), ui.ctx().content_rect());
            });
            output.textures_delta.clear();
            output.viewport_output[&ViewportId::ROOT].repaint_delay
        };
        let every_frame = Duration::from_secs_f32(1.0 / ANIMATION_FPS);
        // Settle egui's own first frames.
        frame(0.0, true, true);
        frame(0.1, true, false);
        frame(0.2, true, false);
        assert_eq!(frame(1.0, true, false), every_frame, "moving after input");
        assert_eq!(frame(IDLE_AFTER - 1.0, true, false), every_frame);
        assert_eq!(frame(IDLE_AFTER + 1.0, true, false), Duration::MAX, "idle");
        assert_eq!(
            frame(IDLE_AFTER + 50.0, true, false),
            Duration::MAX,
            "still idle"
        );
        // Input brings it back. (egui itself draws one more frame straight
        // after any input; the water's own pace shows from the frame after.)
        frame(IDLE_AFTER + 60.0, true, true);
        frame(IDLE_AFTER + 60.5, true, false);
        assert_eq!(
            frame(IDLE_AFTER + 61.0, true, false),
            every_frame,
            "resumed"
        );
        // Unfocused, it never asks, input or not.
        frame(IDLE_AFTER + 62.0, false, true);
        frame(IDLE_AFTER + 62.5, false, false);
        assert_eq!(
            frame(IDLE_AFTER + 63.0, false, false),
            Duration::MAX,
            "unfocused"
        );
    }

    /// A window repainted for something else (a blinking cursor, a file
    /// changing on disk) while unfocused, minimised or idle shows the water
    /// exactly as it was: the water moves on only while it may move.
    #[test]
    fn other_repaints_dont_move_the_water() {
        use eframe::egui::{Event, ViewportId, ViewportInfo};
        let ctx = egui::Context::default();
        let theme = crate::theme_files::bundled();
        let mut backdrop = Backdrop::new();
        let mut frame = |time: f64, focused: bool, minimized: bool, input: bool| -> f64 {
            let mut raw = egui::RawInput {
                time: Some(time),
                focused,
                events: if input {
                    vec![Event::PointerMoved(pos2(10.0, 10.0))]
                } else {
                    Vec::new()
                },
                screen_rect: Some(rect(320.0, 200.0)),
                ..Default::default()
            };
            raw.viewports.insert(
                ViewportId::ROOT,
                ViewportInfo {
                    minimized: Some(minimized),
                    focused: Some(focused),
                    ..Default::default()
                },
            );
            let mut output = ctx.run_ui(raw, |ui| {
                backdrop.prepare(ui.ctx(), Some(theme), false);
                backdrop.paint(ui.ctx(), ui.painter(), ui.ctx().content_rect());
            });
            output.textures_delta.clear();
            backdrop.water_time
        };
        frame(0.0, true, false, true);
        frame(0.1, true, false, false);
        let moved = frame(0.2, true, false, false);
        assert!(moved > 0.0, "it moves while focused and in use");
        // Unfocused: repaints leave it where it was.
        let still = frame(0.3, false, false, false);
        assert_eq!(frame(2.0, false, false, false), still, "unfocused");
        assert_eq!(
            frame(7.5, false, false, true),
            still,
            "unfocused, pointer over it"
        );
        // Minimised, even with focus.
        assert_eq!(frame(9.0, true, true, false), still, "minimised");
        assert_eq!(frame(12.0, true, true, true), still, "minimised");
        // Back in use, it carries on from where it stopped, without a jump.
        frame(20.0, true, false, true);
        let resumed = frame(20.1, true, false, false);
        assert!(
            resumed > still && resumed - still < 0.5,
            "{still} {resumed}"
        );
        // Left idle, it stops again.
        let idle = frame(20.1 + IDLE_AFTER + 1.0, true, false, false);
        assert_eq!(
            frame(20.1 + IDLE_AFTER + 9.0, true, false, false),
            idle,
            "idle"
        );
    }

    /// Draws `theme`'s backdrop with a panel (or the shell) over the whole
    /// window, as Feather does, with lines of text all over it, and checks
    /// that text reads on every single pixel under every line.
    fn every_pixel_reads(theme: &FileTheme, name: &str) {
        use crate::settings::{Settings, ThemeChoice};
        let ctx = egui::Context::default();
        let mut library = crate::theme_files::Library::bundled_only();
        if library.find(&theme.id).is_none() {
            library.themes.push(theme.clone());
        }
        let mut renderer = crate::offscreen::Renderer::default();
        let mut backdrop = Backdrop::new();
        let (w, h) = (360usize, 220usize);
        let wanted = theme.visuals.background != Background::None
            && !matches!(theme.visuals.background, Background::Water(_));
        for dark in [true, false] {
            let settings = Settings {
                theme_name: theme.id.clone(),
                theme: if dark {
                    ThemeChoice::Dark
                } else {
                    ThemeChoice::Light
                },
                ..Settings::default()
            };
            for showcase in [false, true] {
                for fill in ["panel", "shell"] {
                    // Lines of text all over the window, drawn see-through
                    // so only what's under them shows.
                    let mut lines: Vec<Rect> = Vec::new();
                    let mut draw = |backdrop: &mut Backdrop| {
                        lines.clear();
                        renderer.frame(&ctx, w, h, theme.palette(dark).bg_shell, |ui| {
                            crate::theme::apply(ui.ctx(), &settings, &library);
                            backdrop.prepare(ui.ctx(), Some(theme), showcase);
                            let rect = ui.ctx().content_rect();
                            backdrop.paint(ui.ctx(), ui.painter(), rect);
                            let color = if fill == "panel" {
                                theme::panel_fill()
                            } else {
                                theme::shell_fill()
                            };
                            ui.painter().rect_filled(rect, CornerRadius::ZERO, color);
                            let mut y = 2.0;
                            while y < h as f32 - 16.0 {
                                lines.push(ui.painter().text(
                                    pos2(4.0, y),
                                    egui::Align2::LEFT_TOP,
                                    "Text that has to read over whatever is behind it, all the way across",
                                    egui::FontId::proportional(13.0),
                                    Color32::TRANSPARENT,
                                ));
                                y += 18.0;
                            }
                            backdrop.back_text(ui.ctx(), ui.layer_id());
                        })
                    };
                    // Wait for the pictures, as the window would.
                    let deadline = std::time::Instant::now() + Duration::from_secs(10);
                    loop {
                        draw(&mut backdrop);
                        let loaded = (!wanted || backdrop.background.is_some())
                            && (theme.visuals.character.is_none() || backdrop.character.is_some());
                        if loaded {
                            break;
                        }
                        assert!(std::time::Instant::now() < deadline, "never loaded");
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    let frame = draw(&mut backdrop);
                    let palette = theme::current();
                    let mut worst = f32::MAX;
                    let under_text = |x: usize, y: usize| {
                        let at = pos2(x as f32 + 0.5, y as f32 + 0.5);
                        lines.iter().any(|line| line.contains(at))
                    };
                    for (i, p) in frame.pixels.iter().enumerate() {
                        // The outermost pixels are where egui fades the
                        // panel's own edge; text never sits there.
                        let (x, y) = (i % w, i / w);
                        if x == 0 || y == 0 || x == w - 1 || y == h - 1 || !under_text(x, y) {
                            continue;
                        }
                        let seen = Color32::from_rgb(p[0], p[1], p[2]);
                        let reads = contrast(palette.text, seen);
                        worst = worst.min(reads);
                        assert!(
                            reads >= 4.5,
                            "{name} dark={dark} showcase={showcase} {fill}: text on {seen:?} at \
                             {},{} is {reads:.2}:1",
                            i % w,
                            i / w
                        );
                        assert!(contrast(palette.text_secondary, seen) >= 3.0);
                    }
                    frame.snapshot(&format!("reads-{name}-{dark}-{showcase}-{fill}"));
                    assert!(worst >= 4.5);
                }
            }
        }
    }

    /// The round-3 case: a background that is dark in places and white in
    /// others, an opaque white character over it, and clear panels. Text
    /// must read on every pixel under it, over the white parts and the
    /// character too, while the picture still shows as it is away from text.
    #[test]
    fn bright_artwork_never_hides_text() {
        let root = crate::safe_fs::tests::temp_dir("bright");
        let dir = root.join("mixed");
        std::fs::create_dir_all(&dir).unwrap();
        let mut background = image::RgbaImage::from_pixel(64, 32, image::Rgba([0, 0, 0, 255]));
        for y in 0..32 {
            for x in 40..64 {
                background.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        background.save(dir.join("bg.png")).unwrap();
        let mut character = image::RgbaImage::from_pixel(40, 80, image::Rgba([255, 255, 255, 255]));
        for y in 0..20 {
            for x in 0..40 {
                character.put_pixel(x, y, image::Rgba([0, 0, 0, 0]));
            }
        }
        character.save(dir.join("me.png")).unwrap();
        let parsed = crate::theme_files::parse(
            "name = \"Mixed\"\n\
             [dark]\npanel = \"#101010\"\ntext = \"#eeeeee\"\n\
             [light]\npanel = \"#fafafa\"\ntext = \"#111111\"\n\
             [background]\nimage = \"bg.png\"\nscrim = 0\n\
             [character]\nimage = \"me.png\"\nposition = \"left\"\nheight = 0.9\n\
             [panels]\nopacity = 0.5\n",
            "file:mixed",
            Some(&dir),
        )
        .unwrap();
        assert!(parsed.broken.is_empty(), "{:?}", parsed.broken);
        every_pixel_reads(&parsed.theme, "mixed");

        // And the dark parts aren't simply covered up: in showcase, a dark
        // theme's panel over the black part (away from the character) is
        // darker than the panel's own color.
        let ctx = egui::Context::default();
        let mut library = crate::theme_files::Library::bundled_only();
        library.themes.push(parsed.theme.clone());
        let settings = crate::settings::Settings {
            theme_name: "file:mixed".to_owned(),
            theme: crate::settings::ThemeChoice::Dark,
            ..Default::default()
        };
        let mut renderer = crate::offscreen::Renderer::default();
        let mut backdrop = Backdrop::new();
        let mut last = None;
        for _ in 0..500 {
            let frame = renderer.frame(&ctx, 360, 220, Color32::BLACK, |ui| {
                crate::theme::apply(ui.ctx(), &settings, &library);
                backdrop.prepare(ui.ctx(), Some(&parsed.theme), true);
                let rect = ui.ctx().content_rect();
                backdrop.paint(ui.ctx(), ui.painter(), rect);
                ui.painter()
                    .rect_filled(rect, CornerRadius::ZERO, theme::panel_fill());
            });
            last = Some(frame);
            if backdrop.background.is_some() && backdrop.character.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let frame = last.unwrap();
        let through = frame.average(Rect::from_min_size(pos2(200.0, 20.0), vec2(20.0, 20.0)));
        assert!(
            luminance(through) < luminance(parsed.theme.dark.bg_panel),
            "{through:?}"
        );
        // Nor are the bright parts dimmed where there's no text.
        let bright = frame.average(Rect::from_min_size(pos2(300.0, 20.0), vec2(40.0, 40.0)));
        assert!(luminance(bright) > 0.6, "{bright:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn text_reads_everywhere_over_the_water() {
        every_pixel_reads(crate::theme_files::bundled(), "water");
    }

    /// Runs one frame without a window, as a renderer would.
    fn frame(ctx: &egui::Context, run: impl FnMut(&mut egui::Ui)) {
        let mut output = ctx.run_ui(egui::RawInput::default(), run);
        output.textures_delta.clear();
    }

    #[test]
    fn pictures_load_in_the_background_and_become_textures() {
        let dir =
            std::env::temp_dir().join(format!("feather-backdrop-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::from_pixel(64, 32, image::Rgba([250, 250, 250, 255]))
            .save(dir.join("bg.png"))
            .unwrap();
        std::fs::write(
            dir.join("theme.toml"),
            "name = \"Snow\"\n[dark]\npanel = \"#101010\"\ntext = \"#eeeeee\"\n\
             [background]\nimage = \"bg.png\"\n[panels]\nopacity = 0.5\n",
        )
        .unwrap();
        let parsed = crate::theme_files::parse(
            &std::fs::read_to_string(dir.join("theme.toml")).unwrap(),
            "file:snow",
            Some(&dir),
        )
        .unwrap();
        let theme = parsed.theme;

        let ctx = egui::Context::default();
        let mut backdrop = Backdrop::new();
        frame(&ctx, |ui| {
            crate::theme::set_surface(Surface::SOLID);
            backdrop.prepare(ui.ctx(), Some(&theme), false);
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while backdrop.background.is_none() {
            assert!(std::time::Instant::now() < deadline, "never loaded");
            std::thread::sleep(Duration::from_millis(20));
            frame(&ctx, |ui| {
                backdrop.prepare(ui.ctx(), Some(&theme), false);
            });
        }
        assert!(backdrop.errors.is_empty(), "{:?}", backdrop.errors);
        // The panels are as clear as asked; text over a white picture
        // gets a strong strip everywhere instead.
        let surface = theme::surface();
        assert_eq!(surface.opacity, theme.visuals.panel_opacity);
        let plan = backdrop.plan.as_ref().unwrap();
        assert!(
            plan.backing.iter().all(|a| *a > 0.3),
            "{:?}",
            &plan.backing[..8]
        );
        let strip = plan.backing.iter().copied().fold(0.0, f32::max);
        let seen = mix(surface.behind, theme.dark.bg_panel, surface.opacity);
        let seen = mix(seen, theme.dark.bg_shell, strip);
        assert!(contrast(theme.dark.text, seen) >= 4.5, "{surface:?}");

        // Switching to a theme without pictures lets them go.
        frame(&ctx, |ui| {
            backdrop.prepare(ui.ctx(), None, false);
        });
        assert!(backdrop.background.is_none());
        assert_eq!(theme::surface(), Surface::SOLID);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
