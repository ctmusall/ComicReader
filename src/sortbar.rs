//! Shared sort and filter controls used by every list/grid view.

use std::cmp::Ordering;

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
