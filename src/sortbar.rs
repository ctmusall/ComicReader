//! Shared sort and filter controls used by every list/grid view.

use std::cmp::Ordering;

/// Bottom-right corner of a cover: an open book for a single comic, a row of books for a series.
/// Sits above the 5 px progress bar that library cards draw along the bottom edge.
pub fn kind_badge(painter: &egui::Painter, cover: egui::Rect, series: bool) {
    let badge = egui::Rect::from_min_size(cover.right_bottom() + egui::vec2(-28.0, -31.0), egui::vec2(22.0, 20.0));
    painter.rect_filled(badge, 4.0, egui::Color32::from_black_alpha(170));
    let icon = if series { "📚" } else { "📖" };
    painter.text(badge.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(13.0), egui::Color32::WHITE);
}

/// "Sort: <field>" dropdown plus an Ascending/Descending toggle. Returns true when either changed.
pub fn sort_bar<T: Copy + PartialEq>(ui: &mut egui::Ui, id: &str, options: &[(T, &str)], current: &mut T, desc: &mut bool) -> bool {
    let mut changed = false;
    let label = options.iter().find(|o| o.0 == *current).map(|o| o.1).unwrap_or("");
    egui::ComboBox::from_id_salt(id).selected_text(format!("Sort: {label}")).show_ui(ui, |ui| {
        for (value, name) in options {
            changed |= ui.selectable_value(current, *value, *name).changed();
        }
    });
    if ui.button(if *desc { "Descending" } else { "Ascending" }).on_hover_text("Reverse the order").clicked() {
        *desc = !*desc;
        changed = true;
    }
    changed
}

/// Text filter box with a Clear button once it has text.
pub fn filter_box(ui: &mut egui::Ui, text: &mut String, hint: &str) -> bool {
    let mut changed = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(180.0)).changed();
    if !text.is_empty() && ui.small_button("Clear").clicked() {
        text.clear();
        changed = true;
    }
    changed
}

/// Card fill: one step up from the window background, so grouped content reads as a surface.
pub fn card_fill(ui: &egui::Ui) -> egui::Color32 {
    if ui.visuals().dark_mode { egui::Color32::from_gray(36) } else { egui::Color32::WHITE }
}

/// A raised, rounded surface that groups related controls or information. Fills the available width.
pub fn card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::NONE
        .fill(card_fill(ui))
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(8)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A card with a heading line.
pub fn titled_card<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    card(ui, |ui| {
        let size = egui::TextStyle::Body.resolve(ui.style()).size + 2.0;
        ui.label(egui::RichText::new(title).strong().size(size));
        ui.add_space(4.0);
        add(ui)
    })
}

/// Frame for a view's toolbar panel: card-colored strip with even padding.
pub fn toolbar_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::NONE.fill(card_fill(ui)).inner_margin(egui::Margin::symmetric(12, 8))
}

/// Apply a descending flag to an ascending comparison.
pub fn dir(o: Ordering, desc: bool) -> Ordering {
    if desc { o.reverse() } else { o }
}

/// Case-insensitive "contains" for filters; an empty needle matches everything.
pub fn has(haystack: &str, needle_lower: &str) -> bool {
    needle_lower.is_empty() || haystack.to_lowercase().contains(needle_lower)
}

/// Size of a cover card in a grid, and the height of its cover: `card`/`cover_h` on wide windows; on phones scaled
/// so three columns fill the width (two on very narrow screens). The text under the cover wraps into more lines
/// at that width, so its area grows by a third.
pub fn scaled_card(ctx: &egui::Context, card: egui::Vec2, cover_h: f32) -> (egui::Vec2, f32) {
    if !crate::compact(ctx) {
        return (card, cover_h);
    }
    // Central panel margins and the gaps between cards.
    let avail = ctx.content_rect().width() - 32.0;
    // 3 across a phone held upright (2 on tiny ones); on its side, as many ~140 point cards as fit.
    let cols = if avail < 330.0 { 2.0 } else { (avail / 140.0).floor().max(3.0) };
    let w = ((avail - 8.0 * (cols - 1.0)) / cols).floor();
    let s = w / card.x;
    (
        egui::vec2(w, cover_h * s + (card.y - cover_h) * 1.35),
        cover_h * s,
    )
}

/// Which part of a toolbar ([`toolbar`], [`app_bar`]) is asking for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// [`toolbar`]: always visible (back button and title in the reader).
    Main,
    /// Filters, sort and settings, laid out in [`group`]s: in the strip on wide windows, in a sheet on phones.
    More,
    /// [`app_bar`] on phones: the title (a heading, or a picker such as the browse source).
    Title,
    /// [`app_bar`]: the search field ([`search_field`]) and its buttons. Phones show it full width after 🔍.
    Search,
    /// [`app_bar`]: buttons that stay in the bar (on phones laid out right to left, after ⚙); see [`overflow`].
    Actions,
}

