//! Browse (online listings/search) and Series (issue list + downloads) views.

use crate::sources::{self, ListPage, ListSort, SeriesInfo};
use crate::{app_dir, App, DlState, Msg, View};
use egui::{Color32, Rect, Sense, vec2};
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{channel, Sender};

#[derive(Default)]
pub struct BrowseState {
    pub(crate) source: usize,
    query: String,
    /// `None` = latest updates, `Some(q)` = search results.
    active_query: Option<String>,
    page: u32,
    sort: ListSort,
    /// Comic sites list one issue per post: show a card per series instead (setting "browse_by_series").
    pub(crate) by_series: bool,
    /// The current search is one series' issues (opened from a series card or an issue page): list them, ungrouped.
    series_search: bool,
    /// Items per request, sized to the first window (kept after, so page offsets stay consistent).
    per_page: u32,
    pub(crate) listing: Option<Result<ListPage, String>>,
    loading: bool,
    /// The request in flight adds the next page to `listing` (infinite scroll).
    appending: bool,
    req: u64,
    started: bool,
    pub series: Option<SeriesInfo>,
    series_loading: bool,
    series_err: Option<String>,
    series_req: u64,
}

impl BrowseState {
    pub fn on_listing(&mut self, req: u64, res: Result<ListPage, String>) {
        if req != self.req {
            return;
        }
        self.loading = false;
        match (self.appending, res, &mut self.listing) {
            (true, Ok(more), Some(Ok(cur))) => {
                for item in more.items {
                    if !cur.items.iter().any(|i| i.url == item.url) {
                        cur.items.push(item);
                    }
                }
                cur.total_pages = more.total_pages;
            }
            // A failed "load more" keeps what is shown; stop asking for further pages.
            (true, Err(_), Some(Ok(cur))) => cur.total_pages = self.page,
            (_, res, _) => self.listing = Some(res),
        }
    }

    /// Infinite scroll: more pages than are loaded (for open-ended sites, the last page came back full).
    fn has_more(&self) -> bool {
        matches!(&self.listing, Some(Ok(l)) if l.total_pages > self.page)
    }

    fn load_more(&mut self, tx: &Sender<Msg>, ctx: &egui::Context) {
        self.page += 1;
        self.fetch(tx, ctx, true);
    }

    pub fn on_series(&mut self, req: u64, res: Result<SeriesInfo, String>) {
        if req == self.series_req {
            self.series_loading = false;
            match res {
                Ok(s) => self.series = Some(s),
                Err(e) => self.series_err = Some(e),
            }
        }
    }

    fn source(&self) -> &'static dyn sources::Source {
        let all = sources::all();
        all[self.source.min(all.len() - 1)]
    }

    fn load(&mut self, tx: &Sender<Msg>, ctx: &egui::Context) {
        // Every load starts over from the top; scrolling appends the following pages.
        self.page = 1;
        self.fetch(tx, ctx, false);
    }

    fn fetch(&mut self, tx: &Sender<Msg>, ctx: &egui::Context, append: bool) {
        self.appending = append;
        self.req += 1;
        self.loading = true;
        self.started = true;
        let (req, src, q, page, per, sort, tx, ctx) =
            (self.req, self.source(), self.active_query.clone(), self.page.max(1), self.per_page.max(1), self.sort, tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let res = match &q {
                Some(q) => src.search(q, page, per, sort),
                None => src.latest(page, per, sort),
            };
            let _ = tx.send(Msg::Listing(req, res.map_err(net_hint)));
            ctx.request_repaint();
        });
    }

    fn open_series(&mut self, url: String, tx: &Sender<Msg>, ctx: &egui::Context) {
        self.series_req += 1;
        self.series_loading = true;
        self.series_err = None;
        self.series = None;
        let (req, src, tx, ctx) = (self.series_req, self.source(), tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Series(req, src.series(&url).map_err(net_hint)));
            ctx.request_repaint();
        });
    }
}

