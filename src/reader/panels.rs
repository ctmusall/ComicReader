//! Panel detection for panel-by-panel reading: recursive XY-cut on the gutters the page margin reaches, then framed
//! panels inside what's left (insets over a splash), then reading order.

use egui::{Rect, pos2};

/// Width pages are shrunk to before looking for gutters.
const WORK_W: u32 = 400;

/// Panels of a page in reading order, as fractions of the page (0..1): left to right, then right to left. Empty when there
/// aren't at least two (full-bleed art, splash pages): show the whole page.
pub fn detect(img: &image::RgbaImage) -> [Vec<Rect>; 2] {
    let (w, h) = img.dimensions();
    if w < 16 || h < 16 {
        return Default::default();
    }
    let small = image::imageops::thumbnail(img, WORK_W.min(w), (h as u64 * WORK_W.min(w) as u64 / w as u64).max(1) as u32);
    let (w, h) = small.dimensions();
    let luma: Vec<u8> = small.pixels().map(|p| ((p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10) as u8).collect();
    let found = find(&luma, w as usize, h as usize);
    [false, true].map(|rtl| fractions(&order(found.clone(), rtl, h as usize), w as usize, h as usize))
}

fn fractions(found: &[Bounds], w: usize, h: usize) -> Vec<Rect> {
    found.iter().map(|&(x0, y0, x1, y1)| Rect::from_min_max(pos2(x0 as f32 / w as f32, y0 as f32 / h as f32), pos2(x1 as f32 / w as f32, y1 as f32 / h as f32))).collect()
}

#[cfg(test)]
fn detect_luma(luma: &[u8], w: usize, h: usize, rtl: bool) -> Vec<Rect> {
    fractions(&order(find(luma, w, h), rtl, h), w, h)
}

/// The page's panels, in no particular order; none when there aren't at least two.
fn find(luma: &[u8], w: usize, h: usize) -> Vec<Bounds> {
    // Gutter colour: the most common shade along the page border (white on most comics, black on some). Not the average:
    // a scanned edge line or art bleeding off one side would drag it away from the gutters. A band, not the outermost
    // line: a scan line along one edge would be all of it.
    let band = (w.min(h) / 50).max(1);
    let border: Vec<u8> = (0..h)
        .flat_map(|y| (0..w).filter(move |&x| x < band || x >= w - band || y < band || y >= h - band).map(move |x| luma[y * w + x]))
        .collect();
    let mut buckets = [(0u32, 0u32); 16];
    for &p in &border {
        let b = &mut buckets[p as usize / 16];
        (b.0, b.1) = (b.0 + 1, b.1 + p as u32);
    }
    let (n, sum) = buckets.into_iter().max_by_key(|b| b.0).unwrap_or_default();
    let bg = (sum / n.max(1)) as i32;
    // Pages that mix white and black gutters show both along their border.
    let share = |f: fn(u8) -> bool| border.iter().filter(|&&p| f(p)).count() * 10 >= border.len();
    let (white, black) = (share(|p| p > 215), share(|p| p < 40));
    // Gutters run round most of the page: art crossing a gutter can be cut through (see `split`). Not on covers and
    // splash pages, whose art runs off the edges.
    let gutter = |p: u8| (p as i32 - bg).abs() < 40 || (white && p > 215) || (black && p < 40);
    // Real gutters are near white or near black; a flat-coloured cover background isn't one.
    let framed = border.iter().filter(|&&p| gutter(p) && !(40..=215).contains(&p)).count() * 2 >= border.len();
    // Gutters reach the page margin. Gutter-coloured pixels it can't reach are inside panels (white sky, a sheet, a
    // balloon): ink, so no cut runs through them.
    let mut reach = vec![false; w * h];
    let mut stack: Vec<usize> = (0..w * h).filter(|&i| (i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1) && gutter(luma[i])).collect();
    for &i in &stack {
        reach[i] = true;
    }
    while let Some(i) = stack.pop() {
        let (x, y) = (i % w, i / w);
        for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
            if ok && !reach[j] && gutter(luma[j]) {
                reach[j] = true;
                stack.push(j);
            }
        }
    }
    // A gutter that art closes off at both ends (a figure in front of it) is still one: thin and long, where a white sky
    // or a balloon is a blob.
    let mut seen = reach.clone();
    for start in 0..w * h {
        if seen[start] || !gutter(luma[start]) {
            continue;
        }
        let (mut part, mut stack) = (vec![start], vec![start]);
        seen[start] = true;
        let (mut x0, mut y0, mut x1, mut y1) = (start % w, start / w, start % w, start / w);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w, i + 1), (y > 0, i.wrapping_sub(w)), (y + 1 < h, i + w)] {
                if ok && !seen[j] && gutter(luma[j]) {
                    seen[j] = true;
                    part.push(j);
                    stack.push(j);
                }
            }
        }
        let (bw, bh) = (x1 + 1 - x0, y1 + 1 - y0);
        let thin_long = (bw <= w / 25 && bh >= h / 8) || (bh <= h / 25 && bw >= w / 8);
        if thin_long {
            for i in part {
                reach[i] = true;
            }
        }
    }
    let ink = if (100 - bg).abs() >= 40 { 100 } else { 170 };
    let inked: Vec<u8> = luma.iter().zip(&reach).map(|(&p, &r)| if r || !gutter(p) { p } else { ink }).collect();
    let cut = Cut { luma: &inked, raw: luma, w, h, bg, white, black, framed };
    let mut out = Vec::new();
    cut.split((0, 0, w, h), &[], 0, true, &mut out);
    // No gutters to cut along: perhaps panels set over a splash, whose frames still show. Not on a double-page spread
    // (one picture across both pages), nor on a long webtoon strip, which scrolls.
    let found = if out.len() >= 2 { out } else if h > w && h < w * 3 { cut.insets((0, 0, w, h)) } else { Vec::new() };
    // Slivers of art bleeding off the page's edge, left beside the panels: not panels.
    let found: Vec<Bounds> = found.into_iter().filter(|b| (b.2 - b.0) * (b.3 - b.1) * 30 >= w * h || !(b.0 == 0 || b.1 == 0 || b.2 == w || b.3 == h)).collect();
    let whole = |b: &Bounds| (b.2 - b.0) * (b.3 - b.1) * 10 >= w * h * 9;
    if found.len() < 2 || found.iter().any(whole) {
        return Vec::new();
    }
    found
}

