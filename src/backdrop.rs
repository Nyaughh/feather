//! What is drawn behind the panels when a theme has a background: its
//! picture or the animated water, its character, and a scrim over them.
//!
//! Pictures are decoded off the UI thread, scaled down to a sensible size,
//! and kept as textures only while their theme is in use. The water is
//! drawn a few times a second while the window has focus and can be seen,
//! and not at all otherwise, so an idle Feather stays idle.
//!
//! This also decides how see-through the panels are: what the theme asks
//! for (or less, in showcase mode), but never so clear that text on them
//! stops being readable against what is behind.

use eframe::egui::{
    self, Color32, ColorImage, CornerRadius, Painter, Pos2, Rect, TextureHandle, TextureOptions,
    load::SizeHint, pos2,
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
use crate::themes::{contrast, mix};
use crate::water;

/// How often the water is redrawn while it moves.
pub const ANIMATION_FPS: f32 = 8.0;
/// The water stops moving this long after the last input (a key, the
/// pointer, a scroll, the window gaining focus), so a window left alone
/// stops redrawing. The next input starts it again.
pub const IDLE_AFTER: f64 = 30.0;
/// The clearest the panels get in showcase mode, before readability has
/// its say.
pub const SHOWCASE_OPACITY: f32 = 0.2;
/// The largest a background is kept, in pixels on its longer side.
const BACKGROUND_SIDE: u32 = 3840;
/// The largest a character is kept.
const CHARACTER_SIDE: u32 = 2048;
/// Decoding a picture never takes more memory than this.
const DECODE_MEMORY: u64 = 512 * 1024 * 1024;
/// How many points of a background are looked at to judge how bright it is.
const SAMPLE_SIDE: u32 = 24;
/// The share of the background, by brightness, that text must read
/// against. The rest is the most extreme bits (a highlight, a shadow),
/// which would otherwise make the panels solid over any picture.
const READABLE_SHARE: f32 = 0.8;

/// A picture ready to be made into a texture.
struct Picture {
    image: ColorImage,
    /// A few of its colors, for judging how bright it is.
    samples: Vec<Color32>,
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
    samples: Vec<Color32>,
}

pub struct Backdrop {
    /// The pictures last asked for (see [`Visuals::image_key`]).
    key: Option<u64>,
    background: Option<Loaded>,
    character: Option<Loaded>,
    /// Pictures of the theme in use that couldn't be decoded.
    pub errors: Vec<String>,
    results: (Sender<Decoded>, Receiver<Decoded>),
    /// What is drawn this frame: the theme's visuals and the palette's shell.
    active: Option<(Visuals, Color32)>,
    surface: Option<(u64, Surface)>,
    /// When the window last had input, in egui's time.
    last_input: Option<f64>,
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
            surface: None,
            last_input: None,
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
        self.active = Some((visuals.clone(), palette.bg_shell));
        theme::set_surface(self.surface(visuals, &palette, showcase));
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
                    samples: picture.samples,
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
        // The panels may need to be more solid over the new picture.
        self.surface = None;
    }

    /// How see-through the panels are over these visuals.
    fn surface(&mut self, visuals: &Visuals, palette: &Palette, showcase: bool) -> Surface {
        // Everything the answer depends on; checked every frame, so no
        // more than a hash.
        let water = match &visuals.background {
            Background::Water(w) => Some([w.top, w.bottom, w.light]),
            _ => None,
        };
        let signature = egui::util::hash((
            visuals.image_key(),
            visuals.panel_opacity.to_bits(),
            visuals.scrim.to_bits(),
            water,
            [
                palette.bg_panel,
                palette.bg_shell,
                palette.text,
                palette.text_secondary,
            ],
            showcase,
            self.background.as_ref().map(|b| &b.path),
        ));
        if let Some((cached, surface)) = self.surface
            && cached == signature
        {
            return surface;
        }
        let shell = palette.bg_shell;
        let mut behind: Vec<Color32> = match &visuals.background {
            Background::Water(water) => water::samples(water),
            Background::Image { .. } => self
                .background
                .as_ref()
                .map(|b| b.samples.iter().map(|c| over(*c, shell)).collect())
                .unwrap_or_default(),
            Background::None => Vec::new(),
        };
        if behind.is_empty() {
            behind.push(shell);
        }
        for color in &mut behind {
            *color = mix(*color, shell, visuals.scrim);
        }
        let wanted = if showcase {
            SHOWCASE_OPACITY
        } else {
            visuals.panel_opacity
        };
        let opacity = wanted.max(readable_opacity(&behind, palette)).min(0.99);
        let surface = Surface {
            opacity,
            behind: average(&behind),
        };
        self.surface = Some((signature, surface));
        surface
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
        let Some((visuals, shell)) = &self.active else {
            return;
        };
        match &visuals.background {
            Background::Water(water) => {
                let moving = animating(water.animate, awake, time, last_input);
                // Standing still, it shows the same moment every time.
                let at = if water.animate { time } else { 0.0 };
                painter.extend(water::shapes(rect, at, water));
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
        if visuals.scrim > 0.0 {
            painter.rect_filled(
                rect,
                CornerRadius::ZERO,
                shell.gamma_multiply(visuals.scrim),
            );
        }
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

/// The least opacity at which the panels keep text readable over most of
/// what is behind them: body text at 4.5:1 and secondary text at 3:1, on
/// both the panel and the shell, over all but the most extreme
/// [`READABLE_SHARE`] of `behind`.
pub fn readable_opacity(behind: &[Color32], palette: &Palette) -> f32 {
    let needed = |under: Color32| -> f32 {
        let mut opacity = 0.0;
        while opacity < 1.0 {
            let reads = [palette.bg_panel, palette.bg_shell].iter().all(|surface| {
                let seen = mix(under, *surface, opacity);
                contrast(palette.text, seen) >= 4.5 && contrast(palette.text_secondary, seen) >= 3.0
            });
            if reads {
                return opacity;
            }
            opacity += 0.05;
        }
        1.0
    };
    let mut needs: Vec<f32> = behind.iter().map(|c| needed(*c)).collect();
    if needs.is_empty() {
        return 0.0;
    }
    needs.sort_by(f32::total_cmp);
    let index = ((needs.len() as f32 * READABLE_SHARE).ceil() as usize).clamp(1, needs.len()) - 1;
    needs[index]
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
    let samples = samples(&image);
    Ok(Picture { image, samples })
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

/// An even spread of a picture's colors, with their alpha.
fn samples(image: &ColorImage) -> Vec<Color32> {
    let [w, h] = image.size;
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for j in 0..SAMPLE_SIDE {
        for i in 0..SAMPLE_SIDE {
            let x = ((i as f32 + 0.5) / SAMPLE_SIDE as f32 * w as f32) as usize;
            let y = ((j as f32 + 0.5) / SAMPLE_SIDE as f32 * h as f32) as usize;
            let c = image.pixels[y.min(h - 1) * w + x.min(w - 1)];
            // Back from premultiplied to the color as drawn at that alpha.
            let a = c.a();
            out.push(if a == 0 {
                Color32::TRANSPARENT
            } else {
                let un =
                    |v: u8| ((u16::from(v) * 255 + u16::from(a) / 2) / u16::from(a)).min(255) as u8;
                Color32::from_rgba_unmultiplied(un(c.r()), un(c.g()), un(c.b()), a)
            });
        }
    }
    out
}

/// Whether a picture can be shown, for tests elsewhere.
#[cfg(test)]
pub fn decodes(file: &ImageFile) -> bool {
    decode(file, 512).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme_files::Water;
    use crate::themes::{FEATHER_DARK, FEATHER_LIGHT};
    use eframe::egui::vec2;

    fn rect(w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(w, h))
    }

    #[test]
    fn text_stays_readable_over_any_background() {
        for palette in [FEATHER_DARK, FEATHER_LIGHT] {
            for behind in [
                vec![Color32::WHITE; 10],
                vec![Color32::BLACK; 10],
                water::samples(&Water::DEEP),
                vec![Color32::from_rgb(0xff, 0x00, 0xaa); 4],
            ] {
                let opacity = readable_opacity(&behind, &palette);
                // Check the promise against most of what is behind.
                let mut reading: Vec<f32> = behind
                    .iter()
                    .map(|c| contrast(palette.text, mix(*c, palette.bg_panel, opacity)))
                    .collect();
                reading.sort_by(f32::total_cmp);
                let worst_allowed = reading[((reading.len() as f32) * 0.2) as usize];
                assert!(
                    worst_allowed >= 4.5,
                    "{worst_allowed} dark={}",
                    palette.dark
                );
            }
            // Behind that already reads needs no panel at all.
            assert_eq!(readable_opacity(&[palette.bg_panel], &palette), 0.0);
        }
        // Light text over white needs a mostly solid panel.
        assert!(readable_opacity(&[Color32::WHITE], &FEATHER_DARK) >= 0.7);
    }

    #[test]
    fn showcase_is_clearer_but_never_unreadable() {
        let theme = crate::theme_files::bundled();
        let mut backdrop = Backdrop::new();
        let palette = theme.dark;
        let normal = backdrop.surface(&theme.visuals, &palette, false);
        let showcase = backdrop.surface(&theme.visuals, &palette, true);
        assert_eq!(normal.opacity, theme.visuals.panel_opacity);
        assert!(showcase.opacity < normal.opacity);
        let behind: Vec<Color32> = water::samples(&Water::DEEP)
            .into_iter()
            .map(|c| mix(c, palette.bg_shell, theme.visuals.scrim))
            .collect();
        let floor = readable_opacity(&behind, &palette);
        assert!(showcase.opacity >= SHOWCASE_OPACITY.max(floor) - 0.01);

        // The light side, over the same deep water, has to be more solid.
        let light = backdrop.surface(&theme.visuals, &theme.light, true);
        assert!(light.opacity > showcase.opacity);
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
        assert_eq!(picture.samples.len(), (SAMPLE_SIDE * SAMPLE_SIDE) as usize);
        assert_eq!(picture.samples[0], Color32::from_rgb(10, 200, 30));

        let picture = decode(&file(&svg, ImageKind::Svg), 400).unwrap();
        assert_eq!(picture.image.size, [200, 400]);
        // The top is red, the bottom see-through.
        assert_eq!(picture.samples[0], Color32::from_rgb(255, 0, 0));
        assert_eq!(picture.samples.last().unwrap().a(), 0);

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
        // A white picture behind light text: the panels have to be solid
        // enough to read on, whatever the theme asked for.
        let surface = theme::surface();
        assert!(surface.opacity > theme.visuals.panel_opacity, "{surface:?}");
        let seen = mix(surface.behind, theme.dark.bg_panel, surface.opacity);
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
