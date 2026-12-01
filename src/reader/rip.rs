//! "Rip the page out": a drag tears the page along a jagged line, leaving a paper stub at one
//! edge (the binding in dual mode, the edge pulled away from in single mode).
//! Purely visual; the book file is never touched.

use egui::{epaint::Vertex, Color32, Mesh, Painter, Pos2, Rect, Shape, TextureId, Vec2, pos2, vec2};

const STEPS: usize = 28;
/// Width of the paper stub left at the torn edge.
const STUB: f32 = 12.0;
/// Depth of the jagged tear.
const JAG: f32 = 9.0;

/// Edge of the page where the stub stays attached.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// Deterministic jitter in [0, 1) per step, so the tear doesn't flicker between frames.
fn jitter(k: usize) -> f32 {
    ((k as u64).wrapping_mul(2_654_435_761) % 1000) as f32 / 1000.0
}

/// Point `k` of the tear line (k = 0..=STEPS runs along the stub edge).
fn tear_point(rect: Rect, edge: Edge, k: usize) -> Pos2 {
    let t = k as f32 / STEPS as f32;
    let d = STUB + jitter(k) * JAG;
    match edge {
        Edge::Top => pos2(rect.left() + rect.width() * t, rect.top() + d),
        Edge::Bottom => pos2(rect.left() + rect.width() * t, rect.bottom() - d),
        Edge::Left => pos2(rect.left() + d, rect.top() + rect.height() * t),
        Edge::Right => pos2(rect.right() - d, rect.top() + rect.height() * t),
    }
}

/// Point `k` on the stub edge itself, or on the opposite edge.
fn edge_point(rect: Rect, edge: Edge, k: usize, opposite: bool) -> Pos2 {
    let t = k as f32 / STEPS as f32;
    let along_x = rect.left() + rect.width() * t;
    let along_y = rect.top() + rect.height() * t;
    match (edge, opposite) {
        (Edge::Top, false) | (Edge::Bottom, true) => pos2(along_x, rect.top()),
        (Edge::Bottom, false) | (Edge::Top, true) => pos2(along_x, rect.bottom()),
        (Edge::Left, false) | (Edge::Right, true) => pos2(rect.left(), along_y),
        (Edge::Right, false) | (Edge::Left, true) => pos2(rect.right(), along_y),
    }
}

/// Band of quads between two boundary lines `a(k)` and `b(k)`, vertices passed through `xf`.
fn band(tex: TextureId, rect: Rect, a: impl Fn(usize) -> Pos2, b: impl Fn(usize) -> Pos2, xf: impl Fn(Pos2) -> Pos2, color: Color32) -> Mesh {
    let mut m = Mesh::with_texture(tex);
    let uv = |p: Pos2| pos2((p.x - rect.left()) / rect.width(), (p.y - rect.top()) / rect.height());
    for k in 0..=STEPS {
        for p in [a(k), b(k)] {
            m.vertices.push(Vertex { pos: xf(p), uv: uv(p), color });
        }
        if k > 0 {
            let (p0, p1, q0, q1) = (2 * (k - 1) as u32, 2 * (k - 1) as u32 + 1, 2 * k as u32, 2 * k as u32 + 1);
            m.add_triangle(p0, q0, q1);
            m.add_triangle(p0, q1, p1);
        }
    }
    m
}

/// Draw one page mid-rip: the stub at `edge` stays put; the torn piece moves by `offset` and
/// turns by `angle` around `pivot`.
pub fn paint(painter: &Painter, tex: TextureId, rect: Rect, edge: Edge, offset: Vec2, angle: f32, pivot: Pos2) {
    let (sin, cos) = angle.sin_cos();
    let xf = |p: Pos2| {
        let d = p - pivot;
        pivot + vec2(d.x * cos - d.y * sin, d.x * sin + d.y * cos) + offset
    };
    let add = |m: Mesh| {
        if !m.indices.is_empty() {
            painter.add(Shape::mesh(m));
        }
    };
    let tear = |k| tear_point(rect, edge, k);
    let near = |k| edge_point(rect, edge, k, false);
    let far = |k| edge_point(rect, edge, k, true);
    add(band(tex, rect, near, tear, |p| p, Color32::WHITE));
    // Soft shadow under the lifted piece, then the piece itself.
    let shadow = band(TextureId::default(), rect, tear, far, |p| xf(p) + vec2(6.0, 10.0), Color32::from_black_alpha(90));
    add(Mesh { vertices: shadow.vertices.into_iter().map(|v| Vertex { uv: egui::epaint::WHITE_UV, ..v }).collect(), ..shadow });
    add(band(tex, rect, tear, far, xf, Color32::WHITE));
}

/// Tilt that follows the drag: sideways motion and pull distance both turn the piece a little.
pub fn angle_for(offset: Vec2, height: f32) -> f32 {
    offset.x * 0.0012 + offset.y.signum() * (offset.y.abs() / height).min(1.0) * 0.18
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tear_line_stays_near_its_edge() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 400.0));
        for k in 0..=STEPS {
            assert!((STUB..=STUB + JAG).contains(&tear_point(r, Edge::Top, k).y));
            assert!((400.0 - STUB - JAG..=400.0 - STUB).contains(&tear_point(r, Edge::Bottom, k).y));
            assert!((STUB..=STUB + JAG).contains(&tear_point(r, Edge::Left, k).x));
            assert!((100.0 - STUB - JAG..=100.0 - STUB).contains(&tear_point(r, Edge::Right, k).x));
        }
        assert_eq!(tear_point(r, Edge::Left, 3), tear_point(r, Edge::Left, 3), "stable between frames");
        assert_eq!(edge_point(r, Edge::Right, 0, false), pos2(100.0, 0.0));
        assert_eq!(edge_point(r, Edge::Right, STEPS, true), pos2(0.0, 400.0));
    }
}