fn net_hint(e: String) -> String {
    if e.contains("error sending request") || e.contains("dns") || e.contains("connect") {
        format!("Can't reach the site (offline or blocked on this network). Your library still works offline.\n\n{e}")
    } else {
        e
    }
}

fn cache_path(url: &str) -> std::path::PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    app_dir().join("webcache").join(format!("{:016x}", h.finish()))
}

/// Fetches cover thumbnails for the browser, newest request first, cached on disk.
pub fn spawn_thumb_loader(tx: Sender<Msg>, ctx: egui::Context) -> Sender<String> {
    let (req_tx, req_rx) = channel::<String>();
    std::thread::spawn(move || {
        while let Ok(first) = req_rx.recv() {
            let mut queue = vec![first];
            while let Some(url) = {
                queue.extend(req_rx.try_iter());
                queue.pop()
            } {
                let cached = cache_path(&url);
                let bytes = std::fs::read(&cached).ok().or_else(|| {
                    let b = sources::get_bytes(&url, &url).ok()?;
                    let _ = std::fs::write(&cached, &b);
                    Some(b)
                });
                let img = bytes.and_then(|b| image::load_from_memory(&b).ok()).map(|img| {
                    let rgba = img.thumbnail(300, 450).to_rgba8();
                    egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw())
                });
                let _ = tx.send(Msg::Thumb(url, img));
                ctx.request_repaint();
            }
        }
    });
    req_tx
}

const CARD: egui::Vec2 = vec2(150.0, 285.0);

/// Cards that fill the browse area (full rows only, at least one row), below the tool bar.
fn per_page_for(area: egui::Vec2) -> u32 {
    let cols = ((area.x + 8.0) / (CARD.x + 8.0)).floor().max(1.0);
    let rows = ((area.y - 40.0) / (CARD.y + 8.0)).ceil().max(1.0);
    (cols * rows) as u32
}
const COVER_H: f32 = 220.0;

impl App {
    pub(crate) fn thumb(&mut self, url: &str) -> Option<egui::TextureHandle> {
        if url.is_empty() {
            return None;
        }
        match self.thumbs.get(url) {
            Some(t) => t.clone(),
            None => {
                self.thumbs.insert(url.to_string(), None);
                let _ = self.thumb_tx.send(url.to_string());
                None
            }
        }
    }

