use super::*;
use epaint::{ClippedPrimitive, Primitive, Vertex};

#[derive(Default)]
pub struct Atlas {
    width: usize,
    alpha: Vec<u8>,
}
impl Atlas {
    pub fn update(&mut self, delta: TexturesDelta) {
        for (id, part) in delta.set {
            if id != TextureId::default() {
                continue;
            }
            let ImageData::Font(image) = part.image else {
                continue;
            };
            let [w, h] = image.size;
            if part.pos.is_none() {
                self.width = w;
                self.alpha.resize(w * h, 0);
            }
            let [x, y] = part.pos.unwrap_or_default();
            let mut pixels = image.srgba_pixels(None);
            for line in y..y + h {
                let start = line * self.width + x;
                for value in &mut self.alpha[start..start + w] {
                    *value = pixels.next().unwrap().a();
                }
            }
        }
    }
    pub fn draw(&self, pixels: &mut [u32], width: usize, scale: f32, meshes: &[ClippedPrimitive]) {
        if self.width == 0 {
            return;
        }
        let screen = Rect::from_min_size(
            Pos2::ZERO,
            vec2(width as f32, (pixels.len() / width) as f32),
        );
        let tex = vec2(self.width as f32, (self.alpha.len() / self.width) as f32);
        for item in meshes {
            let Primitive::Mesh(mesh) = &item.primitive else {
                continue;
            };
            let clip = Rect::from_min_max(
                (item.clip_rect.min * scale).round(),
                (item.clip_rect.max * scale).round(),
            )
            .intersect(screen);
            if !clip.is_positive() {
                continue;
            }
            let mut idx = &mesh.indices[..];
            while idx.len() >= 3 {
                let [a, b, c] = [idx[0], idx[1], idx[2]].map(|i| mesh.vertices[i as usize]);
                if idx.len() >= 6
                    && idx[3] == idx[2]
                    && idx[4] == idx[1]
                    && a.pos.y == b.pos.y
                    && a.pos.x == c.pos.x
                    && a.uv != b.uv
                {
                    let d = mesh.vertices[idx[5] as usize];
                    let origin = (a.pos * scale).round();
                    let r = Rect::from_min_max(origin, (d.pos * scale).round()).intersect(clip);
                    if r.is_positive() {
                        let uv = (a.uv.to_vec2() * tex).round() + (r.min - origin);
                        let color = pack(a.color);
                        let len = r.width() as usize;
                        for y in 0..r.height() as usize {
                            let dst = (r.top() as usize + y) * width + r.left() as usize;
                            let src = (uv.y as usize + y) * self.width + uv.x as usize;
                            if let Some(alpha) = self.alpha.get(src..src + len) {
                                for (out, &mask) in pixels[dst..dst + len].iter_mut().zip(alpha) {
                                    if mask != 0 {
                                        let opacity = mask as u32 + 1;
                                        let alpha = (a.color.a() as u32 + 1) * opacity >> 8;
                                        *out = scale_color(color, opacity)
                                            + scale_color(*out, 256 - alpha);
                                    }
                                }
                            }
                        }
                    }
                    idx = &idx[6..];
                } else {
                    triangle(pixels, width, scale, clip, [a, b, c]);
                    idx = &idx[3..];
                }
            }
        }
        for pixel in pixels {
            *pixel |= 0xff000000;
        }
    }
}
fn pack(c: Color32) -> u32 {
    u32::from_be_bytes([0, c.r(), c.g(), c.b()])
}
fn scale_color(rgb: u32, alpha: u32) -> u32 {
    (((rgb & 0xff00ff) * alpha >> 8) & 0xff00ff) | (((rgb & 0xff00) * alpha >> 8) & 0xff00)
}
fn triangle(pixels: &mut [u32], width: usize, scale: f32, clip: Rect, vertices: [Vertex; 3]) {
    let [a, b, c] = vertices.map(|v| v.pos * scale);
    let mut r = Rect::from_two_pos(a, b);
    r.extend_with(c);
    let r = r.intersect(clip);
    if !r.is_positive() {
        return;
    }
    let cross = |u: Vec2, v: Vec2| u.x * v.y - u.y * v.x;
    let area = cross(b - a, c - a);
    if area.abs() < 0.0001 {
        return;
    }
    let solid = vertices.iter().all(|v| v.color == vertices[0].color);
    let color = pack(vertices[0].color);
    let alpha = vertices[0].color.a();
    let edge = |p: f32| (p - 0.5).ceil() as usize;
    for y in edge(r.top())..edge(r.bottom()) {
        let cy = y as f32 + 0.5;
        let mut left = r.right();
        let mut right = r.left();
        for (p, q) in [(a, b), (b, c), (c, a)] {
            if (p.y <= cy) != (q.y <= cy) {
                let x = p.x + (q.x - p.x) * (cy - p.y) / (q.y - p.y);
                left = left.min(x);
                right = right.max(x);
            }
        }
        let x0 = edge(left.max(r.left()));
        let x1 = edge(right.min(r.right()));
        if x0 >= x1 {
            continue;
        }
        let dst = &mut pixels[y * width + x0..y * width + x1];
        if solid && alpha == 255 {
            dst.fill(color);
            continue;
        }
        for (i, out) in dst.iter_mut().enumerate() {
            let (fg, opacity) = if solid {
                (color, alpha)
            } else {
                let delta = pos2((x0 + i) as f32 + 0.5, cy) - a;
                let u = cross(delta, c - a) / area;
                let v = cross(b - a, delta) / area;
                let channel = |k: usize| {
                    ((1. - u - v) * vertices[0].color[k] as f32
                        + u * vertices[1].color[k] as f32
                        + v * vertices[2].color[k] as f32)
                        .round() as u8
                };
                (
                    u32::from_be_bytes([0, channel(0), channel(1), channel(2)]),
                    channel(3),
                )
            };
            if opacity == 0 {
                continue;
            }
            *out = fg + scale_color(*out, 255 - opacity as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_glyphs_preserve_the_background_and_use_the_cached_atlas() {
        let ctx = Context::default();
        let mut atlas = Atlas::default();
        let mut pixels = vec![0; 120 * 48];
        let bg = 0xff000000 | pack(palette().bg);
        for _ in 0..3 {
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(120., 48.))),
                    ..Default::default()
                },
                |ctx| {
                    let p = ctx.layer_painter(LayerId::background());
                    p.rect_filled(ctx.screen_rect(), 0., palette().bg);
                    p.with_clip_rect(Rect::from_min_max(pos2(15., 0.), pos2(70., 48.)))
                        .text(
                            pos2(0., 24.),
                            Align2::LEFT_CENTER,
                            "Hello Yomu",
                            code_font(),
                            palette().text,
                        );
                },
            );
            let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
            atlas.update(out.textures_delta);
            atlas.draw(&mut pixels, 120, 1., &meshes);
            assert!(pixels
                .chunks_exact(120)
                .any(|row| row[15..70].iter().any(|&p| p != bg)));
            assert!(pixels
                .chunks_exact(120)
                .all(|row| row[..15].iter().chain(&row[70..]).all(|&p| p == bg)));
        }
    }
}
