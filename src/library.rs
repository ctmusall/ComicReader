//! Library view: offline grid of local comics, filters, import, metadata editing.

use crate::db::Comic;
use crate::lists::{add_to_list_menu, ListPick};
use crate::sortbar::{self, dir, sort_bar};
use crate::{app_dir, App, View};
use egui::{Color32, Rect, Sense, Vec2, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Unread,
    Reading,
    Read,
    Downloaded,
}

/// Comics, manga (right-to-left), or both.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    All,
    Comics,
    Manga,
}

/// Series fields being edited, plus credits to apply to the series' comics.
pub struct SeriesEdit {
    id: i64,
    meta: crate::db::SeriesMeta,
    writer: String,
    artist: String,
    only_empty: bool,
}

/// How the library is browsed: every comic, or grouped by a metadata field.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum GroupBy {
    #[default]
    Comics,
    Series,
    Writers,
    Artists,
    Publishers,
    Genres,
    Years,
}

const UNKNOWN: &str = "Unknown";

/// The groups a comic belongs to. Multi-value fields ("A, B") put it in several groups.
fn group_keys(c: &Comic, g: GroupBy) -> Vec<String> {
    let split = |s: &str| s.split([',', ';']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect::<Vec<_>>();
    let keys = match g {
        GroupBy::Comics => return vec![],
        GroupBy::Series => vec![c.series.clone()],
        GroupBy::Writers => split(&c.writer),
        GroupBy::Artists => split(&c.penciller),
        GroupBy::Publishers => vec![c.publisher.clone()],
        GroupBy::Genres => split(&c.genres),
        GroupBy::Years => vec![c.year.clone()],
    };
    let keys: Vec<String> = keys.into_iter().filter(|k| !k.trim().is_empty()).collect();
    if keys.is_empty() { vec![UNKNOWN.into()] } else { keys }
}

/// Group name -> indices into `comics`, sorted by name (naturally; years newest first), "Unknown" last.
fn build_groups(comics: &[Comic], shown: &[usize], g: GroupBy) -> Vec<(String, Vec<usize>)> {
    let mut map: std::collections::HashMap<String, Vec<usize>> = Default::default();
    for &i in shown {
        for k in group_keys(&comics[i], g) {
            map.entry(k).or_default().push(i);
        }
    }
    let mut groups: Vec<_> = map.into_iter().collect();
    groups.sort_by(|a, b| {
        let by_name = crate::formats::natural_cmp(&a.0, &b.0);
        (a.0 == UNKNOWN).cmp(&(b.0 == UNKNOWN)).then(if g == GroupBy::Years { by_name.reverse() } else { by_name })
    });
    groups
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum ComicSort {
    #[default]
    Series,
    Title,
    Added,
    LastRead,
    Progress,
    Year,
    Publisher,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum GroupSort {
    #[default]
    Name,
    Count,
    Unread,
}

fn progress(c: &Comic) -> f32 {
    if c.read { 1.0 } else if c.page_count == 0 { 0.0 } else { (c.last_page + 1) as f32 / c.page_count as f32 }
}

/// Order library indices for display.
fn sort_comics(comics: &[Comic], idx: &mut [usize], sort: ComicSort, desc: bool) {
    let nat = crate::formats::natural_cmp;
    idx.sort_by(|&a, &b| {
        let (x, y) = (&comics[a], &comics[b]);
        let by_series = || nat(&x.series, &y.series).then_with(|| nat(&x.number, &y.number));
        let o = match sort {
            ComicSort::Series => by_series(),
            ComicSort::Title => nat(&x.display_title(), &y.display_title()),
            ComicSort::Added => x.added.cmp(&y.added),
            ComicSort::LastRead => x.read_at.cmp(&y.read_at),
            ComicSort::Progress => progress(x).total_cmp(&progress(y)),
            ComicSort::Year => nat(&x.year, &y.year).then_with(by_series),
            ComicSort::Publisher => nat(&x.publisher, &y.publisher).then_with(by_series),
        };
        dir(o, desc)
    });
}

/// For each series you've started: the first unread, unstarted issue after the last one you read.
/// Most recently read series first.
fn next_up(comics: &[Comic]) -> Vec<usize> {
    let mut by_series: std::collections::HashMap<i64, Vec<usize>> = Default::default();
    for (i, c) in comics.iter().enumerate() {
        if let Some(s) = c.series_id {
            by_series.entry(s).or_default().push(i);
        }
    }
    let mut out: Vec<(Option<i64>, usize)> = Vec::new();
    for mut idx in by_series.into_values() {
        idx.sort_by(|&a, &b| crate::formats::natural_cmp(&comics[a].number, &comics[b].number));
        let Some(last_read) = idx.iter().rposition(|&i| comics[i].read) else { continue };
        if idx.iter().any(|&i| !comics[i].read && comics[i].last_page > 0) {
            continue; // already in "Continue reading"
        }
        if let Some(&next) = idx[last_read + 1..].iter().find(|&&i| !comics[i].read) {
            let recent = idx.iter().filter_map(|&i| comics[i].read_at).max();
            out.push((recent, next));
        }
    }
    out.sort_by_key(|&(recent, _)| std::cmp::Reverse(recent));
    out.into_iter().map(|(_, i)| i).collect()
}

#[derive(Default)]
pub struct LibraryState {
    search: String,
    filter: Filter,
    kind: Kind,
    sort: ComicSort,
    desc: bool,
    group_sort: GroupSort,
    group_desc: bool,
    group_by: GroupBy,
    /// Group currently opened (e.g. one series); `None` shows the list of groups.
    group: Option<String>,
    edit: Option<Comic>,
    series_edit: Option<SeriesEdit>,
    write_to_file: bool,
    confirm_remove: Option<i64>,
}

enum Action {
    Open(i64),
    Select(i64),
    SetRead(i64, bool),
    Edit(i64),
    /// Edit a library series (its id).
    EditSeries(i64),
    ShowInFolder(i64),
    Remove(i64),
    AddToList(ListPick, i64),
    /// Open the Metron series page.
    SeriesInfo(i64),
    /// Link a library series (id, name) to Metron.
    Link(i64, String),
    Rate(i64, u8),
    /// Pull / unpull a Metron series.
    Pull(i64, bool),
    /// Copy a network comic into the library folder.
    Download(i64),
    /// Delete the downloaded copy of a network comic.
    RemoveDownload(i64),
}

const CARD: Vec2 = vec2(150.0, 268.0);
const COVER_H: f32 = 220.0;
/// Covers decoded per frame, so scrolling a big library stays smooth.
const COVER_LOADS_PER_FRAME: usize = 6;

fn matches(c: &Comic, filter: Filter, kind: Kind, q: &str) -> bool {
    let kind_ok = match kind {
        Kind::All => true,
        Kind::Comics => !crate::is_manga(c),
        Kind::Manga => crate::is_manga(c),
    };
    let state_ok = kind_ok && match filter {
        Filter::All => true,
        Filter::Unread => !c.read && c.last_page == 0,
        Filter::Reading => !c.read && c.last_page > 0,
        Filter::Read => c.read,
        Filter::Downloaded => c.downloaded,
    };
    state_ok
        && (q.is_empty()
            || [&c.series, &c.title, &c.publisher, &c.genres, &c.writer, &c.number]
                .iter()
                .any(|f| f.to_lowercase().contains(q)))
}

impl App {
    pub fn library_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut actions = Vec::new();

        egui::Panel::top("lib_tools").frame(sortbar::toolbar_frame(ui)).show(ui, |ui| {
            let spec = sortbar::BarSpec { search: true, sheet: true, ..Default::default() };
            let bar = sortbar::app_bar(ui, "lib_tools", spec, |ui, part| match part {
                sortbar::Part::Title => sortbar::title(ui, "Library"),
                sortbar::Part::Search => {
                    sortbar::search_field(ui, &mut self.lib.search, "Search title, series, publisher, genre…", 260.0, 0.0);
                }
                sortbar::Part::More => self.library_options(ui, &ctx),
                _ => {}
            });
            if bar.search_closed {
                self.lib.search.clear();
            }
        });

        egui::CentralPanel::default().show(ui, |ui| {
            let q = self.lib.search.to_lowercase();
            let mut shown: Vec<usize> = (0..self.comics.len()).filter(|&i| matches(&self.comics[i], self.lib.filter, self.lib.kind, &q)).collect();
            if self.comics.is_empty() && self.shelved.is_empty() {
                if crate::MOBILE {
                    self.empty_library_mobile(ui, &ctx);
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label("Your library is empty.\nImport CBZ / CBR / PDF / EPUB files, or download issues from Browse.");
                    });
                }
                return;
            }

            // Continue reading strip.
            let mut reading: Vec<&Comic> = self.comics.iter().filter(|c| !c.read && c.last_page > 0).collect();
            reading.sort_by_key(|c| std::cmp::Reverse(c.read_at));
            let reading: Vec<Comic> = reading.into_iter().take(12).cloned().collect();
            let mut loads = 0;

            // Grouped views: the list of groups, or the comics of the opened group.
            if self.lib.group_by != GroupBy::Comics {
                match self.lib.group.clone() {
                    None => {
                        let mut groups = build_groups(&self.comics, &shown, self.lib.group_by);
                        // Series added from Metron without comics: a group with no members, opening the series page.
                        if self.lib.group_by == GroupBy::Series && self.lib.filter == Filter::All && self.lib.kind != Kind::Manga {
                            for (_, title, _, _) in &self.shelved {
                                if (q.is_empty() || title.to_lowercase().contains(&q)) && !groups.iter().any(|g| g.0.eq_ignore_ascii_case(title)) {
                                    groups.push((title.clone(), Vec::new()));
                                }
                            }
                            groups.sort_by(|a, b| (a.0 == UNKNOWN).cmp(&(b.0 == UNKNOWN)).then_with(|| crate::formats::natural_cmp(&a.0, &b.0)));
                        }
                        let unread = |g: &(String, Vec<usize>)| g.1.iter().filter(|&&i| !self.comics[i].read).count();
                        match self.lib.group_sort {
                            // Name order (with "Unknown" last) comes from build_groups.
                            GroupSort::Name if self.lib.group_desc => groups.reverse(),
                            GroupSort::Name => {}
                            GroupSort::Count => groups.sort_by(|a, b| dir(a.1.len().cmp(&b.1.len()), self.lib.group_desc)),
                            GroupSort::Unread => groups.sort_by(|a, b| dir(unread(a).cmp(&unread(b)), self.lib.group_desc)),
                        }
                        if let Some(name) = self.group_grid(ui, &groups, &mut loads) {
                            match groups.iter().find(|g| g.0 == name).filter(|g| g.1.is_empty()).and_then(|_| self.shelved.iter().find(|s| s.1 == name)) {
                                Some(s) => actions.push(Action::SeriesInfo(s.3)),
                                None => self.lib.group = Some(name),
                            }
                        }
                        return;
                    }
                    Some(name) => {
                        shown.retain(|&i| group_keys(&self.comics[i], self.lib.group_by).contains(&name));
                        ui.horizontal(|ui| {
                            if ui.button(format!("‹ All {:?}", self.lib.group_by).to_lowercase()).clicked() {
                                self.lib.group = None;
                            }
                            ui.heading(&name);
                            let unread = shown.iter().filter(|&&i| !self.comics[i].read).count();
                            ui.weak(format!("{} comics · {unread} unread", shown.len()));
                            // A series group links straight into the tracker (series page, pull list).
                            // Same-named series can be several rows; an unlinked one needs the Link button.
                            if self.lib.group_by == GroupBy::Series
                                && let Some(c) = shown.iter().map(|&i| &self.comics[i]).min_by_key(|c| c.series_metron_id.is_some())
                            {
                                ui.separator();
                                if let Some(local) = c.series_id
                                    && ui.button("Edit series").on_hover_text("Publisher, year, genres, description, and writer/artist for its comics").clicked()
                                {
                                    actions.push(Action::EditSeries(local));
                                }
                                match (c.series_metron_id, c.series_id) {
                                    (Some(m), _) => {
                                        if ui.button("Series info").clicked() {
                                            actions.push(Action::SeriesInfo(m));
                                        }
                                        let pulled = self.db.pulls().iter().any(|p| p.0 == m);
                                        if ui.selectable_label(pulled, if pulled { "Pulled" } else { "Pull this series" }).clicked() {
                                            actions.push(Action::Pull(m, !pulled));
                                        }
                                    }
                                    (None, Some(local))
                                        if ui.button("Link to Metron").on_hover_text("Find this series on Metron to track missing issues and pull it").clicked() =>
                                    {
                                        actions.push(Action::Link(local, c.series.clone()));
                                    }
                                    _ => {}
                                }
                            }
                        });
                        ui.add_space(4.0);
                        if self.lib.group_by == GroupBy::Series {
                            let ids: Vec<Option<i64>> = shown.iter().map(|&i| self.comics[i].series_id).collect();
                            if self.lib.series_edit.as_ref().is_some_and(|e| ids.contains(&Some(e.id))) {
                                self.series_edit_card(ui);
                            }
                            if self.pulls.linking.as_ref().is_some_and(|l| ids.contains(&Some(l.0))) {
                                self.link_card(ui);
                            }
                        }
                        ui.separator();
                    }
                }
            }

            sort_comics(&self.comics, &mut shown, self.lib.sort, self.lib.desc);
            let home = self.lib.filter == Filter::All && self.lib.kind == Kind::All && q.is_empty() && self.lib.group_by == GroupBy::Comics;
            let (next, new) = if home {
                let next: Vec<Comic> = next_up(&self.comics).into_iter().take(12).map(|i| self.comics[i].clone()).collect();
                let week_ago = crate::db::now() - 7 * 24 * 3600;
                let mut new: Vec<Comic> = self.comics.iter().filter(|c| c.added >= week_ago).cloned().collect();
                new.sort_by_key(|c| std::cmp::Reverse(c.added));
                new.truncate(24);
                (next, new)
            } else {
                (vec![], vec![])
            };
            let reading = if home { reading } else { vec![] };

            // One scroll area for the home rows and the grid, so small windows can reach everything.
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (title, id, items) in [("Continue reading", "continue", &reading), ("Next up", "next_up", &next), ("New this week", "new_week", &new)] {
                    if items.is_empty() {
                        continue;
                    }
                    ui.strong(title);
                    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for c in items {
                                self.card(ui, c, &mut loads, &mut actions);
                            }
                        });
                    });
                    ui.separator();
                }
                let (card, _) = crate::sortbar::scaled_card(ui.ctx(), CARD, COVER_H);
                let cols = ((ui.available_width() + 8.0) / (card.x + 8.0)).floor().max(1.0) as usize;
                for row in shown.chunks(cols) {
                    // Off-screen rows only reserve space: big libraries stay fast.
                    let row_rect = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), card.y));
                    if !ui.is_rect_visible(row_rect) {
                        ui.allocate_space(vec2(ui.available_width(), card.y));
                        continue;
                    }
                    ui.horizontal(|ui| {
                        for &i in row {
                            let c = self.comics[i].clone();
                            self.card(ui, &c, &mut loads, &mut actions);
                        }
                    });
                }
            });
        });

        self.lib_apply(&ctx, actions);
    }

    /// Library filters, grouping, sort and import: the toolbar strip on wide windows, the options sheet on phones.
    fn library_options(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        sortbar::group(ui, "Show", |ui| {
            for (f, label) in [
                (Filter::All, "All"),
                (Filter::Unread, "Unread"),
                (Filter::Reading, "Reading"),
                (Filter::Read, "Read"),
                (Filter::Downloaded, "Downloaded"),
            ] {
                ui.selectable_value(&mut self.lib.filter, f, label);
            }
        });
        sortbar::group(ui, "Kind", |ui| {
            for (k, label) in [
                (Kind::All, "Comics & manga"),
                (Kind::Comics, "Comics"),
                (Kind::Manga, "Manga"),
            ] {
                ui.selectable_value(&mut self.lib.kind, k, label);
            }
        });
        sortbar::group(ui, "View and sort", |ui| {
            let before = self.lib.group_by;
            egui::ComboBox::from_id_salt("group_by")
                .selected_text(format!("View: {:?}", self.lib.group_by))
                .show_ui(ui, |ui| {
                    for g in [
                        GroupBy::Comics,
                        GroupBy::Series,
                        GroupBy::Writers,
                        GroupBy::Artists,
                        GroupBy::Publishers,
                        GroupBy::Genres,
                        GroupBy::Years,
                    ] {
                        ui.selectable_value(
                            &mut self.lib.group_by,
                            g,
                            format!("{g:?}"),
                        );
                    }
                });
            if before != self.lib.group_by {
                self.lib.group = None;
            }
            if self.lib.group_by != GroupBy::Comics && self.lib.group.is_none() {
                sort_bar(
                    ui,
                    "group_sort",
                    &[
                        (GroupSort::Name, "Name"),
                        (GroupSort::Count, "Comics"),
                        (GroupSort::Unread, "Unread"),
                    ],
                    &mut self.lib.group_sort,
                    &mut self.lib.group_desc,
                );
            } else {
                sort_bar(
                    ui,
                    "comic_sort",
                    &[
                        (ComicSort::Series, "Series & number"),
                        (ComicSort::Title, "Title"),
                        (ComicSort::Added, "Date added"),
                        (ComicSort::LastRead, "Last read"),
                        (ComicSort::Progress, "Progress"),
                        (ComicSort::Year, "Year"),
                        (ComicSort::Publisher, "Publisher"),
                    ],
                    &mut self.lib.sort,
                    &mut self.lib.desc,
                );
            }
        });
        sortbar::group(ui, "Library", |ui| {
            if crate::MOBILE {
                if ui.button("⟳ Rescan folders").on_hover_text("Library folder and network folders").clicked() {
                    self.rescan(ctx);
                }
                return;
            }
            ui.menu_button("Import", |ui| {
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                if ui.button("Files…").clicked()
                    && let Some(files) = rfd::FileDialog::new()
                        .add_filter("Comics", crate::formats::BOOK_EXTS)
                        .pick_files()
                {
                    self.import_paths(files, ctx);
                }
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                if ui.button("Folder…").clicked()
                    && let Some(dir) = rfd::FileDialog::new().pick_folder()
                {
                    self.import_paths(crate::import::find_books(&dir), ctx);
                }
                if ui.button("Rescan folders").on_hover_text("Library folder and network folders").clicked() {
                    self.rescan(ctx);
                }
                if ui.button("Network folders…").clicked() {
                    self.view = View::Settings;
                }
            });
        });
    }

    /// Mobile has no file picker: comics come from the library folder (after granting access) or from Browse.
    fn empty_library_mobile(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.25);
            ui.heading("Your library is empty");
            ui.add_space(8.0);
            ui.label(format!(
                "Copy comics into {}, or download them from Browse.",
                self.lib_dir.display()
            ));
            ui.add_space(16.0);
            #[cfg(target_os = "android")]
            if !crate::android::has_storage_access() {
                ui.label("First allow Panel Peeper to read that folder.");
                if ui.button("Allow file access").clicked()
                    && let Err(e) = crate::android::request_storage_access()
                {
                    self.status = format!("Could not open the permission page: {e}");
                }
                ui.add_space(8.0);
            }
            if ui.button("⟳ Rescan folders").clicked() {
                self.rescan(ctx);
            }
            if ui.button("🖧 Add a network folder").clicked() {
                self.view = crate::View::Settings;
            }
            if ui.button("🔍 Browse comics").clicked() {
                self.view = crate::View::Browse;
            }
        });
    }

    fn lib_apply(&mut self, ctx: &egui::Context, actions: Vec<Action>) {
        let ctx = ctx.clone();
        for a in actions {
            match a {
                Action::Open(id) => self.open_comic(&ctx, id),
                Action::Select(id) => self.view = View::Comic(id),
                Action::SetRead(id, r) => {
                    self.db.set_read(id, r);
                    self.comics_dirty = true;
                }
                Action::Edit(id) => {
                    self.lib.edit = self.comics.iter().find(|c| c.id == id).cloned();
                    self.lib.write_to_file = false;
                    self.view = View::Comic(id);
                }
                Action::ShowInFolder(id) => {
                    if let Some(c) = self.comics.iter().find(|c| c.id == id) {
                        let path = std::path::Path::new(&c.path);
                        let _ = if cfg!(windows) {
                            std::process::Command::new("explorer").arg(format!("/select,{}", c.path)).spawn()
                        } else {
                            // No portable "select file" on Linux; open the containing folder.
                            std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(path)).spawn()
                        };
                    }
                }
                Action::Remove(id) => {
                    self.lib.confirm_remove = Some(id);
                    self.view = View::Comic(id);
                }
                Action::EditSeries(id) => self.start_series_edit(id),
                Action::AddToList(pick, id) => self.add_to_list(pick, "comic", id),
                Action::SeriesInfo(id) => self.open_metron_series(&ctx, id),
                Action::Link(local, name) => {
                    self.start_link(&ctx, local, &name);
                    // The link card lives on the comic page and the series group page; from the plain grid, go to a comic page.
                    let on_series_page = self.view == View::Library && self.lib.group_by == GroupBy::Series && self.lib.group.is_some();
                    if self.view == View::Library
                        && !on_series_page
                        && let Some(id) = self.comics.iter().find(|c| c.series_id == Some(local)).map(|c| c.id)
                    {
                        self.view = View::Comic(id);
                    }
                }
                Action::Pull(m, on) => {
                    self.db.set_pull(m, on);
                    self.status = if on { "Added to your pull list.".into() } else { "Removed from your pull list.".into() };
                }
                Action::Download(id) => self.remote_fetch(&ctx, id, true),
                Action::RemoveDownload(id) => self.remove_download(id),
                Action::Rate(id, stars) => {
                    let mut m = self.db.mark("comic", id);
                    m.rating = stars;
                    self.db.set_mark("comic", id, &m);
                }
            }
        }
    }

    /// Grid of group cards (cover of the group's first comic, name, counts). Returns the clicked group.
    fn group_grid(
        &mut self,
        ui: &mut egui::Ui,
        groups: &[(String, Vec<usize>)],
        loads: &mut usize,
    ) -> Option<String> {
        if groups.is_empty() {
            ui.label("Nothing matches.");
            return None;
        }
        let mut clicked = None;
        let (card, cover_h) = crate::sortbar::scaled_card(ui.ctx(), CARD, COVER_H);
        let cols = ((ui.available_width() + 8.0) / (card.x + 8.0))
            .floor()
            .max(1.0) as usize;
        let rows = groups.len().div_ceil(cols);
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(
            ui,
            card.y + 8.0,
            rows,
            |ui, range| {
                for row in range {
                    ui.horizontal(|ui| {
                        for (name, members) in groups.iter().skip(row * cols).take(cols) {
                            let (rect, resp) = ui.allocate_exact_size(card, Sense::click());
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let cover_rect = Rect::from_min_size(rect.min, vec2(card.x, cover_h));
                            let painter = ui.painter_at(rect.expand2(vec2(0.0, 6.0)));
                            // Stacked look: a second card edge behind the cover.
                            painter.rect_filled(
                                cover_rect.translate(vec2(4.0, -4.0)),
                                4.0,
                                Color32::from_gray(60),
                            );
                            painter.rect_filled(cover_rect, 4.0, Color32::from_gray(40));
                            let shelved_cover = members.is_empty().then(|| self.shelved.iter().find(|s| s.1 == *name).map(|s| s.2.clone()).unwrap_or_default());
                            if let Some(url) = &shelved_cover {
                                self.paint_cover(ui, url, cover_rect);
                            } else if let Some(tex) = self.cover(ui.ctx(), self.comics[members[0]].id, loads) {
                                let s = tex.size_vec2();
                                let scale =
                                    (cover_rect.width() / s.x).min(cover_rect.height() / s.y);
                                painter.image(
                                    tex.id(),
                                    Rect::from_center_size(cover_rect.center(), s * scale),
                                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            }
                            crate::sortbar::kind_badge(&painter, cover_rect, true);
                            if resp.hovered() {
                                painter.rect_stroke(
                                    cover_rect,
                                    4.0,
                                    egui::Stroke::new(2.0, ui.visuals().selection.bg_fill),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let unread = members.iter().filter(|&&i| !self.comics[i].read).count();
                            let text_rect = Rect::from_min_max(
                                pos2(rect.left(), cover_rect.bottom() + 4.0),
                                rect.max,
                            );
                            let title = painter.layout(
                                name.clone(),
                                egui::FontId::proportional(13.0),
                                ui.visuals().strong_text_color(),
                                card.x,
                            );
                            let h = title.size().y;
                            let p = painter.with_clip_rect(text_rect);
                            p.galley(text_rect.min, title, Color32::WHITE);
                            let sub = painter.layout(
                                if members.is_empty() { "Nothing downloaded".to_string() } else { format!("{} · {unread} unread", members.len()) },
                                egui::FontId::proportional(11.0),
                                ui.visuals().weak_text_color(),
                                card.x,
                            );
                            p.galley(text_rect.min + vec2(0.0, h + 2.0), sub, Color32::WHITE);
                            if resp.on_hover_text(name).clicked() {
                                clicked = Some(name.clone());
                            }
                        }
                    });
                }
            },
        );
        clicked
    }

    /// A library comic's cover scaled into `rect` (dark placeholder until it loads).
    pub(crate) fn paint_comic_cover(
        &mut self,
        ui: &egui::Ui,
        id: i64,
        rect: Rect,
        loads: &mut usize,
    ) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 3.0, Color32::from_gray(40));
        if let Some(tex) = self.cover(ui.ctx(), id, loads) {
            let s = tex.size_vec2();
            let scale = (rect.width() / s.x).min(rect.height() / s.y);
            painter.image(
                tex.id(),
                Rect::from_center_size(rect.center(), s * scale),
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }

    fn cover(
        &mut self,
        ctx: &egui::Context,
        id: i64,
        loads: &mut usize,
    ) -> Option<egui::TextureHandle> {
        if let Some(t) = self.covers.get(&id) {
            return t.clone();
        }
        if *loads >= COVER_LOADS_PER_FRAME {
            ctx.request_repaint();
            return None;
        }
        *loads += 1;
        let tex = std::fs::read(app_dir().join("covers").join(format!("{id}.jpg")))
            .ok()
            .and_then(|b| image::load_from_memory(&b).ok())
            .map(|img| {
                let rgba = img.to_rgba8();
                let ci = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                ctx.load_texture(format!("cover-{id}"), ci, egui::TextureOptions::LINEAR)
            });
        self.covers.insert(id, tex.clone());
        tex
    }

    fn card(&mut self, ui: &mut egui::Ui, c: &Comic, loads: &mut usize, actions: &mut Vec<Action>) {
        let (card, cover_h) = crate::sortbar::scaled_card(ui.ctx(), CARD, COVER_H);
        let (rect, resp) = ui.allocate_exact_size(card, Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let cover_rect = Rect::from_min_size(rect.min, vec2(card.x, cover_h));
        let painter = ui.painter_at(rect);
        painter.rect_filled(cover_rect, 4.0, Color32::from_gray(40));
        if let Some(tex) = self.cover(ui.ctx(), c.id, loads) {
            let s = tex.size_vec2();
            let scale = (cover_rect.width() / s.x).min(cover_rect.height() / s.y);
            let r = Rect::from_center_size(cover_rect.center(), s * scale);
            painter.image(
                tex.id(),
                r,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        crate::sortbar::kind_badge(&painter, cover_rect, false);
        // Progress bar / read badge.
        if c.read {
            let badge =
                Rect::from_min_size(cover_rect.right_top() + vec2(-46.0, 6.0), vec2(40.0, 20.0));
            painter.rect_filled(badge, 4.0, Color32::from_rgb(40, 140, 70));
            painter.text(
                badge.center(),
                egui::Align2::CENTER_CENTER,
                "Read",
                egui::FontId::proportional(12.0),
                Color32::WHITE,
            );
        } else if c.last_page > 0 && c.page_count > 0 {
            let frac = (c.last_page + 1) as f32 / c.page_count as f32;
            let bar =
                Rect::from_min_size(cover_rect.left_bottom() - vec2(0.0, 5.0), vec2(card.x, 5.0));
            painter.rect_filled(bar, 0.0, Color32::from_black_alpha(160));
            painter.rect_filled(
                Rect::from_min_size(bar.min, vec2(card.x * frac, 5.0)),
                0.0,
                Color32::from_rgb(70, 140, 230),
            );
        }
        if c.streamed() {
            let badge = Rect::from_min_size(cover_rect.left_top() + vec2(6.0, 6.0), vec2(22.0, 20.0));
            painter.rect_filled(badge, 4.0, Color32::from_black_alpha(170));
            painter.text(badge.center(), egui::Align2::CENTER_CENTER, "🖧", egui::FontId::proportional(13.0), Color32::WHITE);
        }
        if resp.hovered() {
            painter.rect_stroke(
                cover_rect,
                4.0,
                egui::Stroke::new(2.0, ui.visuals().selection.bg_fill),
                egui::StrokeKind::Inside,
            );
        }
        let text_rect = Rect::from_min_max(pos2(rect.left(), cover_rect.bottom() + 4.0), rect.max);
        let galley = painter.layout(
            c.display_title(),
            egui::FontId::proportional(13.0),
            ui.visuals().text_color(),
            card.x,
        );
        painter
            .with_clip_rect(text_rect)
            .galley(text_rect.min, galley, Color32::WHITE);

        let resp = resp.on_hover_text(c.display_title());
        if resp.clicked() {
            actions.push(Action::Open(c.id));
        }
        // Right-click or long-press (touch).
        resp.context_menu(|ui| {
            if ui.button("Details").clicked() {
                actions.push(Action::Select(c.id));
                ui.close();
            }
            let lists = self.lists.cache.clone();
            action_buttons(ui, c, &lists, actions);
        });
    }

    /// Full-page details of one comic: cover on the left, cards on the right. Editing happens in place.
    pub fn comic_page_ui(&mut self, ui: &mut egui::Ui, id: i64) {
        let ctx = ui.ctx().clone();
        let Some(c) = self.comics.iter().find(|c| c.id == id).cloned() else {
            self.view = View::Library;
            return;
        };
        let mut actions = Vec::new();
        egui::Panel::top("comic_top").frame(sortbar::toolbar_frame(ui)).show(ui, |ui| {
            let spec = sortbar::BarSpec { back: true, ..Default::default() };
            let title = c.display_title();
            if sortbar::app_bar(ui, "comic_top", spec, |ui, part| if part == sortbar::Part::Title { sortbar::title(ui, &title) }).back {
                self.view = View::Library;
                self.lib.edit = None;
                self.lib.confirm_remove = None;
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_space(4.0);
                if ui.available_width() >= 720.0 {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(260.0);
                            self.comic_cover_column(ui, &c, &mut actions);
                        });
                        ui.add_space(12.0);
                        ui.vertical(|ui| self.comic_cards(ui, &c, &mut actions));
                    });
                } else {
                    self.comic_cover_column(ui, &c, &mut actions);
                    ui.add_space(8.0);
                    self.comic_cards(ui, &c, &mut actions);
                }
            });
        });
        self.lib_apply(&ctx, actions);
    }

    fn comic_cover_column(&mut self, ui: &mut egui::Ui, c: &Comic, actions: &mut Vec<Action>) {
        let w = ui.available_width().min(260.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(w, w * 1.5), Sense::click());
        let mut loads = 0;
        self.paint_comic_cover(ui, c.id, rect, &mut loads);
        if resp.on_hover_text("Read").clicked() {
            actions.push(Action::Open(c.id));
        }
        ui.add_space(6.0);
        if c.read {
            ui.colored_label(Color32::from_rgb(90, 180, 110), "Read");
        } else if c.page_count > 0 {
            let frac = if c.last_page > 0 { (c.last_page + 1) as f32 / c.page_count as f32 } else { 0.0 };
            ui.add(egui::ProgressBar::new(frac).desired_width(w).text(format!("Page {} of {}", c.last_page + 1, c.page_count)));
        }
        if let Some(r) = crate::pulls::stars(ui, self.db.mark("comic", c.id).rating) {
            actions.push(Action::Rate(c.id, r));
        }
    }

    fn comic_cards(&mut self, ui: &mut egui::Ui, c: &Comic, actions: &mut Vec<Action>) {
        let gap = 10.0;
        if self.lib.confirm_remove == Some(c.id) {
            self.remove_card(ui, c);
            ui.add_space(gap);
        }
        let lists = self.lists.cache.clone();
        sortbar::card(ui, |ui| {
            ui.horizontal_wrapped(|ui| action_buttons(ui, c, &lists, actions));
        });
        ui.add_space(gap);

        if self.lib.edit.as_ref().is_some_and(|e| e.id == c.id) {
            self.edit_card(ui);
        } else {
            sortbar::titled_card(ui, "Details", |ui| {
                egui::Grid::new("meta").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                    for (k, v) in [
                        ("Series", &c.series),
                        ("Number", &c.number),
                        ("Title", &c.title),
                        ("Publisher", &c.publisher),
                        ("Year", &c.year),
                        ("Writer", &c.writer),
                        ("Artist", &c.penciller),
                        ("Genres", &c.genres),
                        ("Format", &c.format),
                    ] {
                        if !v.is_empty() {
                            ui.weak(k);
                            ui.label(v.as_str());
                            ui.end_row();
                        }
                    }
                });
                if let Some(local) = c.series_id {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Edit series").on_hover_text("Publisher, year, genres, description, and writer/artist for every comic in the series").clicked() {
                            actions.push(Action::EditSeries(local));
                        }
                    });
                }
            });
        }
        if c.series_id.is_some() && self.lib.series_edit.as_ref().is_some_and(|e| Some(e.id) == c.series_id) {
            ui.add_space(gap);
            self.series_edit_card(ui);
        }
        if c.series_id.is_some() && self.pulls.linking.as_ref().is_some_and(|l| Some(l.0) == c.series_id) {
            ui.add_space(gap);
            self.link_card(ui);
        }
        if !c.summary.is_empty() {
            ui.add_space(gap);
            sortbar::titled_card(ui, "Summary", |ui| ui.label(&c.summary));
        }
        if let Some(issue) = c.metron_issue_id {
            ui.add_space(gap);
            sortbar::titled_card(ui, "Creators", |ui| self.credits_ui(ui, issue, c.summary.is_empty()));
        }
        ui.add_space(gap);
        sortbar::titled_card(ui, "Notes", |ui| self.note_editor(ui, "comic", c.id));
        ui.add_space(gap);
        sortbar::titled_card(ui, "File", |ui| {
            ui.add(egui::Label::new(egui::RichText::new(&c.path).small().weak()).wrap());
        });
        ui.add_space(gap);
    }

    /// Metadata of the comic being edited, as fields in place of the Details card.
    fn edit_card(&mut self, ui: &mut egui::Ui) {
        let Some(edit) = &mut self.lib.edit else { return };
        let (mut save, mut cancel) = (false, false);
        let is_cbz = matches!(edit.format.as_str(), "cbz" | "zip") && !edit.streamed();
        sortbar::titled_card(ui, "Edit details", |ui| {
            let w = (ui.available_width() - 110.0).clamp(160.0, 520.0);
            egui::Grid::new("edit").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                for (k, v) in [
                    ("Series", &mut edit.series),
                    ("Number", &mut edit.number),
                    ("Title", &mut edit.title),
                    ("Publisher", &mut edit.publisher),
                    ("Year", &mut edit.year),
                    ("Writer", &mut edit.writer),
                    ("Artist", &mut edit.penciller),
                    ("Genres", &mut edit.genres),
                ] {
                    ui.weak(k);
                    ui.add(egui::TextEdit::singleline(v).desired_width(w));
                    ui.end_row();
                }
                ui.weak("Summary");
                ui.add(egui::TextEdit::multiline(&mut edit.summary).desired_width(w).desired_rows(4));
                ui.end_row();
            });
            ui.weak("Typing the name of a series you already have moves this comic into it.");
            ui.add_enabled(is_cbz, egui::Checkbox::new(&mut self.lib.write_to_file, "Also write ComicInfo.xml into the CBZ file"));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                save = ui.button("Save").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if save {
            let c = edit.clone();
            match self.db.update_comic(&c) {
                Ok(()) => self.status = "Metadata saved.".into(),
                Err(e) => self.status = format!("Save failed: {e}"),
            }
            if self.lib.write_to_file && is_cbz
                && let Err(e) = crate::meta::write_to_zip(std::path::Path::new(&c.path), &c.to_info())
            {
                self.status = format!("Saved to library, but writing the file failed: {e}");
            }
            self.comics_dirty = true;
            self.lib.edit = None;
        } else if cancel {
            self.lib.edit = None;
        }
    }

    /// Open the series editor, prefilled with the series fields and its comics' most common writer/artist.
    fn start_series_edit(&mut self, id: i64) {
        let Some(meta) = self.db.series_meta(id) else { return };
        let members: Vec<&Comic> = self.comics.iter().filter(|c| c.series_id == Some(id)).collect();
        let common = |f: fn(&Comic) -> &str| {
            let mut counts: std::collections::HashMap<&str, usize> = Default::default();
            for c in &members {
                if !f(c).is_empty() {
                    *counts.entry(f(c)).or_default() += 1;
                }
            }
            counts.into_iter().max_by_key(|e| e.1).map(|e| e.0.to_string()).unwrap_or_default()
        };
        let (writer, artist) = (common(|c| &c.writer), common(|c| &c.penciller));
        self.lib.series_edit = Some(SeriesEdit { id, meta, writer, artist, only_empty: true });
    }

    /// Inline series editor (shown on the series group page and the comic page).
    fn series_edit_card(&mut self, ui: &mut egui::Ui) {
        let Some(edit) = &mut self.lib.series_edit else { return };
        let (mut save, mut cancel) = (false, false);
        sortbar::titled_card(ui, "Edit series", |ui| {
            let w = (ui.available_width() - 110.0).clamp(160.0, 520.0);
            egui::Grid::new("series_edit").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                for (k, v) in [
                    ("Series", &mut edit.meta.title),
                    ("Publisher", &mut edit.meta.publisher),
                    ("Year", &mut edit.meta.year),
                    ("Genres", &mut edit.meta.genres),
                    ("Writer", &mut edit.writer),
                    ("Artist", &mut edit.artist),
                ] {
                    ui.weak(k);
                    ui.add(egui::TextEdit::singleline(v).desired_width(w));
                    ui.end_row();
                }
                ui.weak("Description");
                ui.add(egui::TextEdit::multiline(&mut edit.meta.description).desired_width(w).desired_rows(4));
                ui.end_row();
            });
            ui.checkbox(&mut edit.only_empty, "Writer/artist: only fill comics that don't have one yet");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                save = ui.button("Save").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if save {
            let SeriesEdit { id, meta, writer, artist, only_empty } = self.lib.series_edit.take().unwrap();
            let result = self.db.update_series(id, &meta).and_then(|_| self.db.fill_series_creators(id, &writer, &artist, only_empty));
            self.status = match result {
                Ok(()) => "Series saved.".into(),
                Err(e) => format!("Save failed: {e}"),
            };
            self.comics_dirty = true;
        } else if cancel {
            self.lib.series_edit = None;
        }
    }

    /// Inline remove confirmation at the top of the comic page.
    fn remove_card(&mut self, ui: &mut egui::Ui, c: &Comic) {
        let mut choice = None;
        egui::Frame::NONE
            .fill(sortbar::card_fill(ui))
            .stroke(egui::Stroke::new(1.0, Color32::from_rgb(200, 80, 70)))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(egui::RichText::new(format!("Remove {}?", c.display_title())).strong());
                if c.streamed() {
                    ui.label("The file stays on the network folder; a rescan adds it back.");
                } else {
                    ui.label("Removing from the library keeps the file on disk. A file in your library folder comes back on the next scan.");
                    ui.label("Deleting the file is permanent and cannot be undone.");
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Remove from library").clicked() {
                        choice = Some(false);
                    }
                    if !c.streamed() && ui.button(egui::RichText::new("Remove and delete file").color(Color32::from_rgb(230, 90, 80))).clicked() {
                        choice = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        self.lib.confirm_remove = None;
                    }
                });
            });
        if let Some(delete_file) = choice {
            if delete_file {
                let p = std::path::Path::new(&c.path);
                let res = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
                if let Err(e) = res {
                    self.status = format!("Could not delete {}: {e}", c.path);
                }
            }
            let id = c.id;
            self.db.remove_comic(id);
            let _ = std::fs::remove_file(app_dir().join("covers").join(format!("{id}.jpg")));
            self.covers.remove(&id);
            self.lib.confirm_remove = None;
            self.view = View::Library;
            self.comics_dirty = true;
        }
    }
}

