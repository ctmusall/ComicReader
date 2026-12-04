//! Activity: every queued, running, failed, cancelled and finished download and network copy. The queue and its
//! history are saved, so a restart resumes queued downloads.

use crate::db::SavedDownload;
use crate::{App, DlEntry, DlState};
use crate::{theme, widgets};

enum Action {
    Cancel(String),
    Retry(String),
    Read(String),
    Forget(String),
    ImportFile(String),
    CancelAll,
    ClearFinished,
}

impl DlEntry {
    fn saved(&self) -> SavedDownload {
        // The post's other issues aren't needed to download this one.
        let series = crate::SeriesInfo { issues: Vec::new(), ..self.series.clone() };
        let item = serde_json::to_string(&(&series, &self.issue)).unwrap_or_default();
        let (state, error) = match &self.state {
            DlState::Queued => ("queued", ""),
            DlState::Running(..) => ("running", ""),
            DlState::Failed(e) => ("failed", e.as_str()),
            DlState::Cancelled => ("cancelled", ""),
            DlState::Done => ("done", ""),
        };
        (self.key.clone(), item, self.metron, state.into(), error.into())
    }

    /// A saved entry; one that was running when the app stopped is queued again.
    fn from_saved((key, item, metron, state, error): SavedDownload) -> Option<DlEntry> {
        let (series, issue) = serde_json::from_str(&item).ok()?;
        let state = match state.as_str() {
            "queued" | "running" => DlState::Queued,
            "failed" => DlState::Failed(error),
            "cancelled" => DlState::Cancelled,
            _ => DlState::Done,
        };
        Some(DlEntry { key, series, issue, metron, state })
    }
}

impl App {
    pub(crate) fn dl_state(&self, key: &str) -> Option<&DlState> {
        self.downloads.iter().find(|e| e.key == key).map(|e| &e.state)
    }

    /// Network copies aren't saved: they restart from the comic's Download.
    fn save_dl(&self, e: &DlEntry) {
        if !e.key.starts_with("remote:") {
            self.db.save_download(&e.saved());
        }
    }

    /// Saves on a change of state only, not on every progress tick.
    pub(crate) fn set_dl(&mut self, key: &str, state: DlState) {
        if let Some(e) = self.downloads.iter_mut().find(|e| e.key == key) {
            let changed = std::mem::discriminant(&e.state) != std::mem::discriminant(&state);
            e.state = state;
            if changed {
                let e = e.clone();
                self.save_dl(&e);
            }
        }
    }

    /// Add an entry, or replace the one with its key in place.
    pub(crate) fn add_dl(&mut self, e: DlEntry) {
        self.save_dl(&e);
        match self.downloads.iter_mut().find(|d| d.key == e.key) {
            Some(d) => *d = e,
            None => self.downloads.push(e),
        }
    }

    pub(crate) fn forget_dl(&mut self, key: &str) {
        self.downloads.retain(|e| e.key != key);
        self.db.forget_download(key);
    }

