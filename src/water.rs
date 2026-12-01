//! Feather's animated water background, drawn with plain triangles.
//!
//! The scene is laid out once, in a 1600 × 900 frame, and scaled to cover
//! the window: a gradient from bright water under the surface down to the
//! depths, a lighter band along the surface, streaks of rippling light that
//! gather into a funnel under where the light comes in, and bubbles rising.
//! The ripples are stepped between three slightly different drawings, like
//! hand-drawn animation, and drift slowly from side to side.
//!
//! Everything is computed from the time it is drawn at, so drawing it at a
//! few frames a second is enough and drawing it once gives a still picture.

use eframe::egui::{Color32, Mesh, Pos2, Rangef, Rect, Shape, pos2};
use std::sync::OnceLock;

use crate::theme_files::Water;
use crate::themes::{luminance, mix};

const W: f32 = 1600.0;
const H: f32 = 900.0;
/// Where the light comes down through the surface.
const FUNNEL_X: f32 = W * 0.7;
/// Each ripple drawing shows for this long before the next.
const STEP: f64 = 0.4;
/// Bubbles change shape faster.
const BUBBLE_STEP: f64 = 0.13;

/// A small, fixed random number generator, so the scene is the same each run.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 as f32 / 4_294_967_296.0
    }
    /// Between -1 and 1.
    fn signed(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }
}

/// Where a ripple sits and how big it is.
#[derive(Clone, Copy)]
struct Spot {
    x: f32,
    y: f32,
    rx: f32,
    ry: f32,
}

/// Rounds off a closed outline by cutting its corners.
fn smooth(points: &[Pos2]) -> Vec<Pos2> {
    let n = points.len();
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        out.push(a + (b - a) * 0.25);
        out.push(a + (b - a) * 0.75);
    }
    out
}

/// A ripple: long and thin, pointed at the ends, with uneven edges.
fn streak(rng: &mut Rng, s: Spot) -> Vec<Pos2> {
    let steps = 3 + (rng.next() * 3.0) as usize;
    let mut top = Vec::new();
    let mut bottom = Vec::new();
    for i in 1..steps {
        let u = i as f32 / steps as f32;
        let x = s.x - s.rx + u * s.rx * 2.0;
        let swell = (u * std::f32::consts::PI).sin().powf(0.7);
        let wave = rng.signed() * s.ry * 0.5;
        top.push(pos2(
            x + rng.signed() * s.rx * 0.08,
            s.y - s.ry * swell * (0.4 + rng.next() * 0.8) + wave,
        ));
        bottom.push(pos2(
            x + rng.signed() * s.rx * 0.08,
            s.y + s.ry * swell * (0.4 + rng.next() * 0.8) + wave,
        ));
    }
    let tip = rng.signed() * s.ry;
    let mut outline = vec![pos2(s.x - s.rx, s.y + tip)];
    outline.extend(top);
    outline.push(pos2(s.x + s.rx, s.y - tip));
    outline.extend(bottom.into_iter().rev());
    smooth(&outline)
}

/// A rounded blob, for a bubble.
fn blob(rng: &mut Rng, cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<Pos2> {
    let n = 6 + (rng.next() * 3.0) as usize;
    let points: Vec<Pos2> = (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let k = 0.75 + rng.next() * 0.35;
            pos2(cx + a.cos() * rx * k, cy + a.sin() * ry * k)
        })
        .collect();
    smooth(&smooth(&points))
}

/// The same ripples drawn three ways, one for each animation step. The
/// first is the one shown when the water stands still.
fn frames(spots: &[Spot], seed: u32) -> [Vec<Vec<Pos2>>; 3] {
    std::array::from_fn(|frame| {
        let mut rng = Rng(seed.wrapping_add(frame as u32 * 7919));
        spots
            .iter()
            .map(|s| {
                let jitter = frame != 0;
                let spot = Spot {
                    x: s.x + if jitter { rng.signed() * 7.0 } else { 0.0 },
                    y: s.y + if jitter { rng.signed() * 2.5 } else { 0.0 },
                    rx: s.rx * (0.88 + rng.next() * 0.24),
                    ry: s.ry * (0.85 + rng.next() * 0.3),
                };
                streak(&mut rng, spot)
            })
            .collect()
    })
}

