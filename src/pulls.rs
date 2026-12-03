//! Tracker views backed by Metron: weekly releases, pull list, want list, series pages,
//! linking library series to Metron, and auto-downloading pulled issues from GetComics.

use crate::db::{now, Comic};
use crate::lists::{add_to_list_menu, ListPick};
use crate::anilist;
use crate::metron::{self, norm_number, Date, MIssue, MSeries};
use crate::sources::{Issue, SeriesInfo};
use crate::sortbar::{dir, filter_box, has, sort_bar};
use crate::{App, DlState, Msg, View};
use egui::{Color32, Rect, Sense, vec2};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Which local comic (id, read) holds a Metron issue: linked directly, or same number in a linked series.
#[derive(Default)]
pub struct Owned {
    by_issue: HashMap<i64, (i64, bool)>,
    by_series_num: HashMap<(i64, String), (i64, bool)>,
}

/// The "comic" of an issue owned outside the library or marked read by hand: there is no file to open.
pub const NO_FILE: i64 = 0;

impl Owned {
    /// From library comics, then issues marked owned/read by hand (`marked`: issue id, read) that have no comic.
    pub fn build(comics: &[Comic], marked: &[(i64, bool)]) -> Owned {
        let mut o = Owned::default();
        for &(id, read) in marked {
            o.by_issue.insert(id, (NO_FILE, read));
        }
        for c in comics {
            if let Some(id) = c.metron_issue_id {
                o.by_issue.insert(id, (c.id, c.read));
            }
            if let Some(sid) = c.series_metron_id
                && !c.number.is_empty()
            {
                o.by_series_num.insert((sid, norm_number(&c.number)), (c.id, c.read));
            }
        }
        o
    }

