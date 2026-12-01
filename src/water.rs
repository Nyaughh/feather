//! Feather's animated water background, drawn with plain triangles.
//!
//! The look follows Kueori/Persona-Theme's deep-water backdrop: in a
//! 1600 × 900 frame scaled to cover the window from the left, a gradient
//! from bright cyan under the surface down to royal blue, a lighter band
//! along the surface, streaks of rippling light that gather into a funnel
//! under where the light comes in, and clusters of bubbles rising to the
//! surface. The ripples and bubbles step between three slightly different
//! drawings, like hand-drawn animation, while their layers drift and sway.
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
const FUNNEL_X: f32 = W * 0.72;
/// Each ripple drawing shows for this long before the next.
const STEP: f64 = 0.4;
/// Bubbles change shape faster.
const BUBBLE_STEP: f64 = 0.125;
/// How see-through the bubbles are.
const BUBBLE_ALPHA: f32 = 0.55;
/// Points worked out along each rounded corner of an outline.
const CURVE_POINTS: usize = 3;

/// A small, fixed random number generator, so the scene is the same each run.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (f64::from(self.0) / 4_294_967_296.0) as f32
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

/// The point `t` of the way along the curve from `a` to `b` that bends
/// towards `control`.
fn curve(a: Pos2, control: Pos2, b: Pos2, t: f32) -> Pos2 {
    let u = 1.0 - t;
    pos2(
        u * u * a.x + 2.0 * u * t * control.x + t * t * b.x,
        u * u * a.y + 2.0 * u * t * control.y + t * t * b.y,
    )
}

/// A smooth closed outline around `corners`: from the middle of each side
/// to the middle of the next, rounding the corner between.
fn rounded(corners: &[Pos2]) -> Vec<Pos2> {
    let n = corners.len();
    let middle = |i: usize| corners[i % n].lerp(corners[(i + 1) % n], 0.5);
    let mut out = Vec::with_capacity(n * CURVE_POINTS);
    for i in 0..n {
        let (from, corner, to) = (middle(i), corners[(i + 1) % n], middle(i + 1));
        out.extend(
            (0..CURVE_POINTS).map(|k| curve(from, corner, to, k as f32 / CURVE_POINTS as f32)),
        );
    }
    out
}