/// Ripples across the whole surface, thickest at the top.
fn surface_spots(seed: u32, count: usize) -> Vec<Spot> {
    let mut rng = Rng(seed);
    (0..count)
        .map(|_| {
            let t = rng.next().powf(1.6);
            Spot {
                x: -120.0 + rng.next() * (W + 240.0),
                y: 4.0 + t * 110.0,
                rx: 40.0 + rng.next() * 120.0 * (1.0 - t * 0.6),
                ry: 4.0 + rng.next() * 10.0 * (1.0 - t * 0.5),
            }
        })
        .collect()
}

/// Ripples gathered into a funnel pointing down under the light.
fn funnel_spots(seed: u32, count: usize, depth: f32) -> Vec<Spot> {
    let mut rng = Rng(seed);
    (0..count)
        .map(|_| {
            let t = rng.next().powf(1.6);
            let half = 400.0 * (1.0 - t) + 40.0;
            Spot {
                x: FUNNEL_X + rng.signed() * half * (0.4 + rng.next() * 0.6),
                y: 12.0 + t * depth,
                rx: 24.0 + rng.next() * 80.0 * (1.0 - t * 0.5),
                ry: 4.0 + rng.next() * 11.0 * (1.0 - t * 0.5),
            }
        })
        .collect()
}

struct Bubble {
    x: f32,
    y: f32,
    rise: f32,
    duration: f32,
    delay: f32,
    wiggle: f32,
    /// The cluster drawn three ways, in its own frame (around 0, 0).
    frames: [Vec<Vec<Pos2>>; 3],
}

fn bubbles() -> Vec<Bubble> {
    let mut rng = Rng(7);
    (0..14)
        .map(|i| {
            let x = 450.0 + rng.next() * 1100.0;
            let y = 260.0 + rng.next() * 300.0;
            let rise = 70.0 + rng.next() * 40.0 + y * 0.6;
            let duration = 3.0 + rng.next() * 2.5;
            let delay = rng.next() * duration;
            let wiggle = 0.8 + rng.next() * 0.6;
            let size = 6.0 + rng.next() * 8.0;
            // (x, y, size, squash) of each bubble in the cluster.
            let mut parts = vec![(0.0, 0.0, size, 0.75 + rng.next() * 0.3)];
            for k in 0..(rng.next() * 3.0) as usize {
                parts.push((
                    rng.signed() * size * 1.2,
                    size * (1.3 + k as f32 * 1.1 + rng.next() * 0.6),
                    size * (0.4 + rng.next() * 0.4),
                    0.9,
                ));
            }
            let frames = std::array::from_fn(|f| {
                let mut shape = Rng(5000 + i * 31 + f as u32 * 977);
                parts
                    .iter()
                    .map(|&(px, py, s, squash)| {
                        let rx = s * (0.9 + shape.next() * 0.2);
                        let ry = s * squash * (0.9 + shape.next() * 0.2);
                        blob(&mut shape, px, py, rx, ry)
                    })
                    .collect()
            });
            Bubble {
                x,
                y,
                rise,
                duration,
                delay,
                wiggle,
                frames,
            }
        })
        .collect()
}

/// The lighter band along the top, with a wavy lower edge: the points of
/// that edge, left to right.
fn band_edge() -> Vec<Pos2> {
    let mut rng = Rng(41);
    let mut edge = Vec::new();
    let mut x = -80.0;
    while x <= W + 80.0 {
        let near_light = (x - FUNNEL_X).abs() < 360.0;
        let y = 28.0 + rng.next() * 46.0 + if near_light { 26.0 } else { 0.0 };
        edge.push(pos2(x, y));
        x += 40.0;
    }
    edge
}

struct Scene {
    surface: [Vec<Vec<Pos2>>; 3],
    funnel: [Vec<Vec<Pos2>>; 3],
    strands: Vec<Vec<Pos2>>,
    bright: [Vec<Vec<Pos2>>; 3],
    band: Vec<Pos2>,
    bubbles: Vec<Bubble>,
}

