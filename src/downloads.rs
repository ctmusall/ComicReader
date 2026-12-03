//! Downloads page: every queued, running, failed, cancelled and finished download.

use crate::sortbar::has;
use crate::{App, DlState};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Show {
    #[default]
    All,
    Active,
    Done,
    Problems,
}

/// Filter state for the Downloads page.
#[derive(Default)]
pub struct DownloadsView {
    text: String,
    show: Show,
    newest_first: bool,
}
use egui::Color32;

enum Action {
    Cancel(String),
    Retry(String),
    Read(String),
    Forget(String),
    ImportFile(String),
    CancelAll,
    ClearFinished,
}

impl App {
    pub(crate) fn dl_state(&self, key: &str) -> Option<&DlState> {
        self.downloads.iter().find(|e| e.key == key).map(|e| &e.state)
    }

    pub(crate) fn set_dl(&mut self, key: &str, state: DlState) {
        if let Some(e) = self.downloads.iter_mut().find(|e| e.key == key) {
            e.state = state;
        }
    }

    /// Active or failed download started for a tracker issue: (key, state).
    pub(crate) fn issue_dl(&self, issue_id: i64) -> Option<(String, DlState)> {
        self.downloads
            .iter()
            .rev()
            .find(|e| e.metron.is_some_and(|m| m.1 == issue_id) && matches!(e.state, DlState::Queued | DlState::Running(..) | DlState::Failed(_)))
            .map(|e| (e.key.clone(), e.state.clone()))
    }

    /// Cancel a queued or running download. The worker skips or aborts it; a partial file is deleted.
    pub fn cancel_download(&mut self, key: &str) {
        if self.dl_state(key).is_some_and(DlState::active) {
            self.cancelled.lock().unwrap().insert(key.to_string());
            self.set_dl(key, DlState::Cancelled);
        }
    }