    pub(crate) fn paint_cover(&mut self, ui: &egui::Ui, url: &str, rect: Rect) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 4.0, Color32::from_gray(40));
        if let Some(tex) = self.thumb(url) {
            let s = tex.size_vec2();
            let scale = (rect.width() / s.x).min(rect.height() / s.y);
            painter.image(tex.id(), Rect::from_center_size(rect.center(), s * scale), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
    }

    /// The source picker: the title of the phone app bar, the start of the strip on wide windows.
    fn source_picker(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let before = self.browse.source;
        egui::ComboBox::from_id_salt("source").selected_text(self.browse.source().name()).show_ui(ui, |ui| {
            for (i, s) in sources::all().iter().enumerate() {
                ui.selectable_value(&mut self.browse.source, i, s.name());
            }
        });
        if before != self.browse.source {
            self.db.set_setting("browse_source", self.browse.source().id());
            self.browse.active_query = None;
            self.browse.page = 1;
            self.browse.load(&self.tx, ctx);
        }
    }

    pub fn browse_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let fits = per_page_for(ui.available_size());
        if !self.browse.started {
            self.browse.page = 1;
            // At least a couple of screens per request on small windows.
            self.browse.per_page = fits.max(24);
            self.browse.load(&self.tx, &ctx);
        }
        let manga = self.browse.source().id() == "weebcentral";
        // Sources whose cards are whole series rather than one post per issue.
        let series_source = manga || self.browse.source().id() == "metron";
        egui::Panel::top("browse_tools").frame(crate::sortbar::toolbar_frame(ui)).show(ui, |ui| {
            let mut go_home = false;
            let spec = crate::sortbar::BarSpec { search: true, sheet: true, ..Default::default() };
            let bar = crate::sortbar::app_bar(ui, "browse_tools", spec, |ui, part| {
                let searching = self.browse.active_query.is_some();
                match part {
                    crate::sortbar::Part::Title => self.source_picker(ui, &ctx),
                    crate::sortbar::Part::Search => {
                        if !crate::sortbar::in_narrow_bar(ui) {
                            self.source_picker(ui, &ctx);
                        }
                        let edit = crate::sortbar::search_field(ui, &mut self.browse.query, "Search comics…", 240.0, 40.0);
                        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        go_home |= edit.has_focus() && searching && ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if ui.button(if crate::sortbar::in_narrow_bar(ui) { "🔍" } else { "Search" }).clicked() || enter {
                            if self.browse.query.trim().is_empty() {
                                go_home |= searching; // searching for nothing = back to the latest comics
                            } else {
                                self.browse.active_query = Some(self.browse.query.trim().to_string());
                                self.browse.series_search = false;
                                self.browse.page = 1;
                                self.browse.load(&self.tx, &ctx);
                            }
                        }
                    }
                    crate::sortbar::Part::Actions if self.browse.loading => {
                        ui.spinner();
                    }
                    crate::sortbar::Part::More => {
                        crate::sortbar::group(ui, "Browse", |ui| {
                            if searching && ui.button("Clear search").clicked() {
                                go_home = true;
                            }
                            if ui
                                .selectable_label(!searching, "Home")
                                .on_hover_text("Latest comics, no search")
                                .clicked()
                            {
                                go_home = true;
                            }
                            if !series_source {
                                ui.horizontal(|ui| {
                                    let before = self.browse.by_series;
                                    ui.selectable_value(&mut self.browse.by_series, false, "Issues");
                                    ui.selectable_value(&mut self.browse.by_series, true, "Series").on_hover_text("One card per series");
                                    if before != self.browse.by_series {
                                        self.db.set_setting("browse_by_series", if self.browse.by_series { "true" } else { "false" });
                                    }
                                });
                            }
                            if ui.button("Refresh").clicked() {
                                self.browse.load(&self.tx, &ctx);
                            }
                            if ui.button("Open site in browser").clicked() {
                                ctx.open_url(egui::OpenUrl::new_tab(self.browse.source().home()));
                            }
                        });
                        crate::sortbar::group(ui, "Sort and filter", |ui| {
                            let mut options = vec![
                                (ListSort::Newest, "Newest"),
                                (ListSort::Oldest, "Oldest"),
                                (ListSort::TitleAz, "Title A–Z"),
                                (ListSort::TitleZa, "Title Z–A"),
                            ];
                            if self.browse.active_query.is_some() {
                                options.insert(0, (ListSort::Relevance, "Best match"));
                            }
                            let before = self.browse.sort;
                            let label = options
                                .iter()
                                .find(|o| o.0 == self.browse.sort)
                                .map(|o| o.1)
                                .unwrap_or("Newest");
                            egui::ComboBox::from_id_salt("browse_sort")
                                .selected_text(format!("Sort: {label}"))
                                .show_ui(ui, |ui| {
                                    for (v, l) in &options {
                                        ui.selectable_value(&mut self.browse.sort, *v, *l);
                                    }
                                });
                            if before != self.browse.sort {
                                self.browse.page = 1;
                                self.browse.load(&self.tx, &ctx);
                            }
                        });
                        crate::sortbar::group(ui, "Results", |ui| self.browse_pager(ui, &ctx));
                    }
                    _ => {}
                }
            });
            go_home |= bar.search_closed && self.browse.active_query.is_some();
            if go_home {
                self.browse.query.clear();
                self.browse.active_query = None;
                self.browse.series_search = false;
                self.browse.page = 1;
                self.browse.load(&self.tx, &ctx);
            }
        });

        let mut open = None;
        let mut open_group = None;
        let mut pull: Option<(String, String)> = None;
        let mut see_series: Option<(String, String)> = None;
        let mut relink: Option<(String, String)> = None;
        let mut download: Option<String> = None;
        let mut shelve: Option<(String, String)> = None;
        let (have_issues, have_series) = self.on_device();
        let mut want_more = false;
        let grouped = self.browse.by_series && !self.browse.series_search && !series_source;
        egui::CentralPanel::default().show(ui, |ui| {
            let items = match &self.browse.listing {
                Some(Ok(l)) if grouped => series_cards(&l.items),
                Some(Ok(l)) => l.items.iter().map(|i| (i.clone(), None, i.title.clone())).collect::<Vec<_>>(),
                Some(Err(e)) => {
                    ui.colored_label(Color32::from_rgb(230, 120, 100), e);
                    return;
                }
                None => return,
            };
            if items.is_empty() {
                ui.label("No results.");
                return;
            }
            let (card, cover_h) = crate::sortbar::scaled_card(ui.ctx(), CARD, COVER_H);
            let cols = ((ui.available_width() + 8.0) / (card.x + 8.0))
                .floor()
                .max(1.0) as usize;
            let rows = items.len().div_ceil(cols);
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(
                ui,
                card.y + 8.0,
                rows,
                |ui, range| {
                    // Last row on screen (or the page doesn't fill the view yet): fetch the next page.
                    want_more = range.end + 1 >= rows;
                    for row in range {
                        ui.horizontal(|ui| {
                            for (item, group, pull_title) in items.iter().skip(row * cols).take(cols) {
                                let (rect, resp) = ui.allocate_exact_size(card, Sense::click());
                                let cover = Rect::from_min_size(rect.min, vec2(card.x, cover_h));
                                self.paint_cover(ui, &item.cover, cover);
                                // Manga listings are whole series; comic posts are issues unless grouped into a series card.
                                let is_series = series_source || group.is_some();
                                crate::sortbar::kind_badge(&ui.painter_at(cover), cover, is_series);
                                let have = if is_series {
                                    have_series.contains(&sources::norm_series(&sources::series_name(&item.title)))
                                } else {
                                    let (s, n) = sources::split_title(&item.title);
                                    !n.is_empty() && have_issues.contains(&(sources::norm_series(&s), crate::metron::norm_number(&n)))
                                };
                                if have {
                                    let b = Rect::from_min_size(cover.left_top() + vec2(6.0, 6.0), vec2(72.0, 20.0));
                                    let p = ui.painter_at(cover);
                                    p.rect_filled(b, 4.0, Color32::from_rgb(40, 140, 70));
                                    p.text(b.center(), egui::Align2::CENTER_CENTER, "In library", egui::FontId::proportional(12.0), Color32::WHITE);
                                }
                                if resp.hovered() {
                                    ui.painter().rect_stroke(
                                        cover,
                                        4.0,
                                        egui::Stroke::new(2.0, ui.visuals().selection.bg_fill),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                let text = Rect::from_min_max(
                                    egui::pos2(rect.left(), cover.bottom() + 4.0),
                                    rect.max,
                                );
                                let p = ui.painter_at(text);
                                let g = p.layout(
                                    item.title.clone(),
                                    egui::FontId::proportional(13.0),
                                    ui.visuals().strong_text_color(),
                                    card.x,
                                );
                                let h = g.size().y;
                                p.galley(text.min, g, Color32::WHITE);
                                let g2 = p.layout(
                                    item.subtitle.clone(),
                                    egui::FontId::proportional(11.0),
                                    ui.visuals().weak_text_color(),
                                    card.x,
                                );
                                p.galley(text.min + vec2(0.0, h + 2.0), g2, Color32::WHITE);
                                let (on, busy) = self.source_pull_state(&item.url);
                                if crate::pulls::pull_pill(
                                    ui,
                                    cover,
                                    ("browse_pull", &item.url),
                                    on,
                                    busy,
                                ) {
                                    pull = Some((item.url.clone(), pull_title.clone()));
                                }
                                let resp = resp.on_hover_text(&item.title);
                                // Right-click or long-press (touch).
                                resp.context_menu(|ui| {
                                    if !is_series && !have && ui.button("Download").clicked() {
                                        download = Some(item.url.clone());
                                    }
                                    if is_series && ui.button("Add series to library").on_hover_text("Puts the series on your shelf; download issues from its page").clicked() {
                                        shelve = Some((item.url.clone(), pull_title.clone()));
                                    }
                                    if ui.button("Go to series").clicked() {
                                        see_series = Some((item.url.clone(), pull_title.clone()));
                                    }
                                    if !series_source && ui.button("Link to a different series…").clicked() {
                                        relink = Some((item.url.clone(), pull_title.clone()));
                                    }
                                });
                                if resp.clicked() {
                                    match group {
                                        Some(name) => open_group = Some(name.clone()),
                                        None => open = Some(item.url.clone()),
                                    }
                                }
                            }
                        });
                    }
                },
            );
        });
        if want_more
            && self.browse.has_more()
            && !self.browse.loading
        {
            self.browse.load_more(&self.tx, &ctx);
        }
        if let Some(url) = open {
            match sources::metron_src::series_id(&url) {
                Some(id) => self.open_metron_series(&ctx, id),
                None => {
                    self.browse.open_series(url, &self.tx, &ctx);
                    self.view = View::Series;
                }
            }
        }
        if let Some(name) = open_group {
            self.browse_series_issues(&ctx, name);
        }
        if let Some((url, title)) = pull {
            self.toggle_source_pull(&ctx, &url, &title, manga);
        }
        if let Some((url, title)) = see_series {
            self.open_source_series(&ctx, &url, &title, manga);
        }
        if let Some((url, title)) = relink {
            self.relink_source_series(&ctx, &url, &title, manga);
        }
        if let Some((url, title)) = shelve {
            self.shelve_source_series(&ctx, &url, &title, manga);
        }
        if let Some(url) = download {
            let (src, tx, ctx) = (self.browse.source(), self.tx.clone(), ctx.clone());
            self.status = "Finding the download…".into();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::BrowseDownload(src.series(&url).map_err(net_hint)));
                ctx.request_repaint();
            });
        }
    }

    /// Issues (normalized series, number) and series with a file on this device, for the "In library" badges.
    fn on_device(&self) -> (std::collections::HashSet<(String, String)>, std::collections::HashSet<String>) {
        let mut issues = std::collections::HashSet::new();
        let mut series = std::collections::HashSet::new();
        for c in self.comics.iter().filter(|c| !c.streamed()) {
            let s = sources::norm_series(&c.series);
            if !c.number.is_empty() {
                issues.insert((s.clone(), crate::metron::norm_number(&c.number)));
            }
            series.insert(s);
        }
        (issues, series)
    }

    /// A Browse card's "Download": queue every issue of the post not in the library yet.
    pub fn browse_download(&mut self, res: Result<SeriesInfo, String>) {
        let s = match res {
            Ok(s) => s,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let missing: Vec<_> = s.issues.iter().filter(|i| self.db.comic_by_source_key(&format!("{}:{}", s.source, i.id)).is_none()).cloned().collect();
        if missing.is_empty() {
            self.status = format!("Nothing to download for {}.", s.title);
        }
        for issue in missing.iter().rev() {
            self.queue_download(&s, issue);
        }
        if !missing.is_empty() {
            self.status = format!("Downloading {}", s.title);
        }
    }

    pub fn series_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut pull = None;
        let mut see_series = None;
        let mut relink = None;
        let mut all_issues = None;
        egui::Panel::top("series_tools").frame(crate::sortbar::toolbar_frame(ui)).show(ui, |ui| {
            let title = self.browse.series.as_ref().map(|s| s.title.clone()).unwrap_or_default();
            let spec = crate::sortbar::BarSpec { back: true, ..Default::default() };
            let bar = crate::sortbar::app_bar(ui, "series_tools", spec, |ui, part| match part {
                crate::sortbar::Part::Title => crate::sortbar::title(ui, &title),
                crate::sortbar::Part::Actions => {
                    if let Some(s) = &self.browse.series
                        && s.source != "weebcentral"
                        && ui.button("All issues").on_hover_text(format!("Every issue of {} on this site", sources::series_name(&s.title))).clicked()
                    {
                        all_issues = Some(sources::series_name(&s.title));
                    }
                    if let Some(s) = &self.browse.series {
                        crate::sortbar::overflow(ui, |ui| {
                            if ui.button("Open page in browser").clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(&s.url));
                            }
                            if ui.button("Link to a different series…").clicked() {
                                relink = Some((s.url.clone(), s.title.clone(), s.source == "weebcentral"));
                            }
                        });
                        let (on, busy) = self.source_pull_state(&s.url);
                        if busy {
                            ui.add_enabled(false, egui::Button::new("Finding…"));
                        } else {
                            if ui.button("Go to series").on_hover_text("The series page: every issue, owned or missing").clicked() {
                                see_series = Some((s.url.clone(), s.title.clone(), s.source == "weebcentral"));
                            }
                            if crate::pulls::pull_button(ui, on).clicked() {
                                pull = Some((s.url.clone(), s.title.clone(), s.source == "weebcentral"));
                            }
                        }
                    }
                    if self.browse.series_loading {
                        ui.spinner();
                    }
                }
                _ => {}
            });
            if bar.back {
                self.view = View::Browse;
            }
        });
        if let Some((url, title, manga)) = pull {
            self.toggle_source_pull(&ctx, &url, &title, manga);
        }
        if let Some((url, title, manga)) = see_series {
            self.open_source_series(&ctx, &url, &title, manga);
        }
        if let Some((url, title, manga)) = relink {
            self.relink_source_series(&ctx, &url, &title, manga);
        }
        if let Some(name) = all_issues {
            self.browse_series_issues(&ctx, name);
            return;
        }
        let Some(series) = self.browse.series.clone() else {
            egui::CentralPanel::default().show(ui, |ui| {
                if let Some(e) = &self.browse.series_err {
                    ui.colored_label(Color32::from_rgb(230, 120, 100), e);
                } else {
                    ui.spinner();
                }
            });
            return;
        };
        let downloaded: std::collections::HashMap<String, i64> = series
            .issues
            .iter()
            .filter_map(|i| Some((i.id.clone(), self.db.comic_by_source_key(&format!("{}:{}", series.source, i.id))?)))
            .collect();
        let mut open = None;
        let mut queue = Vec::new();
        let mut cancels = Vec::new();

        crate::sortbar::info_panel(ui, "series_info", 320.0).frame(crate::sortbar::toolbar_frame(ui).inner_margin(12)).show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let rect = crate::sortbar::info_head(ui, vec2(260.0, 390.0), |ui| {
                    ui.heading(&series.title);
                    let line: Vec<&str> = [series.publisher.as_str(), series.year.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
                    if !line.is_empty() {
                        ui.label(line.join(" · "));
                    }
                    if !series.writers.is_empty() {
                        ui.label(format!("Writer: {}", series.writers.join(", ")));
                    }
                    if !series.genres.is_empty() {
                        ui.weak(series.genres.join(", "));
                    }
                });
                self.paint_cover(ui, &series.cover, rect);
                ui.add_space(6.0);
                ui.label(&series.description);
            });
        });

        egui::CentralPanel::default().show(ui, |ui| {
            let missing: Vec<_> = series.issues.iter().filter(|i| !downloaded.contains_key(&i.id)).cloned().collect();
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("{} issues · {} in library", series.issues.len(), downloaded.len()));
                if ui.add_enabled(!missing.is_empty(), egui::Button::new("Download all")).clicked() {
                    // Oldest first, so they land in reading order.
                    queue.extend(series.issues.iter().rev().filter(|i| !downloaded.contains_key(&i.id)).cloned());
                }
                // "New" = newer than the newest issue already in the library.
                let newest_have = series.issues.iter().position(|i| downloaded.contains_key(&i.id));
                let new: Vec<_> = match newest_have {
                    Some(pos) => series.issues[..pos].to_vec(),
                    None => vec![],
                };
                if ui.add_enabled(!new.is_empty(), egui::Button::new(format!("Download new ({})", new.len()))).clicked() {
                    queue.extend(new.into_iter().rev());
                }
            });
            ui.separator();
            let row_h = ui.spacing().interact_size.y.max(28.0);
            let action_w = if ui.available_width() < 600.0 { 160.0 } else { 230.0 };
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, row_h, series.issues.len(), |ui, range| {
                for issue in &series.issues[range] {
                    ui.horizontal(|ui| {
                        ui.set_min_height(row_h);
                        let key = format!("{}:{}", series.source, issue.id);
                        // Fixed-width status column, so the titles line up whatever each row shows.
                        ui.allocate_ui_with_layout(vec2(action_w, row_h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.set_min_width(action_w);
                            if let Some(&comic_id) = downloaded.get(&issue.id) {
                                if ui.button("Read").clicked() {
                                    open = Some(comic_id);
                                }
                                ui.label(egui::RichText::new("In library").color(Color32::from_rgb(90, 180, 110)));
                            } else {
                                let mut cancel = false;
                                match self.dl_state(&key) {
                                    Some(st @ (DlState::Queued | DlState::Running(..))) => {
                                        cancel = crate::downloads::dl_progress(ui, &st.clone(), action_w);
                                    }
                                    Some(DlState::Failed(e)) => {
                                        if ui.button("Retry").on_hover_text(e).clicked() {
                                            queue.push(issue.clone());
                                        }
                                        ui.colored_label(Color32::from_rgb(230, 120, 100), "Failed");
                                    }
                                    // Done but no longer in the library (removed), cancelled, or never tried.
                                    _ => {
                                        if ui.button("Download").clicked() {
                                            queue.push(issue.clone());
                                        }
                                    }
                                }
                                if cancel {
                                    cancels.push(key.clone());
                                }
                            }
                        });
                        ui.label(&issue.title);
                        ui.weak([issue.size.as_str(), issue.date.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
                        // Other hosts need a browser (captchas, wait pages): hand them to it.
                        for (label, url) in &issue.links {
                            if ui.small_button(label).on_hover_text(url).clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                            }
                        }
                    });
                }
            });
        });

        for issue in queue {
            self.queue_download(&series, &issue);
        }
        for key in cancels {
            self.cancel_download(&key);
        }
        if let Some(id) = open {
            self.open_comic(&ctx, id);
        }
    }
}