fn scene() -> &'static Scene {
    static SCENE: OnceLock<Scene> = OnceLock::new();
    SCENE.get_or_init(|| {
        let [strands, _, _] = frames(&funnel_spots(5, 50, 230.0), 1000);
        Scene {
            surface: frames(&surface_spots(3, 60), 2000),
            funnel: frames(&funnel_spots(11, 80, 290.0), 3000),
            strands,
            bright: frames(&funnel_spots(17, 55, 190.0), 4000),
            band: band_edge(),
            bubbles: bubbles(),
        }
    })
}

/// The colors the scene is painted in, worked out from the theme's three.
struct Colors {
    gradient: [(f32, Color32); 6],
    band: Color32,
    light: Color32,
    bright: Color32,
    strand: Color32,
    bubble: Color32,
}

fn colors(water: &Water) -> Colors {
    let (top, bottom, light) = (water.top, water.bottom, water.light);
    Colors {
        gradient: [
            (0.0, top),
            (0.11, mix(top, light, 0.1)),
            (0.17, mix(top, bottom, 0.38)),
            (0.39, mix(top, bottom, 0.62)),
            (0.5, mix(top, bottom, 0.72)),
            (1.0, bottom),
        ],
        band: mix(top, light, 0.45),
        light,
        bright: mix(light, Color32::WHITE, 0.55),
        strand: mix(top, bottom, 0.3),
        bubble: mix(light, bottom, 0.55).gamma_multiply(0.55),
    }
}

/// The gradient's color `t` of the way down.
fn gradient_at(stops: &[(f32, Color32)], t: f32) -> Color32 {
    for pair in stops.windows(2) {
        let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
        if t <= t1 {
            return mix(c0, c1, ((t - t0) / (t1 - t0)).clamp(0.0, 1.0));
        }
    }
    stops[stops.len() - 1].1
}

/// How far down (in the scene's 900) the ripples of light can reach, with
/// room for their sway.
const LIGHT_REACHES: f32 = 360.0;
/// How far down the lighter band along the surface reaches.
const BAND_REACHES: f32 = 140.0;
/// How far down bubbles can be.
const BUBBLES_REACH: f32 = 620.0;

/// The lightest and darkest the water can be anywhere across `rect` within
/// the rows `rows` (window coordinates), at any moment of its movement.
/// Left to right is ignored, which only ever widens the range.
pub fn extremes(rect: Rect, rows: Rangef, water: &Water) -> (Color32, Color32) {
    let colors = colors(water);
    let place = Place::new(rect);
    let scene = |y: f32| (y - place.origin.y) / place.scale;
    let (top, bottom) = (scene(rows.min), scene(rows.max));
    let mut candidates = Vec::new();
    // The gradient over these rows: its ends and any stop in between.
    let t = |y: f32| (y / H).clamp(0.0, 1.0);
    candidates.push(gradient_at(&colors.gradient, t(top)));
    candidates.push(gradient_at(&colors.gradient, t(bottom)));
    for (stop, color) in colors.gradient {
        if (t(top)..=t(bottom)).contains(&stop) {
            candidates.push(color);
        }
    }
    let gradient = candidates.clone();
    if top < BAND_REACHES {
        candidates.push(colors.band);
    }
    if top < LIGHT_REACHES {
        candidates.extend([colors.light, colors.bright, colors.strand]);
    }
    if top < BUBBLES_REACH {
        // A bubble over any of the water behind it.
        let bubble = mix(water.light, water.bottom, 0.55);
        candidates.extend(gradient.iter().map(|g| mix(*g, bubble, 0.55)));
    }
    let lightest = candidates
        .iter()
        .copied()
        .max_by(|a, b| luminance(*a).total_cmp(&luminance(*b)))
        .unwrap_or(water.top);
    let darkest = candidates
        .iter()
        .copied()
        .min_by(|a, b| luminance(*a).total_cmp(&luminance(*b)))
        .unwrap_or(water.bottom);
    (lightest, darkest)
}

/// Goes from 0 to 1 and back over `2 × period` seconds, easing at each end.
fn sway(time: f64, period: f64, offset: f64) -> f32 {
    let p = ((time + offset) / period).rem_euclid(2.0) as f32;
    let p = if p > 1.0 { 2.0 - p } else { p };
    p * p * (3.0 - 2.0 * p)
}

/// Maps scene points into the window: scaled to cover it, from the left
/// and centred vertically.
#[derive(Clone, Copy)]
struct Place {
    origin: Pos2,
    scale: f32,
}

