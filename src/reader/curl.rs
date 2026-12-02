//! 3D page curl. The leaf is a grid bent around a cylinder whose axis is perpendicular to the drag
//! direction, then projected orthographically. Front- and back-facing triangles are split into
//! separate meshes so the folded-over back is drawn on top with its own texture.
//!
//! Page-local coordinates: x runs from the spine (0) to the free edge (w), y from top (0) to bottom (h).
//! Right-to-left books mirror that on screen (spine on the right), so the same maths turns the left page.

use egui::{epaint::Vertex, Color32, Mesh, Painter, Pos2, Rect, Shape, TextureId, Vec2, pos2, vec2};
use std::f32::consts::PI;

const COLS: usize = 48;
const ROWS: usize = 72;

pub struct Leaf {
    /// Screen rect of the turning page.
    pub rect: Rect,
    pub front: TextureId,
    /// Texture printed on the back of the leaf (next spread's left page); `None` = blank paper
    /// with the front showing through faintly.
    pub back: Option<TextureId>,
    /// Right-to-left: the spine is the rect's right edge. Only positions mirror; the pictures don't.
    pub mirror: bool,
}

/// Bent position of a local point: (position, z height, normal z).
fn bend(p: Vec2, line: Vec2, n: Vec2, r: f32) -> (Vec2, f32, f32) {
    let d = (p - line).dot(n);
    if d <= 0.0 {
        (p, 0.0, 1.0)
    } else if d < PI * r {
        let t = d / r;
        (p - n * d + n * (r * t.sin()), r * (1.0 - t.cos()), t.cos())
    } else {
        (p - n * d + n * (PI * r - d), 2.0 * r, -1.0)
    }
}

/// Distance from the curl line to the grabbed corner so that the corner lands on the pointer.
fn corner_depth(pull: f32, r: f32) -> f32 {
    let f = |d: f32| if d < PI * r { d - r * (d / r).sin() } else { 2.0 * d - PI * r };
    let (mut lo, mut hi) = (0.0f32, pull / 2.0 + PI * r + 1.0);
    for _ in 0..40 {
        let mid = (lo + hi) / 2.0;
        if f(mid) < pull { lo = mid } else { hi = mid }
    }
    (lo + hi) / 2.0
}

/// Keep the pointer where a real leaf hinged at the spine could reach.
pub fn clamp_pointer(corner: Vec2, p: Vec2, w: f32, h: f32) -> Vec2 {
    let near = vec2(0.0, corner.y);
    let far = vec2(0.0, h - corner.y);
    let mut p = p;
    if (p - near).length() > w {
        p = near + (p - near).normalized() * w;
    }
    let diag = (w * w + h * h).sqrt();
    if (p - far).length() > diag {
        p = far + (p - far).normalized() * diag;
    }
    p
}

/// Progress of a turn in [0, 1] from where the grabbed corner currently is.
pub fn progress(p: Vec2, w: f32) -> f32 {
    ((w - p.x) / (2.0 * w)).clamp(0.0, 1.0)
}