    pub fn get(&self, is: &MIssue) -> Option<(i64, bool)> {
        self.by_issue.get(&is.id).or_else(|| self.by_series_num.get(&(is.series_id, norm_number(&is.number)))).copied()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Home,
    Week,
    Pulls,
    Want,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SeriesSort {
    #[default]
    Relevance,
    Name,
    Year,
    Issues,
}

/// Filters and order for Metron series search results.
#[derive(Clone, Default)]
pub struct SeriesFilter {
    pub text: String,
    pub publisher: String,
    pub year_min: i64,
    pub year_max: i64,
    pub min_issues: i64,
    pub sort: SeriesSort,
    pub desc: bool,
}

/// Series results that pass the filter, in the chosen order.
pub fn filter_series(all: &[(MSeries, String)], f: &SeriesFilter) -> Vec<(MSeries, String)> {
    let t = f.text.to_lowercase();
    let mut v: Vec<(MSeries, String)> = all
        .iter()
        .filter(|(s, _)| {
            (has(&s.label(), &t) || has(&s.publisher, &t))
                && (f.publisher.is_empty() || s.publisher == f.publisher)
                && (f.year_min == 0 || s.year_began >= f.year_min)
                && (f.year_max == 0 || (s.year_began > 0 && s.year_began <= f.year_max))
                && s.issue_count >= f.min_issues
        })
        .cloned()
        .collect();
    let nat = crate::formats::natural_cmp;
    match f.sort {
        SeriesSort::Relevance => {
            if f.desc {
                v.reverse();
            }
        }
        SeriesSort::Name => v.sort_by(|a, b| dir(nat(&a.0.name, &b.0.name).then(a.0.year_began.cmp(&b.0.year_began)), f.desc)),
        SeriesSort::Year => v.sort_by(|a, b| dir(a.0.year_began.cmp(&b.0.year_began).then_with(|| nat(&a.0.name, &b.0.name)), f.desc)),
        SeriesSort::Issues => v.sort_by(|a, b| dir(a.0.issue_count.cmp(&b.0.issue_count), f.desc)),
    }
    v
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum IssueSort {
    #[default]
    Series,
    Released,
}

fn sort_issues(v: &mut [MIssue], sort: IssueSort, desc: bool) {
    let nat = crate::formats::natural_cmp;
    v.sort_by(|a, b| {
        let o = match sort {
            IssueSort::Series => nat(&a.series_name, &b.series_name).then_with(|| nat(&a.number, &b.number)),
            IssueSort::Released => a.store_date.cmp(&b.store_date).then_with(|| nat(&a.series_name, &b.series_name)),
        };
        dir(o, desc)
    });
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PullSort {
    #[default]
    Name,
    Latest,
    Next,
    Missing,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum StatusFilter {
    #[default]
    All,
    Missing,
    Owned,
    Read,
    Wanted,
    Upcoming,
}

#[derive(Default)]
pub struct PullsState {
    tab: Tab,
    week: Option<Date>,
    loading_weeks: HashSet<Date>,
    week_err: Option<String>,
    filter: String,
    search: String,
    search_req: u64,
    search_loading: bool,
    /// Series search results with cover URLs; shown in place of the tab content.
    search_results: Option<Result<Vec<(MSeries, String)>, String>>,
    loading_series: HashSet<i64>,
    series_err: HashMap<i64, String>,
    finding: HashSet<i64>,
    /// Library series being linked to Metron: (local series id, its name).
    pub linking: Option<(i64, String)>,
    /// Browse series (by URL) being looked up on Metron/AniList to pull.
    pub resolving: HashSet<String>,
    /// A Browse series whose match wasn't certain: the user picks from these.
    pub choosing: Option<Choosing>,
    /// Note being edited: (kind, ref, text). Saved on every change.
    note: Option<(String, i64, String)>,
    /// View to return to from a series page.
    pub back: Option<View>,
    /// Weeks still to load before the auto-download check runs.
    auto_pending: usize,
    // sort / filter state per view
    series_filter: SeriesFilter,
    week_sort: IssueSort,
    week_desc: bool,
    pulls_filter: String,
    pulls_sort: PullSort,
    pulls_desc: bool,
    want_filter: String,
    want_sort: IssueSort,
    want_desc: bool,
    issue_status: StatusFilter,
    issues_newest_first: bool,
    /// Issue shown in the series page's details panel.
    selected_issue: Option<i64>,
    loading_details: HashSet<i64>,
    /// Series search looks up manga (AniList) instead of comics (Metron).
    pub manga: bool,
    /// MangaDex chapters not in a volume yet, per manga series (from the last fetch).
    manga_loose: HashMap<i64, Vec<(String, String)>>,
}

/// Something a click asked for; applied after drawing so borrows stay simple.
enum Act {
    OpenSeries(i64),
    Pull(i64, bool),
    Auto(i64, bool),
    /// Add a Metron series to the library without comics (true), or take it back out.
    Shelve(i64, bool),
    /// Mark an issue owned outside the library and/or read: (issue, owned, read), None leaves it.
    MarkIssue(i64, Option<bool>, Option<bool>),
    /// A library comic's read state.
    ComicRead(i64, bool),
    Want(i64, bool),
    Download(MIssue),
    /// The user has the file already: pick it and link it to this issue.
    ImportFile(MIssue),
    Read(i64),
    AddToList(ListPick, i64),
    Week(i64),
    ThisWeek,
    RefreshWeek,
    RefreshSeries(i64),
    Rate(&'static str, i64, u8),
    Link(i64, i64),
    SelectIssue(Option<i64>),
    DownloadMany(Vec<MIssue>),
    CancelDl(String),
    Chapters(i64, Vec<(String, String)>),
}

const CARD: egui::Vec2 = vec2(150.0, 268.0);
const COVER_H: f32 = 220.0;
const WEEK_TTL_CURRENT: i64 = 12 * 3600;
const WEEK_TTL_PAST: i64 = 7 * 24 * 3600;
const SERIES_TTL: i64 = 24 * 3600;
const AUTO_EVERY: f64 = 6.0 * 3600.0;

const PULLED_GOLD: Color32 = Color32::from_rgb(250, 200, 60);
const PULL_HINT: &str = "Follow this series: new releases show up under Pulls";
const UNPULL_HINT: &str = "Click to stop pulling this series";

/// "+ Pull" / "Pulled" toggle button (series pages).
pub(crate) fn pull_button(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let b = if on { egui::Button::new(egui::RichText::new("Pulled").color(Color32::BLACK)).fill(PULLED_GOLD) } else { egui::Button::new("+ Pull") };
    ui.add(b).on_hover_text(if on { UNPULL_HINT } else { PULL_HINT })
}

/// "+ Pull" / "Pulled" pill painted over the bottom of a cover, without taking layout space
/// (a placed widget would shift the next card). Returns true when clicked.
pub(crate) fn pull_pill(ui: &mut egui::Ui, cover: Rect, salt: impl std::hash::Hash + std::fmt::Debug, on: bool, busy: bool) -> bool {
    let rect = Rect::from_min_size(cover.left_bottom() + vec2(6.0, -30.0), vec2(cover.width() - 12.0, 24.0));
    let b = ui.interact(rect, ui.scope_id().with(salt), if busy { Sense::hover() } else { Sense::click() });
    let fill = if on {
        PULLED_GOLD
    } else if b.hovered() && !busy {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        ui.visuals().widgets.inactive.weak_bg_fill
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, fill);
    let (label, color) = match (busy, on) {
        (true, _) => ("Finding…", ui.visuals().weak_text_color()),
        (false, true) => ("Pulled", Color32::BLACK),
        (false, false) => ("+ Pull", ui.visuals().strong_text_color()),
    };
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(14.0), color);
    !busy && b.on_hover_text(if on { UNPULL_HINT } else { PULL_HINT }).clicked()
}

/// What to do with a Browse series once it is matched to a tracker series.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Pull,
    Open,
    /// Pick again, replacing the remembered match.
    Relink,
    /// Add it to the library without comics.
    Shelve,
}

/// A Browse series looked up on Metron/AniList: one series with the same name, or candidates for the user to
/// pick from (best guess first; empty when nothing came close).
#[derive(Clone, Debug)]
pub enum SeriesMatch {
    Sure(MSeries),
    Choose(Vec<(MSeries, String)>),
}

/// The open "Which series is this?" dialog.
#[derive(Clone, Debug)]
pub struct Choosing {
    url: String,
    title: String,
    then: Then,
    candidates: Vec<(MSeries, String)>,
}

/// Search Metron (or AniList) for a Browse series. Certain only when a series has the same (folded) name; else
/// the candidates from the name search and, for "Series - Subtitle" names, a search for the subtitle (Metron's
/// search misses "Series: Subtitle" for "Series - Subtitle").
fn match_series(token: &str, name: &str, year: Option<i64>, manga: bool) -> Result<SeriesMatch, String> {
    let mut found = if manga { anilist::search_series(name)? } else { metron::search_series(token, name)? };
    if let Some(s) = pick_series(&found, name, year, false) {
        return Ok(SeriesMatch::Sure(s));
    }
    let mut guess = None;
    if !manga && let Some(sub) = subtitle(name) {
        let more = metron::search_series(token, sub)?;
        if let Some(s) = pick_series(&more, name, year, false) {
            return Ok(SeriesMatch::Sure(s));
        }
        guess = pick_by_subtitle(&more, name, sub, year).map(|s| s.id);
        for m in more {
            if !found.iter().any(|f| f.0.id == m.0.id) {
                found.push(m);
            }
        }
    }
    if let Some(g) = guess.and_then(|id| found.iter().position(|f| f.0.id == id)) {
        let best = found.remove(g);
        found.insert(0, best);
    }
    Ok(SeriesMatch::Choose(found))
}

/// The tracker series a Browse series is: same name (folded), and for comics the run that started
/// closest before the post's year (or the newest run). Manga fall back to AniList's best match.
fn pick_series(results: &[(MSeries, String)], name: &str, year: Option<i64>, manga: bool) -> Option<MSeries> {
    let want = crate::sources::norm_series(name);
    let same: Vec<&MSeries> = results.iter().map(|r| &r.0).filter(|s| crate::sources::norm_series(&s.name) == want).collect();
    pick_run(&same, year).or_else(|| if manga { results.first().map(|r| r.0.clone()) } else { None })
}

/// The run that started closest before `year`, or the newest run.
fn pick_run(same: &[&MSeries], year: Option<i64>) -> Option<MSeries> {
    let best = match year {
        Some(y) => same.iter().filter(|s| s.year_began <= y).max_by_key(|s| s.year_began).or(same.first()),
        None => same.iter().max_by_key(|s| s.year_began),
    };
    best.map(|s| (*s).clone())
}

/// The part after a series name's last " - " or ": ", if it is long enough to search on its own.
fn subtitle(name: &str) -> Option<&str> {
    let sub = [" - ", " – ", " — ", ": "].iter().filter_map(|sep| name.rsplit_once(sep).map(|p| p.1.trim())).min_by_key(|s| s.len())?;
    (crate::sources::norm_series(sub).len() >= 4).then_some(sub)
}

/// From a search for the subtitle: the series with the full name if it is there, else one whose (folded) name
/// ends with the subtitle and contains every word before it, else any that ends with the subtitle.
/// "TMNT - Saturday Morning Adventures" must not land on "Dungeons & Dragons: Saturday Morning Adventures".
fn pick_by_subtitle(results: &[(MSeries, String)], name: &str, sub: &str, year: Option<i64>) -> Option<MSeries> {
    let norm = crate::sources::norm_series;
    let (full, want) = (norm(name), norm(sub));
    let prefix: Vec<String> = norm(&name[..name.len() - sub.len()]).split(' ').filter(|w| !w.is_empty()).map(String::from).collect();
    let ends: Vec<&MSeries> = results.iter().map(|r| &r.0).filter(|s| { let n = norm(&s.name); n == want || n.ends_with(&format!(" {want}")) }).collect();
    let exact: Vec<&MSeries> = ends.iter().copied().filter(|s| norm(&s.name) == full).collect();
    let with_prefix: Vec<&MSeries> =
        ends.iter().copied().filter(|s| { let n = norm(&s.name); prefix.iter().all(|w| n.split(' ').any(|x| x == w)) }).collect();
    [exact, with_prefix, ends].into_iter().find(|v| !v.is_empty()).and_then(|v| pick_run(&v, year))
}

/// A fixed-width row cell with its content left-aligned and vertically centered.
fn cell(ui: &mut egui::Ui, width: f32, height: f32, add: impl FnOnce(&mut egui::Ui) -> egui::Response) {
    ui.allocate_ui_with_layout(vec2(width, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_width(width);
        add(ui);
    });
}

/// Filled five-point star, drawn as a triangle fan (the default font has no star glyph).
fn paint_star(painter: &egui::Painter, center: egui::Pos2, r: f32, color: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(center, color);
    for k in 0..=10 {
        let angle = -std::f32::consts::FRAC_PI_2 + k as f32 * std::f32::consts::PI / 5.0;
        let radius = if k % 2 == 0 { r } else { r * 0.45 };
        mesh.colored_vertex(center + radius * vec2(angle.cos(), angle.sin()), color);
        if k > 0 {
            mesh.add_triangle(0, k, k + 1);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// 1-5 clickable stars; clicking the current rating clears it.
pub fn stars(ui: &mut egui::Ui, rating: u8) -> Option<u8> {
    let mut out = None;
    let size = ui.spacing().interact_size.y.max(22.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for n in 1..=5u8 {
            let (rect, r) = ui.allocate_exact_size(vec2(size, size), Sense::click());
            let lit = n <= rating || r.hovered();
            let color = if lit { Color32::from_rgb(250, 200, 60) } else { Color32::from_gray(80) };
            paint_star(ui.painter(), rect.center(), size * 0.42, color);
            if r.on_hover_text(format!("{n} star{}", if n == 1 { "" } else { "s" })).clicked() {
                out = Some(if n == rating { 0 } else { n });
            }
        }
    });
    out
}

fn week_label(start: Date) -> String {
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let end = start.add_days(6);
    format!("{} {} – {} {}, {}", M[start.m as usize - 1], start.d, M[end.m as usize - 1], end.d, end.y)
}

impl App {
    fn token(&self) -> String {
        self.metron_token.clone()
    }

    fn spawn(&self, ctx: &egui::Context, job: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }

    /// Fetch a week from Metron unless the cached copy is fresh (or `force`).
    fn ensure_week(&mut self, ctx: &egui::Context, start: Date, force: bool) -> bool {
        if self.pulls.loading_weeks.contains(&start) || self.metron_token.trim().is_empty() {
            return false;
        }
        let ttl = if start.add_days(6) < Date::today() { WEEK_TTL_PAST } else { WEEK_TTL_CURRENT };
        let fresh = self.db.week_fetched(&start.to_string()).is_some_and(|t| now() - t < ttl);
        if fresh && !force {
            return false;
        }
        self.pulls.loading_weeks.insert(start);
        let token = self.token();
        self.spawn(ctx, move || Msg::MWeek(start, metron::week(&token, start)));
        true
    }

    fn ensure_series(&mut self, ctx: &egui::Context, id: i64, force: bool) {
        let manga = anilist::is_manga(id);
        if self.pulls.loading_series.contains(&id) || (!manga && self.metron_token.trim().is_empty()) {
            return;
        }
        let fresh = self.db.series_info(id).is_some_and(|(_, t)| now() - t < SERIES_TTL);
        // Loose manga chapters are only kept in memory, so the first visit after start-up refetches.
        if fresh && !force && (!manga || self.pulls.manga_loose.contains_key(&id)) {
            return;
        }
        self.pulls.loading_series.insert(id);
        self.pulls.series_err.remove(&id);
        if manga {
            self.spawn(ctx, move || Msg::Manga(id, anilist::fetch(id)));
        } else {
            let token = self.token();
            self.spawn(ctx, move || Msg::MSeries(id, metron::series_with_issues(&token, id)));
        }
    }

    /// Fetch one issue's credits/synopsis once (cached forever; they rarely change).
    fn ensure_issue_detail(&mut self, ctx: &egui::Context, id: i64) {
        if anilist::is_manga(id) || self.metron_token.trim().is_empty() || self.pulls.loading_details.contains(&id) || self.db.issue_detail(id).is_some() {
            return;
        }
        self.pulls.loading_details.insert(id);
        let token = self.token();
        self.spawn(ctx, move || Msg::MIssueDetail(id, metron::issue_detail(&token, id)));
    }

    /// Creators by role and synopsis for a Metron issue (loads on first view).
    pub(crate) fn credits_ui(&mut self, ui: &mut egui::Ui, issue_id: i64, show_description: bool) {
        let ctx = ui.ctx().clone();
        self.ensure_issue_detail(&ctx, issue_id);
        match self.db.issue_detail(issue_id) {
            Some(d) => {
                if d.credits.is_empty() {
                    ui.weak("No creator credits on Metron yet.");
                }
                egui::Grid::new(("credits", issue_id)).num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
                    for line in &d.credits {
                        let (role, names) = line.split_once(": ").unwrap_or((line, ""));
                        ui.strong(role);
                        ui.label(names);
                        ui.end_row();
                    }
                    if d.pages > 0 {
                        ui.strong("Pages");
                        ui.label(d.pages.to_string());
                        ui.end_row();
                    }
                });
                if show_description && !d.description.is_empty() {
                    ui.add_space(6.0);
                    ui.label(&d.description);
                }
            }
            None if self.pulls.loading_details.contains(&issue_id) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak("Loading credits…");
                });
            }
            None => {}
        }
    }

    /// Add a Metron series to the library without downloading anything: a series row linked to it.
    fn shelve(&mut self, id: i64) {
        let Some((s, _)) = self.db.series_info(id) else {
            self.status = "The series hasn't loaded yet.".into();
            return;
        };
        let cover = self.db.series_issues(id).into_iter().map(|i| i.image).find(|c| !c.is_empty()).unwrap_or_default();
        self.shelve_as(&s, cover);
    }

    /// Add a tracker series to the library without comics.
    fn shelve_as(&mut self, s: &MSeries, cover: String) {
        let id = s.id;
        let meta = crate::db::SeriesMeta {
            title: s.name.clone(),
            source: "metron".into(),
            publisher: s.publisher.clone(),
            year: if s.year_began > 0 { s.year_began.to_string() } else { String::new() },
            description: s.description.clone(),
            genres: s.genres.clone(),
            cover,
            ..Default::default()
        };
        match self.db.shelve_series(&meta, id) {
            Ok(_) => {
                self.comics_dirty = true;
                self.status = format!("Added {} to your library", s.label());
            }
            Err(e) => self.status = format!("Database error: {e}"),
        }
    }

    pub fn open_metron_series(&mut self, ctx: &egui::Context, id: i64) {
        if !matches!(self.view, View::MetronSeries(_)) {
            self.pulls.back = Some(self.view);
        }
        self.view = View::MetronSeries(id);
        self.ensure_series(ctx, id, false);
    }

    /// Look the issue up on GetComics and queue the download (linked to Metron) if found.
    fn find_and_download(&mut self, ctx: &egui::Context, is: MIssue, auto: bool) {
        if anilist::is_manga(is.id) {
            self.download_volume(&is, auto);
            return;
        }
        if !self.pulls.finding.insert(is.id) {
            return;
        }
        if !auto {
            self.status = format!("Looking for {} on GetComics…", is.label());
        }
        self.spawn(ctx, move || {
            let res = crate::sources::find_issue(&is.series_name, is.year(), &is.number);
            Msg::Found(Box::new(is), auto, res)
        });
    }

    /// Look up many issues on GetComics one at a time (polite to the site); each result
    /// arrives as its own `Found` message and is queued for download.
    fn find_many(&mut self, ctx: &egui::Context, issues: Vec<MIssue>, auto: bool) {
        let (manga, issues): (Vec<MIssue>, Vec<MIssue>) = issues.into_iter().partition(|is| anilist::is_manga(is.id));
        for is in &manga {
            self.download_volume(is, auto);
        }
        let issues: Vec<MIssue> = issues.into_iter().filter(|is| self.pulls.finding.insert(is.id)).collect();
        if issues.is_empty() {
            return;
        }
        if !auto {
            self.status = format!("Looking for {} issue(s) on GetComics…", issues.len());
        }
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            for is in issues {
                let res = crate::sources::find_issue(&is.series_name, is.year(), &is.number);
                if tx.send(Msg::Found(Box::new(is), auto, res)).is_err() {
                    return;
                }
                ctx.request_repaint();
                std::thread::sleep(std::time::Duration::from_millis(700));
            }
        });
    }

    pub(crate) fn on_metron_msg(&mut self, ctx: &egui::Context, msg: Msg) {
        match msg {
            Msg::MWeek(start, res) => {
                self.pulls.loading_weeks.remove(&start);
                match res {
                    Ok(issues) => {
                        self.db.cache_issues(&issues);
                        self.db.set_week_fetched(&start.to_string());
                        self.pulls.week_err = None;
                    }
                    Err(e) => self.pulls.week_err = Some(e),
                }
                if self.pulls.auto_pending > 0 {
                    self.pulls.auto_pending -= 1;
                    if self.pulls.auto_pending == 0 {
                        self.run_auto_download(ctx);
                    }
                }
            }
            Msg::MSeries(id, res) => {
                self.pulls.loading_series.remove(&id);
                match res {
                    Ok((series, issues)) => self.db.cache_series(&series, &issues),
                    Err(e) => {
                        self.pulls.series_err.insert(id, e);
                    }
                }
            }
            Msg::Manga(id, res) => {
                self.pulls.loading_series.remove(&id);
                match res {
                    Ok(m) => self.cache_manga(m),
                    Err(e) => {
                        self.pulls.series_err.insert(id, e);
                    }
                }
            }
            Msg::PullFound(url, title, then, res) => {
                self.pulls.resolving.remove(&url);
                match res {
                    Ok(SeriesMatch::Sure(s)) if then != Then::Relink => self.use_source_series(ctx, &url, then, &s),
                    Ok(SeriesMatch::Sure(s)) => self.pulls.choosing = Some(Choosing { url, title, then, candidates: vec![(s, String::new())] }),
                    Ok(SeriesMatch::Choose(c)) if c.is_empty() => {
                        self.status = "Couldn't find that series on Metron/AniList. Try Pulls > Find.".into();
                    }
                    Ok(SeriesMatch::Choose(candidates)) => self.pulls.choosing = Some(Choosing { url, title, then, candidates }),
                    Err(e) => self.status = e,
                }
            }
            Msg::MIssueDetail(id, res) => {
                self.pulls.loading_details.remove(&id);
                match res {
                    Ok(d) => self.db.cache_issue_detail(&d),
                    Err(e) => self.status = format!("Couldn't load issue details: {e}"),
                }
            }
            Msg::MSearch(req, res) => {
                if req == self.pulls.search_req {
                    self.pulls.search_loading = false;
                    self.pulls.search_results = Some(res);
                }
            }
            Msg::Found(is, auto, res) => {
                self.pulls.finding.remove(&is.id);
                match res {
                    Ok(Some(info)) if !info.issues.is_empty() => {
                        let issue = info.issues[0].clone();
                        self.queue_download_linked(&info, &issue, Some((is.series_id, is.id)));
                        self.status = format!("{} {}", if auto { "Auto-downloading" } else { "Downloading" }, is.label());
                    }
                    Ok(_) if !auto => self.status = format!("{} isn't on GetComics yet.", is.label()),
                    Err(e) if !auto => self.status = format!("GetComics search failed: {e}"),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Every few hours: refresh this and last week, then queue pulled issues not owned yet.
    pub fn auto_tick(&mut self, ctx: &egui::Context) {
        if !self.auto_download {
            return;
        }
        let t = ctx.input(|i| i.time);
        if t < self.auto_next {
            ctx.request_repaint_after(Duration::from_secs_f64(self.auto_next - t));
            return;
        }
        self.auto_next = t + AUTO_EVERY;
        // Manga have no weekly feed: refetch pulled series so newly posted volumes show up (dated today).
        for (id, _) in self.db.pulls() {
            if anilist::is_manga(id) {
                self.ensure_series(ctx, id, true);
            }
        }
        let this = Date::today().week_start();
        self.pulls.auto_pending = 0;
        for w in [this, this.add_days(-7)] {
            if self.ensure_week(ctx, w, true) {
                self.pulls.auto_pending += 1;
            }
        }
        if self.pulls.auto_pending == 0 {
            self.run_auto_download(ctx);
        }
    }

    fn run_auto_download(&mut self, ctx: &egui::Context) {
        let today = Date::today();
        let retry_before = now() - 20 * 3600;
        let mut candidates = self.db.auto_candidates(&today.add_days(-14).to_string(), &today.to_string(), retry_before);
        if self.auto_wanted {
            for is in self.db.wanted_candidates(&today.to_string(), retry_before) {
                if !candidates.iter().any(|c| c.id == is.id) {
                    candidates.push(is);
                }
            }
        }
        candidates.retain(|is| self.owned.get(is).is_none());
        for is in &candidates {
            self.db.record_attempt(is.id);
        }
        self.find_many(ctx, candidates, true);
    }

    fn apply(&mut self, ctx: &egui::Context, acts: Vec<Act>) {
        for a in acts {
            match a {
                Act::OpenSeries(id) => self.open_metron_series(ctx, id),
                Act::Pull(id, on) => {
                    self.db.set_pull(id, on);
                    if on {
                        self.ensure_series(ctx, id, false);
                    }
                }
                Act::Auto(id, on) => self.db.set_pull_auto(id, on),
                Act::Shelve(id, true) => self.shelve(id),
                Act::MarkIssue(id, owned, read) => {
                    let mut m = self.db.mark("issue", id);
                    m.owned = owned.unwrap_or(m.owned);
                    m.read = read.unwrap_or(m.read);
                    self.db.set_mark("issue", id, &m);
                    self.comics_dirty = true;
                }
                Act::ComicRead(comic, read) => {
                    self.db.set_read(comic, read);
                    self.comics_dirty = true;
                }
                Act::Shelve(id, false) => {
                    self.db.unshelve_series(id);
                    self.comics_dirty = true;
                }
                Act::Want(id, on) => {
                    let mut m = self.db.mark("issue", id);
                    m.want = on;
                    self.db.set_mark("issue", id, &m);
                }
                Act::Download(is) => self.find_and_download(ctx, is, false),
                Act::CancelDl(key) => self.cancel_download(&key),
                Act::ImportFile(is) => {
                    // File under the library series already linked to this Metron series, so it groups with its issues.
                    let title = self.comics.iter().find(|c| c.series_metron_id == Some(is.series_id)).map(|c| c.series.clone()).unwrap_or_else(|| is.series_name.clone());
                    let series = SeriesInfo { source: "metron".into(), title, ..Default::default() };
                    let issue = Issue { id: is.id.to_string(), title: is.label(), number: is.number.clone(), ..Default::default() };
                    #[cfg(not(any(target_os = "android", target_os = "ios")))]
                    self.import_for_issue(ctx, series, issue, Some((is.series_id, is.id)));
                    #[cfg(any(target_os = "android", target_os = "ios"))]
                    let _ = (series, issue);
                }
                Act::Read(comic) => self.open_comic(ctx, comic),
                Act::AddToList(pick, issue) => self.add_to_list(pick, "issue", issue),
                Act::Week(delta) => {
                    let w = self.pulls.week.unwrap_or_else(|| Date::today().week_start());
                    self.pulls.week = Some(w.add_days(7 * delta));
                }
                Act::ThisWeek => self.pulls.week = Some(Date::today().week_start()),
                Act::RefreshWeek => {
                    let w = self.pulls.week.unwrap_or_else(|| Date::today().week_start());
                    self.ensure_week(ctx, w, true);
                }
                Act::RefreshSeries(id) => self.ensure_series(ctx, id, true),
                Act::Rate(kind, r, stars) => {
                    let mut m = self.db.mark(kind, r);
                    m.rating = stars;
                    self.db.set_mark(kind, r, &m);
                }
                Act::SelectIssue(id) => self.pulls.selected_issue = id,
                Act::DownloadMany(list) => self.find_many(ctx, list, false),
                Act::Chapters(id, chapters) => self.download_chapters(id, chapters),
                Act::Link(local, metron) => {
                    self.db.link_series(local, metron);
                    self.pulls.linking = None;
                    self.comics_dirty = true;
                    self.open_metron_series(ctx, metron);
                }
            }
        }
    }

    /// Comics come from Metron, which needs a free account; manga (AniList) don't. Without a token,
    /// say so in a line and let everything else work. Returns whether the token is missing.
    fn metron_banner(&mut self, ui: &mut egui::Ui) -> bool {
        if !self.metron_token.trim().is_empty() {
            return false;
        }
        crate::sortbar::card(ui, |ui| {
            ui.label("Manga work without an account. For comics, create a free account at metron.cloud and paste your API token in Settings.");
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open metron.cloud").clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab("https://metron.cloud/"));
                }
                if ui.button("Open Settings").clicked() {
                    self.view = View::Settings;
                }
            });
        });
        ui.add_space(6.0);
        true
    }

    /// Note editor bound to (kind, ref); keeps the text across frames and saves each change.
    pub(crate) fn note_editor(&mut self, ui: &mut egui::Ui, kind: &str, reference: i64) {
        if !matches!(&self.pulls.note, Some((k, r, _)) if k == kind && *r == reference) {
            self.pulls.note = Some((kind.to_string(), reference, self.db.mark(kind, reference).note));
        }
        let Some((_, _, text)) = &mut self.pulls.note else { return };
        let resp = ui.add(egui::TextEdit::multiline(text).hint_text("Your notes…").desired_rows(3).desired_width(f32::INFINITY));
        if resp.changed() {
            let mut m = self.db.mark(kind, reference);
            m.note = text.clone();
            self.db.set_mark(kind, reference, &m);
        }
    }

    // ---- Pulls tab -----------------------------------------------------------------------

    pub fn pulls_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut acts = Vec::new();
        let tab_before = self.pulls.tab;
        egui::Panel::top("pulls_tabs").frame(crate::sortbar::toolbar_frame(ui)).show(ui, |ui| {
            let compact = crate::sortbar::bar_narrow(ui);
            let names: [(Tab, &str); 4] = if compact {
                [(Tab::Home, "This week"), (Tab::Week, "Releases"), (Tab::Pulls, "Pulls"), (Tab::Want, "Wants")]
            } else {
                [(Tab::Home, "This week"), (Tab::Week, "Releases"), (Tab::Pulls, "My pulls"), (Tab::Want, "Want list")]
            };
            let spec = crate::sortbar::BarSpec { search: true, ..Default::default() };
            let bar = crate::sortbar::app_bar(ui, "pulls_tools", spec, |ui, part| match part {
                crate::sortbar::Part::Title => crate::sortbar::title(ui, "Pulls"),
                crate::sortbar::Part::Search => {
                    if compact {
                        // Comics or manga picks what the search finds.
                        egui::ComboBox::from_id_salt("pulls_kind").width(70.0).selected_text(if self.pulls.manga { "Manga" } else { "Comics" }).show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.pulls.manga, false, "Comics");
                            ui.selectable_value(&mut self.pulls.manga, true, "Manga");
                        });
                    } else {
                        crate::sortbar::tabs(ui, &mut self.pulls.tab, &names);
                        ui.separator();
                        ui.selectable_value(&mut self.pulls.manga, false, "Comics");
                        ui.selectable_value(&mut self.pulls.manga, true, "Manga");
                    }
                    let hint = if self.pulls.manga { "Find a manga on AniList…" } else { "Find a series on Metron…" };
                    let edit = crate::sortbar::search_field(ui, &mut self.pulls.search, hint, 220.0, 50.0);
                    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if (ui.button("Find").clicked() || enter) && !self.pulls.search.trim().is_empty() {
                        self.search_metron(&ctx, self.pulls.search.clone());
                    }
                }
                crate::sortbar::Part::Actions if self.pulls.search_loading => {
                    ui.spinner();
                }
                _ => {}
            });
            if bar.search_closed {
                self.pulls.search.clear();
            }
            if compact {
                crate::sortbar::tabs(ui, &mut self.pulls.tab, &names);
            }
        });
        // Picking a tab leaves the search results.
        if self.pulls.tab != tab_before {
            self.pulls.search_results = None;
            self.pulls.search_loading = false;
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.metron_banner(ui);
            if (self.pulls.search_results.is_some() || self.pulls.search_loading) && self.pulls.linking.is_none() {
                ui.horizontal(|ui| {
                    if ui.button("‹ Back").clicked() {
                        self.pulls.search_results = None;
                        self.pulls.search_loading = false;
                    }
                    ui.heading(format!("Series matching “{}”", self.pulls.search.trim()));
                    if self.pulls.search_loading {
                        ui.spinner();
                    }
                });
                ui.weak("Press + Pull to follow a series (new issues show up on This week). Click a cover to see all its issues first.");
                ui.separator();
                self.search_results_ui(ui, None, &mut acts);
                return;
            }
            match self.pulls.tab {
                Tab::Home => self.home_ui(ui, &mut acts),
                Tab::Week => self.week_ui(ui, &mut acts),
                Tab::Pulls => self.my_pulls_ui(ui, &mut acts),
                Tab::Want => self.want_ui(ui, &mut acts),
            }
        });
        self.apply(&ctx, acts);
    }

    fn search_metron(&mut self, ctx: &egui::Context, q: String) {
        self.pulls.search_req += 1;
        self.pulls.search_loading = true;
        let (req, token, manga) = (self.pulls.search_req, self.token(), self.pulls.manga);
        self.spawn(ctx, move || Msg::MSearch(req, if manga { anilist::search_series(&q) } else { metron::search_series(&token, &q) }));
    }

    /// Series search results: a cover grid, or with `link_to` compact rows that link that library series.
    fn search_results_ui(&mut self, ui: &mut egui::Ui, link_to: Option<i64>, acts: &mut Vec<Act>) {
        match &self.pulls.search_results {
            None => {}
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(230, 120, 100), e);
            }
            Some(Ok(v)) if v.is_empty() => {
                ui.label("No series found.");
            }
            Some(Ok(all)) => {
                let all = all.clone();
                let v = filter_series(&all, &self.pulls.series_filter);
                if link_to.is_none() {
                    self.series_filter_bar(ui, &all, v.len());
                    ui.separator();
                }
                if v.is_empty() {
                    ui.label("No series match the filters.");
                    return;
                }
                let pulled: HashSet<i64> = self.db.pulls().into_iter().map(|p| p.0).collect();
                let sub = |s: &MSeries| {
                    let count = match (anilist::is_manga(s.id), s.issue_count) {
                        (true, 0) => "Ongoing".to_string(), // AniList has no volume count until a series ends
                        (true, n) => format!("{n} volumes"),
                        (false, n) => format!("{n} issues"),
                    };
                    let mut parts = vec![count];
                    if !s.publisher.is_empty() {
                        parts.push(s.publisher.clone());
                    }
                    parts.join(" · ")
                };
                if let Some(local) = link_to {
                    // Link dialog: compact rows with a small cover.
                    egui::ScrollArea::vertical()
                        .id_salt("series_results")
                        .max_height(420.0)
                        .show(ui, |ui| {
                            for (s, cover) in &v {
                                ui.horizontal(|ui| {
                                    let (rect, _) =
                                        ui.allocate_exact_size(vec2(40.0, 60.0), Sense::hover());
                                    self.paint_cover(ui, cover, rect);
                                    ui.vertical(|ui| {
                                        ui.strong(s.label());
                                        ui.weak(sub(s));
                                        if ui.button("Link to this series").clicked() {
                                            acts.push(Act::Link(local, s.id));
                                        }
                                    });
                                });
                            }
                        });
                    return;
                }
                egui::ScrollArea::vertical()
                    .id_salt("series_results")
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (s, cover) in &v {
                                let (card, cover_h) =
                                    crate::sortbar::scaled_card(ui.ctx(), CARD, COVER_H);
                                let (rect, resp) = ui.allocate_exact_size(card, Sense::click());
                                if !ui.is_rect_visible(rect) {
                                    continue;
                                }
                                let cover_rect =
                                    Rect::from_min_size(rect.min, vec2(card.x, cover_h));
                                self.paint_cover(ui, cover, cover_rect);
                                let painter = ui.painter_at(rect);
                                crate::sortbar::kind_badge(&painter, cover_rect, true);
                                let on = pulled.contains(&s.id);
                                if on {
                                    painter.rect_stroke(
                                        cover_rect,
                                        4.0,
                                        egui::Stroke::new(3.0, Color32::from_rgb(250, 200, 60)),
                                        egui::StrokeKind::Inside,
                                    );
                                } else if resp.hovered() {
                                    painter.rect_stroke(
                                        cover_rect,
                                        4.0,
                                        egui::Stroke::new(2.0, ui.visuals().selection.bg_fill),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                if cover.is_empty() {
                                    painter.text(
                                        cover_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "No cover",
                                        egui::FontId::proportional(12.0),
                                        Color32::GRAY,
                                    );
                                }
                                let text = Rect::from_min_max(
                                    egui::pos2(rect.left(), cover_rect.bottom() + 4.0),
                                    rect.max,
                                );
                                let p = painter.with_clip_rect(text);
                                let g = p.layout(
                                    s.label(),
                                    egui::FontId::proportional(13.0),
                                    ui.visuals().strong_text_color(),
                                    card.x,
                                );
                                let h = g.size().y;
                                p.galley(text.min, g, Color32::WHITE);
                                let g2 = p.layout(
                                    sub(s),
                                    egui::FontId::proportional(11.0),
                                    ui.visuals().weak_text_color(),
                                    card.x,
                                );
                                p.galley(text.min + vec2(0.0, h + 2.0), g2, Color32::WHITE);
                                if pull_pill(ui, cover_rect, ("pull", s.id), on, false) {
                                    acts.push(Act::Pull(s.id, !on));
                                }
                                let resp = resp.on_hover_text(s.label());
                                if resp.clicked() {
                                    acts.push(Act::OpenSeries(s.id));
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("Open series").clicked() {
                                        acts.push(Act::OpenSeries(s.id));
                                        ui.close();
                                    }
                                    if ui
                                        .button(if on { "Unpull series" } else { "Pull series" })
                                        .clicked()
                                    {
                                        acts.push(Act::Pull(s.id, !on));
                                        ui.close();
                                    }
                                });
                            }
                        });
                    });
            }
        }
    }

    fn series_filter_bar(&mut self, ui: &mut egui::Ui, all: &[(MSeries, String)], shown: usize) {
        let f = &mut self.pulls.series_filter;
        ui.horizontal_wrapped(|ui| {
            filter_box(ui, &mut f.text, "Filter results…");
            let pubs: std::collections::BTreeSet<String> = all.iter().map(|(s, _)| s.publisher.clone()).filter(|p| !p.is_empty()).collect();
            let label = if f.publisher.is_empty() { "Any publisher".to_string() } else { f.publisher.clone() };
            egui::ComboBox::from_id_salt("series_pub").selected_text(label).show_ui(ui, |ui| {
                ui.selectable_value(&mut f.publisher, String::new(), "Any publisher");
                for p in pubs {
                    ui.selectable_value(&mut f.publisher, p.clone(), p);
                }
            });
            let year = |v: i64| if v == 0 { "any".to_string() } else { v.to_string() };
            ui.label("Started");
            ui.add(egui::DragValue::new(&mut f.year_min).range(0..=2100).custom_formatter(move |v, _| year(v as i64)));
            ui.label("to");
            ui.add(egui::DragValue::new(&mut f.year_max).range(0..=2100).custom_formatter(move |v, _| year(v as i64)));
            ui.label("Min issues");
            ui.add(egui::DragValue::new(&mut f.min_issues).range(0..=5000));
            sort_bar(
                ui,
                "series_sort",
                &[(SeriesSort::Relevance, "Relevance"), (SeriesSort::Name, "Name"), (SeriesSort::Year, "Start year"), (SeriesSort::Issues, "Issue count")],
                &mut f.sort,
                &mut f.desc,
            );
            ui.weak(format!("{shown} of {} shown", all.len()));
        });
    }

    /// Dashboard: what's new for your pulls this week, what to read/get next, what's coming.
    fn home_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let ctx = ui.ctx().clone();
        let today = Date::today();
        let this_week = today.week_start();
        self.ensure_week(&ctx, this_week, false);
        self.ensure_week(&ctx, this_week.add_days(7), false);
        let pulls = self.db.pulls();
        if pulls.is_empty() {
            ui.heading("Nothing pulled yet");
            ui.label("Pulling a series follows it: new issues (comics) or volumes (manga) show up here, and can download automatically.");
            ui.add_space(6.0);
            ui.label("1. In the bar above, choose Comics or Manga and type the series name, then press Find.");
            ui.label("2. Press + Pull under the series you want.");
            ui.label("You can also pull from Browse: open a series and press Pull series…");
            return;
        }
        let pulled: HashSet<i64> = pulls.iter().map(|p| p.0).collect();
        for &(id, _) in &pulls {
            self.ensure_series(&ctx, id, false);
        }
        let wanted: HashSet<i64> = self.db.wanted().into_iter().collect();
        let lists = self.lists.cache.clone();
        let t = today.to_string();

        let mut new_this_week: Vec<MIssue> = self
            .db
            .issues_between(&this_week.to_string(), &this_week.add_days(6).to_string())
            .into_iter()
            .filter(|i| pulled.contains(&i.series_id))
            .collect();
        sort_issues(&mut new_this_week, IssueSort::Series, false);

        // Next up per pulled series: the first released issue you haven't read (owned or not).
        let mut next_up: Vec<MIssue> = pulls
            .iter()
            .filter_map(|&(id, _)| {
                self.db
                    .series_issues(id)
                    .into_iter()
                    .filter(|i| !i.store_date.is_empty() && i.store_date <= t)
                    .find(|i| !matches!(self.owned.get(i), Some((_, true))))
            })
            .collect();
        // Owned (ready to read) first, then by release date.
        next_up.sort_by(|a, b| self.owned.get(a).is_none().cmp(&self.owned.get(b).is_none()).then(a.store_date.cmp(&b.store_date)));

        let mut coming: Vec<MIssue> = self
            .db
            .issues_between(&today.add_days(1).to_string(), &today.add_days(28).to_string())
            .into_iter()
            .filter(|i| pulled.contains(&i.series_id))
            .collect();
        sort_issues(&mut coming, IssueSort::Released, false);

        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.heading(format!("New for your pulls · {}", week_label(this_week)));
            if self.pulls.loading_weeks.contains(&this_week) {
                ui.spinner();
            }
            if new_this_week.is_empty() {
                ui.weak("None of your pulled series have a release this week.");
            }
            ui.horizontal_wrapped(|ui| {
                for is in &new_this_week {
                    self.issue_card(ui, is, true, wanted.contains(&is.id), &lists, acts);
                }
            });
            ui.add_space(8.0);
            ui.heading("Next up");
            ui.weak("The next issue you haven't read in each pulled series. Owned ones first.");
            if next_up.is_empty() {
                ui.weak("You're all caught up.");
            }
            ui.horizontal_wrapped(|ui| {
                for is in &next_up {
                    self.issue_card(ui, is, true, wanted.contains(&is.id), &lists, acts);
                }
            });
            ui.add_space(8.0);
            ui.heading("Coming soon");
            if coming.is_empty() {
                ui.weak("No upcoming issues known for the next four weeks.");
            }
            for is in &coming {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(32.0, 48.0), Sense::hover());
                    self.paint_cover(ui, &is.image, rect);
                    ui.add_sized([96.0, 18.0], egui::Label::new(egui::RichText::new(&is.store_date).weak()));
                    if ui.link(is.label()).clicked() {
                        acts.push(Act::OpenSeries(is.series_id));
                    }
                });
            }
        });
    }

    fn week_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let ctx = ui.ctx().clone();
        let start = *self.pulls.week.get_or_insert_with(|| Date::today().week_start());
        self.ensure_week(&ctx, start, false);
        ui.horizontal(|ui| {
            if ui.button("‹").on_hover_text("Previous week").clicked() {
                acts.push(Act::Week(-1));
            }
            ui.heading(week_label(start));
            if ui.button("›").on_hover_text("Next week").clicked() {
                acts.push(Act::Week(1));
            }
            if start != Date::today().week_start() && ui.button("This week").clicked() {
                acts.push(Act::ThisWeek);
            }
            if ui.button("Refresh").clicked() {
                acts.push(Act::RefreshWeek);
            }
            filter_box(ui, &mut self.pulls.filter, "Filter…");
            sort_bar(
                ui,
                "week_sort",
                &[(IssueSort::Series, "Series"), (IssueSort::Released, "Release day")],
                &mut self.pulls.week_sort,
                &mut self.pulls.week_desc,
            );
            if self.pulls.loading_weeks.contains(&start) {
                ui.spinner();
                ui.weak("Loading releases from Metron…");
            }
        });
        if let Some(e) = &self.pulls.week_err {
            ui.colored_label(Color32::from_rgb(230, 120, 100), e);
        }
        let issues = self.db.issues_between(&start.to_string(), &start.add_days(6).to_string());
        let pulled: HashSet<i64> = self.db.pulls().into_iter().map(|p| p.0).collect();
        let wanted: HashSet<i64> = self.db.wanted().into_iter().collect();
        let f = self.pulls.filter.to_lowercase();
        let issues: Vec<MIssue> = issues.into_iter().filter(|i| f.is_empty() || i.label().to_lowercase().contains(&f)).collect();
        if issues.is_empty() && !self.pulls.loading_weeks.contains(&start) {
            ui.label("No releases cached for this week. Press Refresh to load them.");
            return;
        }
        let mut issues = issues;
        sort_issues(&mut issues, self.pulls.week_sort, self.pulls.week_desc);
        let (mine, rest): (Vec<_>, Vec<_>) = issues.into_iter().partition(|i| pulled.contains(&i.series_id));
        let (want, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|i| wanted.contains(&i.id));
        let lists = self.lists.cache.clone();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (title, group) in [("Your pulls", &mine), ("Wanted", &want), ("All releases", &rest)] {
                if group.is_empty() {
                    continue;
                }
                ui.add_space(6.0);
                ui.heading(format!("{title} ({})", group.len()));
                ui.horizontal_wrapped(|ui| {
                    for is in group.iter() {
                        self.issue_card(ui, is, pulled.contains(&is.series_id), wanted.contains(&is.id), &lists, acts);
                    }
                });
            }
        });
    }

    fn issue_card(&mut self, ui: &mut egui::Ui, is: &MIssue, pulled: bool, wanted: bool, lists: &[(i64, String, i64)], acts: &mut Vec<Act>) {
        let (card, cover_h) = crate::sortbar::scaled_card(ui.ctx(), CARD, COVER_H);
        let (rect, resp) = ui.allocate_exact_size(card, Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let cover = Rect::from_min_size(rect.min, vec2(card.x, cover_h));
        self.paint_cover(ui, &is.image, cover);
        let painter = ui.painter_at(rect);
        crate::sortbar::kind_badge(&painter, cover, false);
        let owned = self.owned.get(is);
        let dl = if owned.is_none() { self.issue_dl(is.id).map(|d| d.1) } else { None };
        let badge = match owned {
            Some((_, true)) => Some(("Read", Color32::from_rgb(40, 140, 70))),
            Some((_, false)) => Some(("Owned", Color32::from_rgb(60, 110, 190))),
            None if self.pulls.finding.contains(&is.id) => {
                Some(("Searching", Color32::from_gray(90)))
            }
            None if matches!(dl, Some(DlState::Queued)) => Some(("Queued", Color32::from_gray(90))),
            None if matches!(dl, Some(DlState::Running(..))) => Some(("Getting", Color32::from_rgb(60, 110, 190))),
            None if matches!(dl, Some(DlState::Failed(_))) => Some(("Failed", Color32::from_rgb(190, 70, 60))),
            None if wanted => Some(("Wanted", Color32::from_rgb(190, 120, 40))),
            None => None,
        };
        if let Some((text, color)) = badge {
            let b = Rect::from_min_size(cover.left_top() + vec2(6.0, 6.0), vec2(62.0, 20.0));
            painter.rect_filled(b, 4.0, color);
            painter.text(
                b.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(12.0),
                Color32::WHITE,
            );
        }
        if pulled {
            painter.rect_stroke(
                cover,
                4.0,
                egui::Stroke::new(3.0, Color32::from_rgb(250, 200, 60)),
                egui::StrokeKind::Inside,
            );
        } else if resp.hovered() {
            painter.rect_stroke(
                cover,
                4.0,
                egui::Stroke::new(2.0, ui.visuals().selection.bg_fill),
                egui::StrokeKind::Inside,
            );
        }
        let text = Rect::from_min_max(egui::pos2(rect.left(), cover.bottom() + 4.0), rect.max);
        let p = painter.with_clip_rect(text);
        let g = p.layout(
            is.label(),
            egui::FontId::proportional(13.0),
            ui.visuals().strong_text_color(),
            card.x,
        );
        p.galley(text.min, g, Color32::WHITE);

        let resp = resp.on_hover_text(format!("{}\nReleased {}", is.label(), is.store_date));
        if resp.clicked() {
            acts.push(Act::OpenSeries(is.series_id));
        }
        resp.context_menu(|ui| self.issue_menu(ui, is, pulled, wanted, lists, acts));
    }

    /// Progress of this issue's download, if one is queued, running or failed. True when something was shown.
    fn dl_shown(&self, ui: &mut egui::Ui, issue_id: i64, width: f32, acts: &mut Vec<Act>) -> bool {
        let Some((key, state)) = self.issue_dl(issue_id) else { return false };
        if let DlState::Failed(e) = &state {
            ui.colored_label(Color32::from_rgb(230, 120, 100), "Failed").on_hover_text(e);
            return false;
        }
        if crate::downloads::dl_progress(ui, &state, width) {
            acts.push(Act::CancelDl(key));
        }
        true
    }

    /// Actions for one issue, shared by cards (context menu) and the series page.
    fn issue_menu(
        &self,
        ui: &mut egui::Ui,
        is: &MIssue,
        pulled: bool,
        wanted: bool,
        lists: &[(i64, String, i64)],
        acts: &mut Vec<Act>,
    ) {
        let owned = self.owned.get(is);
        if let Some((comic, _)) = owned {
            if comic != NO_FILE && ui.button("Read").clicked() {
                acts.push(Act::Read(comic));
                ui.close();
            }
        } else if ui.add_enabled(!self.pulls.finding.contains(&is.id), egui::Button::new("Download")).clicked() {
            acts.push(Act::Download(is.clone()));
            ui.close();
        }
        if owned.is_none() && cfg!(not(any(target_os = "android", target_os = "ios"))) && ui.button("Import file…").clicked() {
            acts.push(Act::ImportFile(is.clone()));
            ui.close();
        }
        if ui.button("Open series").clicked() {
            acts.push(Act::OpenSeries(is.series_id));
            ui.close();
        }
        if ui.button(if pulled { "Unpull series" } else { "Pull series" }).clicked() {
            acts.push(Act::Pull(is.series_id, !pulled));
            ui.close();
        }
        if owned.is_none() && ui.button(if wanted { "Remove from want list" } else { "Want" }).clicked() {
            acts.push(Act::Want(is.id, !wanted));
            ui.close();
        }
        if let Some(pick) = add_to_list_menu(ui, lists) {
            acts.push(Act::AddToList(pick, is.id));
        }
    }

    fn my_pulls_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let pulls = self.db.pulls();
        if pulls.is_empty() {
            ui.label("You aren't pulling any series yet. Use Pull on a release, a series page, or Find a series above.");
            return;
        }
        let today = Date::today().to_string();
        struct Row {
            id: i64,
            auto: bool,
            name: String,
            owned: usize,
            released: usize,
            latest: Option<MIssue>,
            next: Option<MIssue>,
            cover: String,
        }
        let mut rows: Vec<Row> = pulls
            .into_iter()
            .map(|(id, auto)| {
                let issues = self.db.series_issues(id);
                let released: Vec<&MIssue> = issues.iter().filter(|i| !i.store_date.is_empty() && i.store_date <= today).collect();
                Row {
                    id,
                    auto,
                    name: self.db.series_info(id).map(|s| s.0.label()).unwrap_or_else(|| format!("Series {id}")),
                    owned: released.iter().filter(|i| self.owned.get(i).is_some()).count(),
                    released: released.len(),
                    latest: released.last().map(|i| (*i).clone()),
                    next: issues.iter().find(|i| i.store_date > today).cloned(),
                    cover: released
                        .iter()
                        .rev()
                        .chain(issues.iter().collect::<Vec<_>>().iter())
                        .find(|i| !i.image.is_empty())
                        .map(|i| i.image.clone())
                        .unwrap_or_default(),
                }
            })
            .collect();
        ui.horizontal_wrapped(|ui| {
            filter_box(ui, &mut self.pulls.pulls_filter, "Filter series…");
            sort_bar(
                ui,
                "pulls_sort",
                &[(PullSort::Name, "Name"), (PullSort::Latest, "Latest release"), (PullSort::Next, "Next release"), (PullSort::Missing, "Missing issues")],
                &mut self.pulls.pulls_sort,
                &mut self.pulls.pulls_desc,
            );
        });
        let f = self.pulls.pulls_filter.to_lowercase();
        rows.retain(|r| has(&r.name, &f));
        let date = |i: &Option<MIssue>| i.as_ref().map(|i| i.store_date.clone()).unwrap_or_default();
        let nat = crate::formats::natural_cmp;
        rows.sort_by(|a, b| {
            let o = match self.pulls.pulls_sort {
                PullSort::Name => nat(&a.name, &b.name),
                PullSort::Latest => date(&a.latest).cmp(&date(&b.latest)),
                // Series with no known next issue go last.
                PullSort::Next => (a.next.is_none(), date(&a.next)).cmp(&(b.next.is_none(), date(&b.next))),
                PullSort::Missing => (a.released - a.owned).cmp(&(b.released - b.owned)),
            };
            dir(o, self.pulls.pulls_desc)
        });
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Grid::new("pulls").striped(true).num_columns(7).spacing([16.0, 8.0]).show(ui, |ui| {
                for h in ["", "Series", "Owned", "Latest", "Next", "Auto-download", ""] {
                    ui.strong(h);
                }
                ui.end_row();
                for r in &rows {
                    let (rect, cover) = ui.allocate_exact_size(vec2(56.0, 84.0), Sense::click());
                    self.paint_cover(ui, &r.cover, rect);
                    if cover.on_hover_text("Open series").clicked() {
                        acts.push(Act::OpenSeries(r.id));
                    }
                    if ui.link(&r.name).clicked() {
                        acts.push(Act::OpenSeries(r.id));
                    }
                    ui.label(format!("{} / {}", r.owned, r.released));
                    ui.label(r.latest.as_ref().map(|i| format!("{} · {}", i.short(), i.store_date)).unwrap_or_default());
                    ui.label(r.next.as_ref().map(|i| format!("{} · {}", i.short(), i.store_date)).unwrap_or_else(|| "—".into()));
                    let mut a = r.auto;
                    if ui.checkbox(&mut a, "").changed() {
                        acts.push(Act::Auto(r.id, a));
                    }
                    if ui.button("Unpull").clicked() {
                        acts.push(Act::Pull(r.id, false));
                    }
                    ui.end_row();
                }
            });
        });
    }

    fn want_ui(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        let mut wanted: Vec<MIssue> = self.db.wanted().into_iter().filter_map(|id| self.db.issue(id)).collect();
        if wanted.is_empty() {
            ui.label("Your want list is empty. Use Want on an issue you don't own.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            filter_box(ui, &mut self.pulls.want_filter, "Filter…");
            sort_bar(
                ui,
                "want_sort",
                &[(IssueSort::Released, "Release date"), (IssueSort::Series, "Series")],
                &mut self.pulls.want_sort,
                &mut self.pulls.want_desc,
            );
        });
        let f = self.pulls.want_filter.to_lowercase();
        wanted.retain(|i| has(&i.label(), &f));
        sort_issues(&mut wanted, self.pulls.want_sort, self.pulls.want_desc);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for is in &wanted {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(40.0, 60.0), Sense::hover());
                    self.paint_cover(ui, &is.image, rect);
                    match self.owned.get(is) {
                        Some((comic, _)) => {
                            if comic != NO_FILE && ui.button("Read").clicked() {
                                acts.push(Act::Read(comic));
                            }
                        }
                        None if self.dl_shown(ui, is.id, 220.0, acts) => {}
                        None => {
                            if ui.add_enabled(!self.pulls.finding.contains(&is.id), egui::Button::new("Download")).clicked() {
                                acts.push(Act::Download(is.clone()));
                            }
                        }
                    }
                    if ui.button("Remove").clicked() {
                        acts.push(Act::Want(is.id, false));
                    }
                    if ui.link(is.label()).clicked() {
                        acts.push(Act::OpenSeries(is.series_id));
                    }
                    ui.weak(&is.store_date);
                });
            }
        });
    }

    // ---- Series page ---------------------------------------------------------------------

    pub fn metron_series_ui(&mut self, ui: &mut egui::Ui, id: i64) {
        let ctx = ui.ctx().clone();
        let mut acts = Vec::new();
        self.ensure_series(&ctx, id, false);
        let info = self.db.series_info(id).map(|s| s.0);
        let issues = self.db.series_issues(id);
        let pulled = self.db.pulls().into_iter().find(|p| p.0 == id);
        let wanted: HashSet<i64> = self.db.wanted().into_iter().collect();
        let lists = self.lists.cache.clone();
        let today = Date::today().to_string();

        egui::Panel::top("mseries_top").frame(crate::sortbar::toolbar_frame(ui)).show(ui, |ui| {
            let title = info.as_ref().map(|s| s.label()).unwrap_or_else(|| "Series".into());
            let spec = crate::sortbar::BarSpec { back: true, ..Default::default() };
            let bar = crate::sortbar::app_bar(ui, "mseries_top", spec, |ui, part| match part {
                crate::sortbar::Part::Title => crate::sortbar::title(ui, &title),
                crate::sortbar::Part::Actions => {
                    if self.pulls.loading_series.contains(&id) {
                        ui.spinner();
                    } else if ui.button(if crate::sortbar::in_narrow_bar(ui) { "⟳" } else { "Refresh" }).clicked() {
                        acts.push(Act::RefreshSeries(id));
                    }
                }
                _ => {}
            });
            if bar.back {
                self.view = self.pulls.back.take().unwrap_or(View::Pulls);
            }
        });
        crate::sortbar::info_panel(ui, "mseries_info", 300.0).frame(crate::sortbar::toolbar_frame(ui).inner_margin(12)).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let released: Vec<&MIssue> = issues.iter().filter(|i| !i.store_date.is_empty() && i.store_date <= today).collect();
                let owned = released.iter().filter(|i| self.owned.get(i).is_some()).count();
                let rect = crate::sortbar::info_head(ui, vec2(220.0, 330.0), |ui| {
                    if let Some(s) = &info {
                        let years = match (s.year_began, s.year_end) {
                            (0, _) => String::new(),
                            (b, 0) => format!("{b}–present"),
                            (b, e) => format!("{b}–{e}"),
                        };
                        ui.label([s.publisher.as_str(), years.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "));
                        if !s.genres.is_empty() {
                            ui.weak(&s.genres);
                        }
                    }
                    ui.strong(format!("{owned} of {} released issues owned", released.len()));
                });
                if let Some(first) = issues.first() {
                    self.paint_cover(ui, &first.image, rect);
                }
                let missing: Vec<MIssue> = released
                    .iter()
                    .filter(|i| self.owned.get(i).is_none() && !self.pulls.finding.contains(&i.id))
                    .map(|i| (*i).clone())
                    .collect();
                if !missing.is_empty()
                    && ui
                        .button(format!("Download all missing ({})", missing.len()))
                        .on_hover_text(if anilist::is_manga(id) {
                            "Queues every volume whose chapters are on weebcentral (one at a time)"
                        } else {
                            "Searches GetComics for each one and queues what it finds (one at a time)"
                        })
                        .clicked()
                {
                    acts.push(Act::DownloadMany(missing));
                }
                ui.horizontal(|ui| {
                    let on = pulled.is_some();
                    if pull_button(ui, on).clicked() {
                        acts.push(Act::Pull(id, !on));
                    }
                    if !anilist::is_manga(id) {
                        let shelved = self.shelved.iter().any(|s| s.3 == id);
                        if shelved {
                            if ui.button("Remove from library").on_hover_text("Nothing is downloaded yet, so this only takes the series off your shelf").clicked() {
                                acts.push(Act::Shelve(id, false));
                            }
                        } else if !self.db.in_library(id)
                            && ui.button("Add to library").on_hover_text("Shows the series in your library without downloading anything").clicked()
                        {
                            acts.push(Act::Shelve(id, true));
                        }
                    }
                    if let Some((_, auto)) = pulled {
                        let mut a = auto;
                        if ui.checkbox(&mut a, "Auto-download").changed() {
                            acts.push(Act::Auto(id, a));
                        }
                    }
                });
                if let Some(loose) = self.pulls.manga_loose.get(&id).filter(|l| !l.is_empty()).cloned() {
                    let (first, last) = (&loose[0].0, &loose[loose.len() - 1].0);
                    ui.label(format!("{} chapter(s) not in a volume yet (ch. {first}–{last})", loose.len()));
                    if ui.button("Download new chapters").on_hover_text("One CBZ per chapter, from weebcentral").clicked() {
                        acts.push(Act::Chapters(id, loose));
                    }
                }
                if let Some(r) = stars(ui, self.db.mark("series", id).rating) {
                    acts.push(Act::Rate("series", id, r));
                }
                self.note_editor(ui, "series", id);
                if let Some(s) = &info
                    && !s.description.is_empty()
                {
                    ui.separator();
                    ui.label(&s.description);
                }
                if let Some(e) = self.pulls.series_err.get(&id) {
                    ui.colored_label(Color32::from_rgb(230, 120, 100), e);
                }
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if !anilist::is_manga(id) && self.metron_banner(ui) {
                return;
            }
            if issues.is_empty() {
                ui.label(if self.pulls.loading_series.contains(&id) { "Loading issues…" } else { "No issues cached." });
                return;
            }
            ui.horizontal_wrapped(|ui| {
                for (f, label) in [
                    (StatusFilter::All, "All"),
                    (StatusFilter::Missing, "Missing"),
                    (StatusFilter::Owned, "Owned"),
                    (StatusFilter::Read, "Read"),
                    (StatusFilter::Wanted, "Wanted"),
                    (StatusFilter::Upcoming, "Upcoming"),
                ] {
                    ui.selectable_value(&mut self.pulls.issue_status, f, label);
                }
                ui.separator();
                ui.checkbox(&mut self.pulls.issues_newest_first, "Newest first");
            });
            // Selected issue: an inline card above the list (no side split).
            if let Some(sel) = self.pulls.selected_issue.and_then(|s| issues.iter().find(|i| i.id == s).cloned()) {
                crate::sortbar::card(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(120.0, 180.0), Sense::hover());
                        self.paint_cover(ui, &sel.image, rect);
                        ui.add_space(8.0);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new(sel.label()).strong().size(16.0));
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.button("Close").clicked() {
                                        acts.push(Act::SelectIssue(None));
                                    }
                                });
                            });
                            ui.weak(format!("Released {}", if sel.store_date.is_empty() { "TBA" } else { &sel.store_date }));
                            ui.horizontal_wrapped(|ui| {
                                let owned = self.owned.get(&sel);
                                match owned {
                                    Some((comic, _)) => {
                                        if comic != NO_FILE && ui.button("Read").clicked() {
                                            acts.push(Act::Read(comic));
                                        }
                                    }
                                    None if self.dl_shown(ui, sel.id, 220.0, &mut acts) => {}
                                    None if !sel.store_date.is_empty()
                                        && sel.store_date <= today
                                        && ui.add_enabled(!self.pulls.finding.contains(&sel.id), egui::Button::new("Download")).clicked() =>
                                    {
                                        acts.push(Act::Download(sel.clone()));
                                    }
                                    None => {}
                                }
                                if owned.is_none()
                                    && cfg!(not(any(target_os = "android", target_os = "ios")))
                                    && ui.button("Import file…").on_hover_text("Have this issue as a file already? Pick it to link it here").clicked()
                                {
                                    acts.push(Act::ImportFile(sel.clone()));
                                }
                                let w = wanted.contains(&sel.id);
                                if owned.is_none() && ui.selectable_label(w, "Want").clicked() {
                                    acts.push(Act::Want(sel.id, !w));
                                }
                                if let Some(pick) = add_to_list_menu(ui, &lists) {
                                    acts.push(Act::AddToList(pick, sel.id));
                                }
                            });
                            if let Some(r) = stars(ui, self.db.mark("issue", sel.id).rating) {
                                acts.push(Act::Rate("issue", sel.id, r));
                            }
                            // Owned / read by hand. A library comic is owned already; its read state is the comic's.
                            ui.horizontal(|ui| {
                                let m = self.db.mark("issue", sel.id);
                                match self.owned.get(&sel) {
                                    Some((comic, read)) if comic != NO_FILE => {
                                        ui.weak("In your library");
                                        if ui.selectable_label(read, "Read").clicked() {
                                            acts.push(Act::ComicRead(comic, !read));
                                        }
                                    }
                                    _ => {
                                        if ui.selectable_label(m.owned, "Owned").on_hover_text("You have it outside this library (paper, another app)").clicked() {
                                            acts.push(Act::MarkIssue(sel.id, Some(!m.owned), None));
                                        }
                                        if ui.selectable_label(m.read, "Read").clicked() {
                                            acts.push(Act::MarkIssue(sel.id, None, Some(!m.read)));
                                        }
                                    }
                                }
                            });
                            egui::ScrollArea::vertical().id_salt("sel_issue").max_height(220.0).show(ui, |ui| {
                                self.credits_ui(ui, sel.id, true);
                                ui.add_space(4.0);
                                self.note_editor(ui, "issue", sel.id);
                            });
                        });
                    });
                });
                ui.add_space(8.0);
            }
            let status = self.pulls.issue_status;
            let mut view: Vec<&MIssue> = issues
                .iter()
                .filter(|is| {
                    let owned = self.owned.get(is);
                    let upcoming = is.store_date.is_empty() || is.store_date > today;
                    match status {
                        StatusFilter::All => true,
                        StatusFilter::Missing => owned.is_none() && !upcoming,
                        StatusFilter::Owned => owned.is_some(),
                        StatusFilter::Read => matches!(owned, Some((_, true))),
                        StatusFilter::Wanted => wanted.contains(&is.id),
                        StatusFilter::Upcoming => upcoming,
                    }
                })
                .collect();
            if self.pulls.issues_newest_first {
                view.reverse();
            }
            if view.is_empty() {
                ui.label("No issues match.");
                return;
            }
            let row_h = 66.0f32.max(ui.spacing().interact_size.y + 4.0);
            // Rows can't wrap (fixed-height virtual list): narrower panes drop the stars (rating is in the issue
            // card) and fold Want / Add to list into a "…" menu; phones also drop the date.
            let narrow = ui.available_width() < 900.0;
            let tiny = ui.available_width() < 500.0;
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, row_h, view.len(), |ui, range| {
                for &is in &view[range] {
                    ui.horizontal(|ui| {
                        ui.set_min_height(row_h);
                        let (rect, thumb) = ui.allocate_exact_size(vec2(40.0, 60.0), Sense::click());
                        self.paint_cover(ui, &is.image, rect);
                        if thumb.on_hover_text("Details").clicked() {
                            acts.push(Act::SelectIssue(Some(is.id)));
                        }
                        let owned = self.owned.get(is);
                        let is_wanted = wanted.contains(&is.id);
                        let (chip, color) = match owned {
                            Some((_, true)) => ("Read", Color32::from_rgb(90, 180, 110)),
                            Some((_, false)) => ("Owned", Color32::from_rgb(110, 160, 230)),
                            None if is.store_date.is_empty() || is.store_date > today => ("Upcoming", Color32::GRAY),
                            None if is_wanted => ("Wanted", Color32::from_rgb(230, 160, 70)),
                            None => ("Missing", Color32::from_rgb(230, 120, 100)),
                        };
                        // Left-aligned fixed-width cells (add_sized centers text, so "Read" and "Missing" started at
                        // different places).
                        cell(ui, 70.0, row_h, |ui| ui.label(egui::RichText::new(chip).color(color)));
                        let selected = self.pulls.selected_issue == Some(is.id);
                        if ui.add_sized([90.0, 24.0], egui::Button::selectable(selected, is.short())).on_hover_text("Details and credits").clicked() {
                            acts.push(Act::SelectIssue(if selected { None } else { Some(is.id) }));
                        }
                        if !tiny {
                            // Fixed width: an issue without a date would shift the rest of its row.
                            cell(ui, 84.0, row_h, |ui| ui.weak(&is.store_date));
                        }
                        if !narrow && let Some(r) = stars(ui, self.db.mark("issue", is.id).rating) {
                            acts.push(Act::Rate("issue", is.id, r));
                        }
                        let released = !is.store_date.is_empty() && is.store_date <= today;
                        let dl_w = if tiny { 120.0 } else { 170.0 };
                        ui.allocate_ui_with_layout(vec2(dl_w, row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_min_width(dl_w);
                            match owned {
                                Some((comic, _)) => {
                                    if comic != NO_FILE && ui.button("Read").clicked() {
                                        acts.push(Act::Read(comic));
                                    }
                                }
                                None if self.dl_shown(ui, is.id, dl_w, &mut acts) => {}
                                None if released => {
                                    let busy = self.pulls.finding.contains(&is.id);
                                    if ui.add_enabled(!busy, egui::Button::new(if busy { "Searching…" } else { "Download" })).clicked() {
                                        acts.push(Act::Download(is.clone()));
                                    }
                                }
                                None => {}
                            }
                        });
                        let mut more = |ui: &mut egui::Ui| {
                            if owned.is_none() && ui.selectable_label(is_wanted, "Want").clicked() {
                                acts.push(Act::Want(is.id, !is_wanted));
                            }
                            if let Some(pick) = add_to_list_menu(ui, &lists) {
                                acts.push(Act::AddToList(pick, is.id));
                            }
                        };
                        if narrow {
                            ui.menu_button("…", more);
                        } else {
                            more(ui);
                        }
                    });
                }
            });
        });
        self.apply(&ctx, acts);
    }

    // ---- Manga downloads -------------------------------------------------------------------

    /// Cache a fetched manga: series, volumes (newly downloadable ones dated today) and their chapters.
    fn cache_manga(&mut self, m: anilist::Manga) {
        let id = m.series.id;
        let seen_before = self.db.series_info(id).is_some_and(|(_, t)| t > 0);
        let today = Date::today().to_string();
        let start = if m.series.year_began > 0 { format!("{}-01-01", m.series.year_began) } else { "1900-01-01".into() };
        let mut volumes = m.volumes;
        for v in &mut volumes {
            let was_available = !self.db.manga_chapters(v.issue.id).is_empty();
            let cached = self.db.issue(v.issue.id).map(|i| i.store_date).filter(|d| !d.is_empty());
            // A volume that just became downloadable counts as this week's release; otherwise keep its date.
            v.issue.store_date = if seen_before && !v.chapters.is_empty() && !was_available { today.clone() } else { cached.unwrap_or_else(|| start.clone()) };
        }
        let issues: Vec<MIssue> = volumes.iter().map(|v| v.issue.clone()).collect();
        self.db.cache_series(&m.series, &issues);
        self.db.set_manga_chapters(&volumes);
        self.pulls.manga_loose.insert(id, m.loose);
    }

    /// Library series info for a manga download (grouped under the AniList title).
    fn manga_series_info(&self, series_id: i64, cover: &str) -> SeriesInfo {
        let s = self.db.series_info(series_id).map(|s| s.0).unwrap_or_default();
        SeriesInfo {
            source: "weebcentral".into(),
            title: s.name,
            cover: cover.into(),
            description: s.description,
            genres: s.genres.split(", ").filter(|g| !g.is_empty()).map(String::from).collect(),
            writers: vec![s.publisher],
            year: if s.year_began > 0 { s.year_began.to_string() } else { String::new() },
            ..Default::default()
        }
    }

    /// Queue a manga volume: its weebcentral chapters, saved as one CBZ.
    fn download_volume(&mut self, is: &MIssue, auto: bool) {
        let chapters = self.db.manga_chapters(is.id);
        if chapters.is_empty() {
            if !auto {
                self.status = format!("{} isn't on weebcentral yet.", is.label());
            }
            return;
        }
        let info = self.manga_series_info(is.series_id, &is.image);
        let issue = Issue { id: is.id.to_string(), title: is.label(), number: is.number.clone(), url: format!("weebcentral:{}", chapters.join(",")), ..Default::default() };
        self.queue_download_linked(&info, &issue, Some((is.series_id, is.id)));
        self.status = format!("{} {}", if auto { "Auto-downloading" } else { "Downloading" }, is.label());
    }

    /// Chapters past the last known volume: one CBZ each, not linked to a volume.
    fn download_chapters(&mut self, series_id: i64, chapters: Vec<(String, String)>) {
        let image = self.db.series_issues(series_id).first().map(|i| i.image.clone()).unwrap_or_default();
        let info = self.manga_series_info(series_id, &image);
        for (n, chapter_id) in chapters {
            let issue = Issue { id: format!("ch-{chapter_id}"), title: format!("{} Ch. {n}", info.title), url: format!("weebcentral:{chapter_id}"), ..Default::default() };
            self.queue_download_linked(&info, &issue, None);
        }
        self.status = "Downloading chapters from weebcentral…".into();
    }

    /// "Link to Metron" dialog for a library series, opened from the library details panel.
    /// Inline card for linking a library series to Metron/AniList (shown where the link was started).
    pub fn link_card(&mut self, ui: &mut egui::Ui) {
        let Some((local, name)) = self.pulls.linking.clone() else { return };
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        let mut open = true;
        let mut acts = Vec::new();
        crate::sortbar::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("Link “{name}” to Metron")).strong().size(egui::TextStyle::Body.resolve(ui.style()).size + 2.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        open = false;
                    }
                });
            });
            ui.add_space(4.0);
            self.metron_banner(ui);
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.pulls.manga, false, "Comics");
                ui.selectable_value(&mut self.pulls.manga, true, "Manga");
                let edit = ui.add(egui::TextEdit::singleline(&mut self.pulls.search).desired_width(220.0));
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button("Search").clicked() || enter {
                    self.search_metron(ctx, self.pulls.search.clone());
                }
                if self.pulls.search_loading {
                    ui.spinner();
                }
            });
            ui.weak("Pick the matching series (check the start year).");
            self.search_results_ui(ui, Some(local), &mut acts);
        });
        if !open {
            self.pulls.linking = None;
        }
        self.apply(ctx, acts);
    }

    /// Tracker series a Browse series (by URL) was pulled as, and whether it is pulled now.
    pub fn source_pull_state(&self, url: &str) -> (bool, bool) {
        let on = self.source_series(url).is_some_and(|id| self.db.pulls().iter().any(|p| p.0 == id));
        (on, self.pulls.resolving.contains(url))
    }

    /// The tracker series of a Browse card: Metron cards carry it, others were matched before (or not yet).
    fn source_series(&self, url: &str) -> Option<i64> {
        crate::sources::metron_src::series_id(url).or_else(|| self.db.source_link(url))
    }

    /// Pull/unpull a Browse series. The first pull looks it up on Metron (comics) or AniList (manga) in the
    /// background; the match is remembered by URL.
    pub fn toggle_source_pull(&mut self, ctx: &egui::Context, url: &str, title: &str, manga: bool) {
        if let Some(id) = self.source_series(url) {
            let on = self.db.pulls().iter().any(|p| p.0 == id);
            self.db.set_pull(id, !on);
            if !on {
                self.ensure_series(ctx, id, false);
            }
            return;
        }
        self.find_source_series(ctx, url, title, manga, Then::Pull);
    }

    /// "Add series to library" on a Browse card: match it on Metron/AniList, then shelve it.
    pub fn shelve_source_series(&mut self, ctx: &egui::Context, url: &str, title: &str, manga: bool) {
        match self.source_series(url).and_then(|id| self.db.series_info(id)) {
            Some((s, _)) => self.use_source_series(ctx, url, Then::Shelve, &s),
            None => self.find_source_series(ctx, url, title, manga, Then::Shelve),
        }
    }

    /// Pick the tracker series of a Browse series again (its remembered match was wrong).
    pub fn relink_source_series(&mut self, ctx: &egui::Context, url: &str, title: &str, manga: bool) {
        self.find_source_series(ctx, url, title, manga, Then::Relink);
    }

    /// Remember the match, then pull or open it.
    fn use_source_series(&mut self, ctx: &egui::Context, url: &str, then: Then, s: &MSeries) {
        let old = self.db.source_link(url);
        self.db.set_source_link(url, s.id);
        match then {
            Then::Open => self.open_metron_series(ctx, s.id),
            Then::Pull => {
                self.db.set_pull(s.id, true);
                self.ensure_series(ctx, s.id, false);
                self.status = format!("Pulled {}", s.label());
            }
            Then::Shelve => {
                let cover = match &self.browse.listing {
                    Some(Ok(l)) => l.items.iter().find(|i| i.url == url).map(|i| i.cover.clone()),
                    _ => None,
                };
                self.shelve_as(s, cover.unwrap_or_default());
                self.ensure_series(ctx, s.id, false);
            }
            Then::Relink => {
                // A pull of the wrong series moves to the right one.
                if let Some(old) = old.filter(|&o| o != s.id && self.db.pulls().iter().any(|p| p.0 == o)) {
                    self.db.set_pull(old, false);
                    self.db.set_pull(s.id, true);
                    self.ensure_series(ctx, s.id, false);
                }
                self.status = format!("Linked to {}", s.label());
            }
        }
    }

    /// "Which series is this?": the candidates of an uncertain match, one row each.
    pub fn choose_series_prompt(&mut self, ctx: &egui::Context) {
        let Some(c) = self.pulls.choosing.clone() else { return };
        let width = (ctx.content_rect().width() - 48.0).min(520.0);
        let height = (ctx.content_rect().height() - 160.0).clamp(160.0, 520.0);
        let mut picked = None;
        let modal = egui::Modal::new(egui::Id::NULL.with("choose_series")).show(ctx, |ui| {
            ui.set_width(width);
            ui.heading("Which series is this?");
            ui.label(egui::RichText::new(&c.title).weak());
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
                for (i, (s, cover)) in c.candidates.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let (rect, thumb) = ui.allocate_exact_size(vec2(40.0, 60.0), Sense::click());
                        self.paint_cover(ui, cover, rect);
                        ui.vertical(|ui| {
                            ui.strong(&s.name);
                            let years = if s.year_began > 0 { s.year_began.to_string() } else { String::new() };
                            let issues = if s.issue_count > 0 { format!("{} issues", s.issue_count) } else { String::new() };
                            let line: Vec<&str> = [s.publisher.as_str(), years.as_str(), issues.as_str()].into_iter().filter(|x| !x.is_empty()).collect();
                            ui.weak(line.join(" · "));
                            ui.horizontal(|ui| {
                                if ui.button("This one").clicked() || thumb.clicked() {
                                    picked = Some(s.clone());
                                }
                                if i == 0 && c.candidates.len() > 1 {
                                    ui.weak("Best guess");
                                }
                            });
                        });
                    });
                    ui.separator();
                }
            });
            ui.button("None of these").clicked()
        });
        if let Some(s) = picked {
            self.pulls.choosing = None;
            self.use_source_series(ctx, &c.url, c.then, &s);
        } else if modal.inner || modal.should_close() {
            self.pulls.choosing = None;
            self.status = "Not linked. Pulls > Find searches Metron by any name.".into();
        }
    }

    /// Open the Metron/AniList page of a Browse series without pulling it.
    pub fn open_source_series(&mut self, ctx: &egui::Context, url: &str, title: &str, manga: bool) {
        match self.source_series(url) {
            Some(id) => self.open_metron_series(ctx, id),
            None => self.find_source_series(ctx, url, title, manga, Then::Open),
        }
    }

    /// Look a Browse series up on Metron (comics) or AniList (manga) in the background; the match is remembered
    /// by URL, then pulled or opened.
    fn find_source_series(&mut self, ctx: &egui::Context, url: &str, title: &str, manga: bool, then: Then) {
        if !manga && self.metron_token.trim().is_empty() {
            self.status = "Add your Metron API token in Settings to see or pull comic series.".into();
            return;
        }
        if !self.pulls.resolving.insert(url.to_string()) {
            return;
        }
        let (url, title, name, year, token) =
            (url.to_string(), title.to_string(), crate::sources::series_name(title), crate::sources::title_year(title), self.token());
        self.spawn(ctx, move || {
            let res = match_series(&token, &name, year, manga);
            Msg::PullFound(url, title, then, res)
        });
    }

    /// Start linking a library series: prefill and run the search.
    pub fn start_link(&mut self, ctx: &egui::Context, local_series_id: i64, name: &str) {
        self.pulls.linking = Some((local_series_id, name.to_string()));
        self.pulls.search = name.to_string();
        self.pulls.search_results = None;
        if self.pulls.manga || !self.metron_token.trim().is_empty() {
            self.search_metron(ctx, name.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_by_link_or_series_number() {
        let comics = vec![
            Comic { id: 1, number: "001".into(), series_metron_id: Some(7), ..Default::default() },
            Comic { id: 2, read: true, metron_issue_id: Some(99), ..Default::default() },
        ];
        let o = Owned::build(&comics, &[(77, true)]);
        let issue = |id, series_id, number: &str| MIssue { id, series_id, number: number.into(), ..Default::default() };
        assert_eq!(o.get(&issue(5, 7, "1")), Some((1, false)), "same number in linked series");
        assert_eq!(o.get(&issue(99, 3, "4")), Some((2, true)), "direct link");
        assert_eq!(o.get(&issue(6, 7, "2")), None);
        assert_eq!(o.get(&issue(5, 8, "1")), None, "other series");
        assert_eq!(o.get(&issue(77, 9, "3")), Some((NO_FILE, true)), "marked read by hand, no file");
    }

    #[test]
    fn series_filter_and_sort() {
        let s = |id, name: &str, year, issues, publisher: &str| {
            (MSeries { id, name: name.into(), year_began: year, issue_count: issues, publisher: publisher.into(), ..Default::default() }, String::new())
        };
        let all = vec![s(1, "Batman", 2016, 160, "DC Comics"), s(2, "Batman", 1940, 700, "DC Comics"), s(3, "Batman Beyond", 1999, 6, "DC Comics"), s(4, "Bat Boy", 2020, 3, "Image")];
        let ids = |f: &SeriesFilter| filter_series(&all, f).iter().map(|x| x.0.id).collect::<Vec<_>>();
        assert_eq!(ids(&SeriesFilter::default()), [1, 2, 3, 4], "relevance keeps API order");
        assert_eq!(ids(&SeriesFilter { sort: SeriesSort::Year, ..Default::default() }), [2, 3, 1, 4]);
        assert_eq!(ids(&SeriesFilter { sort: SeriesSort::Issues, desc: true, ..Default::default() }), [2, 1, 3, 4]);
        assert_eq!(ids(&SeriesFilter { publisher: "Image".into(), ..Default::default() }), [4]);
        assert_eq!(ids(&SeriesFilter { year_min: 2000, year_max: 2019, ..Default::default() }), [1]);
        assert_eq!(ids(&SeriesFilter { min_issues: 100, text: "bat".into(), ..Default::default() }), [1, 2]);
    }

    #[test]
    fn browse_series_pick_the_right_run() {
        let s = |id, name: &str, year| (MSeries { id, name: name.into(), year_began: year, ..Default::default() }, String::new());
        let all = vec![s(1, "Batman", 1940), s(2, "Batman", 2016), s(3, "Batman", 2025), s(4, "Batman Beyond", 2016)];
        assert_eq!(pick_series(&all, "Batman", Some(2024), false).map(|s| s.id), Some(2), "run that started before the post's year");
        assert_eq!(pick_series(&all, "Batman", None, false).map(|s| s.id), Some(3), "newest run without a year");
        assert_eq!(pick_series(&all, "Robin", None, false), None, "comics need a name match");
        let name = "Tales of the Teenage Mutant Ninja Turtles - Coastal Chaos";
        assert_eq!(subtitle(name), Some("Coastal Chaos"));
        assert_eq!(subtitle("Batman"), None);
        let found = vec![s(5, "TMNT: Coastal Chaos", 2026), s(6, "Coastal Chaos Annual Special", 2026), s(7, "Chaos", 2026)];
        assert_eq!(pick_by_subtitle(&found, name, "Coastal Chaos", Some(2026)).map(|s| s.id), Some(5));
        // What Metron returns for "Saturday Morning Adventures": the newest run before 2026 is the wrong one.
        let sma = vec![
            s(15036, "Dungeons & Dragons: Saturday Morning Adventures", 2023),
            s(6884, "Dungeons & Dragons: Saturday Morning Adventures II", 2024),
            s(11745, "Teenage Mutant Ninja Turtles: Saturday Morning Adventures", 2022),
            s(5811, "Teenage Mutant Ninja Turtles: Saturday Morning Adventures", 2023),
            s(7817, "Teenage Mutant Ninja Turtles / Usagi Yojimbo: Saturday Morning Adventures", 2024),
        ];
        let name = "Teenage Mutant Ninja Turtles \u{2013} Saturday Morning Adventures";
        assert_eq!(pick_by_subtitle(&sma, name, subtitle(name).unwrap(), Some(2026)).map(|s| s.id), Some(5811));
        assert_eq!(pick_series(&[s(-9, "Sousou no Frieren", 2020)], "Frieren - Beyond Journey's End", None, true).map(|s| s.id), Some(-9), "manga fall back to the best match");
    }

    #[test]
    fn week_labels() {
        assert_eq!(week_label(Date { y: 2026, m: 11, d: 29 }), "Nov 29 – Dec 5, 2026");
    }
}