/// Whether a view's bar takes the one-row phone layout: on phones, and wherever the bar is under 700 points wide
/// (a tablet held upright, beside the rail). Call it where the bar goes, before [`app_bar`].
pub fn bar_narrow(ui: &egui::Ui) -> bool {
    crate::compact(ui.ctx()) || ui.available_width() < 700.0
}

fn narrow_id() -> egui::Id {
    egui::Id::NULL.with("bar_narrow")
}

/// Inside an [`app_bar`] (and the tabs under it): whether that bar took the phone layout.
pub fn in_narrow_bar(ui: &egui::Ui) -> bool {
    ui.data(|d| d.get_temp::<bool>(narrow_id())).unwrap_or_else(|| crate::compact(ui.ctx()))
}

/// What [`app_bar`] lays out besides the title.
#[derive(Clone, Copy, Default)]
pub struct BarSpec {
    /// A "‹" back button before the title (phones).
    pub back: bool,
    /// A search field (`Part::Search`); phones open it with 🔍.
    pub search: bool,
    /// Options in a sheet (`Part::More`); phones open it with ⚙.
    pub sheet: bool,
}

/// What happened in an [`app_bar`].
#[derive(Clone, Copy, Default)]
pub struct Bar {
    pub back: bool,
    /// The phone search field was closed with ×: clear the query.
    pub search_closed: bool,
}

/// A view's top bar. Wide windows: one wrapped strip of search, actions and options. Phones: one row with the
/// title and icon buttons (🔍 search, ⚙ options sheet, actions); 🔍 turns the whole row into the search field.
pub fn app_bar(ui: &mut egui::Ui, id: &str, spec: BarSpec, mut add: impl FnMut(&mut egui::Ui, Part)) -> Bar {
    let mut bar = Bar::default();
    let narrow = bar_narrow(ui);
    ui.data_mut(|d| d.insert_temp(narrow_id(), narrow));
    if !narrow {
        ui.horizontal_wrapped(|ui| {
            // Detail pages: back and title on wide windows too.
            if spec.back {
                bar.back = ui.button("‹ Back").clicked();
                add(ui, Part::Title);
            }
            if spec.search {
                add(ui, Part::Search);
            }
            add(ui, Part::Actions);
            if spec.sheet {
                add(ui, Part::More);
            }
        });
        return bar;
    }
    let search_id = ui.make_persistent_id(id).with("search_open");
    let sheet_id = ui.make_persistent_id(id).with("options_open");
    let mut searching = spec.search && ui.data(|d| d.get_temp::<bool>(search_id).unwrap_or(false));
    let mut open = ui.data(|d| d.get_temp::<bool>(sheet_id).unwrap_or(false));
    let icon = |ui: &mut egui::Ui, glyph: &str| ui.add(egui::Button::new(egui::RichText::new(glyph).size(20.0)).frame(false).min_size(egui::vec2(44.0, 44.0)));
    ui.horizontal(|ui| {
        ui.set_min_height(44.0);
        if searching {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon(ui, "×").clicked() {
                    searching = false;
                    bar.search_closed = true;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| add(ui, Part::Search));
            });
            return;
        }
        if spec.back && icon(ui, "‹").clicked() {
            bar.back = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if spec.sheet && icon(ui, "⚙").clicked() {
                open = true;
            }
            add(ui, Part::Actions);
            if spec.search && icon(ui, "🔍").clicked() {
                searching = true;
                ui.data_mut(|d| d.insert_temp(egui::Id::NULL.with("focus_search"), true));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| add(ui, Part::Title));
        });
    });
    if open {
        let screen = ui.ctx().content_rect();
        let modal = egui::Modal::new(sheet_id.with("sheet")).show(ui.ctx(), |ui| {
            ui.set_width((screen.width() - 48.0).min(480.0));
            egui::ScrollArea::vertical().max_height(screen.height() * 0.7).show(ui, |ui| add(ui, Part::More));
            ui.add_space(8.0);
            ui.vertical_centered_justified(|ui| ui.button("Done").clicked()).inner
        });
        if modal.inner || modal.should_close() {
            open = false;
        }
    }
    ui.data_mut(|d| {
        d.insert_temp(search_id, searching);
        d.insert_temp(sheet_id, open);
    });
    bar
}

/// A view's search box: `wide` points wide on wide windows, the rest of the row on phones (keeping `keep` points
/// for buttons after it). Takes the keyboard focus when the phone app bar has just opened it.
pub fn search_field(ui: &mut egui::Ui, text: &mut String, hint: &str, wide: f32, keep: f32) -> egui::Response {
    let w = if in_narrow_bar(ui) { (ui.available_width() - keep).max(80.0) } else { wide };
    let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(w));
    if ui.data_mut(|d| d.remove_temp::<bool>(egui::Id::NULL.with("focus_search"))).unwrap_or(false) {
        r.request_focus();
    }
    r
}