/// One card per series among the loaded posts, in order of first appearance: (card, series name, a post title for
/// pulling). The card shows the newest post's cover and the number of loaded posts.
fn series_cards(items: &[sources::Listing]) -> Vec<(sources::Listing, Option<String>, String)> {
    let mut groups: Vec<(String, Vec<&sources::Listing>)> = Vec::new();
    for item in items {
        let name = sources::series_name(&item.title);
        let key = sources::norm_series(&name);
        match groups.iter_mut().find(|g| sources::norm_series(&g.0) == key) {
            Some(g) => g.1.push(item),
            None => groups.push((name, vec![item])),
        }
    }
    groups
        .into_iter()
        .map(|(name, posts)| {
            let subtitle = if posts.len() == 1 { posts[0].subtitle.clone() } else { format!("{} posts", posts.len()) };
            let card = sources::Listing { title: name.clone(), url: posts[0].url.clone(), cover: posts[0].cover.clone(), subtitle };
            (card, Some(name), posts[0].title.clone())
        })
        .collect()
}

impl App {
    /// Browse the site's posts for one series (a site search for its name), listed as issues.
    fn browse_series_issues(&mut self, ctx: &egui::Context, name: String) {
        self.browse.query = name.clone();
        self.browse.active_query = Some(name);
        self.browse.series_search = true;
        self.browse.load(&self.tx, ctx);
        self.view = View::Browse;
    }

