//! Reading-spot light over the pages: sun with cloud shadows drifting by (beach), shade with dappled
//! sunlight swaying in the wind (meadow), or a sunny clearing in the woods with sun shafts.
//! Soft shapes are radial-gradient meshes; egui has no blur.

use egui::{pos2, vec2, Color32, Mesh, Painter, Pos2, Rect, Vec2};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Ambience {
    #[default]
    Off,
    Beach,
    Meadow,
    Woods,
}

/// Wind strength around 0 (-1.6..1.6): a slow sway plus gusts, shared so the whole canopy moves together.
pub fn wind(t: f32) -> f32 {
    (t * 0.6).sin() + 0.5 * (t * 1.7 + 1.3).sin() + 0.25 * (t * 3.1).sin() * (t * 0.23).sin().max(0.0)
}

/// Added light (premultiplied with zero alpha blends additively): it brightens the page, where a
/// translucent warm colour would only tint white paper darker.
fn light(r: f32, g: f32, b: f32, strength: f32) -> Color32 {
    let k = strength.clamp(0.0, 1.0);
    Color32::from_rgba_premultiplied((r * k) as u8, (g * k) as u8, (b * k) as u8, 0)
}

/// Sun spots through leaves: they sway with the wind (outer twigs more) and flicker as leaves pass.
fn dapples(m: &mut Mesh, rect: Rect, t: f32, count: u32, alpha: f32) {
    let (w, h) = (rect.width(), rect.height());
    let wind = wind(t);
    for i in 0..count {
        let depth = rand(i, 1);
        let base = pos2(rect.left() + w * (rand(i, 2) * 1.2 - 0.1), rect.top() + h * (rand(i, 3) * 1.2 - 0.1));
        let flutter = (t * (2.0 + 3.0 * rand(i, 4)) + rand(i, 5) * 6.0).sin();
        let sway = vec2(wind * (6.0 + 22.0 * depth) + flutter * 3.0, wind * 4.0 * depth + flutter * 2.0);
        let r = w * (0.025 + 0.06 * rand(i, 6));
        let k = alpha / 255.0 * (0.55 + 0.45 * (t * (1.0 + rand(i, 7)) + rand(i, 8) * 9.0).sin());
        blob(m, base + sway, vec2(r, r * (0.7 + 0.5 * rand(i, 9))), light(255.0, 236.0, 170.0, k));
    }
}

/// Big soft patches of leaf shade, heavier toward the edges, swaying slowly with the wind. No
/// branch shapes: just the out-of-focus shade of a canopy overhead.
fn canopy_shade(m: &mut Mesh, rect: Rect, t: f32) {
    let (w, h) = (rect.width(), rect.height());
    let wind = wind(t);
    for i in 0..9u32 {
        // Alternate sides, so the middle of the page stays the sunniest.
        let x = if i % 2 == 0 { rand(i, 1) * 0.35 } else { 0.65 + rand(i, 1) * 0.35 };
        let c = pos2(rect.left() + w * x, rect.top() + h * rand(i, 2));
        let drift = vec2(wind * (8.0 + 10.0 * rand(i, 3)), (t * 0.3 + i as f32).sin() * 4.0);
        let r = vec2(w * (0.22 + 0.18 * rand(i, 4)), h * (0.12 + 0.12 * rand(i, 5)));
        let breathe = 1.0 + 0.08 * (t * 0.4 + rand(i, 6) * 6.0).sin();
        blob(m, c + drift, r * breathe, Color32::from_rgba_unmultiplied(10, 26, 8, 70));
    }
}

/// Slanted beams of sunlight from the top, shimmering as the canopy moves.
fn sun_shafts(m: &mut Mesh, rect: Rect, t: f32) {
    let w = rect.width();
    let slant = w * 0.35;
    for i in 0..3u32 {
        let x = rect.left() + w * (0.15 + 0.3 * i as f32 + 0.1 * rand(i, 1)) + wind(t) * 4.0;
        let half = w * (0.04 + 0.05 * rand(i, 2));
        let shimmer = 0.6 + 0.4 * (t * (0.7 + 0.5 * rand(i, 3)) + i as f32 * 2.0).sin();
        let strength = 0.25 * shimmer;
        let base = m.vertices.len() as u32;
        // Top edge across the beam (clear, bright, clear), then the same lower down and slanted.
        for (y, dx, fade) in [(rect.top(), 0.0, 1.0), (rect.bottom(), slant, 0.35)] {
            let mid = light(255.0, 236.0, 170.0, strength * fade);
            m.colored_vertex(pos2(x + dx - half, y), Color32::TRANSPARENT);
            m.colored_vertex(pos2(x + dx, y), mid);
            m.colored_vertex(pos2(x + dx + half * 1.6, y), Color32::TRANSPARENT);
        }
        for (a, b2, c) in [(0, 1, 4), (0, 4, 3), (1, 2, 5), (1, 5, 4)] {
            m.add_triangle(base + a, base + b2, base + c);
        }
    }
}

