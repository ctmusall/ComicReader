//! Reader view: single/dual pages, RTL, zoom & pan, keyboard/mouse/touch, page-turn animations.

pub mod curl;
mod rip;

use crate::formats::Book;
use egui::{Color32, ColorImage, Key, Pos2, Rect, Sense, TextureHandle, TextureOptions, Vec2, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Single,
    Dual,
    /// Dual, with the cover shown on its own like a printed book.
    DualCover,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Anim {
    Curl,
    Slide,
    None,
}

#[derive(Clone, Copy, Debug)]
pub struct ReaderSettings {
    pub mode: Mode,
    pub rtl: bool,
    pub anim: Anim,
}

impl ReaderSettings {
    pub fn encode(&self) -> String {
        format!("{:?},{},{:?}", self.mode, self.rtl, self.anim)
    }
    pub fn decode(s: &str) -> ReaderSettings {
        let mut it = s.split(',');
        let mode = match it.next() {
            Some("Dual") => Mode::Dual,
            Some("DualCover") => Mode::DualCover,
            _ => Mode::Single,
        };
        let rtl = it.next() == Some("true");
        let anim = match it.next() {
            Some("Slide") => Anim::Slide,
            Some("None") => Anim::None,
            _ => Anim::Curl,
        };
        ReaderSettings { mode, rtl, anim }
    }
}

pub enum ReaderEvent {
    Progress { page: usize, finished: bool },
    SettingsChanged(ReaderSettings),
    Close,
}

/// Decodes pages on a worker thread that owns the `Book`. Newest requests are served first,
/// so scrubbing across the book doesn't queue up stale work.
struct Loader {
    req: Sender<(usize, u32)>,
    res: Receiver<(usize, u32, Result<ColorImage, String>)>,
}

impl Loader {
    fn spawn(path: PathBuf, ctx: egui::Context) -> Result<(Loader, usize), String> {
        let (req_tx, req_rx) = channel::<(usize, u32)>();
        let (res_tx, res_rx) = channel();
        let (open_tx, open_rx) = channel();
        std::thread::spawn(move || {
            let mut book = match Book::open(&path) {
                Ok(b) => {
                    let _ = open_tx.send(Ok(b.page_count()));
                    b
                }
                Err(e) => {
                    let _ = open_tx.send(Err(e));
                    return;
                }
            };
            while let Ok(first) = req_rx.recv() {
                let mut queue = vec![first];
                queue.extend(req_rx.try_iter());
                while let Some((i, h)) = queue.pop() {
                    queue.extend(req_rx.try_iter());
                    let img = book.page(i, h).map(|img| {
                        ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
                    });
                    if res_tx.send((i, h, img)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
        });
        let count = open_rx.recv().map_err(|_| "reader thread died".to_string())??;
        Ok((Loader { req: req_tx, res: res_rx }, count))
    }
}

struct TurnAnim {
    t0: f64,
    dur: f32,
    from: Vec2,
    to: Vec2,
    complete: bool,
    lift: bool,
}

/// A page turn in progress. For a backward turn the leaf is the previous spread's outer page
/// falling back into place, so the same geometry runs in reverse.
struct Turn {
    forward: bool,
    corner: Vec2,
    pointer: Vec2,
    anim: Option<TurnAnim>,
}

/// A page being ripped out (vertical drag). `anim` = (start, from, to, complete).
struct Rip {
    offset: Vec2,
    anim: Option<(f64, Vec2, Vec2, bool)>,
    /// Slot (0 or 1, in reading order) of the page being torn when two pages are showing.
    slot: usize,
}

const RIP_SECS: f32 = 0.35;

struct Slide {
    t0: f64,
    forward: bool,
    target: usize,
}

pub struct Reader {
    pub comic_id: i64,
    pub title: String,
    pages: usize,
    page: usize,
    pub settings: ReaderSettings,
    loader: Loader,
    textures: HashMap<usize, TextureHandle>,
    /// Height each texture was requested at, so pages re-decode sharper when the window grows.
    decoded_at: HashMap<usize, u32>,
    failed: HashMap<usize, String>,
    pending: HashSet<usize>,
    decode_h: u32,
    zoom: f32,
    pan: Vec2,
    turn: Option<Turn>,
    slide: Option<Slide>,
    rip: Option<Rip>,
    /// Bars pinned open (centre tap). Otherwise they show only while revealed.
    toolbar: bool,
    /// Bars stay visible until this time (hover near an edge, edge swipe, opening the comic).
    bars_until: f64,
    /// Measured heights of the top and bottom bars, for the hover zones.
    bar_h: (f32, f32),
    /// A drag that started at the top/bottom edge reveals the bars instead of turning or panning.
    edge_drag: bool,
    wheel_acc: f32,
    events: Vec<ReaderEvent>,
}

const TURN_SECS: f32 = 0.45;
const SLIDE_SECS: f32 = 0.25;
const DEFAULT_ASPECT: f32 = 0.66;

impl Reader {
    pub fn open(ctx: &egui::Context, comic_id: i64, title: String, path: PathBuf, start_page: usize, settings: ReaderSettings) -> Result<Reader, String> {
        let (loader, pages) = Loader::spawn(path, ctx.clone())?;
        let mut r = Reader {
            comic_id,
            title,
            pages,
            page: 0,
            settings,
            loader,
            textures: HashMap::new(),
            decoded_at: HashMap::new(),
            failed: HashMap::new(),
            pending: HashSet::new(),
            decode_h: 1200,
            zoom: 1.0,
            pan: Vec2::ZERO,
            turn: None,
            slide: None,
            toolbar: false,
            bars_until: -1.0,
            bar_h: (48.0, 56.0),
            edge_drag: false,
            rip: None,
            wheel_acc: 0.0,
            events: Vec::new(),
        };
        r.page = r.spread_at(start_page.min(pages.saturating_sub(1))).0;
        Ok(r)
    }

    pub fn page_count(&self) -> usize {
        self.pages
    }

    // ---- spreads -------------------------------------------------------------------------

    /// (first page, page count) of the spread containing `p`, in reading order.
    fn spread_at(&self, p: usize) -> (usize, usize) {
        let p = p.min(self.pages.saturating_sub(1));
        let start = match self.settings.mode {
            Mode::Single => return (p, 1),
            Mode::Dual => p - p % 2,
            Mode::DualCover if p == 0 => return (0, 1),
            Mode::DualCover => 1 + (p - 1) / 2 * 2,
        };
        (start, (self.pages - start).min(2))
    }

    fn next_start(&self) -> Option<usize> {
        let (s, n) = self.spread_at(self.page);
        (s + n < self.pages).then_some(s + n)
    }

    fn prev_start(&self) -> Option<usize> {
        let (s, _) = self.spread_at(self.page);
        (s > 0).then(|| self.spread_at(s - 1).0)
    }

    fn set_page(&mut self, p: usize) {
        let p = self.spread_at(p).0;
        if p != self.page {
            self.page = p;
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
            let (s, n) = self.spread_at(p);
            self.events.push(ReaderEvent::Progress { page: s + n - 1, finished: s + n >= self.pages });
        }
    }

    // ---- textures ------------------------------------------------------------------------

    fn pump(&mut self, ctx: &egui::Context) {
        for (i, h, img) in self.loader.res.try_iter() {
            self.pending.remove(&i);
            match img {
                Ok(img) => {
                    // Replaces any lower-resolution texture in place, so there's no "Loading…" flash.
                    let tex = ctx.load_texture(format!("page-{}-{i}", self.comic_id), img, TextureOptions::LINEAR);
                    self.textures.insert(i, tex);
                    self.decoded_at.insert(i, h);
                }
                Err(e) => {
                    self.failed.insert(i, e);
                }
            }
        }
        // Keep the current spread plus neighbours; request nearest first (worker serves newest first).
        let (s, n) = self.spread_at(self.page);
        let lo = s.saturating_sub(4);
        let hi = (s + n + 4).min(self.pages);
        self.textures.retain(|&i, _| i + 6 >= s && i < s + n + 6);
        self.decoded_at.retain(|i, _| self.textures.contains_key(i));
        let mut wanted: Vec<usize> = (lo..hi).collect();
        wanted.sort_by_key(|&i| std::cmp::Reverse(if i < s { s - i } else { i.saturating_sub(s + n - 1) }));
        for i in wanted {
            let sharp = self.decoded_at.get(&i).is_some_and(|&h| h >= self.decode_h);
            if !sharp && !self.failed.contains_key(&i) && self.pending.insert(i) {
                let _ = self.loader.req.send((i, self.decode_h));
            }
        }
        self.pending.retain(|&i| i + 6 >= s && i < s + n + 6);
    }

    fn aspect(&self, i: usize) -> f32 {
        self.textures.get(&i).map(|t| {
            let [w, h] = t.size();
            w as f32 / h as f32
        }).unwrap_or(DEFAULT_ASPECT)
    }

    /// Screen rects of the pages of the spread starting at `start`, in reading order.
    fn layout(&self, avail: Rect, start: usize) -> Vec<(usize, Rect)> {
        let (s, n) = self.spread_at(start);
        let idx: Vec<usize> = (s..s + n).collect();
        let total_aspect: f32 = idx.iter().map(|&i| self.aspect(i)).sum();
        let h = avail.height().min(avail.width() / total_aspect);
        let base = Rect::from_center_size(avail.center(), vec2(h * total_aspect, h));
        let content = Rect::from_center_size(avail.center() - self.pan, base.size() * self.zoom);
        let mut x = content.left();
        let mut out: Vec<(usize, Rect)> = Vec::new();
        // Left to right on screen.
        let order: Vec<usize> = if self.settings.rtl { idx.iter().rev().copied().collect() } else { idx };
        for i in order {
            let w = content.height() * self.aspect(i);
            out.push((i, Rect::from_min_size(pos2(x, content.top()), vec2(w, content.height()))));
            x += w;
        }
        if self.settings.rtl {
            out.reverse();
        }
        out
    }

    fn paint_page(&self, painter: &egui::Painter, i: usize, rect: Rect) {
        match self.textures.get(&i) {
            Some(t) => {
                painter.image(t.id(), rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                painter.rect_filled(rect, 0.0, Color32::from_gray(28));
                let msg = self.failed.get(&i).map(|e| format!("Page {}: {e}", i + 1)).unwrap_or_else(|| "Loading…".into());
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(16.0), Color32::GRAY);
            }
        }
    }

    // ---- turning -------------------------------------------------------------------------

    /// Whether the curl can run between the current spread and its neighbour (both full spreads,
    /// or single mode). Otherwise turns fall back to the slide.
    fn curl_ok(&self, forward: bool) -> bool {
        if self.settings.anim != Anim::Curl || self.zoom > 1.01 {
            return false;
        }
        let other = if forward { self.next_start() } else { self.prev_start() };
        let Some(other) = other else { return false };
        self.settings.mode == Mode::Single || (self.spread_at(self.page).1 == 2 && self.spread_at(other).1 == 2)
    }

    /// Rect of the turning leaf and whether its spine is on its right edge.
    fn leaf_rect(&self, avail: Rect) -> (Rect, bool) {
        let rects = self.layout(avail, self.page);
        (rects.last().map(|r| r.1).unwrap_or(avail), self.settings.rtl)
    }

    pub fn turn(&mut self, forward: bool, now: f64, avail: Rect) {
        if self.turn.is_some() || self.slide.is_some() {
            return;
        }
        let Some(target) = (if forward { self.next_start() } else { self.prev_start() }) else { return };
        if self.curl_ok(forward) {
            let (leaf, _) = self.leaf_rect(avail);
            let (w, h) = (leaf.width(), leaf.height());
            // Tap/key turns grab the middle of the edge, so the fold runs top-to-bottom like a real
            // page; a slight lift keeps it from looking mechanical.
            let corner = vec2(w, h * 0.5);
            let (from, to) = if forward { (corner, vec2(-w, corner.y)) } else { (vec2(-w, corner.y), corner) };
            self.turn = Some(Turn {
                forward,
                corner,
                pointer: from,
                anim: Some(TurnAnim { t0: now, dur: TURN_SECS, from, to, complete: true, lift: true }),
            });
        } else if self.settings.anim == Anim::None {
            self.set_page(target);
        } else {
            self.slide = Some(Slide { t0: now, forward, target });
        }
    }

    fn release_turn(&mut self, now: f64, w: f32) {
        let Some(turn) = &mut self.turn else { return };
        let complete = if turn.forward { turn.pointer.x < w * 0.6 } else { turn.pointer.x > -w * 0.6 };
        let to = if turn.forward == complete { vec2(-w, turn.corner.y) } else { turn.corner };
        let frac = (turn.pointer - to).length() / (2.0 * w);
        turn.anim = Some(TurnAnim { t0: now, dur: (TURN_SECS * frac).max(0.12), from: turn.pointer, to, complete, lift: false });
    }

    fn step_animations(&mut self, now: f64, ctx: &egui::Context) {
        if let Some(turn) = &mut self.turn
            && let Some(a) = &turn.anim
        {
            let t = ((now - a.t0) as f32 / a.dur).min(1.0);
            let e = curl::ease(t);
            turn.pointer = a.from + (a.to - a.from) * e;
            if a.lift {
                turn.pointer.y -= (e * std::f32::consts::PI).sin() * a.from.y.max(a.to.y) * 0.08;
            }
            if t >= 1.0 {
                let (forward, complete) = (turn.forward, a.complete);
                self.turn = None;
                if complete {
                    let target = if forward { self.next_start() } else { self.prev_start() };
                    if let Some(p) = target {
                        self.set_page(p);
                    }
                }
            }
            ctx.request_repaint();
        }
        if let Some(rip) = &mut self.rip
            && let Some((t0, from, to, complete)) = rip.anim
        {
            let t = ((now - t0) as f32 / RIP_SECS).min(1.0);
            rip.offset = from + (to - from) * curl::ease(t);
            if t >= 1.0 {
                self.rip = None;
                if complete && let Some(p) = self.next_start() {
                    self.set_page(p);
                }
            }
            ctx.request_repaint();
        }
        if let Some(s) = &self.slide {
            if (now - s.t0) as f32 >= SLIDE_SECS {
                let target = s.target;
                self.slide = None;
                self.set_page(target);
            }
            ctx.request_repaint();
        }
    }

    // ---- zoom ----------------------------------------------------------------------------

    fn zoom_at(&mut self, avail: Rect, at: Pos2, new_zoom: f32) {
        let new_zoom = new_zoom.clamp(1.0, 5.0);
        let center = avail.center() - self.pan;
        let c = (at - center) * (new_zoom / self.zoom);
        self.pan = avail.center() - (at - c);
        self.zoom = new_zoom;
        self.clamp_pan(avail);
    }

    fn clamp_pan(&mut self, avail: Rect) {
        if self.zoom <= 1.0 {
            self.pan = Vec2::ZERO;
            return;
        }
        let rects = self.layout(avail, self.page);
        let content = rects.iter().fold(Rect::NOTHING, |a, r| a.union(r.1));
        // Unpanned content size, to compute how far it can move.
        let size = content.size();
        let max = ((size - avail.size()) / 2.0).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-max, max);
    }

    fn fit_width(&mut self, avail: Rect) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        let rects = self.layout(avail, self.page);
        let content = rects.iter().fold(Rect::NOTHING, |a, r| a.union(r.1));
        if content.width() > 0.0 {
            self.zoom = (avail.width() / content.width()).clamp(1.0, 5.0);
            self.clamp_pan(avail);
            self.pan.y = -((content.height() * self.zoom - avail.height()) / 2.0).max(0.0); // start at the top
        }
    }

    // ---- ui ------------------------------------------------------------------------------

    pub fn ui(&mut self, ui: &mut egui::Ui) -> Vec<ReaderEvent> {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        // Decode at the size pages are actually shown (window height x zoom), growing only.
        let shown_px = ui.max_rect().height() * ctx.pixels_per_point() * self.zoom.min(2.5);
        let wanted = ((shown_px / 512.0).ceil() * 512.0).clamp(1200.0, 4096.0) as u32;
        if wanted > self.decode_h {
            self.decode_h = wanted;
        }
        self.pump(&ctx);
        self.step_animations(now, &ctx);

        let avail = ui.max_rect();
        let painter = ui.painter_at(avail);
        painter.rect_filled(avail, 0.0, Color32::from_gray(12));

        let resp = ui.interact(avail, ui.scope_id().with("reader"), Sense::click_and_drag());
        self.handle_input(&ctx, &resp, avail, now);

        // ---- draw
        let (_, n) = self.spread_at(self.page);
        if let Some(rip) = &self.rip {
            let pages = self.layout(avail, self.page);
            let next = self.layout(avail, self.next_start().unwrap_or(self.page));
            let spread = pages.iter().fold(Rect::NOTHING, |a, r| a.union(r.1));
            let angle = rip::angle_for(rip.offset, avail.height());
            if pages.len() == 2 {
                // Dual: only the grabbed page tears off, along the binding; the matching page of
                // the next spread shows through its slot and the other page stays put.
                let slot = rip.slot.min(1);
                let (i, r) = pages[slot];
                if let Some(&(n, _)) = next.get(slot) {
                    self.paint_page(&painter, n, r);
                }
                let (o, other) = pages[1 - slot];
                self.paint_page(&painter, o, other);
                if let Some(t) = self.textures.get(&i) {
                    let left_side = r.center().x < spread.center().x;
                    let side = if left_side { -1.0 } else { 1.0 };
                    let edge = if left_side { rip::Edge::Right } else { rip::Edge::Left };
                    let pull = (rip.offset.y.abs() / avail.height()).min(1.0);
                    let offset = rip.offset + vec2(side * rip.offset.y.abs() * 0.3, 0.0);
                    rip::paint(&painter, t.id(), r, edge, offset, angle + side * pull * 0.25, r.center());
                }
            } else {
                // Single: next page underneath; tear near the edge the page is pulled away from.
                for (n, r) in &next {
                    self.paint_page(&painter, *n, *r);
                }
                let edge = if rip.offset.y >= 0.0 { rip::Edge::Top } else { rip::Edge::Bottom };
                for (i, r) in &pages {
                    if let Some(t) = self.textures.get(i) {
                        rip::paint(&painter, t.id(), *r, edge, rip.offset, angle, spread.center());
                    }
                }
            }
        } else if let Some(turn) = &self.turn {
            self.draw_turn(&painter, avail, turn);
        } else if let Some(s) = &self.slide {
            let t = curl::ease((now - s.t0) as f32 / SLIDE_SECS);
            let dir = if s.forward != self.settings.rtl { -1.0 } else { 1.0 };
            let shift = vec2(dir * t * avail.width(), 0.0);
            for (i, r) in self.layout(avail, self.page) {
                self.paint_page(&painter, i, r.translate(shift));
            }
            for (i, r) in self.layout(avail, s.target) {
                self.paint_page(&painter, i, r.translate(shift - vec2(dir * avail.width(), 0.0)));
            }
        } else {
            for (i, r) in self.layout(avail, self.page) {
                self.paint_page(&painter, i, r);
            }
            if n == 2 {
                // Gutter shading between facing pages.
                let rects = self.layout(avail, self.page);
                let spine = if self.settings.rtl { rects[0].1.left() } else { rects[0].1.right() };
                let g = Rect::from_min_max(pos2(spine - 10.0, rects[0].1.top()), pos2(spine + 10.0, rects[0].1.bottom()));
                let mut m = egui::Mesh::default();
                let dark = Color32::from_black_alpha(70);
                let clear = Color32::TRANSPARENT;
                m.colored_vertex(g.left_top(), clear);
                m.colored_vertex(pos2(spine, g.top()), dark);
                m.colored_vertex(g.right_top(), clear);
                m.colored_vertex(g.left_bottom(), clear);
                m.colored_vertex(pos2(spine, g.bottom()), dark);
                m.colored_vertex(g.right_bottom(), clear);
                for (a, b, c) in [(0, 1, 4), (0, 4, 3), (1, 2, 5), (1, 5, 4)] {
                    m.add_triangle(a, b, c);
                }
                painter.add(egui::Shape::mesh(m));
            }
        }

        // Bars hide while reading; hovering near the top/bottom edge or swiping in from it shows them.
        if self.bars_until < 0.0 {
            self.bars_until = now + 2.5; // show briefly when a comic opens
        }
        let near_edge = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| {
            avail.contains(p) && (p.y < avail.top() + self.bar_h.0 + 12.0 || p.y > avail.bottom() - self.bar_h.1 - 12.0)
        });
        if near_edge && !ctx.input(|i| i.any_touches()) {
            self.bars_until = self.bars_until.max(now + 1.0);
        }
        if self.toolbar || now < self.bars_until {
            self.toolbar_ui(&ctx, avail);
            if !self.toolbar {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64((self.bars_until - now).max(0.05)));
            }
        }
        std::mem::take(&mut self.events)
    }

    fn draw_turn(&self, painter: &egui::Painter, avail: Rect, turn: &Turn) {
        let (leaf, mirror) = self.leaf_rect(avail);
        let cur = self.layout(avail, self.page);
        let (base_pages, leaf_front, leaf_back): (Vec<(usize, Rect)>, usize, Option<usize>) = if turn.forward {
            let next = self.layout(avail, self.next_start().unwrap_or(self.page));
            match self.settings.mode {
                Mode::Single => (vec![(next[0].0, leaf)], cur[0].0, None),
                _ => (vec![(cur[0].0, cur[0].1), (next[1].0, leaf)], cur[1].0, Some(next[0].0)),
            }
        } else {
            let prev_start = self.prev_start().unwrap_or(self.page);
            let prev = self.layout(avail, prev_start);
            match self.settings.mode {
                Mode::Single => (vec![(cur[0].0, leaf)], prev[0].0, None),
                _ => (vec![(prev[0].0, cur[0].1), (cur[1].0, leaf)], prev[1].0, Some(cur[0].0)),
            }
        };
        for (i, r) in &base_pages {
            self.paint_page(painter, *i, *r);
        }
        let (Some(front), back) = (self.textures.get(&leaf_front), leaf_back.and_then(|b| self.textures.get(&b))) else {
            return;
        };
        let leaf_spec = curl::Leaf { rect: leaf, mirror, front: front.id(), back: back.map(|t| t.id()) };
        curl::paint(painter, &leaf_spec, turn.corner, turn.pointer);
    }

    fn handle_input(&mut self, ctx: &egui::Context, resp: &egui::Response, avail: Rect, now: f64) {
        let rtl = self.settings.rtl;
        // Keyboard
        let (next_key, prev_key) = if rtl { (Key::ArrowLeft, Key::ArrowRight) } else { (Key::ArrowRight, Key::ArrowLeft) };
        let keys = ctx.input(|i| {
            (
                i.key_pressed(next_key) || i.key_pressed(Key::PageDown) || i.key_pressed(Key::Space),
                i.key_pressed(prev_key) || i.key_pressed(Key::PageUp),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
                i.key_pressed(Key::Escape),
                i.viewport().fullscreen.unwrap_or(false),
            )
        });
        let (next, prev, home, end, esc, fullscreen) = keys;
        if next {
            self.turn(true, now, avail);
        }
        if prev {
            self.turn(false, now, avail);
        }
        if home {
            self.set_page(0);
        }
        if end {
            self.set_page(self.pages.saturating_sub(1));
        }
        if esc {
            if fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            } else {
                self.events.push(ReaderEvent::Close);
            }
        }

        // Pinch (touch) or ctrl+wheel zoom.
        let (zoom_delta, scroll, multi) = ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta(), i.multi_touch()));
        if (zoom_delta - 1.0).abs() > 1e-3 && resp.hovered() || multi.is_some() {
            let at = multi.map(|m| m.center_pos).or(resp.hover_pos()).unwrap_or(avail.center());
            if (zoom_delta - 1.0).abs() > 1e-3 {
                self.zoom_at(avail, at, self.zoom * zoom_delta);
            }
            if let Some(m) = multi
                && self.zoom > 1.01
            {
                self.pan -= m.translation_delta;
                self.clamp_pan(avail);
            }
        }
        let zoomed = self.zoom > 1.01;
        let busy = self.turn.as_ref().is_some_and(|t| t.anim.is_some())
            || self.slide.is_some()
            || self.rip.as_ref().is_some_and(|r| r.anim.is_some());

        // Wheel: pan when zoomed, otherwise turn pages.
        if resp.hovered() && (zoom_delta - 1.0).abs() <= 1e-3 {
            if zoomed {
                self.pan -= scroll;
                self.clamp_pan(avail);
            } else if scroll.y != 0.0 && !busy {
                self.wheel_acc += scroll.y;
                if self.wheel_acc.abs() > 60.0 {
                    self.turn(self.wheel_acc < 0.0, now, avail);
                    self.wheel_acc = 0.0;
                }
            }
        }

        // Taps: outer thirds turn, centre toggles toolbar, double-tap in centre zooms.
        if resp.double_clicked()
            && let Some(pos) = resp.interact_pointer_pos()
            && (pos.x - avail.center().x).abs() < avail.width() / 6.0
        {
            if zoomed {
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
            } else {
                self.zoom_at(avail, pos, 2.5);
            }
        } else if resp.clicked()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let third = avail.width() / 3.0;
            if pos.x < avail.left() + third && !zoomed {
                self.turn(rtl, now, avail);
            } else if pos.x > avail.right() - third && !zoomed {
                self.turn(!rtl, now, avail);
            } else {
                self.toolbar = !self.toolbar;
            }
        }

        // Swipe in from the top or bottom edge: show the bars, nothing else.
        if resp.drag_started()
            && let Some(pos) = resp.interact_pointer_pos()
            && (pos.y < avail.top() + 40.0 || pos.y > avail.bottom() - 40.0)
        {
            self.edge_drag = true;
            self.bars_until = now + 4.0;
        }
        if self.edge_drag {
            if resp.drag_stopped() || !resp.dragged() {
                self.edge_drag = false;
            }
            return;
        }

        // Drags: pan when zoomed; otherwise curl the page (or swipe for slide/none).
        if zoomed {
            if resp.dragged() {
                self.pan -= resp.drag_delta();
                self.clamp_pan(avail);
            }
            return;
        }
        if busy {
            return;
        }
        // Mostly-vertical drag: rip the page out (just skips to the next page; the file is untouched).
        if resp.drag_started() && self.next_start().is_some() {
            let d = resp.drag_delta();
            if d.y.abs() > d.x.abs() * 1.5 {
                // Tear the page under the finger (in dual mode the other page stays put).
                let at = resp.interact_pointer_pos().map(|p| p.x).unwrap_or(avail.center().x);
                let pages = self.layout(avail, self.page);
                let slot = pages
                    .iter()
                    .enumerate()
                    .min_by(|a, b| (a.1.1.center().x - at).abs().total_cmp(&(b.1.1.center().x - at).abs()))
                    .map_or(0, |(i, _)| i);
                self.rip = Some(Rip { offset: d, anim: None, slot });
                return;
            }
        }
        if let Some(rip) = &mut self.rip
            && rip.anim.is_none()
        {
            rip.offset += resp.drag_delta();
            if resp.drag_stopped() || !resp.dragged() {
                let complete = rip.offset.y.abs() > avail.height() * 0.22;
                let to = if complete {
                    vec2(rip.offset.x * 1.6, rip.offset.y.signum() * avail.height() * 1.3)
                } else {
                    Vec2::ZERO
                };
                rip.anim = Some((now, rip.offset, to, complete));
            }
            ctx.request_repaint();
            return;
        }
        let (leaf, mirror) = self.leaf_rect(avail);
        if resp.drag_started()
            && let Some(pos) = resp.interact_pointer_pos()
        {
            let local = curl::local_of(leaf, mirror, pos);
            let forward = local.x > 0.0;
            if self.curl_ok(forward) {
                // Near a corner: curl that corner. Elsewhere on the edge: turn the whole edge.
                let h = leaf.height();
                let y = local.y.clamp(0.0, h);
                let corner_y = if y < h * 0.2 { 0.0 } else if y > h * 0.8 { h } else { y };
                let corner = vec2(leaf.width(), corner_y);
                self.turn = Some(Turn { forward, corner, pointer: if forward { corner } else { vec2(-leaf.width(), corner.y) }, anim: None });
            }
        }
        if let Some(turn) = &mut self.turn
            && turn.anim.is_none()
        {
            if let Some(pos) = resp.interact_pointer_pos() {
                let local = curl::local_of(leaf, mirror, pos);
                let corner_grab = turn.corner.y == 0.0 || turn.corner.y == leaf.height();
                // Edge grabs follow the finger vertically only a little, keeping the fold upright.
                let y = if corner_grab && turn.forward { local.y } else { turn.corner.y + (local.y - turn.corner.y) * 0.3 };
                let x = if turn.forward { local.x } else { local.x.min(leaf.width()) };
                turn.pointer = vec2(x, y);
            }
            if resp.drag_stopped() {
                self.release_turn(now, leaf.width());
            }
            ctx.request_repaint();
        } else if resp.drag_stopped() {
            let dx = resp.total_drag_delta().map(|d| d.x).unwrap_or(0.0);
            if dx.abs() > 60.0 {
                let forward = (dx < 0.0) != rtl;
                self.turn(forward, now, avail);
            }
        }
    }

    fn toolbar_ui(&mut self, ctx: &egui::Context, avail: Rect) {
        let mut changed = false;
        let before = (self.settings.mode, self.settings.rtl, self.settings.anim);
        let top = egui::Area::new(egui::Id::unique("reader_top"))
            .fixed_pos(avail.left_top())
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new().fill(Color32::from_black_alpha(200)).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(avail.width() - 16.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("‹ Library").clicked() {
                            self.events.push(ReaderEvent::Close);
                        }
                        ui.label(egui::RichText::new(&self.title).strong().color(Color32::WHITE));
                        ui.separator();
                        ui.selectable_value(&mut self.settings.mode, Mode::Single, "Single");
                        ui.selectable_value(&mut self.settings.mode, Mode::Dual, "Dual");
                        ui.selectable_value(&mut self.settings.mode, Mode::DualCover, "Dual + cover");
                        ui.separator();
                        ui.toggle_value(&mut self.settings.rtl, "Right-to-left");
                        ui.separator();
                        if ui.button("Fit page").clicked() {
                            self.zoom = 1.0;
                            self.pan = Vec2::ZERO;
                        }
                        if ui.button("Fit width").clicked() {
                            self.fit_width(avail);
                        }
                        ui.separator();
                        egui::ComboBox::from_id_salt("anim")
                            .selected_text(format!("Turn: {:?}", self.settings.anim))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.settings.anim, Anim::Curl, "Curl");
                                ui.selectable_value(&mut self.settings.anim, Anim::Slide, "Slide");
                                ui.selectable_value(&mut self.settings.anim, Anim::None, "None");
                            });
                        let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                        if ui.button(if fs { "Exit full screen" } else { "Full screen" }).clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                        }
                    });
                });
            });
        let bottom = egui::Area::new(egui::Id::unique("reader_bottom"))
            .fixed_pos(pos2(avail.left(), avail.bottom() - 56.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new().fill(Color32::from_black_alpha(200)).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(avail.width() - 16.0);
                    ui.horizontal(|ui| {
                        let (s, n) = self.spread_at(self.page);
                        let label = if n == 2 { format!("{}-{} / {}", s + 1, s + 2, self.pages) } else { format!("{} / {}", s + 1, self.pages) };
                        ui.label(egui::RichText::new(label).color(Color32::WHITE));
                        let mut p = self.page + 1;
                        ui.spacing_mut().slider_width = (avail.width() - 160.0).max(100.0);
                        if ui.add(egui::Slider::new(&mut p, 1..=self.pages.max(1)).show_value(false)).changed() {
                            self.set_page(p - 1);
                        }
                    });
                });
            });
        self.bar_h = (top.response.rect.height(), bottom.response.rect.height());
        if before != (self.settings.mode, self.settings.rtl, self.settings.anim) {
            changed = true;
        }
        if changed {
            self.turn = None;
            self.slide = None;
            self.page = self.spread_at(self.page).0;
            self.events.push(ReaderEvent::SettingsChanged(self.settings));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        let s = ReaderSettings { mode: Mode::DualCover, rtl: true, anim: Anim::Slide };
        let d = ReaderSettings::decode(&s.encode());
        assert_eq!((d.mode, d.rtl, d.anim), (s.mode, s.rtl, s.anim));
    }
}
