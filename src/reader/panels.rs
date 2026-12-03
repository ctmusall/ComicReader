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
    let cut = Cut { luma, w, h, bg, white, black, rtl };
    let mut out = Vec::new();
    cut.split(0, 0, w, h, 0, &mut out);
    if out.len() < 2 {
        return Vec::new();
    }
    out.into_iter()
        .map(|(x0, y0, x1, y1)| Rect::from_min_max(pos2(x0 as f32 / w as f32, y0 as f32 / h as f32), pos2(x1 as f32 / w as f32, y1 as f32 / h as f32)))
        .collect()
}

struct Cut<'a> {
    luma: &'a [u8],
    w: usize,
    h: usize,
    bg: i32,
    /// White / black also count as gutter (each covers a tenth of the border or more).
    white: bool,
    black: bool,
    rtl: bool,
}

impl Cut<'_> {
    /// A line of pixels is gutter when almost all of it (a speck of ink doesn't count) is the page's gutter colour, or
    /// white or black on pages that mix them.
    fn blank(&self, pixels: impl Iterator<Item = u8> + Clone, len: usize) -> bool {
        let most = |f: &dyn Fn(i32) -> bool| pixels.clone().filter(|&p| !f(p as i32)).count() * 100 <= len;
        most(&|p| (p - self.bg).abs() < 40) || (self.white && most(&|p| p > 215)) || (self.black && most(&|p| p < 40))
    }

    fn row_blank(&self, y: usize, x0: usize, x1: usize) -> bool {
        self.blank(self.luma[y * self.w + x0..y * self.w + x1].iter().copied(), x1 - x0)
    }

    fn col_blank(&self, x: usize, y0: usize, y1: usize) -> bool {
        self.blank((y0..y1).map(|y| self.luma[y * self.w + x]), y1 - y0)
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

    fn split(&self, x0: usize, y0: usize, x1: usize, y1: usize, depth: u32, out: &mut Vec<(usize, usize, usize, usize)>) {
        // Too small to be a panel: a caption scrap, a page number, noise.
        if x1 - x0 < self.w / 12 || y1 - y0 < self.h / 20 {
            return;
        }
        // Thin gutters exist (a few px at this size); a row only counts when nearly all of it is gutter colour.
        let min_gap = (self.h / 250).max(2);
        let rows = Self::bands((y0..y1).map(|y| self.row_blank(y, x0, x1)), y0, min_gap);
        if rows.len() > 1 && depth < 8 {
            for (a, b) in rows {
                self.split(x0, a, x1, b, depth + 1, out);
            }
            return;
        }
        // One band: trim blank margins to it, then try columns.
        let (y0, y1) = rows.first().copied().unwrap_or((y0, y1));
        if y1 <= y0 {
            return;
        }
        let min_gap = (self.w / 250).max(2);
        let mut cols = Self::bands((x0..x1).map(|x| self.col_blank(x, y0, y1)), x0, min_gap);
        if cols.len() > 1 && depth < 8 {
            if self.rtl {
                cols.reverse();
            }
            for (a, b) in cols {
                self.split(a, y0, b, y1, depth + 1, out);
            }
            return;
        }
        let (x0, x1) = cols.first().copied().unwrap_or((x0, x1));
        if x1 - x0 >= self.w / 12 && y1 - y0 >= self.h / 20 {
            out.push((x0, y0, x1, y1));
        }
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
}

/// Draws detected panels onto real pages for eyeballing:
/// `PP_PANELS_CBZ=<comic> PP_PANELS_OUT=<dir> cargo test --lib panels_on_real_pages -- --ignored`
#[cfg(test)]
#[test]
#[ignore]
fn panels_on_real_pages() {
    let (Ok(path), Ok(out)) = (std::env::var("PP_PANELS_CBZ"), std::env::var("PP_PANELS_OUT")) else { return };
    let mut book = crate::formats::Book::open(std::path::Path::new(&path)).unwrap();
    let from: usize = std::env::var("PP_PANELS_FROM").ok().and_then(|f| f.parse().ok()).unwrap_or(0);
    for i in from..book.page_count().min(from + 14) {
        let mut img = book.page(i, 1200).unwrap();
        let (w, h) = img.dimensions();
        let found = detect(&img, false);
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
        image::imageops::thumbnail(&img, w / 2, h / 2).save(format!("{out}/p{i:02}.png")).unwrap();
    }
}