/// Draw the curling leaf, plus the shadow it casts on the page revealed underneath.
pub fn paint(painter: &Painter, leaf: &Leaf, corner: Vec2, pointer: Vec2) {
    let (w, h) = (leaf.rect.width(), leaf.rect.height());
    let pointer = clamp_pointer(corner, pointer, w, h);
    let pull = (corner - pointer).length();
    let to_screen = |p: Vec2| {
        let x = if leaf.mirror { leaf.rect.right() - p.x } else { leaf.rect.left() + p.x };
        pos2(x, leaf.rect.top() + p.y)
    };
    let uv = |p: Vec2| {
        let u = (p.x / w).clamp(0.0, 1.0);
        let u = if leaf.mirror { 1.0 - u } else { u };
        pos2(u, (p.y / h).clamp(0.0, 1.0))
    };
    if pull < 0.5 {
        let mut m = Mesh::with_texture(leaf.front);
        m.add_rect_with_uv(leaf.rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        painter.add(Shape::mesh(m));
        return;
    }
    let n = (corner - pointer) / pull;
    let r = (w * 0.10).max(6.0) * (1.0 - 0.6 * progress(pointer, w));
    let line = corner - n * corner_depth(pull, r);

    // Grid, bent.
    let mut grid = Vec::with_capacity((COLS + 1) * (ROWS + 1));
    for j in 0..=ROWS {
        for i in 0..=COLS {
            let p = vec2(w * i as f32 / COLS as f32, h * j as f32 / ROWS as f32);
            let (q, _z, nz) = bend(p, line, n, r);
            let d = (p - line).dot(n);
            grid.push((p, q, nz, d));
        }
    }
    let idx = |i: usize, j: usize| j * (COLS + 1) + i;

    // Shadow cast onto the revealed page: darkest at the fold, fading away from it.
    let mut shadow = Mesh::default();
    for &(p, _, _, d) in &grid {
        let a = if d > 0.0 { (1.0 - d / (PI * r * 2.5)).clamp(0.0, 1.0) * 0.55 } else { 0.0 };
        shadow.colored_vertex(to_screen(p), Color32::from_black_alpha((a * 255.0) as u8));
    }

    let mut front = Mesh::with_texture(leaf.front);
    let mut paper = Mesh::default();
    let mut back = Mesh::with_texture(leaf.back.unwrap_or(leaf.front));
    for &(p, q, nz, d) in &grid {
        let pos = to_screen(q);
        // Lambert shading from the bent normal, plus a soft crease shadow just before the fold.
        let crease = if d > -r && d <= 0.0 { 1.0 - 0.18 * (1.0 + d / r) } else { 1.0 };
        let lf = ((0.55 + 0.45 * nz.max(0.0)) * crease * 255.0) as u8;
        front.vertices.push(Vertex { pos, uv: uv(p), color: Color32::from_gray(lf) });
        let lb = ((0.72 + 0.28 * (-nz).max(0.0)) * 255.0) as u8;
        paper.colored_vertex(pos, Color32::from_gray(lb));
        let back_uv = { let u = uv(p); pos2(1.0 - u.x, u.y) };
        let color = if leaf.back.is_some() {
            Color32::from_gray(lb)
        } else {
            let a = (lb as f32 * 0.12) as u8; // show-through of the front, premultiplied
            Color32::from_rgba_premultiplied(a, a, a, a)
        };
        back.vertices.push(Vertex { pos, uv: back_uv, color });
    }
    for j in 0..ROWS {
        for i in 0..COLS {
            let (a, b, c, d) = (idx(i, j), idx(i + 1, j), idx(i + 1, j + 1), idx(i, j + 1));
            for [x, y, z] in [[a, b, c], [a, c, d]] {
                shadow.add_triangle(x as u32, y as u32, z as u32);
                // Per-triangle facing keeps the fold silhouette smooth.
                let nz = grid[x].2 + grid[y].2 + grid[z].2;
                let targets: &mut [&mut Mesh] = if nz >= 0.0 { &mut [&mut front] } else { &mut [&mut paper, &mut back] };
                for m in targets.iter_mut() {
                    m.add_triangle(x as u32, y as u32, z as u32);
                }
            }
        }
    }
    // egui-wgpu rejects meshes without indices (e.g. no back-facing triangles yet).
    for m in [shadow, front, paper, back] {
        if !m.indices.is_empty() {
            painter.add(Shape::mesh(m));
        }
    }
}

pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Screen position to page-local coordinates (see the module docs; `mirror` for right-to-left).
pub fn local_of(rect: Rect, pos: Pos2, mirror: bool) -> Vec2 {
    let x = if mirror { rect.right() - pos.x } else { pos.x - rect.left() };
    vec2(x, pos.y - rect.top())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grabbed_corner_lands_on_pointer() {
        let (w, h) = (400.0, 600.0);
        let corner = vec2(w, h);
        for pointer in [vec2(300.0, 560.0), vec2(120.0, 500.0), vec2(-150.0, 580.0)] {
            let pointer = clamp_pointer(corner, pointer, w, h);
            let pull = (corner - pointer).length();
            let n = (corner - pointer) / pull;
            let r = 30.0;
            let line = corner - n * corner_depth(pull, r);
            let (q, _, _) = bend(corner, line, n, r);
            assert!((q - pointer).length() < 1.0, "corner at {q:?}, pointer {pointer:?}");
        }
    }

    #[test]
    fn mirrored_leaf_has_its_spine_on_the_right() {
        let rect = Rect::from_min_size(pos2(100.0, 0.0), vec2(400.0, 600.0));
        assert_eq!(local_of(rect, pos2(500.0, 10.0), true), vec2(0.0, 10.0));
        assert_eq!(local_of(rect, pos2(100.0, 10.0), true), vec2(400.0, 10.0));
        assert_eq!(local_of(rect, pos2(100.0, 10.0), false), vec2(0.0, 10.0));
    }

    #[test]
    fn points_behind_the_line_stay_flat() {
        let (q, z, nz) = bend(vec2(10.0, 10.0), vec2(200.0, 0.0), vec2(1.0, 0.0), 20.0);
        assert_eq!((q, z, nz), (vec2(10.0, 10.0), 0.0, 1.0));
    }
}