impl Place {
    fn new(rect: Rect) -> Self {
        let scale = (rect.width() / W).max(rect.height() / H);
        Self {
            origin: pos2(rect.left(), rect.center().y - H * scale / 2.0),
            scale,
        }
    }
    fn at(&self, x: f32, y: f32) -> Pos2 {
        pos2(
            self.origin.x + x * self.scale,
            self.origin.y + y * self.scale,
        )
    }
}

/// Adds a filled outline to `mesh`, as a fan of triangles from its middle.
fn fill(mesh: &mut Mesh, outline: &[Pos2], color: Color32, map: impl Fn(Pos2) -> Pos2) {
    if outline.len() < 3 {
        return;
    }
    let sum = outline.iter().fold(Pos2::ZERO, |a, p| a + p.to_vec2());
    let center = map(sum / outline.len() as f32);
    let first = mesh.vertices.len() as u32;
    mesh.colored_vertex(center, color);
    for p in outline {
        mesh.colored_vertex(map(*p), color);
    }
    let n = outline.len() as u32;
    for i in 0..n {
        mesh.add_triangle(first, first + 1 + i, first + 1 + (i + 1) % n);
    }
}

/// The water filling `rect`, as it looks at `time` seconds.
pub fn shapes(rect: Rect, time: f64, water: &Water) -> Vec<Shape> {
    let scene = scene();
    let colors = colors(water);
    let place = Place::new(rect);
    let step = (time / STEP).floor().rem_euclid(3.0) as usize;
    // On narrow windows the funnel moves left so it stays in view.
    let aspect = rect.width() / rect.height().max(1.0);
    let funnel_shift = if aspect < 1.0 {
        -420.0
    } else if aspect < 1.5 {
        -200.0
    } else {
        0.0
    };

    let mut mesh = Mesh::default();

    // The gradient, as a strip of rows.
    let (left, right) = (place.at(0.0, 0.0).x, place.at(W, 0.0).x);
    let left = left.min(rect.left());
    let right = right.max(rect.right());
    for (i, (t, color)) in colors.gradient.iter().enumerate() {
        let y = place.at(0.0, t * H).y;
        let y = if i == 0 { y.min(rect.top()) } else { y };
        let y = if i + 1 == colors.gradient.len() {
            y.max(rect.bottom())
        } else {
            y
        };
        mesh.colored_vertex(pos2(left, y), *color);
        mesh.colored_vertex(pos2(right, y), *color);
        if i > 0 {
            let base = (i as u32 - 1) * 2;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 3, base + 2);
        }
    }

    // The band along the surface.
    let drift_a = -24.0 + 48.0 * sway(time, 9.0, 0.0);
    {
        let first = mesh.vertices.len() as u32;
        for p in &scene.band {
            mesh.colored_vertex(place.at(p.x + drift_a, -40.0), colors.band);
            mesh.colored_vertex(place.at(p.x + drift_a, p.y), colors.band);
        }
        for i in 0..scene.band.len().saturating_sub(1) as u32 {
            let a = first + i * 2;
            mesh.add_triangle(a, a + 1, a + 2);
            mesh.add_triangle(a + 1, a + 3, a + 2);
        }
    }

    for outline in &scene.surface[step] {
        fill(&mut mesh, outline, colors.light, |p| {
            place.at(p.x + drift_a, p.y)
        });
    }

    // The funnel: two swaying layers of light around a slower drift of
    // darker strands.
    let wob = |offset: f64| {
        let s = sway(time, 5.0, offset);
        (-12.0 + 24.0 * s, 0.97 + 0.06 * s, 0.75 + 0.25 * s)
    };
    let (dx, scale_y, opacity) = wob(0.0);
    for outline in &scene.funnel[step] {
        fill(
            &mut mesh,
            outline,
            colors.light.gamma_multiply(opacity),
            |p| place.at(p.x + dx + funnel_shift, p.y * scale_y),
        );
    }
    let drift_b = 18.0 - 36.0 * sway(time, 7.0, 0.0);
    for outline in &scene.strands {
        fill(&mut mesh, outline, colors.strand, |p| {
            place.at(p.x + drift_b + funnel_shift, p.y)
        });
    }
    let (dx, scale_y, opacity) = wob(2.5);
    let (dx, scale_y, opacity) = (-dx, 2.0 - scale_y, 1.75 - opacity);
    for outline in &scene.bright[step] {
        fill(
            &mut mesh,
            outline,
            colors.bright.gamma_multiply(opacity),
            |p| place.at(p.x + dx + funnel_shift, p.y * scale_y),
        );
    }

    // Bubbles, rising and fading at the top.
    let bubble_step = (time / BUBBLE_STEP).floor().rem_euclid(3.0) as usize;
    for bubble in &scene.bubbles {
        let phase = ((time + f64::from(bubble.delay)) / f64::from(bubble.duration)).fract() as f32;
        let risen = phase.powf(1.4) * bubble.rise;
        let opacity = if phase < 0.15 {
            phase / 0.15
        } else if phase > 0.8 {
            (1.0 - phase) / 0.2
        } else {
            1.0
        };
        let wiggle = -4.0 + 8.0 * sway(time, f64::from(bubble.wiggle), f64::from(bubble.delay));
        let color = colors.bubble.gamma_multiply(opacity);
        for outline in &bubble.frames[bubble_step] {
            fill(&mut mesh, outline, color, |p| {
                place.at(bubble.x + p.x + wiggle, bubble.y + p.y - risen)
            });
        }
    }

    vec![Shape::mesh(mesh)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::luminance;

    fn render(width: usize, height: usize, time: f64) -> Vec<[u8; 3]> {
        let ctx = eframe::egui::Context::default();
        let frame = crate::offscreen::Renderer::default().frame(
            &ctx,
            width,
            height,
            Color32::BLACK,
            |ui| {
                let rect = ui.ctx().content_rect();
                ui.painter().extend(shapes(rect, time, &Water::DEEP));
            },
        );
        frame.pixels
    }

    fn lum(p: [u8; 3]) -> f32 {
        luminance(Color32::from_rgb(p[0], p[1], p[2]))
    }

    #[test]
    fn the_water_is_bright_at_the_surface_and_deep_below() {
        let (w, h) = (320, 180);
        let pixels = render(w, h, 0.0);
        // Every pixel is painted.
        assert!(pixels.iter().all(|p| *p != [0, 0, 0]));
        let row = |y: usize| {
            pixels[y * w..(y + 1) * w]
                .iter()
                .map(|p| lum(*p))
                .sum::<f32>()
                / w as f32
        };
        assert!(row(2) > 0.5, "surface {}", row(2));
        assert!(row(h - 2) < 0.05, "depths {}", row(h - 2));
        assert!(row(h / 2) < row(h / 6));

        crate::offscreen::Frame {
            width: w,
            height: h,
            pixels,
        }
        .snapshot("water");
    }

    #[test]
    fn the_water_moves_but_stands_still_when_asked() {
        let still = render(160, 90, 0.0);
        assert_eq!(still, render(160, 90, 0.0));
        assert_ne!(still, render(160, 90, 1.3));
    }

    #[test]
    fn any_window_shape_is_covered() {
        for (w, h) in [(80, 400), (400, 60), (1, 1)] {
            assert!(render(w, h, 2.0).iter().all(|p| *p != [0, 0, 0]), "{w}×{h}");
        }
    }

    #[test]
    fn extremes_cover_every_pixel_the_water_paints() {
        let (w, h) = (240, 160);
        let rect = Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(w as f32, h as f32));
        for time in [0.0, 0.7, 1.9, 3.3, 8.8] {
            let pixels = render(w, h, time);
            for band in 0..16 {
                let rows = Rangef::new(band as f32 * 10.0, band as f32 * 10.0 + 10.0);
                let (light, dark) = extremes(rect, rows, &Water::DEEP);
                for y in band * 10..band * 10 + 10 {
                    for x in 0..w {
                        let [r, g, b] = pixels[y * w + x];
                        let lum = luminance(Color32::from_rgb(r, g, b));
                        // A little slack for how edges are blended.
                        assert!(lum <= luminance(light) + 0.01, "{time} {x},{y} too light");
                        assert!(lum >= luminance(dark) - 0.01, "{time} {x},{y} too dark");
                    }
                }
            }
        }
    }
}
