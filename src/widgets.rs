//! Pieces drawn the same way on every screen: cover cards, list rows, inline confirmations and empty states.

use crate::theme;
use egui::{Color32, FontId, Rect, RichText, Sense, Stroke, Vec2, pos2, vec2};

/// A grid card on wide windows, and the height of its cover; [`crate::sortbar::scaled_card`] fits it to phones.
pub const CARD: Vec2 = vec2(150.0, 268.0);
pub const COVER_H: f32 = 220.0;
/// List row thumbnail.
pub const THUMB: Vec2 = vec2(40.0, 60.0);

/// A cover scaled into `rect`, on a placeholder until it loads.
pub fn paint_cover(painter: &egui::Painter, rect: Rect, tex: Option<&egui::TextureHandle>) {
    painter.rect_filled(rect, 4.0, theme::RAISED);
    if let Some(tex) = tex {
        let s = tex.size_vec2();
        let scale = (rect.width() / s.x).min(rect.height() / s.y);
        painter.image(tex.id(), Rect::from_center_size(rect.center(), s * scale), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
}

/// What a [`cover_card`] shows over and under its cover.
#[derive(Default)]
pub struct Card<'a> {
    pub title: &'a str,
    /// Second line under the title; without it the title gets two lines.
    pub subtitle: &'a str,
    /// Top-left badge: text and fill.
    pub status: Option<(&'a str, Color32)>,
    /// Top-right check mark.
    pub read: bool,
    /// Bottom-right kind badge: a row of books (a series) instead of an open book (one comic).
    pub series: bool,
    /// Reading progress along the bottom edge, 0 to 1.
    pub progress: Option<f32>,
    /// Gold outline: a pulled series.
    pub pulled: bool,
    /// A second card edge behind the cover, for groups and series.
    pub stacked: bool,
    /// "+ Pull" / "Pulled" pill at the bottom left: (id, pulled, looking the series up).
    pub pill: Option<(egui::Id, bool, bool)>,
    /// Text on the cover while there is no image.
    pub placeholder: &'a str,
}

/// A cover card in a grid. Returns the card's response (click, context menu, hover text are the caller's) and
/// whether the pull pill was clicked. Badge slots: status top-left, read top-right, kind bottom-right, progress
/// along the bottom. The bottom-right corner above the progress strip is kept for a state button.
pub fn cover_card(ui: &mut egui::Ui, tex: Option<&egui::TextureHandle>, card: &Card) -> (egui::Response, bool) {
    let (size, cover_h) = crate::sortbar::scaled_card(ui.ctx(), CARD, COVER_H);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(rect) {
        return (resp, false);
    }
    let cover = Rect::from_min_size(rect.min, vec2(size.x, cover_h));
    // Taller than the card: the stacked edge peeks out above it.
    let painter = ui.painter_at(rect.expand2(vec2(0.0, 6.0)));
    if card.stacked {
        painter.rect_filled(cover.translate(vec2(4.0, -4.0)), 4.0, theme::HI);
    }
    paint_cover(&painter, cover, tex);
    if tex.is_none() && !card.placeholder.is_empty() {
        painter.text(cover.center(), egui::Align2::CENTER_CENTER, card.placeholder, FontId::proportional(theme::SMALL), theme::WEAK);
    }
    if let Some((text, fill)) = card.status {
        badge(&painter, cover.left_top() + vec2(6.0, 6.0), text, fill);
    }
    if card.read {
        let c = cover.right_top() + vec2(-16.0, 16.0);
        painter.circle_filled(c, 10.0, theme::SCRIM);
        painter.add(egui::Shape::line(vec![c + vec2(-4.5, 0.0), c + vec2(-1.5, 3.5), c + vec2(4.5, -3.5)], Stroke::new(2.0, theme::TEXT)));
    }
    kind_badge(&painter, cover, card.series);
    if let Some(frac) = card.progress {
        let bar = Rect::from_min_size(cover.left_bottom() - vec2(0.0, 4.0), vec2(size.x, 4.0));
        painter.rect_filled(bar, 0.0, theme::SCRIM);
        painter.rect_filled(Rect::from_min_size(bar.min, vec2(size.x * frac.clamp(0.0, 1.0), 4.0)), 0.0, theme::ACCENT);
    }
    if card.pulled {
        painter.rect_stroke(cover, 4.0, Stroke::new(2.0, theme::PULLED), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        painter.rect_stroke(cover, 4.0, Stroke::new(2.0, theme::ACCENT), egui::StrokeKind::Inside);
    }

    let text = Rect::from_min_max(pos2(rect.left(), cover.bottom() + 4.0), rect.max);
    let p = painter.with_clip_rect(text);
    let line = |s: &str, size: f32, color: Color32, rows: usize| {
        let mut job = egui::text::LayoutJob::simple(s.to_owned(), FontId::proportional(size), color, rect.width());
        job.wrap.max_rows = rows;
        p.layout_job(job)
    };
    let title = line(card.title, theme::BODY, ui.visuals().strong_text_color(), if card.subtitle.is_empty() { 2 } else { 1 });
    let h = title.size().y;
    p.galley(text.min, title, theme::TEXT);
    if !card.subtitle.is_empty() {
        p.galley(text.min + vec2(0.0, h + 2.0), line(card.subtitle, theme::SMALL, theme::WEAK, 1), theme::WEAK);
    }

    let mut pill_clicked = false;
    if let Some((id, on, busy)) = card.pill {
        let label = if busy { "Finding…" } else if on { "Pulled" } else { "+ Pull" };
        let font = FontId::proportional(theme::SMALL);
        let w = painter.layout_no_wrap(label.to_owned(), font.clone(), theme::TEXT).size().x + 20.0;
        let r = Rect::from_min_size(cover.left_bottom() + vec2(6.0, -30.0), vec2(w, 24.0));
        let b = ui.interact(r, id, if busy { Sense::hover() } else { Sense::click() });
        let (fill, ink) = match (on, busy) {
            (true, _) => (theme::PULLED, theme::INK_DARK),
            (false, true) => (theme::SCRIM, theme::WEAK),
            (false, false) if b.hovered() => (theme::HI, theme::PULLED),
            (false, false) => (theme::SCRIM, theme::PULLED),
        };
        painter.rect(r, 12.0, fill, Stroke::new(1.0, theme::PULLED.gamma_multiply(0.5)), egui::StrokeKind::Inside);
        painter.text(r.center(), egui::Align2::CENTER_CENTER, label, font, ink);
        pill_clicked = !busy && b.on_hover_text(if on { crate::pulls::UNPULL_HINT } else { crate::pulls::PULL_HINT }).clicked();
    }
    (resp, pill_clicked)
}

/// A small filled label on a cover.
fn badge(painter: &egui::Painter, at: egui::Pos2, text: &str, fill: Color32) {
    let g = painter.layout_no_wrap(text.to_owned(), FontId::proportional(theme::SMALL), theme::ink_on(fill));
    let r = Rect::from_min_size(at, vec2(g.size().x + 10.0, 20.0));
    painter.rect_filled(r, 4.0, fill);
    painter.galley(r.center() - g.size() / 2.0, g, theme::TEXT);
}

/// Bottom-right corner of a cover: an open book for a single comic, a row of books for a series.
fn kind_badge(painter: &egui::Painter, cover: Rect, series: bool) {
    let badge = Rect::from_min_size(cover.right_bottom() + vec2(-28.0, -31.0), vec2(22.0, 20.0));
    painter.rect_filled(badge, 4.0, theme::SCRIM);
    let icon = if series { "📚" } else { "📖" };
    painter.text(badge.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(theme::SMALL), theme::TEXT);
}

/// What a [`list_row`] shows beside its thumbnail.
#[derive(Default)]
pub struct Row<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    /// Coloured status word before the subtitle.
    pub chip: Option<(&'a str, Color32)>,
    /// Shown under the subtitle in red, wrapped (touch screens can't hover for it).
    pub error: Option<&'a str>,
    pub selected: bool,
}

/// One list row: 40×60 thumbnail, title and subtitle, then `actions` right-aligned (added right to left).
/// Returns the thumbnail's response (paint the cover into its rect) and the title's; both sense clicks.
pub fn list_row(ui: &mut egui::Ui, row: Row, actions: impl FnOnce(&mut egui::Ui)) -> (egui::Response, egui::Response) {
    let h = THUMB.y.max(ui.spacing().interact_size.y);
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(4, 2))
        .corner_radius(theme::RADIUS)
        .fill(if row.selected { theme::RAISED } else { Color32::TRANSPARENT })
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_height(h);
                let thumb = ui.allocate_exact_size(THUMB, Sense::click()).1;
                let title = ui
                    .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        actions(ui);
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            let small = egui::TextStyle::Small.resolve(ui.style());
                            if row.error.is_none() {
                                // Centre the two lines on the thumbnail.
                                let text_h = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y + small.size * 1.3;
                                ui.add_space(((h - text_h) / 2.0).max(0.0));
                            }
                            let title = ui.add(egui::Label::new(RichText::new(row.title).strong()).truncate().sense(Sense::click()));
                            let mut job = egui::text::LayoutJob::default();
                            if let Some((chip, color)) = row.chip {
                                job.append(chip, 0.0, egui::TextFormat::simple(small.clone(), color));
                                if !row.subtitle.is_empty() {
                                    job.append(" · ", 0.0, egui::TextFormat::simple(small.clone(), theme::WEAK));
                                }
                            }
                            job.append(row.subtitle, 0.0, egui::TextFormat::simple(small, theme::WEAK));
                            if !job.is_empty() {
                                ui.add(egui::Label::new(job).truncate());
                            }
                            if let Some(err) = row.error {
                                ui.add(egui::Label::new(RichText::new(err).small().color(theme::FAILED)).wrap());
                            }
                            title
                        })
                        .inner
                    })
                    .inner;
                (thumb, title)
            })
            .inner
        })
        .inner
}