/// Less-used actions: a "…" menu on phones, plain buttons in the strip on wide windows.
pub fn overflow(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    if in_narrow_bar(ui) {
        ui.menu_button(egui::RichText::new("…").size(20.0), add);
    } else {
        add(ui);
    }
}

/// A view title in the phone app bar.
pub fn title(ui: &mut egui::Ui, text: &str) {
    ui.add(egui::Label::new(egui::RichText::new(text).heading()).truncate());
}

/// A view's toolbar. `add` is called once per [`Part`]. Wide windows show both parts in one wrapped strip. Phones
/// show `Main` with an "Options" button that opens `More` in a sheet, one labeled group per section.
pub fn toolbar(ui: &mut egui::Ui, id: &str, mut add: impl FnMut(&mut egui::Ui, Part)) {
    if !crate::compact(ui.ctx()) {
        ui.horizontal_wrapped(|ui| {
            add(ui, Part::Main);
            add(ui, Part::More);
        });
        return;
    }
    let open_id = ui.make_persistent_id(id).with("options_open");
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    ui.horizontal(|ui| {
        // The button is laid out right to left first so `Main` gets whatever width is left.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Options").clicked() {
                open = true;
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                add(ui, Part::Main)
            });
        });
    });
    if open {
        let screen = ui.ctx().content_rect();
        let modal = egui::Modal::new(open_id.with("sheet")).show(ui.ctx(), |ui| {
            ui.set_width((screen.width() - 48.0).min(480.0));
            egui::ScrollArea::vertical()
                .max_height(screen.height() * 0.7)
                .show(ui, |ui| {
                    add(ui, Part::More);
                });
            ui.add_space(8.0);
            ui.vertical_centered_justified(|ui| ui.button("Done").clicked())
                .inner
        });
        if modal.inner || modal.should_close() {
            open = false;
        }
    }
    ui.data_mut(|d| d.insert_temp(open_id, open));
}

/// One section of a toolbar's `More` part: inline after a separator in the wide strip, or a titled row of
/// wrapped controls in the phone sheet.
pub fn group(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    if ui.layout().main_dir().is_horizontal() {
        ui.separator();
        add(ui);
    } else {
        ui.add_space(6.0);
        ui.label(egui::RichText::new(title).strong());
        ui.horizontal_wrapped(add);
    }
}

/// A detail page's info column (cover, description): a left panel on wide windows, a scrolling strip over the
/// content on phones, where a side column would leave no room.
pub fn info_panel(ui: &egui::Ui, id: &str, wide: f32) -> egui::Panel {
    if crate::compact(ui.ctx()) {
        // Own id: a shared one would hand the full-width top strip's size to the left panel after rotating.
        let h = ui.ctx().content_rect().height() * 0.25;
        egui::Panel::top(format!("{id}_top")).resizable(false).default_size(h).max_size(h)
    } else {
        egui::Panel::left(id).default_size(wide).max_size(ui.ctx().content_rect().width() * 0.4)
    }
}

/// A detail page's cover with `rest` (title, facts, buttons) under it on wide windows; on phones a small
/// cover with `rest` beside it, so the info strip stays short. Returns the cover's rect to paint into.
pub fn info_head(ui: &mut egui::Ui, wide: egui::Vec2, rest: impl FnOnce(&mut egui::Ui)) -> egui::Rect {
    if crate::compact(ui.ctx()) {
        ui.horizontal_top(|ui| {
            let (rect, _) = ui.allocate_exact_size(wide * 0.4, egui::Sense::hover());
            ui.vertical(rest);
            rect
        })
        .inner
    } else {
        let (rect, _) = ui.allocate_exact_size(wide, egui::Sense::hover());
        rest(ui);
        rect
    }
}

/// Label/control rows: a two-column grid on wide windows; on phones each label sits above its control.
/// Rows end with `ui.end_row()` either way.
pub fn form(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    if crate::compact(ui.ctx()) {
        ui.vertical(add);
    } else {
        egui::Grid::new(id)
            .num_columns(2)
            .spacing([24.0, 10.0])
            .min_col_width(170.0)
            .show(ui, add);
    }
}

/// Sub-tabs of a view. Phones get one full-width row of equal segments, so they never wrap.
pub fn tabs<T: Copy + PartialEq>(ui: &mut egui::Ui, current: &mut T, options: &[(T, &str)]) {
    if !in_narrow_bar(ui) {
        for (v, label) in options {
            ui.selectable_value(current, *v, *label);
        }
        return;
    }
    let w = (ui.available_width() - ui.spacing().item_spacing.x * (options.len() as f32 - 1.0))
        / options.len() as f32;
    ui.horizontal(|ui| {
        for (v, label) in options {
            let b =
                egui::Button::selectable(*current == *v, egui::RichText::new(*label).size(15.0))
                    .min_size(egui::vec2(w, 40.0));
            if ui.add_sized(egui::vec2(w, 40.0), b).clicked() {
                *current = *v;
            }
        }
    });
}
