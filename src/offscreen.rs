//! Draws egui frames into a pixel buffer, without a window or a GPU, so
//! tests can look at what the app paints.
//!
//! It is a plain triangle rasterizer: no anti-aliasing beyond what egui's
//! own meshes carry, and textures are sampled at the nearest texel. That is
//! plenty to check colors, layering and transparency.

use eframe::egui::{
    self, Color32, ColorImage, ImageData, Pos2, Rect, TextureId, epaint::Primitive, pos2,
};
use std::collections::HashMap;

/// The pixels of a frame, top row first.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[u8; 3]>,
}

impl Frame {
    pub fn at(&self, x: usize, y: usize) -> [u8; 3] {
        self.pixels[y.min(self.height - 1) * self.width + x.min(self.width - 1)]
    }

    /// The average color over a rectangle of pixels.
    pub fn average(&self, rect: Rect) -> Color32 {
        let (mut sum, mut n) = ([0f32; 3], 0f32);
        for y in rect.top() as usize..rect.bottom() as usize {
            for x in rect.left() as usize..rect.right() as usize {
                let p = self.at(x, y);
                for k in 0..3 {
                    sum[k] += f32::from(p[k]);
                }
                n += 1.0;
            }
        }
        let n = n.max(1.0);
        Color32::from_rgb((sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8)
    }

    /// Saves it as a PNG in `$FEATHER_SNAPSHOT_DIR`, if that is set, to look at.
    pub fn snapshot(&self, name: &str) {
        let Some(dir) = std::env::var_os("FEATHER_SNAPSHOT_DIR") else {
            return;
        };
        let mut image = image::RgbImage::new(self.width as u32, self.height as u32);
        for (i, p) in self.pixels.iter().enumerate() {
            image.put_pixel(
                (i % self.width) as u32,
                (i / self.width) as u32,
                image::Rgb(*p),
            );
        }
        image
            .save(std::path::Path::new(&dir).join(format!("{name}.png")))
            .unwrap();
    }
}

/// Keeps the textures egui has asked for between frames.
#[derive(Default)]
pub struct Renderer {
    textures: HashMap<TextureId, ColorImage>,
}

impl Renderer {
    /// Runs one frame of `ctx` at `width` × `height` points (one pixel each)
    /// and paints it over `clear`.
    pub fn frame(
        &mut self,
        ctx: &egui::Context,
        width: usize,
        height: usize,
        clear: Color32,
        run: impl FnMut(&mut egui::Ui),
    ) -> Frame {
        self.frame_with(ctx, width, height, clear, Vec::new(), run)
    }

    /// The same, with input for the frame: pointer moves and clicks inside
    /// this context only. Nothing reaches the system or any real window.
    pub fn frame_with(
        &mut self,
        ctx: &egui::Context,
        width: usize,
        height: usize,
        clear: Color32,
        events: Vec<egui::Event>,
        run: impl FnMut(&mut egui::Ui),
    ) -> Frame {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(width as f32, height as f32),
            )),
            focused: false,
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, run);
        let updates = std::mem::take(&mut output.textures_delta.set);
        for (id, delta) in updates
            .into_iter()
            .flat_map(|(id, deltas)| deltas.into_iter().map(move |d| (id, d)))
        {
            let ImageData::Color(image) = delta.image;
            match delta.pos {
                None => {
                    self.textures.insert(id, (*image).clone());
                }
                Some([x0, y0]) => {
                    if let Some(target) = self.textures.get_mut(&id) {
                        let w = target.size[0];
                        for y in 0..image.size[1] {
                            for x in 0..image.size[0] {
                                target.pixels[(y0 + y) * w + x0 + x] =
                                    image.pixels[y * image.size[0] + x];
                            }
                        }
                    }
                }
            }
        }
        for id in std::mem::take(&mut output.textures_delta.free) {
            self.textures.remove(&id);
        }
        let primitives = ctx.tessellate(output.shapes, 1.0);
        let mut pixels = vec![[clear.r(), clear.g(), clear.b()]; width * height];
        for primitive in primitives {
            let Primitive::Mesh(mesh) = primitive.primitive else {
                continue;
            };
            let clip = primitive.clip_rect.intersect(Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(width as f32, height as f32),
            ));
            let texture = self.textures.get(&mesh.texture_id);
            for tri in mesh.indices.chunks(3) {
                let v = [0, 1, 2].map(|k| &mesh.vertices[tri[k] as usize]);
                fill_triangle(&mut pixels, width, clip, v, texture);
            }
        }
        Frame {
            width,
            height,
            pixels,
        }
    }
}

fn fill_triangle(
    pixels: &mut [[u8; 3]],
    width: usize,
    clip: Rect,
    v: [&egui::epaint::Vertex; 3],
    texture: Option<&ColorImage>,
) {
    let (a, b, c) = (v[0].pos, v[1].pos, v[2].pos);
    let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    if area.abs() < 1e-6 {
        return;
    }
    let min_x = a.x.min(b.x).min(c.x).max(clip.left()).floor().max(0.0) as usize;
    let max_x = a.x.max(b.x).max(c.x).min(clip.right()).ceil().max(0.0) as usize;
    let min_y = a.y.min(b.y).min(c.y).max(clip.top()).floor().max(0.0) as usize;
    let max_y = a.y.max(b.y).max(c.y).min(clip.bottom()).ceil().max(0.0) as usize;
    for y in min_y..max_y {
        for x in min_x..max_x {
            // A hair off the pixel's center, so a pixel exactly on the edge
            // two triangles share is painted by one of them, not both (what
            // a GPU's fill rule does).
            let p = pos2(x as f32 + 0.5 + 1.0 / 1024.0, y as f32 + 0.5 + 1.0 / 2048.0);
            if !clip.contains(p) {
                continue;
            }
            let w0 = ((b.x - p.x) * (c.y - p.y) - (b.y - p.y) * (c.x - p.x)) / area;
            let w1 = ((c.x - p.x) * (a.y - p.y) - (c.y - p.y) * (a.x - p.x)) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let lerp = |get: fn(&Color32) -> u8| {
                w0 * f32::from(get(&v[0].color))
                    + w1 * f32::from(get(&v[1].color))
                    + w2 * f32::from(get(&v[2].color))
            };
            let mut color = [
                lerp(Color32::r),
                lerp(Color32::g),
                lerp(Color32::b),
                lerp(Color32::a),
            ];
            if let Some(texture) = texture {
                let u = w0 * v[0].uv.x + w1 * v[1].uv.x + w2 * v[2].uv.x;
                let t = w0 * v[0].uv.y + w1 * v[1].uv.y + w2 * v[2].uv.y;
                let [tw, th] = texture.size;
                let tx = ((u * tw as f32) as usize).min(tw.saturating_sub(1));
                let ty = ((t * th as f32) as usize).min(th.saturating_sub(1));
                let texel = texture.pixels[ty * tw + tx];
                let texel = [texel.r(), texel.g(), texel.b(), texel.a()];
                for k in 0..4 {
                    color[k] = color[k] * f32::from(texel[k]) / 255.0;
                }
            }
            // Premultiplied: source + destination × (1 − α).
            let px = &mut pixels[y * width + x];
            let alpha = color[3] / 255.0;
            for k in 0..3 {
                px[k] = (color[k] + f32::from(px[k]) * (1.0 - alpha))
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
}