/// A ripple: long and thin, pointed at the ends, with wavy, uneven edges.
fn streak(rng: &mut Rng, s: Spot) -> Vec<Pos2> {
    let steps = 3 + (rng.next() * 3.0) as usize;
    let mut top = Vec::new();
    let mut bottom = Vec::new();
    for i in 1..steps {
        let u = i as f32 / steps as f32;
        let x = s.x - s.rx + u * s.rx * 2.0;
        let swell = (u * std::f32::consts::PI).sin().powf(0.7);
        let wave = rng.signed() * s.ry * 0.6;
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
    rounded(&outline)
}

/// A lumpy round blob, for a bubble.
fn blob(rng: &mut Rng, cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<Pos2> {
    let n = 6 + (rng.next() * 3.0) as usize;
    let corners: Vec<Pos2> = (0..n)
        .map(|i| {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            let k = 0.6 + rng.next() * 0.5;
            pos2(cx + a.cos() * rx * k, cy + a.sin() * ry * k)
        })
        .collect();
    rounded(&corners)
}

/// The same ripples drawn three ways, one for each animation step. The
/// first is the one shown when the water stands still.
fn frames(spots: &[Spot]) -> [Vec<Vec<Pos2>>; 3] {
    std::array::from_fn(|frame| {
        let mut rng = Rng(1000 + frame as u32 * 7919);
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

/// A cluster of bubbles that rises to the surface, fades there and starts
/// again below.
struct Bubble {
    x: f32,
    y: f32,
    /// How far it rises.
    rise: f32,
    /// Seconds from the bottom to the top.
    duration: f32,
    /// How far into its rise it is at time 0, in seconds.
    head_start: f32,
    /// Seconds for one sway from side to side.
    wiggle: f32,
    /// The cluster drawn three ways, around its own (0, 0).
    frames: [Vec<Vec<Pos2>>; 3],
}

/// Rounds to tenths, as the timings are written.
fn tenths(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn bubbles() -> Vec<Bubble> {
    let mut rng = Rng(7);
    (0..14u32)
        .map(|i| {
            let x = 450.0 + rng.next() * 1100.0;
            let y = 260.0 + rng.next() * 300.0;
            let rise = y - 70.0 - rng.next() * 40.0;
            let duration = tenths(3.0 + rng.next() * 2.5);
            let size = 6.0 + rng.next() * 8.0;
            // (x, y, size, squash) of each bubble in the cluster.
            let mut parts = vec![(0.0, 0.0, size, 0.75 + rng.next() * 0.3)];
            for k in 0..(rng.next() * 3.0) as usize {
                let dx = rng.signed() * size * 1.2;
                let dy = size * (1.3 + k as f32 * 1.1 + rng.next() * 0.6);
                parts.push((dx, dy, size * (0.4 + rng.next() * 0.4), 0.9));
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
            let head_start = tenths(rng.next() * duration);
            let wiggle = tenths(0.8 + rng.next() * 0.6);
            Bubble {
                x,
                y,
                rise,
                duration,
                head_start,
                wiggle,
                frames,
            }
        })
        .collect()
}

/// The lower edge of the lighter band along the surface, left to right: a
/// wavy line, dipping lower under the light.
fn band_edge() -> Vec<Pos2> {
    let mut rng = Rng(41);
    let mut at = pos2(W + 40.0, 40.0 + rng.next() * 30.0);
    let mut edge = vec![at];
    let mut x = W + 40.0;
    while x > -40.0 {
        let near_light = (x - FUNNEL_X).abs() < 360.0;
        let y = 30.0 + rng.next() * 50.0 + if near_light { 30.0 } else { 0.0 };
        let control = pos2(x - 40.0, y + rng.signed() * 18.0);
        let to = pos2(x - 80.0, y);
        edge.extend((1..=4).map(|k| curve(at, control, to, k as f32 / 4.0)));
        at = to;
        x -= 80.0;
    }
    edge.reverse();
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
        let [strands, _, _] = frames(&funnel_spots(5, 50, 230.0));
        Scene {
            surface: frames(&surface_spots(3, 60)),
            funnel: frames(&funnel_spots(11, 80, 290.0)),
            strands,
            bright: frames(&funnel_spots(17, 55, 190.0)),
            band: band_edge(),
            bubbles: bubbles(),
        }
    })
}

/// The colors the scene is painted in.
struct Colors {
    gradient: [(f32, Color32); 12],
    band: Color32,
    light: Color32,
    bright: Color32,
    strand: Color32,
    /// Before it's made see-through.
    bubble: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// The scene's own colors, for the water's default three.
const GRADIENT: [(f32, Color32); 12] = [
    (0.0, rgb(0x0ef0fc)),
    (0.11, rgb(0x1ae0f8)),
    (0.17, rgb(0x0b98fa)),
    (0.22, rgb(0x0985ed)),
    (0.28, rgb(0x0877da)),
    (0.33, rgb(0x0565cd)),
    (0.39, rgb(0x0258c3)),
    (0.5, rgb(0x0044be)),
    (0.61, rgb(0x0033b9)),
    (0.72, rgb(0x0023b5)),
    (0.83, rgb(0x0013b2)),
    (1.0, rgb(0x0003ad)),
];
const BAND: Color32 = rgb(0x3ff4ff);
const BRIGHT: Color32 = rgb(0xc8feff);
const STRAND: Color32 = rgb(0x1597ee);
const BUBBLE: Color32 = rgb(0x3d9df5);

fn colors(water: &Water) -> Colors {
    // Each color is the scene's own, moved by as much as a rough estimate
    // of it moves when the water's three colors change. With the default
    // three, that's exactly the scene's colors.
    let (top, bottom, light) = (water.top, water.bottom, water.light);
    let deep = Water::DEEP;
    let moved = |own: Color32, estimate: &dyn Fn(Color32, Color32, Color32) -> Color32| {
        let now = estimate(top, bottom, light);
        let was = estimate(deep.top, deep.bottom, deep.light);
        let channel =
            |o: u8, n: u8, w: u8| (i16::from(o) + i16::from(n) - i16::from(w)).clamp(0, 255) as u8;
        Color32::from_rgb(
            channel(own.r(), now.r(), was.r()),
            channel(own.g(), now.g(), was.g()),
            channel(own.b(), now.b(), was.b()),
        )
    };
    Colors {
        gradient: GRADIENT.map(|(t, own)| (t, moved(own, &|top, bottom, _| mix(top, bottom, t)))),
        band: moved(BAND, &|top, _, light| mix(top, light, 0.45)),
        light,
        bright: moved(BRIGHT, &|_, _, light| mix(light, Color32::WHITE, 0.55)),
        strand: moved(STRAND, &|top, bottom, _| mix(top, bottom, 0.3)),
        bubble: moved(BUBBLE, &|_, bottom, light| mix(light, bottom, 0.55)),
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

/// CSS's `cubic-bezier(x1, y1, x2, y2)` easing at `x`, from 0 to 1.
fn ease(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let at = |a: f32, b: f32, t: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
    };
    // Finds where along the curve x is, by halving.
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, (lo + hi) / 2.0)
}

/// CSS's `ease-in-out`.
fn ease_in_out(x: f32) -> f32 {
    ease(0.42, 0.0, 0.58, 1.0, x)
}

/// How far down (in the scene's 900) the ripples of light can reach, with
/// room for their sway.
const LIGHT_REACHES: f32 = 360.0;
/// How far down the lighter band along the surface reaches.
const BAND_REACHES: f32 = 140.0;
/// How far down bubbles can be.
const BUBBLES_REACH: f32 = 640.0;

/// The lightest and darkest the water can be anywhere across `rect` within
/// the rows `rows` (window coordinates), at any moment of its movement,
/// `frost` as [`shapes`] draws it. Left to right is ignored, which only
/// ever widens the range.
pub fn extremes(rect: Rect, rows: Rangef, water: &Water, frost: f32) -> (Color32, Color32) {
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
    let shown = 1.0 - frost.clamp(0.0, 1.0);
    if top < LIGHT_REACHES {
        // Faded ripples pile up where they overlap, which they do a lot, so
        // they can be about as light as the lightest of their colors.
        let [light, bright, strand] = [colors.light, colors.bright, colors.strand];
        candidates.push(Color32::from_rgb(
            light.r().max(bright.r()).max(strand.r()),
            light.g().max(bright.g()).max(strand.g()),
            light.b().max(bright.b()).max(strand.b()),
        ));
        candidates.push(strand);
    }
    if top < BUBBLES_REACH {
        // A bubble over any of the water behind it.
        candidates.extend(
            gradient
                .iter()
                .map(|g| mix(*g, colors.bubble, BUBBLE_ALPHA * shown)),
        );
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

/// Goes from 0 to 1 and back over `2 × period` seconds, easing in and out
/// at each end, `offset` seconds along.
fn sway(time: f64, period: f64, offset: f64) -> f32 {
    let p = ((time + offset) / period).rem_euclid(2.0) as f32;
    ease_in_out(if p > 1.0 { 2.0 - p } else { p })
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

/// The water filling `rect`, as it looks at `time` seconds. `frost`, from
/// 0 to 1, fades the ripples and bubbles, as frosted glass in front of them
/// would blur them away.
pub fn shapes(rect: Rect, time: f64, water: &Water, frost: f32) -> Vec<Shape> {
    let shown = 1.0 - frost.clamp(0.0, 1.0);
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
        fill(
            &mut mesh,
            outline,
            colors.light.gamma_multiply(shown),
            |p| place.at(p.x + drift_a, p.y),
        );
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
            colors.light.gamma_multiply(opacity * shown),
            |p| place.at(p.x + dx + funnel_shift, p.y * scale_y),
        );
    }
    let drift_b = 18.0 - 36.0 * sway(time, 7.0, 0.0);
    for outline in &scene.strands {
        fill(
            &mut mesh,
            outline,
            colors.strand.gamma_multiply(shown),
            |p| place.at(p.x + drift_b + funnel_shift, p.y),
        );
    }
    let (dx, scale_y, opacity) = wob(2.5);
    let (dx, scale_y, opacity) = (-dx, 2.0 - scale_y, 1.75 - opacity);
    for outline in &scene.bright[step] {
        fill(
            &mut mesh,
            outline,
            colors.bright.gamma_multiply(opacity * shown),
            |p| place.at(p.x + dx + funnel_shift, p.y * scale_y),
        );
    }

    // Bubbles, rising and fading at the top. They speed up as they rise.
    let rising = |x: f32| ease(0.4, 0.0, 0.8, 0.6, x);
    let bubble_step = (time / BUBBLE_STEP).floor().rem_euclid(3.0) as usize;
    for bubble in &scene.bubbles {
        let duration = f64::from(bubble.duration);
        let phase = ((time + f64::from(bubble.head_start)) / duration).rem_euclid(1.0) as f32;
        let risen = rising(phase) * bubble.rise;
        let opacity = if phase < 0.15 {
            rising(phase / 0.15)
        } else if phase > 0.8 {
            1.0 - rising((phase - 0.8) / 0.2)
        } else {
            1.0
        };
        let wiggle = -4.0 + 8.0 * sway(time, f64::from(bubble.wiggle), 0.0);
        let color = colors.bubble.gamma_multiply(BUBBLE_ALPHA * opacity * shown);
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
        render_frosted(width, height, time, 0.0)
    }

    fn render_frosted(width: usize, height: usize, time: f64, frost: f32) -> Vec<[u8; 3]> {
        let ctx = eframe::egui::Context::default();
        let frame = crate::offscreen::Renderer::default().frame(
            &ctx,
            width,
            height,
            Color32::BLACK,
            |ui| {
                let rect = ui.ctx().content_rect();
                ui.painter().extend(shapes(rect, time, &Water::DEEP, frost));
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
        for (time, frost) in [(0.0, 0.0), (0.7, 0.0), (1.9, 0.5), (3.3, 0.0), (8.8, 0.5)] {
            let pixels = render_frosted(w, h, time, frost);
            for band in 0..16 {
                let rows = Rangef::new(band as f32 * 10.0, band as f32 * 10.0 + 10.0);
                let (light, dark) = extremes(rect, rows, &Water::DEEP, frost);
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