/// Fixed pseudo-random value in 0..1 for (`i`, `salt`), so the scene is the same every frame.
fn rand(i: u32, salt: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

/// Soft ellipse: `color` at the centre fading to nothing at the rim.
fn blob(m: &mut Mesh, c: Pos2, r: Vec2, color: Color32) {
    const N: u32 = 20;
    let base = m.vertices.len() as u32;
    m.colored_vertex(c, color);
    for k in 0..N {
        let a = k as f32 / N as f32 * std::f32::consts::TAU;
        m.colored_vertex(c + vec2(a.cos() * r.x, a.sin() * r.y), Color32::TRANSPARENT);
    }
    for k in 0..N {
        m.add_triangle(base, base + 1 + k, base + 1 + (k + 1) % N);
    }
}

/// Paint the light over `rect` (the pages) at time `t` seconds.
pub fn paint(painter: &Painter, rect: Rect, kind: Ambience, t: f64) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let (w, h) = (rect.width(), rect.height());
    let t = t as f32;
    let mut m = Mesh::default();
    match kind {
        Ambience::Off => return,
        Ambience::Beach => {
            // Bright warm sun on the paper.
            painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(255, 214, 150, 22));
            // Clouds: clusters of soft shadows drifting left to right, spaced so one is always crossing.
            const CLOUDS: u32 = 5;
            let span = w * 2.0;
            let speed = w / 25.0; // a page width every 25 s
            for cloud in 0..CLOUDS {
                let slot = (cloud as f32 + 0.5 * rand(cloud, 2)) / CLOUDS as f32;
                let x0 = (slot * span + t * speed) % span - w * 0.5;
                let y0 = rect.top() + h * (rand(cloud, 3) * 1.2 - 0.1);
                let size = w * (0.35 + 0.35 * rand(cloud, 4));
                for puff in 0..5 {
                    let off = vec2((rand(cloud * 8 + puff, 5) - 0.5) * size * 1.4, (rand(cloud * 8 + puff, 6) - 0.5) * size * 0.6);
                    // Puffs breathe slowly as the cloud changes shape.
                    let grow = 1.0 + 0.15 * (t * 0.2 + puff as f32 * 1.7 + cloud as f32).sin();
                    let r = vec2(size * 0.55, size * 0.4) * (0.6 + 0.4 * rand(cloud * 8 + puff, 7)) * grow;
                    blob(&mut m, pos2(rect.left() + x0, y0) + off, r, Color32::from_black_alpha(55));
                }
            }
        }
        Ambience::Meadow => {
            // Under a tree: cool green shade with sun dapples moving as the branches sway.
            painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(10, 30, 8, 70));
            dapples(&mut m, rect, t, 42, 40.0);
        }
        Ambience::Woods => {
            // Golden sunlight on the page, soft canopy shade drifting over parts of it, shimmering
            // shafts and sun spots between the leaves.
            painter.rect_filled(rect, 0.0, light(255.0, 200.0, 90.0, 0.07));
            canopy_shade(&mut m, rect, t);
            sun_shafts(&mut m, rect, t);
            dapples(&mut m, rect, t, 22, 75.0);
        }
    }
    painter.add(egui::Shape::mesh(m));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_is_stable_and_in_range() {
        for i in 0..200 {
            let v = rand(i, 3);
            assert!((0.0..=1.0).contains(&v));
            assert_eq!(v, rand(i, 3), "same value every frame");
        }
        assert_ne!(rand(1, 3), rand(2, 3));
    }

    /// Render each scene over a plain page to PNGs in $AMBIENT_PREVIEW (a folder), to look at by eye.
    /// `AMBIENT_PREVIEW=dir cargo test preview -- --ignored`
    #[test]
    #[ignore]
    fn preview() {
        let Ok(dir) = std::env::var("AMBIENT_PREVIEW") else { return };
        let (pw, ph) = (700u32, 1000u32);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(pw as f32, ph as f32));
        let ctx = egui::Context::default();
        for kind in [Ambience::Beach, Ambience::Meadow, Ambience::Woods] {
            for t in [3.0, 7.0] {
                let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| paint(ui.painter(), rect, kind, t));
                out.textures_delta.clear();
                let prims = ctx.tessellate(out.shapes, 1.0);
                // Paper with grey comic panels.
                let mut img = image::RgbImage::from_fn(pw, ph, |x, y| {
                    let panel = (x % 340 > 20 && x % 340 < 320) && (y % 320 > 20 && y % 320 < 300) && (x / 40 + y / 60) % 3 == 0;
                    if panel { image::Rgb([150, 150, 160]) } else { image::Rgb([244, 240, 230]) }
                });
                for p in prims {
                    let egui::epaint::Primitive::Mesh(mesh) = p.primitive else { continue };
                    for tri in mesh.indices.chunks(3) {
                        let v = [mesh.vertices[tri[0] as usize], mesh.vertices[tri[1] as usize], mesh.vertices[tri[2] as usize]];
                        let (x0, x1) = (v.iter().map(|v| v.pos.x).fold(f32::MAX, f32::min).max(0.0), v.iter().map(|v| v.pos.x).fold(f32::MIN, f32::max).min(pw as f32 - 1.0));
                        let (y0, y1) = (v.iter().map(|v| v.pos.y).fold(f32::MAX, f32::min).max(0.0), v.iter().map(|v| v.pos.y).fold(f32::MIN, f32::max).min(ph as f32 - 1.0));
                        let area = (v[1].pos - v[0].pos).x * (v[2].pos - v[0].pos).y - (v[1].pos - v[0].pos).y * (v[2].pos - v[0].pos).x;
                        if area.abs() < 1e-6 {
                            continue;
                        }
                        for y in y0 as u32..=y1 as u32 {
                            for x in x0 as u32..=x1 as u32 {
                                let q = pos2(x as f32 + 0.5, y as f32 + 0.5);
                                let w0 = ((v[1].pos - q).x * (v[2].pos - q).y - (v[1].pos - q).y * (v[2].pos - q).x) / area;
                                let w1 = ((v[2].pos - q).x * (v[0].pos - q).y - (v[2].pos - q).y * (v[0].pos - q).x) / area;
                                let w2 = 1.0 - w0 - w1;
                                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                                    continue;
                                }
                                let c = |i: usize| v[0].color[i] as f32 * w0 + v[1].color[i] as f32 * w1 + v[2].color[i] as f32 * w2;
                                let a = c(3) / 255.0;
                                let px = img.get_pixel_mut(x, y);
                                for i in 0..3 {
                                    px[i] = (c(i) + px[i] as f32 * (1.0 - a)).clamp(0.0, 255.0) as u8; // premultiplied over
                                }
                            }
                        }
                    }
                }
                img.save(format!("{dir}/{kind:?}_{t}.png")).unwrap();
            }
        }
    }

    /// Both scenes put visible, moving shapes on the page.
    #[test]
    fn scenes_draw_and_move() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let draw = |kind, t| {
            let mut out = ctx.run_ui(Default::default(), |ui| paint(ui.painter(), rect, kind, t));
            out.textures_delta.clear();
            let mut verts = Vec::new();
            for s in out.shapes {
                if let egui::Shape::Mesh(m) = s.shape {
                    verts.extend(m.vertices.iter().filter(|v| v.color != Color32::TRANSPARENT && rect.contains(v.pos)).map(|v| v.pos));
                }
            }
            verts
        };
        for kind in [Ambience::Beach, Ambience::Meadow, Ambience::Woods] {
            for t in (0..120).step_by(3) {
                let (a, b) = (draw(kind, t as f64), draw(kind, t as f64 + 1.0));
                assert!(!a.is_empty(), "{kind:?} has shade on the page at {t} s");
                assert_ne!(a, b, "{kind:?} moves over time");
            }
        }
    }
}