fn action_buttons(ui: &mut egui::Ui, c: &Comic, lists: &[(i64, String, i64)], actions: &mut Vec<Action>) {
    let mut clicked = |ui: &mut egui::Ui, label: &str, a: Action| {
        if ui.button(label).clicked() {
            actions.push(a);
            ui.close();
        }
    };
    clicked(ui, if c.last_page > 0 && !c.read { "Continue reading" } else { "Read" }, Action::Open(c.id));
    if c.read {
        clicked(ui, "Mark as unread", Action::SetRead(c.id, false));
    } else {
        clicked(ui, "Mark as read", Action::SetRead(c.id, true));
    }
    clicked(ui, "Edit metadata", Action::Edit(c.id));
    match (c.series_metron_id, c.series_id) {
        (Some(m), _) => clicked(ui, "Series info", Action::SeriesInfo(m)),
        (None, Some(local)) => clicked(ui, "Link series to Metron", Action::Link(local, c.series.clone())),
        _ => {}
    }
    if c.streamed() {
        clicked(ui, "Download", Action::Download(c.id));
    } else if !c.remote.is_empty() {
        clicked(ui, "Remove download", Action::RemoveDownload(c.id));
    }
    if !crate::MOBILE && !c.streamed() {
        clicked(ui, "Show in folder", Action::ShowInFolder(c.id));
    }
    clicked(ui, "Remove", Action::Remove(c.id));
    if let Some(pick) = add_to_list_menu(ui, lists) {
        actions.push(Action::AddToList(pick, c.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comic(series: &str, writer: &str, year: &str) -> Comic {
        Comic { series: series.into(), writer: writer.into(), year: year.into(), ..Default::default() }
    }

    #[test]
    fn next_up_picks_issue_after_last_read() {
        let c = |id, series, number: &str, read, read_at| Comic {
            id,
            series_id: Some(series),
            number: number.into(),
            read,
            read_at,
            ..Default::default()
        };
        let comics = vec![
            c(1, 1, "1", true, Some(10)),
            c(2, 1, "10", false, None),
            c(3, 1, "2", true, Some(20)),
            c(4, 1, "3", false, None),
            c(5, 2, "1", false, None), // never started: no next up
            c(6, 3, "1", true, Some(30)),
            c(7, 3, "2", false, None),
        ];
        let ids: Vec<i64> = next_up(&comics).into_iter().map(|i| comics[i].id).collect();
        assert_eq!(ids, [7, 4], "series 3 read most recently; series 1 continues at #3, not #10");
    }

    #[test]
    fn comic_sorting() {
        let c = |id, series: &str, number: &str, added| Comic { id, series: series.into(), number: number.into(), added, ..Default::default() };
        let comics = vec![c(1, "Saga", "10", 5), c(2, "Saga", "2", 9), c(3, "Aliens", "1", 1)];
        let order = |s, d| {
            let mut idx = vec![0, 1, 2];
            sort_comics(&comics, &mut idx, s, d);
            idx.iter().map(|&i| comics[i].id).collect::<Vec<_>>()
        };
        assert_eq!(order(ComicSort::Series, false), [3, 2, 1]);
        assert_eq!(order(ComicSort::Added, true), [2, 1, 3]);
    }

    #[test]
    fn groups_split_multi_value_fields_and_put_unknown_last() {
        let comics = vec![comic("Saga", "Brian K. Vaughan", "2012"), comic("Paper Girls", "Brian K. Vaughan, Cliff Chiang", "2015"), comic("", "", "")];
        let all: Vec<usize> = (0..comics.len()).collect();
        let writers = build_groups(&comics, &all, GroupBy::Writers);
        let names: Vec<&str> = writers.iter().map(|g| g.0.as_str()).collect();
        assert_eq!(names, ["Brian K. Vaughan", "Cliff Chiang", "Unknown"]);
        assert_eq!(writers[0].1, [0, 1]);
        let years: Vec<String> = build_groups(&comics, &all, GroupBy::Years).into_iter().map(|g| g.0).collect();
        assert_eq!(years, ["2015", "2012", "Unknown"]);
    }
}