/// Reading order: split the panels into groups no panel straddles (a little overlap allowed), rows top to bottom first,
/// else columns left to right (right to left with `rtl`), and order each group the same way. Panels laid out so no line
/// separates them (a pinwheel) read by their tops.
fn order(mut panels: Vec<Bounds>, rtl: bool, h: usize) -> Vec<Bounds> {
    if panels.len() < 2 {
        return panels;
    }
    let tol = h / 10;
    // A line at `at` along an axis splits the panels when each lies on one side of it but for `tol` at most.
    let groups = |span: &dyn Fn(&Bounds) -> (usize, usize), panels: &[Bounds]| -> Option<Vec<Vec<Bounds>>> {
        let mut edges: Vec<usize> = panels.iter().flat_map(|p| [span(p).0, span(p).1]).collect();
        edges.sort();
        edges.dedup();
        let mut best: Option<(usize, usize)> = None;
        for &at in &edges {
            let straddle = panels.iter().map(|p| {
                let (a, b) = span(p);
                if a < at && at < b { (at - a).min(b - at) } else { 0 }
            }).max().unwrap_or(0);
            let (before, after) = panels.iter().partition::<Vec<&Bounds>, _>(|p| {
                let (a, b) = span(p);
                (a + b) / 2 < at
            });
            if straddle <= tol && !before.is_empty() && !after.is_empty() && best.is_none_or(|(s, _)| straddle < s) {
                best = Some((straddle, at));
            }
        }
        let (_, at) = best?;
        let (a, b): (Vec<Bounds>, Vec<Bounds>) = panels.iter().partition(|p| {
            let (a, b) = span(p);
            (a + b) / 2 < at
        });
        Some(vec![a, b])
    };
    if let Some(rows) = groups(&|p| (p.1, p.3), &panels) {
        return rows.into_iter().flat_map(|g| order(g, rtl, h)).collect();
    }
    if let Some(mut cols) = groups(&|p| (p.0, p.2), &panels) {
        if rtl {
            cols.reverse();
        }
        return cols.into_iter().flat_map(|g| order(g, rtl, h)).collect();
    }
    panels.sort_by_key(|p| (p.1, if rtl { usize::MAX - p.2 } else { p.0 }));
    panels
}

/// Ways to look for the cuts between panels, in the order `split` tries them.
enum Pass {
    /// Horizontal/vertical gutters; up to this percentage of a gutter line may be art.
    Straight(usize),
    /// Gutters that art crosses on one side only (see `open_cuts`).
    Open,
    /// Border lines between panels drawn edge to edge (see `line_cuts`).
    Lines,
    /// Slanted gutters (see `tilted`).
    Tilted(usize),
}

/// A region's bounding box: (x0, y0, x1, y1), ends exclusive.
type Bounds = (usize, usize, usize, usize);

/// One side of a slanted gutter: pixels with `a·x + b·y + c >= 0`.
#[derive(Clone, Copy)]
struct Plane {
    a: f32,
    b: f32,
    c: f32,
}

/// A piece of the page: its bounding box, cut down to the pixels on the inner side of every slanted gutter around it.
type Part = (Bounds, Vec<Plane>);

struct Cut<'a> {
    /// The page with gutter-coloured pixels the margin can't reach inked (see `find`).
    luma: &'a [u8],
    /// The page as it is: for drawn lines.
    raw: &'a [u8],
    w: usize,
    h: usize,
    bg: i32,
    /// White / black also count as gutter (each covers a tenth of the border or more).
    white: bool,
    black: bool,
    /// Most of the page border is gutter.
    framed: bool,
}