    /// The saved queue at start-up: queued (and interrupted) downloads start again, unless the file made it.
    pub(crate) fn load_downloads(&mut self) {
        self.downloads = self.db.saved_downloads().into_iter().filter_map(DlEntry::from_saved).collect();
        for e in self.downloads.clone() {
            if e.state != DlState::Queued {
                continue;
            }
            match crate::sources::by_id(&e.series.source) {
                _ if self.db.comic_by_source_key(&e.key).is_some() => self.set_dl(&e.key, DlState::Done),
                // Tracker items are lookups and imports, not downloads: Retry starts them again.
                Some(source) if e.series.source != "metron" => self.send_job(source, &e.series, &e.issue, e.metron),
                _ => self.set_dl(&e.key, DlState::Cancelled),
            }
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

    /// Cancel a queued or running download or copy. The worker skips or aborts it; a partial file is deleted.
    pub fn cancel_download(&mut self, key: &str) {
        if self.dl_state(key).is_some_and(DlState::active) {
            self.cancelled.lock().unwrap().insert(key.to_string());
            self.set_dl(key, DlState::Cancelled);
        }
    }

    /// The Activity list: "n active · Clear finished", then one row per download or copy, newest first.
    pub fn activity_list(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();
        let active = self.downloads.iter().filter(|d| d.state.active()).count();
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("{active} active"));
            if active > 0 && ui.button("Cancel all").clicked() {
                actions.push(Action::CancelAll);
            }
            if self.downloads.len() > active && ui.button("Clear finished").clicked() {
                actions.push(Action::ClearFinished);
            }
            crate::sortbar::dir_toggle(ui, &mut self.dl_oldest_first, "Oldest first", "Newest first");
        });
        ui.separator();
        if self.downloads.is_empty() {
            widgets::empty_state(ui, "Nothing here yet", "Downloads and network copies show here. Use Download on a comic in Discover or Pulls.", &[]);
        }
        // Owned copies, so painting covers (needs `&mut self`) can happen inside the loop.
        let mut rows = self.downloads.clone();
        if !self.dl_oldest_first {
            rows.reverse();
        }
        for e in &rows {
            let error = if let DlState::Failed(err) = &e.state { Some(err.as_str()) } else { None };
            // The issue title usually repeats the series name, so on a phone every row read "Series na…": lead with
            // what tells the rows apart.
            let issue = e.issue.title.strip_prefix(e.series.title.as_str()).map(|s| s.trim_start_matches([' ', ':', '-', '–'])).filter(|s| !s.is_empty()).unwrap_or(&e.issue.title);
            let row = widgets::Row { title: issue, subtitle: &e.series.title, error, ..Default::default() };
            let copy = e.key.starts_with("remote:");
            let thumb = widgets::list_row(ui, row, |ui| {
                let key = e.key.clone();
                let forget = |ui: &mut egui::Ui, actions: &mut Vec<Action>| {
                    if ui.button("Remove from list").clicked() {
                        actions.push(Action::Forget(key.clone()));
                    }
                };
                match &e.state {
                    DlState::Queued => {
                        if ui.button("Cancel").clicked() {
                            actions.push(Action::Cancel(key.clone()));
                        }
                        ui.label("Queued");
                    }
                    DlState::Running(d, t) => {
                        if ui.button("Cancel").clicked() {
                            actions.push(Action::Cancel(key.clone()));
                        }
                        let mb = |b: usize| b as f32 / 1_048_576.0;
                        let (frac, text) = if *t > 0 {
                            (*d as f32 / *t as f32, format!("{:.0} / {:.0} MB", mb(*d), mb(*t)))
                        } else {
                            (0.0, format!("{:.0} MB", mb(*d)))
                        };
                        // Words over a thin bar: text inside a tall bar drew its first few percent as a round blob.
                        ui.vertical(|ui| {
                            ui.small(text);
                            ui.add(egui::ProgressBar::new(frac).fill(theme::ACCENT).desired_width(110.0).desired_height(6.0));
                        });
                    }
                    DlState::Done => {
                        forget(ui, &mut actions);
                        if ui.button("Read").clicked() {
                            actions.push(Action::Read(key.clone()));
                        }
                    }
                    DlState::Failed(_) | DlState::Cancelled => {
                        forget(ui, &mut actions);
                        #[cfg(not(any(target_os = "android", target_os = "ios")))]
                        if !copy && ui.button("Import file…").on_hover_text("Downloaded it yourself? Pick the file and it counts as this issue").clicked() {
                            actions.push(Action::ImportFile(key.clone()));
                        }
                        if ui.button("Retry").clicked() {
                            actions.push(Action::Retry(key.clone()));
                        }
                        // A failure's error is under the title.
                        if e.state == DlState::Cancelled {
                            ui.weak("Cancelled");
                        }
                    }
                }
            })
            .0;
            if !copy {
                self.paint_cover(ui, &e.series.cover, thumb.rect);
            }
            ui.separator();
        }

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
                    let Some(e) = self.downloads.iter().find(|e| e.key == k).cloned() else { continue };
                    if let Some(id) = k.strip_prefix("remote:").and_then(|id| id.parse().ok()) {
                        self.remote_fetch(&ctx, id, true);
                    } else if let (true, Some((_, issue))) = (e.series.source == "metron", e.metron) {
                        // A tracker issue not found on the site (or a failed import of a file for it): look again.
                        if let Some(is) = self.db.issue(issue) {
                            self.find_and_download(&ctx, is, false);
                        }
                    } else {
                        self.queue_download(&e.series, &e.issue);
                    }
                }
                Action::Read(k) => {
                    let id = match k.strip_prefix("remote:") {
                        Some(id) => id.parse().ok(),
                        None => self.db.comic_by_source_key(&k),
                    };
                    if let Some(id) = id {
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
                Action::Forget(k) => self.forget_dl(&k),
                Action::ClearFinished => {
                    let done: Vec<String> = self.downloads.iter().filter(|d| !d.state.active()).map(|d| d.key.clone()).collect();
                    for k in done {
                        self.forget_dl(&k);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, state: DlState) -> DlEntry {
        let series = crate::SeriesInfo { source: "getcomics".into(), title: "Saga".into(), issues: vec![Default::default()], ..Default::default() };
        let issue = crate::Issue { id: key.into(), title: format!("Saga #{key}"), url: "https://x/7.cbz".into(), ..Default::default() };
        DlEntry { key: format!("getcomics:{key}"), series, issue, metron: Some((1, 2)), state }
    }

    #[test]
    fn saved_queue_survives_a_restart() {
        let db = crate::Db::memory().unwrap();
        for e in [entry("1", DlState::Running(5, 10)), entry("2", DlState::Done), entry("3", DlState::Failed("404".into())), entry("4", DlState::Queued)] {
            db.save_download(&e.saved());
        }
        db.save_download(&entry("2", DlState::Done).saved()); // an update keeps its place
        db.forget_download("getcomics:4");
        let back: Vec<DlEntry> = db.saved_downloads().into_iter().filter_map(DlEntry::from_saved).collect();
        let states: Vec<(&str, &DlState)> = back.iter().map(|e| (e.key.as_str(), &e.state)).collect();
        assert_eq!(states, [("getcomics:1", &DlState::Queued), ("getcomics:2", &DlState::Done), ("getcomics:3", &DlState::Failed("404".into()))]);
        let e = &back[0];
        assert_eq!((e.issue.url.as_str(), e.series.title.as_str(), e.metron), ("https://x/7.cbz", "Saga", Some((1, 2))));
        assert!(e.series.issues.is_empty(), "the post's issue list isn't saved");
    }
}