/// Answer from a [`confirm`] card.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    Waiting,
    Cancel,
    /// Index into the `actions` given.
    Pick(usize),
}

/// An inline confirmation card: `title`, `detail`, one button per action (the last one red: the destructive
/// choice), then Cancel.
pub fn confirm(ui: &mut egui::Ui, title: &str, detail: &str, actions: &[&str]) -> Confirm {
    let mut out = Confirm::Waiting;
    egui::Frame::NONE
        .fill(theme::SURFACE)
        .stroke(Stroke::new(1.0, theme::FAILED))
        .corner_radius(theme::RADIUS)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).strong());
            if !detail.is_empty() {
                ui.label(detail);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (i, a) in actions.iter().enumerate() {
                    let b = if i + 1 == actions.len() {
                        egui::Button::new(RichText::new(*a).color(Color32::WHITE)).fill(theme::FAILED)
                    } else {
                        egui::Button::new(*a)
                    };
                    if ui.add(b).clicked() {
                        out = Confirm::Pick(i);
                    }
                }
                if ui.button("Cancel").clicked() {
                    out = Confirm::Cancel;
                }
            });
        });
    out
}

/// A page with nothing to show: a heading, one line, up to two buttons (the first the primary one). Returns the
/// index of the clicked button.
pub fn empty_state(ui: &mut egui::Ui, heading: &str, line: &str, buttons: &[&str]) -> Option<usize> {
    let mut out = None;
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.2).clamp(16.0, 160.0));
        ui.heading(heading);
        if !line.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(line).color(theme::WEAK));
        }
        ui.add_space(12.0);
        for (i, b) in buttons.iter().enumerate() {
            let button = if i == 0 { egui::Button::new(RichText::new(*b).color(Color32::WHITE)).fill(theme::ACCENT) } else { egui::Button::new(*b) };
            if ui.add(button).clicked() {
                out = Some(i);
            }
        }
    });
    out
}
