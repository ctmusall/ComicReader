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

/// Apply a descending flag to an ascending comparison.
pub fn dir(o: Ordering, desc: bool) -> Ordering {
    if desc { o.reverse() } else { o }
}

/// Case-insensitive "contains" for filters; an empty needle matches everything.
pub fn has(haystack: &str, needle_lower: &str) -> bool {
    needle_lower.is_empty() || haystack.to_lowercase().contains(needle_lower)
}
