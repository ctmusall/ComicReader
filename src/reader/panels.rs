//! Panel detection for panel-by-panel reading: recursive XY-cut on the blank gutters between panels.

use egui::{Rect, pos2};

/// Width pages are shrunk to before looking for gutters.
const WORK_W: u32 = 400;

/// Panels of a page in reading order, as fractions of the page (0..1): rows top to bottom, panels in a row left to right
/// (right to left with `rtl`). Empty when there aren't at least two (full-bleed art, splash pages): show the whole page.
pub fn detect(img: &image::RgbaImage, rtl: bool) -> Vec<Rect> {
    let (w, h) = img.dimensions();
    if w < 16 || h < 16 {
        return Vec::new();
    }
    let small = image::imageops::thumbnail(img, WORK_W.min(w), (h as u64 * WORK_W.min(w) as u64 / w as u64).max(1) as u32);
    let (w, h) = small.dimensions();
    let luma: Vec<u8> = small.pixels().map(|p| ((p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32) / 10) as u8).collect();
    detect_luma(&luma, w as usize, h as usize, rtl)
}

fn detect_luma(luma: &[u8], w: usize, h: usize, rtl: bool) -> Vec<Rect> {
    // Gutter colour: the most common shade along the page border (white on most comics, black on some). Not the average:
    // a scanned edge line or art bleeding off one side would drag it away from the gutters.
    let border: Vec<u8> = (0..w).flat_map(|x| [luma[x], luma[(h - 1) * w + x]]).chain((0..h).flat_map(|y| [luma[y * w], luma[y * w + w - 1]])).collect();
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
    let cut = Cut { luma, w, h, bg, white, black, framed, rtl };
    let mut out = Vec::new();
    cut.split((0, 0, w, h), &[], 0, true, &mut out);
    if out.len() < 2 {
        return Vec::new();
    }
    out.into_iter()
        .map(|(x0, y0, x1, y1)| Rect::from_min_max(pos2(x0 as f32 / w as f32, y0 as f32 / h as f32), pos2(x1 as f32 / w as f32, y1 as f32 / h as f32)))
        .collect()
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
    luma: &'a [u8],
    w: usize,
    h: usize,
    bg: i32,
    /// White / black also count as gutter (each covers a tenth of the border or more).
    white: bool,
    black: bool,
    /// Most of the page border is gutter.
    framed: bool,
    rtl: bool,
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
            let Some((parts, columns)) = cut.filter(|c| c.0.iter().all(sizable)) else { continue };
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
            // Columns cut through crossing art aren't real columns (no row gutter reached across them): read their
            // panels in rows, as the page lays them out. Clean columns keep column order (a tall panel beside two).
            if columns && ink > 1 {
                self.in_rows(&mut found);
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

    /// Reorder panels into rows: those whose tops line up (within a tenth of the page) read together, left to right
    /// (right to left with `rtl`), rows top to bottom.
    fn in_rows(&self, panels: &mut [Bounds]) {
        panels.sort_by_key(|p| p.1);
        let tol = self.h / 10;
        let mut row_top = 0;
        let mut keyed = Vec::new();
        for (i, p) in panels.iter().enumerate() {
            if i == 0 || p.1 > row_top + tol {
                row_top = p.1;
            }
            let x = if self.rtl { usize::MAX - p.2 } else { p.0 };
            keyed.push((row_top, x, *p));
        }
        keyed.sort_by_key(|k| (k.0, k.1));
        for (slot, k) in panels.iter_mut().zip(keyed) {
            *slot = k.2;
        }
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
        let l = self.luma;
        let w = self.w;
        let rows = lines(y0, y1, self.h / 8, x1 - x0, &|y, j| {
            let x = x0 + j;
            edge(l[(y - 2) * w + x], l[(y + 2) * w + x], l[y * w + x])
        });
        if rows.len() > 1 {
            return Some(rows.into_iter().map(|(a, b)| (x0, a, x1, b)).collect());
        }
        let mut cols = lines(x0, x1, self.w / 5, y1 - y0, &|x, j| {
            let y = y0 + j;
            edge(l[y * w + x - 2], l[y * w + x + 2], l[y * w + x])
        });
        if cols.len() < 2 {
            return None;
        }
        if self.rtl {
            cols.reverse();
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
        let mut cols = pieces(cols, x0, (self.w / 250).max(2), self.w / 25);
        if cols.len() < 2 {
            return None;
        }
        if self.rtl {
            cols.reverse();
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
            let mut cols = self.tilted((x0, y0, x1, y1), planes, ink, true)?;
            if self.rtl {
                cols.reverse();
            }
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
        let mut cols = Self::bands((x0..x1).map(|x| self.col_blank(x, y0, y1, planes, ink)), x0, (self.w / 250).max(2));
        if cols.len() > 1 {
            if self.rtl {
                cols.reverse();
            }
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

/// Draws detected panels onto real pages for eyeballing:
/// `PP_PANELS_CBZ=<comic> PP_PANELS_OUT=<dir> cargo test --lib panels_on_real_pages -- --ignored` (`PP_PANELS_FROM`: first page,
/// `PP_PANELS_N`: page count, `PP_PANELS_RTL`: right-to-left order)
#[cfg(test)]
#[test]
#[ignore]
fn panels_on_real_pages() {
    let (Ok(path), Ok(out)) = (std::env::var("PP_PANELS_CBZ"), std::env::var("PP_PANELS_OUT")) else { return };
    let mut book = crate::formats::Book::open(std::path::Path::new(&path)).unwrap();
    let from: usize = std::env::var("PP_PANELS_FROM").ok().and_then(|f| f.parse().ok()).unwrap_or(0);
    for i in from..book.page_count().min(from + std::env::var("PP_PANELS_N").ok().and_then(|n| n.parse().ok()).unwrap_or(14)) {
        let mut img = book.page(i, 1200).unwrap();
        let (w, h) = img.dimensions();
        let found = detect(&img, std::env::var("PP_PANELS_RTL").is_ok());
        for (n, r) in found.iter().enumerate() {
            let (x0, y0) = ((r.min.x * w as f32) as u32, (r.min.y * h as f32) as u32);
            let (x1, y1) = (((r.max.x * w as f32) as u32).min(w - 1), ((r.max.y * h as f32) as u32).min(h - 1));
            let c = image::Rgba([255, (n * 60 % 256) as u8, 0, 255]);
            for t in 0..4 {
                for x in x0..=x1 {
                    img.put_pixel(x, (y0 + t).min(h - 1), c);
                    img.put_pixel(x, y1.saturating_sub(t), c);
                }
                for y in y0..=y1 {
                    img.put_pixel((x0 + t).min(w - 1), y, c);
                    img.put_pixel(x1.saturating_sub(t), y, c);
                }
            }
        }
        println!("page {i}: {} panels", found.len());
        for r in &found {
            println!("  ({:.2},{:.2})-({:.2},{:.2})", r.min.x, r.min.y, r.max.x, r.max.y);
        }
        image::imageops::thumbnail(&img, w / 2, h / 2).save(format!("{out}/p{i:02}.png")).unwrap();
    }
}