    pub fn downloads_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();
        let active = self.downloads.iter().filter(|d| d.state.active()).count();
        egui::Panel::top("dl_tools").frame(crate::sortbar::toolbar_frame(ui)).show(ui, |ui| {
            if !crate::sortbar::bar_narrow(ui) {
                ui.heading("Downloads");
                ui.add_space(4.0);
            }
            let spec = crate::sortbar::BarSpec { search: true, sheet: true, ..Default::default() };
            let bar = crate::sortbar::app_bar(ui, "dl_tools", spec, |ui, part| match part {
                crate::sortbar::Part::Title => crate::sortbar::title(ui, "Downloads"),
                crate::sortbar::Part::Search => {
                    crate::sortbar::search_field(ui, &mut self.dl_view.text, "Filter downloads…", 200.0, 0.0);
                }
                crate::sortbar::Part::Actions => crate::sortbar::overflow(ui, |ui| {
                    if ui.add_enabled(active > 0, egui::Button::new("Cancel all")).clicked() {
                        actions.push(Action::CancelAll);
                    }
                    if ui.button("Clear finished").clicked() {
                        actions.push(Action::ClearFinished);
                    }
                }),
                crate::sortbar::Part::More => crate::sortbar::group(ui, "Show", |ui| {
                    for (s, label) in [(Show::All, "All"), (Show::Active, "Active"), (Show::Done, "Done"), (Show::Problems, "Failed / cancelled")] {
                        ui.selectable_value(&mut self.dl_view.show, s, label);
                    }
                    ui.checkbox(&mut self.dl_view.newest_first, "Newest first");
                }),
                _ => {}
            });
            if bar.search_closed {
                self.dl_view.text.clear();
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            ui.weak(format!("{active} active · {} total", self.downloads.len()));
            ui.separator();
            if self.downloads.is_empty() {
                ui.weak("Nothing downloaded yet. Use Download on a comic in Browse or Pulls.");
            }
            let t = self.dl_view.text.to_lowercase();
            let show = self.dl_view.show;
            // Owned copies, so painting covers (needs `&mut self`) can happen inside the loop.
            let mut rows: Vec<crate::DlEntry> = self
                .downloads
                .iter()
                .filter(|e| has(&e.issue.title, &t) || has(&e.series.title, &t))
                .filter(|e| match show {
                    Show::All => true,
                    Show::Active => e.state.active(),
                    Show::Done => e.state == DlState::Done,
                    Show::Problems => matches!(e.state, DlState::Failed(_) | DlState::Cancelled),
                })
                .cloned()
                .collect();
            if self.dl_view.newest_first {
                rows.reverse();
            }
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for e in &rows {
                    crate::sortbar::card(ui, |ui| ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(40.0, 60.0), egui::Sense::hover());
                        self.paint_cover(ui, &e.series.cover, rect);
                        ui.vertical(|ui| {
                            ui.label(&e.issue.title);
                            ui.weak(&e.series.title);
                            // Shown, not a tooltip: touch screens can't hover.
                            if let DlState::Failed(err) = &e.state {
                                ui.add(egui::Label::new(egui::RichText::new(err).small().color(Color32::from_rgb(230, 120, 100))).wrap());
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let key = e.key.clone();
                            match &e.state {
                                DlState::Queued => {
                                    if ui.button("Cancel").clicked() {
                                        actions.push(Action::Cancel(key));
                                    }
                                    ui.label("Queued");
                                }
                                DlState::Running(d, t) => {
                                    if ui.button("Cancel").clicked() {
                                        actions.push(Action::Cancel(key));
                                    }
                                    let mb = |b: usize| b as f32 / 1_048_576.0;
                                    let (frac, text) = if *t > 0 {
                                        (*d as f32 / *t as f32, format!("{:.0} / {:.0} MB", mb(*d), mb(*t)))
                                    } else {
                                        (0.0, format!("{:.0} MB", mb(*d)))
                                    };
                                    ui.add(egui::ProgressBar::new(frac).desired_width(160.0).text(text));
                                }
                                DlState::Done => {
                                    if ui.button("Remove from list").clicked() {
                                        actions.push(Action::Forget(key.clone()));
                                    }
                                    if ui.button("Read").clicked() {
                                        actions.push(Action::Read(key));
                                    }
                                    ui.colored_label(Color32::from_rgb(90, 180, 110), "Done");
                                }
                                DlState::Failed(err) => {
                                    if ui.button("Remove from list").clicked() {
                                        actions.push(Action::Forget(key.clone()));
                                    }
                                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                                    if ui.button("Import file…").on_hover_text("Downloaded it yourself? Pick the file and it counts as this issue").clicked() {
                                        actions.push(Action::ImportFile(key.clone()));
                                    }
                                    if ui.button("Retry").clicked() {
                                        actions.push(Action::Retry(key));
                                    }
                                    ui.colored_label(Color32::from_rgb(230, 120, 100), "Failed").on_hover_text(err);
                                }
                                DlState::Cancelled => {
                                    if ui.button("Remove from list").clicked() {
                                        actions.push(Action::Forget(key.clone()));
                                    }
                                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                                    if ui.button("Import file…").on_hover_text("Downloaded it yourself? Pick the file and it counts as this issue").clicked() {
                                        actions.push(Action::ImportFile(key.clone()));
                                    }
                                    if ui.button("Retry").clicked() {
                                        actions.push(Action::Retry(key));
                                    }
                                    ui.weak("Cancelled");
                                }
                            }
                        });
                    }));
                    ui.add_space(6.0);
                }
            });
        });

        for a in actions {
            match a {
                Action::Cancel(k) => self.cancel_download(&k),
                Action::CancelAll => {
                    let keys: Vec<String> = self.downloads.iter().filter(|d| d.state.active()).map(|d| d.key.clone()).collect();
                    for k in keys {
                        self.cancel_download(&k);
                    }
                }
                Action::Retry(k) => {
                    if let Some(e) = self.downloads.iter().find(|e| e.key == k) {
                        let (series, issue) = (e.series.clone(), e.issue.clone());
                        self.queue_download(&series, &issue);
                    }
                }
                Action::Read(k) => {
                    if let Some(id) = self.db.comic_by_source_key(&k) {
                        self.open_comic(&ctx, id);
                    }
                }
                Action::ImportFile(k) => {
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    if let Some(e) = self.downloads.iter().find(|e| e.key == k).cloned() {
                        self.import_for_issue(&ctx, e.series, e.issue, e.metron);
                    }
                    #[cfg(any(target_os = "android", target_os = "ios"))]
                    let _ = k;
                }
                Action::Forget(k) => self.downloads.retain(|e| e.key != k),
                Action::ClearFinished => self.downloads.retain(|e| e.state.active()),
            }
        }
    }
}

/// Queued spinner or progress bar for an active download, with a cancel button. True when cancel was clicked.
pub(crate) fn dl_progress(ui: &mut egui::Ui, state: &DlState, width: f32) -> bool {
    match state {
        DlState::Queued => {
            ui.spinner();
            ui.label("Queued");
        }
        DlState::Running(d, t) => {
            let mb = |b: usize| b as f32 / 1_048_576.0;
            let (frac, text) = if *t > 0 { (*d as f32 / *t as f32, format!("{:.0} / {:.0} MB", mb(*d), mb(*t))) } else { (0.0, format!("{:.0} MB", mb(*d))) };
            ui.add(egui::ProgressBar::new(frac).desired_width((width - 60.0).max(40.0)).text(text));
        }
        _ => return false,
    }
    ui.small_button("Cancel").clicked()
}