    /// How many titles are loaded, and whether scrolling down loads more.
    fn browse_pager(&mut self, ui: &mut egui::Ui, _ctx: &egui::Context) {
        let n = match &self.browse.listing {
            Some(Ok(l)) => l.items.len(),
            _ => 0,
        };
        ui.weak(if self.browse.has_more() { format!("{n} loaded, scroll for more") } else { format!("{n} titles") });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_size_follows_window() {
        assert_eq!(per_page_for(vec2(1280.0, 800.0)), 8 * 3);
        assert_eq!(per_page_for(vec2(1920.0, 1100.0)), 12 * 4);
        assert_eq!(per_page_for(vec2(100.0, 50.0)), 1);
    }

    #[test]
    fn posts_group_into_series_cards() {
        let post = |t: &str, u: &str| sources::Listing { title: t.into(), url: u.into(), cover: format!("{u}.jpg"), subtitle: "Marvel".into() };
        let items = [post("Batman #3 (2026)", "b3"), post("Saga #1 (2026)", "s1"), post("Batman #2 (2026)", "b2")];
        let cards = series_cards(&items);
        let summary: Vec<_> = cards.iter().map(|(c, g, pull)| (c.title.as_str(), g.as_deref(), c.url.as_str(), c.subtitle.as_str(), pull.as_str())).collect();
        assert_eq!(
            summary,
            [("Batman", Some("Batman"), "b3", "2 posts", "Batman #3 (2026)"), ("Saga", Some("Saga"), "s1", "Marvel", "Saga #1 (2026)")]
        );
    }

    #[test]
    fn more_pages_append() {
        let item = |u: &str| sources::Listing { url: u.into(), ..Default::default() };
        let page = |urls: &[&str], total| Ok(ListPage { items: urls.iter().map(|u| item(u)).collect(), total_pages: total });
        let mut b = BrowseState { page: 1, req: 1, ..Default::default() };
        b.on_listing(1, page(&["a", "b"], 2));
        assert!(b.has_more());

        // Next page: appended, duplicates dropped; a short page ends the list.
        b.page = 2;
        b.appending = true;
        b.req = 2;
        b.on_listing(2, page(&["b", "c"], 2));
        let urls = |b: &BrowseState| b.listing.as_ref().unwrap().as_ref().unwrap().items.iter().map(|i| i.url.clone()).collect::<Vec<_>>();
        assert_eq!(urls(&b), ["a", "b", "c"]);
        assert!(!b.has_more());

        // A stale reply is ignored; a failed "load more" keeps the list and stops paging.
        b.on_listing(1, page(&["x"], 9));
        assert_eq!(urls(&b), ["a", "b", "c"]);
        b.listing.as_mut().unwrap().as_mut().unwrap().total_pages = 3;
        b.page = 3;
        b.req = 3;
        b.on_listing(3, Err("timeout".into()));
        assert_eq!(urls(&b), ["a", "b", "c"]);
        assert!(!b.has_more());

        // A fresh (non-appending) load replaces.
        b.appending = false;
        b.req = 4;
        b.on_listing(4, page(&["z"], 1));
        assert_eq!(urls(&b), ["z"]);
    }
}