impl Cut<'_> {
    /// A line of pixels is gutter when almost all of it (a speck of ink doesn't count) is the page's gutter colour, or
    /// white or black on pages that mix them.
    /// `ink`: the percentage of the line that may be art (1 normally; more when art crosses gutters, see `split`).
    /// A line with no pixels in the region is blank too.
    fn blank(&self, pixels: impl Iterator<Item = u8>, ink: usize) -> bool {
        let (mut n, mut off_bg, mut off_white, mut off_black) = (0, 0, 0, 0);
        for p in pixels {
            n += 1;
            off_bg += ((p as i32 - self.bg).abs() >= 40) as usize;
            off_white += (p <= 215) as usize;
            off_black += (p >= 40) as usize;
        }
        let most = |off: usize| off * 100 <= n * ink;
        most(off_bg) || (self.white && most(off_white)) || (self.black && most(off_black))
    }

    fn inside(planes: &[Plane], x: usize, y: usize) -> bool {
        planes.iter().all(|p| p.a * x as f32 + p.b * y as f32 + p.c >= 0.0)
    }

    fn row_blank(&self, y: usize, x0: usize, x1: usize, planes: &[Plane], ink: usize) -> bool {
        self.blank((x0..x1).filter(|&x| Self::inside(planes, x, y)).map(|x| self.luma[y * self.w + x]), ink)
    }

    fn col_blank(&self, x: usize, y0: usize, y1: usize, planes: &[Plane], ink: usize) -> bool {
        self.blank((y0..y1).filter(|&y| Self::inside(planes, x, y)).map(|y| self.luma[y * self.w + x]), ink)
    }

    /// Runs of non-gutter lines between gutters at least `min_gap` thick: the bands a region splits into.
    fn bands(blank: impl Iterator<Item = bool>, start: usize, min_gap: usize) -> Vec<(usize, usize)> {
        let mut bands = Vec::new();
        let (mut band_start, mut gap) = (None::<usize>, 0);
        let mut end = start;
        for (i, b) in blank.enumerate() {
            let i = start + i;
            end = i + 1;
            if b {
                gap += 1;
                if gap == min_gap
                    && let Some(s) = band_start.take()
                {
                    bands.push((s, i + 1 - min_gap));
                }
            } else {
                gap = 0;
                band_start.get_or_insert(i);
            }
        }
        if let Some(s) = band_start {
            bands.push((s, end));
        }
        bands
    }

    /// `lines`: border-line cuts allowed (see `line_cuts`): only where no gutter was found above, since inside a panel
    /// a long straight edge is art (a crosshair, a horizon, a logo).
    #[allow(clippy::too_many_arguments)]
    fn split(&self, (x0, y0, x1, y1): Bounds, planes: &[Plane], depth: u32, lines: bool, out: &mut Vec<Bounds>) {
        // Too small to be a panel: a caption scrap, a page number, noise.
        if x1 - x0 < self.w / 12 || y1 - y0 < self.h / 20 {
            return;
        }
        // Clean gutters first. A region that big that doesn't split is usually panels with art crossing their gutters
        // (a figure bursting out, a sword tip): try again letting a gutter line be partly art. Then border lines between
        // panels drawn edge to edge, then slanted gutters (rarest).
        let big = self.framed && (x1 - x0) * (y1 - y0) * 6 >= self.w * self.h;
        // Slants only on light gutters: on black-gutter pages a slanted line finds "gutters" through dark night skies.
        let passes: &[Pass] = if big && self.bg < 128 {
            &[Pass::Straight(1), Pass::Straight(8), Pass::Straight(20), Pass::Lines, Pass::Open]
        } else if big {
            &[Pass::Straight(1), Pass::Straight(8), Pass::Straight(20), Pass::Lines, Pass::Tilted(1), Pass::Tilted(8), Pass::Tilted(20), Pass::Open]
        } else {
            &[Pass::Straight(1), Pass::Lines]
        };
        for pass in passes {
            if depth >= 8 {
                break;
            }
            let (ink, cut) = match *pass {
                Pass::Straight(ink) => (ink, self.cuts((x0, y0, x1, y1), planes, ink, false)),
                Pass::Tilted(ink) => (ink, self.cuts((x0, y0, x1, y1), planes, ink, true)),
                Pass::Lines if lines && (x1 - x0) * (y1 - y0) * 8 >= self.w * self.h => {
                    (1, self.line_cuts(x0, y0, x1, y1).map(|parts| (parts.into_iter().map(|b| (b, planes.to_vec())).collect(), false)))
                }
                Pass::Lines => continue,
                Pass::Open => (100, self.open_cuts((x0, y0, x1, y1), planes)),
            };
            // The loosest cut must leave real panels, not slivers (a title box on an ad, a caption).
            // Slanted cuts too: a slight tilt finds thin "gutters" in lettering and spray.
            let loose = ink > 8 || matches!(pass, Pass::Tilted(_) | Pass::Open);
            let sizable = |p: &Part| !loose || (p.0.2 - p.0.0 >= self.w / 5 && p.0.3 - p.0.1 >= self.h / 8);
            let Some((parts, _)) = cut.filter(|c| c.0.iter().all(sizable)) else { continue };
            let mut found = Vec::new();
            for (bounds, planes) in parts {
                // Border lines only where no gutter was found above.
                self.split(bounds, &planes, depth + 1, matches!(pass, Pass::Lines), &mut found);
            }
            // Beside panels cut free of crossing art lie scraps of that art (a shoulder, a sleeve): not panels.
            if matches!(pass, Pass::Open) {
                let scraps = found.iter().filter(|p| p.2 - p.0 < self.w / 6 || p.3 - p.1 < self.h / 10).count();
                if found.len() - scraps >= 2 {
                    found.retain(|p| p.2 - p.0 >= self.w / 6 && p.3 - p.1 >= self.h / 10);
                }
            }
            // A guess (border lines, slants) that leaves one panel or none was wrong: try the next.
            if found.len() < 2 && !matches!(pass, Pass::Straight(_)) {
                continue;
            }
            // A slanted strip's box can be big while the strip is thin: judge what it leaves.
            // Nor may its panels mostly cover each other (a slant through lightning, not between panels).
            let area = |p: &Bounds| (p.2 - p.0) * (p.3 - p.1);
            let overlap = |a: &Bounds, b: &Bounds| a.2.min(b.2).saturating_sub(a.0.max(b.0)) * a.3.min(b.3).saturating_sub(a.1.max(b.1));
            if matches!(pass, Pass::Tilted(_))
                && (!found.iter().all(|p| p.2 - p.0 >= self.w / 5 && p.3 - p.1 >= self.h / 8)
                    || found.iter().enumerate().any(|(i, a)| found[i + 1..].iter().any(|b| overlap(a, b) * 2 > area(a).min(area(b)))))
            {
                continue;
            }
            out.extend(found);
            return;
        }
        // One panel: trimmed to its content.
        let rows = Self::bands((y0..y1).map(|y| self.row_blank(y, x0, x1, planes, 1)), y0, 2);
        let (y0, y1) = (rows.first().map_or(y0, |r| r.0), rows.last().map_or(y1, |r| r.1));
        let cols = Self::bands((x0..x1).map(|x| self.col_blank(x, y0, y1, planes, 1)), x0, 2);
        let (x0, x1) = (cols.first().map_or(x0, |c| c.0), cols.last().map_or(x1, |c| c.1));
        if x1 > x0 && y1 > y0 && x1 - x0 >= self.w / 12 && y1 - y0 >= self.h / 20 {
            out.push((x0, y0, x1, y1));
        }
    }

    /// Framed panels inside a big piece (insets over a splash, panels set into a bigger one): rectangles whose four sides
    /// are drawn lines. Then what's left of the piece, when that's a sizable stretch of it. Just the piece without frames.
    fn insets(&self, (x0, y0, x1, y1): Bounds) -> Vec<Bounds> {
        let (w, h, l) = (self.w, self.h, self.raw);
        // A line pixel: a thin stripe lighter or darker than both sides, or a sharp step across it.
        let line = |far0: u8, near0: u8, at: u8, near1: u8, far1: u8| {
            let (f0, at, f1) = (far0 as i32, at as i32, far1 as i32);
            (at - f0 > 20 && at - f1 > 20) || (f0 - at > 20 && f1 - at > 20) || (near0 as i32 - near1 as i32).abs() > 30
        };
        let (mut hl, mut vl) = (vec![false; w * h], vec![false; w * h]);
        for y in 2..h - 2 {
            for x in 2..w - 2 {
                let i = y * w + x;
                hl[i] = line(l[i - 2 * w], l[i - w], l[i], l[i + w], l[i + 2 * w]);
                vl[i] = line(l[i - 2], l[i - 1], l[i], l[i + 1], l[i + 2]);
            }
        }
        // A line wanders a pixel up or down along its length (a slight tilt, a scan): thicken it across.
        let thick = |m: &[bool], step: usize| -> Vec<bool> { (0..w * h).map(|i| m[i] || (i >= step && m[i - step]) || (i + step < w * h && m[i + step])).collect() };
        let (hl, vl) = (thick(&hl, w), thick(&vl, 1));
        // Line pixels counted down each column and along each row, for a side's coverage at a glance.
        let (mut down, mut along) = (vec![0u32; w * (h + 1)], vec![0u32; (w + 1) * h]);
        for y in 0..h {
            for x in 0..w {
                down[(y + 1) * w + x] = down[y * w + x] + vl[y * w + x] as u32;
                along[y * (w + 1) + x + 1] = along[y * (w + 1) + x] + hl[y * w + x] as u32;
            }
        }
        let column = |x: usize, a: usize, b: usize| (down[b * w + x] - down[a * w + x]) * 100 >= (b - a) as u32 * 85;
        let row = |y: usize, a: usize, b: usize| (along[y * (w + 1) + b] - along[y * (w + 1) + a]) * 100 >= (b - a) as u32 * 85;
        // Horizontal runs of line pixels (gaps of a few pixels bridged) long enough to edge a panel.
        let mut runs = Vec::new();
        for y in y0.max(2)..y1.min(h - 2) {
            let (mut start, mut last) = (None::<usize>, 0);
            for x in x0..=x1 {
                if x < x1 && hl[y * w + x] {
                    if let Some(s) = start
                        && x > last + 6
                    {
                        if last + 1 - s >= w / 6 {
                            runs.push((y, s, last + 1));
                        }
                        start = None;
                    }
                    start.get_or_insert(x);
                    last = x;
                }
            }
            if let Some(s) = start
                && last + 1 - s >= w / 6
            {
                runs.push((y, s, last + 1));
            }
        }
        // A top run and a bottom run, joined at both ends by lines down: the outermost such columns within the stretch
        // the two runs share, the frame's sides.
        let mut frames: Vec<Bounds> = Vec::new();
        for (i, &(ya, a0, a1)) in runs.iter().enumerate() {
            for &(yb, b0, b1) in &runs[i + 1..] {
                let (o0, o1) = (a0.max(b0), a1.min(b1));
                if yb < ya + h / 10 || o1 < o0 + w / 6 {
                    continue;
                }
                let third = (o1 - o0) / 3;
                let Some(left) = (o0.saturating_sub(4)..o0 + third).find(|&x| column(x, ya, yb)) else { continue };
                let Some(right) = (o1 - third..(o1 + 4).min(w)).rev().find(|&x| column(x, ya, yb)) else { continue };
                let f = (left, ya, right + 1, yb + 1);
                let near = |g: &Bounds| f.0.abs_diff(g.0) <= 6 && f.1.abs_diff(g.1) <= 6 && f.2.abs_diff(g.2) <= 6 && f.3.abs_diff(g.3) <= 6;
                if f.2 >= f.0 + w / 6
                    && (f.3 - f.1) * (f.2 - f.0) * 100 < (x1 - x0) * (y1 - y0) * 85
                    && row(ya, f.0, f.2)
                    && row(yb, f.0, f.2)
                    && !frames.iter().any(near)
                {
                    frames.push(f);
                }
            }
        }
        // Outermost frames only (a frame drawn inside a panel is its art); of two that cross, the bigger.
        let area = |b: &Bounds| (b.2 - b.0) * (b.3 - b.1);
        let overlap = |a: &Bounds, b: &Bounds| a.2.min(b.2).saturating_sub(a.0.max(b.0)) * a.3.min(b.3).saturating_sub(a.1.max(b.1));
        frames.sort_by_key(|f| std::cmp::Reverse(area(f)));
        let mut kept: Vec<Bounds> = Vec::new();
        for f in frames {
            if kept.iter().all(|k| overlap(k, &f) * 5 < area(&f)) {
                kept.push(f);
            }
        }
        if kept.is_empty() {
            return vec![(x0, y0, x1, y1)];
        }
        // What's left: the longest stretch of rows the frames mostly leave free, then of columns within it (or columns
        // first, whichever leaves more). Kept when it's big and mostly free (the splash round the insets).
        let covered = |x: usize, y: usize| kept.iter().any(|k| k.0 <= x && x < k.2 && k.1 <= y && y < k.3);
        let longest_free = |range: std::ops::Range<usize>, free: &dyn Fn(usize) -> bool| {
            let (mut best, mut start) = ((range.start, range.start), None);
            for i in range.clone().chain([range.end]) {
                if i < range.end && free(i) {
                    start.get_or_insert(i);
                } else if let Some(s) = start.take()
                    && i - s > best.1 - best.0
                {
                    best = (s, i);
                }
            }
            best
        };
        let rows_free = |b: Bounds| longest_free(b.1..b.3, &|y| (b.0..b.2).filter(|&x| covered(x, y)).count() * 2 <= b.2 - b.0);
        let cols_free = |b: Bounds| longest_free(b.0..b.2, &|x| (b.1..b.3).filter(|&y| covered(x, y)).count() * 2 <= b.3 - b.1);
        let rows_first = {
            let (a, b) = rows_free((x0, y0, x1, y1));
            let (c, d) = cols_free((x0, a, x1, b));
            (c, a, d, b)
        };
        let cols_first = {
            let (c, d) = cols_free((x0, y0, x1, y1));
            let (a, b) = rows_free((c, y0, d, y1));
            (c, a, d, b)
        };
        let rest = if area(&rows_first) >= area(&cols_first) { rows_first } else { cols_first };
        let free = (rest.0..rest.2).flat_map(|x| (rest.1..rest.3).map(move |y| (x, y))).filter(|&(x, y)| !covered(x, y)).count();
        if area(&rest) * 8 >= w * h && free * 10 >= area(&rest) * 6 {
            kept.push(rest);
        }
        kept
    }

    /// The pieces a region splits into along border lines: rows where nearly every pixel is dark or sits on a sharp
    /// change from the pixels above to those below (columns likewise, left/right). Lines near the region's edge are
    /// its own frame, not a cut.
    fn line_cuts(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Option<Vec<Bounds>> {
        let edge = |a: u8, b: u8, at: u8| at < 40 || (a as i32 - b as i32).abs() > 40;
        // Border lines are thin: a long run of "lines" is a gradient or texture. Cuts closer than `min` to the last one
        // (or to the region's edge) would leave a sliver, not a panel.
        let lines = |from: usize, to: usize, min: usize, len: usize, hit: &dyn Fn(usize, usize) -> bool| {
            let mut cuts = vec![from];
            let mut run = None;
            for i in from + 2..to.saturating_sub(2) {
                if (0..len).filter(|&j| hit(i, j)).count() * 100 >= len * 85 {
                    run.get_or_insert(i);
                    continue;
                }
                if let Some(s) = run.take()
                    && i - s <= min / 4
                    && (s + i) / 2 >= cuts[cuts.len() - 1] + min
                    && (s + i) / 2 + min <= to
                {
                    cuts.push((s + i) / 2);
                }
            }
            cuts.push(to);
            cuts.windows(2).map(|p| (p[0], p[1])).collect::<Vec<_>>()
        };
        let l = self.raw;
        let w = self.w;
        let rows = lines(y0, y1, self.h / 8, x1 - x0, &|y, j| {
            let x = x0 + j;
            edge(l[(y - 2) * w + x], l[(y + 2) * w + x], l[y * w + x])
        });
        if rows.len() > 1 {
            return Some(rows.into_iter().map(|(a, b)| (x0, a, x1, b)).collect());
        }
        let cols = lines(x0, x1, self.w / 5, y1 - y0, &|x, j| {
            let y = y0 + j;
            edge(l[y * w + x - 2], l[y * w + x + 2], l[y * w + x])
        });
        if cols.len() < 2 {
            return None;
        }
        Some(cols.into_iter().map(|(a, b)| (a, y0, b, y1)).collect())
    }

    /// Gutters that art (a figure standing in front of two panels) crosses at one end: thin runs of lines that are
    /// gutter from one side of the region for at least half its width (rows; columns likewise from the top or bottom).
    /// A panel's white inside doesn't count: its frame stops the run, and white sky is thicker than a gutter.
    fn open_cuts(&self, (x0, y0, x1, y1): Bounds, planes: &[Plane]) -> Option<(Vec<Part>, bool)> {
        let gutter = |p: u8| (p as i32 - self.bg).abs() < 40 || (self.white && p > 215) || (self.black && p < 40);
        let open = |line: &mut dyn Iterator<Item = u8>, len: usize| {
            let px: Vec<u8> = line.collect();
            let from_start = px.iter().take_while(|&&p| gutter(p)).count();
            let from_end = px.iter().rev().take_while(|&&p| gutter(p)).count();
            from_start.max(from_end) * 2 >= len
        };
        // Runs of open lines between `min` and `max` thick, away from the region's ends: cut through their middle.
        let pieces = |flags: Vec<bool>, start: usize, min: usize, max: usize| {
            let mut cuts = vec![start];
            let mut i = 0;
            while i < flags.len() {
                let run = flags[i..].iter().take_while(|&&f| f).count();
                if run >= min && run <= max && i > 0 && i + run < flags.len() {
                    cuts.push(start + i + run / 2);
                }
                i += run.max(1);
            }
            cuts.push(start + flags.len());
            cuts.windows(2).map(|c| (c[0], c[1])).collect::<Vec<_>>()
        };
        let l = self.luma;
        let w = self.w;
        let rows: Vec<bool> = (y0..y1).map(|y| open(&mut (x0..x1).filter(|&x| Self::inside(planes, x, y)).map(|x| l[y * w + x]), x1 - x0)).collect();
        let rows = pieces(rows, y0, (self.h / 250).max(2), self.h / 25);
        if rows.len() > 1 {
            return Some((rows.into_iter().map(|(a, b)| ((x0, a, x1, b), planes.to_vec())).collect(), false));
        }
        let cols: Vec<bool> = (x0..x1).map(|x| open(&mut (y0..y1).filter(|&y| Self::inside(planes, x, y)).map(|y| l[y * w + x]), y1 - y0)).collect();
        let cols = pieces(cols, x0, (self.w / 250).max(2), self.w / 25);
        if cols.len() < 2 {
            return None;
        }
        Some((cols.into_iter().map(|(a, b)| ((a, y0, b, y1), planes.to_vec())).collect(), true))
    }

    /// The pieces a region splits into across its gutters: rows top to bottom if it has horizontal gutters, else columns
    /// in reading order (the flag: columns). None when it has neither. `tilt`: slanted gutters instead.
    fn cuts(&self, (x0, y0, x1, y1): Bounds, planes: &[Plane], ink: usize, tilt: bool) -> Option<(Vec<Part>, bool)> {
        if tilt {
            if let Some(rows) = self.tilted((x0, y0, x1, y1), planes, ink, false) {
                return Some((rows, false));
            }
            let cols = self.tilted((x0, y0, x1, y1), planes, ink, true)?;
            return Some((cols, true));
        }
        // Thin gutters exist (a few px at this size); a line only counts when nearly all of it is gutter colour.
        let rows = Self::bands((y0..y1).map(|y| self.row_blank(y, x0, x1, planes, ink)), y0, (self.h / 250).max(2));
        if rows.len() > 1 {
            return Some((rows.into_iter().map(|(a, b)| ((x0, a, x1, b), planes.to_vec())).collect(), false));
        }
        let (y0, y1) = rows.first().copied().unwrap_or((y0, y1));
        if y1 <= y0 {
            return None;
        }
        let cols = Self::bands((x0..x1).map(|x| self.col_blank(x, y0, y1, planes, ink)), x0, (self.w / 250).max(2));
        if cols.len() > 1 {
            return Some((cols.into_iter().map(|(a, b)| ((a, y0, b, y1), planes.to_vec())).collect(), true));
        }
        None
    }

    /// Slanted gutters (dynamic layouts): like straight ones, along lines tilted up to 0.3 px per px either way, the
    /// least tilted first. `vertical`: column gutters (x drifts with y) instead of row gutters (y drifts with x).
    fn tilted(&self, (x0, y0, x1, y1): Bounds, planes: &[Plane], ink: usize, vertical: bool) -> Option<Vec<Part>> {
        // `t` runs along the gutter, `u` across it: (x, y) for row gutters, (y, x) for column gutters.
        let (t0, t1, u0, u1) = if vertical { (y0, y1, x0, x1) } else { (x0, x1, y0, y1) };
        let len = (t1 - t0) as f32;
        let min_gap = ((if vertical { self.w } else { self.h }) / 250).max(2);
        for step in 1..=15 {
            for s in [step as f32 * 0.02, step as f32 * -0.02] {
                // Line `c`: u = c + s·(t − t0), for every c whose line crosses the box.
                let lo = (u0 as f32 - (s * len).max(0.0)).floor() as isize;
                let hi = (u1 as f32 - (s * len).min(0.0)).ceil() as isize;
                let line = |c: isize| {
                    (t0..t1).filter_map(move |t| {
                        let u = (c as f32 + s * (t - t0) as f32).round() as isize;
                        if u < u0 as isize || u >= u1 as isize {
                            return None;
                        }
                        let (x, y) = if vertical { (u as usize, t) } else { (t, u as usize) };
                        Self::inside(planes, x, y).then(|| self.luma[y * self.w + x])
                    })
                };
                let bands = Self::bands((lo..hi).map(|c| self.blank(line(c), ink)), 0, min_gap);
                if bands.len() < 2 {
                    continue;
                }
                let parts: Vec<Part> = bands
                    .into_iter()
                    .filter_map(|(a, b)| {
                        let (ca, cb) = ((lo + a as isize) as f32, (lo + b as isize) as f32);
                        let from = (ca + (s * len).min(0.0)).floor().max(u0 as f32) as usize;
                        let to = (cb + (s * len).max(0.0)).ceil().min(u1 as f32) as usize;
                        // Between the lines through ca and cb: u - s·t - (ca - s·t0) >= 0 and (cb - s·t0) + s·t - u >= 0.
                        let (low, high) = if vertical {
                            (Plane { a: 1.0, b: -s, c: s * t0 as f32 - ca }, Plane { a: -1.0, b: s, c: cb - s * t0 as f32 })
                        } else {
                            (Plane { a: -s, b: 1.0, c: s * t0 as f32 - ca }, Plane { a: s, b: -1.0, c: cb - s * t0 as f32 })
                        };
                        let mut planes = planes.to_vec();
                        planes.extend([low, high]);
                        let bounds = if vertical { (from, y0, to, y1) } else { (x0, from, x1, to) };
                        (to > from).then_some((bounds, planes))
                    })
                    .collect();
                if parts.len() > 1 {
                    return Some(parts);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_two_by_two_grid_in_reading_order() {
        // White page, four panels of textured art (mid-tones, like real pages) with white gutters.
        let (w, h) = (200usize, 300usize);
        let mut luma = vec![255u8; w * h];
        for (px, py) in [(10, 10), (105, 10), (10, 155), (105, 155)] {
            for y in py..py + 135 {
                for x in px..px + 85 {
                    luma[y * w + x] = (60 + (x * 7 + y * 3) % 120) as u8;
                }
            }
        }
        let centers = |rtl| detect_luma(&luma, w, h, rtl).iter().map(|r| ((r.center().x * 2.0) as u8, (r.center().y * 2.0) as u8)).collect::<Vec<_>>();
        assert_eq!(centers(false), [(0, 0), (1, 0), (0, 1), (1, 1)], "left to right, then down");
        assert_eq!(centers(true), [(1, 0), (0, 0), (1, 1), (0, 1)], "right to left, then down");
        // A dark scan line along the top edge doesn't change the gutter colour.
        let mut lined = luma.clone();
        lined[..w * 3].fill(0);
        assert_eq!(detect_luma(&lined, w, h, false).len(), 4, "edge line");
        // White margins and gutters on the top half, black on the bottom half (a scene fading to night).
        let mut mixed: Vec<u8> = (0..w * h).map(|i| if i / w < 150 { 255 } else { 0 }).collect();
        for (px, py) in [(10, 10), (105, 10), (10, 160), (105, 160)] {
            for y in py..py + 130 {
                for x in px..px + 85 {
                    mixed[y * w + x] = (60 + (x * 7 + y * 3) % 120) as u8;
                }
            }
        }
        assert_eq!(detect_luma(&mixed, w, h, false).len(), 4, "white and black gutters on one page");
        // Full-bleed art: no gutters, so no panels (the reader shows the whole page).
        let art: Vec<u8> = (0..w * h).map(|i| ((i % w) * 7 + (i / w) * 13) as u8).collect();
        assert!(detect_luma(&art, w, h, false).is_empty());
    }

    #[test]
    fn reads_rows_across_a_column_cut_through_art() {
        // Staggered rows (left row gutter lower than the right) and a balloon bridging the column gutter, so only a
        // loose column cut splits the page. The panels still read in rows: top two, then bottom two.
        let (w, h) = (200usize, 300usize);
        let mut luma = vec![255u8; w * h];
        for (x0, y0, x1, y1) in [(10, 10, 100, 135), (110, 10, 190, 115), (10, 140, 100, 290), (110, 120, 190, 290), (95, 60, 115, 72)] {
            for y in y0..y1 {
                for x in x0..x1 {
                    luma[y * w + x] = (60 + (x * 7 + y * 3) % 120) as u8;
                }
            }
        }
        let found = detect_luma(&luma, w, h, false);
        let tops: Vec<_> = found.iter().map(|r| ((r.center().x * 2.0) as u8, (r.min.y * 300.0) as u16 / 100)).collect();
        assert_eq!(tops, [(0, 0), (1, 0), (0, 1), (1, 1)], "{found:?}");
    }

    #[test]
    fn cuts_along_border_lines_without_gutters() {
        // Art to the frame: a dark top panel and a light bottom one meeting at a black border line, the bottom one
        // split by another line. No gutters anywhere.
        let (w, h) = (200usize, 300usize);
        let mut luma: Vec<u8> = (0..w * h).map(|i| if i / w < 120 { 90 } else { 190 } + ((i % w) * 7 + (i / w) * 3) as u8 % 20).collect();
        for x in 0..w {
            luma[119 * w + x] = 0;
        }
        for y in 120..h {
            luma[y * w + 90] = 0;
        }
        // A thin black frame round the page, as printed.
        for (i, p) in luma.iter_mut().enumerate() {
            if i % w < 3 || i % w >= w - 3 || i / w < 3 || i / w >= h - 3 {
                *p = 0;
            }
        }
        let found = detect_luma(&luma, w, h, false);
        let centers: Vec<_> = found.iter().map(|r| ((r.center().x * 2.0) as u8, (r.center().y * 2.0) as u8)).collect();
        assert_eq!(centers, [(1, 0), (0, 1), (1, 1)], "{found:?}");
    }

    #[test]
    fn reading_order_follows_the_layout() {
        let h = 300;
        // A tall panel beside two stacked ones, a full-width panel below: the tall one first, then its column.
        let tall = vec![(110, 10, 190, 140), (10, 10, 100, 140), (110, 150, 190, 290), (10, 150, 100, 290)];
        let page = vec![(10, 10, 100, 200), (110, 10, 190, 95), (110, 105, 190, 200), (10, 210, 190, 290)];
        assert_eq!(order(page.clone(), false, h), page, "left to right");
        assert_eq!(order(page.clone(), true, h), [page[1], page[2], page[0], page[3]], "right to left");
        // A 2x2 grid in any order comes out in rows.
        assert_eq!(order(tall.clone(), false, h), [tall[1], tall[0], tall[3], tall[2]]);
        // Rows whose gutters don't line up (stepped by less than a tenth of the page) still read as rows.
        let stepped = vec![(10, 10, 100, 135), (110, 10, 190, 115), (10, 140, 100, 290), (110, 120, 190, 290)];
        assert_eq!(order(stepped.clone(), false, h), stepped);
    }

    #[test]
    fn white_inside_a_panel_is_not_a_gutter() {
        // Two framed panels stacked; the top one is mostly white sky with a band of white running right across it, which
        // a cut on gutter colour alone would take for a gutter.
        let (w, h) = (200usize, 300usize);
        let mut luma = vec![255u8; w * h];
        for (y0, y1) in [(10, 140), (150, 290)] {
            for y in y0..y1 {
                for x in 10..190 {
                    let frame = y < y0 + 2 || y >= y1 - 2 || x < 12 || x >= 188;
                    let art = y0 == 150 || (y > y0 + 20 && y < y0 + 50) || y > y0 + 80;
                    luma[y * w + x] = if frame { 0 } else if art { (60 + (x * 7 + y * 3) % 120) as u8 } else { 255 };
                }
            }
        }
        let found = detect_luma(&luma, w, h, false);
        let centers: Vec<_> = found.iter().map(|r| ((r.center().x * 2.0) as u8, (r.center().y * 2.0) as u8)).collect();
        assert_eq!(centers, [(1, 0), (1, 1)], "{found:?}");
    }

    #[test]
    fn finds_panels_framed_over_a_splash() {
        // Art over the whole page, two framed panels set over it at the top corners: those, then the splash below them.
        let (w, h) = (200usize, 300usize);
        let mut luma: Vec<u8> = (0..w * h).map(|i| (30 + (i as u64 * 2654435761 >> 13) % 170) as u8).collect();
        for (x0, x1) in [(10, 95), (105, 190)] {
            for y in 10..100 {
                for x in x0..x1 {
                    let frame = y < 12 || y >= 98 || x < x0 + 2 || x >= x1 - 2;
                    luma[y * w + x] = if frame { 250 } else { 160 };
                }
            }
        }
        let found = detect_luma(&luma, w, h, false);
        let centers: Vec<_> = found.iter().map(|r| ((r.center().x * 4.0).round() as u8, (r.center().y * 4.0).round() as u8)).collect();
        assert_eq!(centers, [(1, 1), (3, 1), (2, 3)], "{found:?}");
    }

    #[test]
    fn cuts_gutters_that_art_crosses_on_one_side() {
        // White page, two framed panels stacked; a figure on the right stands in front of both, across the gutter.
        let (w, h) = (200usize, 300usize);
        let mut luma = vec![255u8; w * h];
        for (y0, y1) in [(10, 140), (150, 290)] {
            for y in y0..y1 {
                for x in 10..190 {
                    luma[y * w + x] = if y < y0 + 2 || y >= y1 - 2 || x < 12 || x >= 188 { 0 } else { 150 };
                }
            }
        }
        for y in 60..240 {
            for x in 140..196 {
                luma[y * w + x] = 60;
            }
        }
        let found = detect_luma(&luma, w, h, false);
        let centers: Vec<_> = found.iter().map(|r| ((r.center().x * 2.0) as u8, (r.center().y * 2.0) as u8)).collect();
        assert_eq!(centers, [(1, 0), (1, 1)], "{found:?}");
    }
}

/// Scores detection against hand-checked pages from a local library:
/// `PP_PANELS_LIB=<library dir> PP_PANELS_OUT=<dir> cargo test --release --lib panels_corpus -- --ignored --nocapture`.
/// Each line of `tests/panels/corpus.txt`: `book path in the library|page|rtl (0/1)|panels`, panels as `x0,y0,x1,y1`
/// fractions joined by `;` in reading order, empty for "show the whole page", `?` to print what's detected instead.
/// A page passes when it gets as many panels as expected, each matching its expected one (IoU >= 0.7) in order.
/// Overlays: expected green, detected red to yellow in reading order.
#[cfg(test)]
#[test]
#[ignore]
fn panels_corpus() {
    let (Ok(lib), Ok(out)) = (std::env::var("PP_PANELS_LIB"), std::env::var("PP_PANELS_OUT")) else { return };
    let corpus = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/panels/corpus.txt")).unwrap();
    let iou = |a: &Rect, b: &Rect| {
        let i = a.intersect(*b);
        let i = if i.is_positive() { i.area() } else { 0.0 };
        i / (a.area() + b.area() - i)
    };
    let (mut passed, mut scored, mut ms) = (0, 0, 0u128);
    let mut books: std::collections::HashMap<String, crate::formats::Book> = Default::default();
    for (n, line) in corpus.lines().enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split('|').collect();
        let book = books.entry(f[0].to_string()).or_insert_with(|| crate::formats::Book::open(&std::path::Path::new(&lib).join(f[0])).unwrap());
        let page: usize = f[1].parse().unwrap();
        let mut img = book.page(page, 1200).unwrap();
        let t = std::time::Instant::now();
        let found = detect(&img)[(f[2] == "1") as usize].clone();
        ms += t.elapsed().as_millis();
        let fmt = |r: &Rect| format!("{:.2},{:.2},{:.2},{:.2}", r.min.x, r.min.y, r.max.x, r.max.y);
        let label = format!("{n:03} {} p{page}", f[0].rsplit('/').next().unwrap_or(f[0]).chars().take(40).collect::<String>());
        let want: Vec<Rect> = if f[3].trim() == "?" {
            println!("? {label}
  {}|{}|{}|{}", f[0], f[1], f[2], found.iter().map(fmt).collect::<Vec<_>>().join(";"));
            Vec::new()
        } else {
            f[3].split(';').filter(|b| !b.trim().is_empty()).map(|b| {
                let v: Vec<f32> = b.split(',').map(|x| x.trim().parse().unwrap()).collect();
                Rect::from_min_max(pos2(v[0], v[1]), pos2(v[2], v[3]))
            }).collect()
        };
        if f[3].trim() != "?" {
            scored += 1;
            let ok = want.len() == found.len() && want.iter().zip(&found).all(|(a, b)| iou(a, b) >= 0.7);
            passed += ok as usize;
            if !ok {
                println!("FAIL {label}
  want {}
  got  {}", want.iter().map(fmt).collect::<Vec<_>>().join(";"), found.iter().map(fmt).collect::<Vec<_>>().join(";"));
            }
        }
        let (w, h) = img.dimensions();
        let mut draw = |r: &Rect, c: image::Rgba<u8>, inset: u32| {
            let (x0, y0) = ((r.min.x * w as f32) as u32 + inset, (r.min.y * h as f32) as u32 + inset);
            let (x1, y1) = (((r.max.x * w as f32) as u32).min(w - 1).saturating_sub(inset), ((r.max.y * h as f32) as u32).min(h - 1).saturating_sub(inset));
            for t in 0..4 {
                for x in x0..=x1.max(x0) {
                    img.put_pixel(x.min(w - 1), (y0 + t).min(h - 1), c);
                    img.put_pixel(x.min(w - 1), y1.saturating_sub(t), c);
                }
                for y in y0..=y1.max(y0) {
                    img.put_pixel((x0 + t).min(w - 1), y.min(h - 1), c);
                    img.put_pixel(x1.saturating_sub(t), y.min(h - 1), c);
                }
            }
        };
        for r in &want {
            draw(r, image::Rgba([0, 220, 0, 255]), 0);
        }
        for (i, r) in found.iter().enumerate() {
            draw(r, image::Rgba([255, (i * 255 / found.len().max(2).saturating_sub(1)).min(255) as u8, 0, 255]), 6);
        }
        image::imageops::thumbnail(&img, w / 2, h / 2).save(format!("{out}/{n:03}.png")).unwrap();
    }
    println!("{passed}/{scored} pages pass, {} ms per page", ms / corpus.lines().count().max(1) as u128);
}
