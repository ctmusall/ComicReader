//! weebcentral.com: manga chapters as page images (plain HTML, htmx endpoints). The only manga download source,
//! also browsable. Chapters carry no volume numbers; `anilist` groups them into volumes. Structure verified 2026-12-01.

use super::getcomics::norm_series;
use super::{encode, get_bytes, get_text_and_header, html_text, Issue, ListPage, ListSort, Listing, SeriesInfo, Source};
use scraper::{Html, Selector};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const BASE: &str = "https://weebcentral.com";
const REFERER: &str = "https://weebcentral.com/";

fn get_text(url: &str) -> Result<String, String> {
    get_text_and_header(url, REFERER, "content-length").map(|(body, _)| body).map_err(|e| format!("weebcentral: {e}"))
}

/// Series per search request (the site's fixed page size).
const MAX_PER_PAGE: u32 = 32;

pub struct WeebCentral;

impl Source for WeebCentral {
    fn id(&self) -> &'static str {
        "weebcentral"
    }
    fn name(&self) -> &'static str {
        "Weeb Central"
    }
    fn home(&self) -> &'static str {
        REFERER
    }
    fn referer(&self) -> &'static str {
        REFERER
    }

    fn latest(&self, page: u32, per_page: u32, sort: ListSort) -> Result<ListPage, String> {
        self.search("", page, per_page, if sort == ListSort::Relevance { ListSort::Newest } else { sort })
    }

    fn search(&self, query: &str, page: u32, per_page: u32, sort: ListSort) -> Result<ListPage, String> {
        let (order_by, order) = match sort {
            ListSort::Newest => ("Latest+Updates", "Descending"),
            ListSort::Oldest => ("Latest+Updates", "Ascending"),
            ListSort::TitleAz => ("Alphabet", "Ascending"),
            ListSort::TitleZa => ("Alphabet", "Descending"),
            ListSort::Relevance => ("Best+Match", "Ascending"),
        };
        // The site ignores smaller limits and always returns up to 32, so page by 32.
        let _ = per_page;
        let (page, limit) = (page.max(1), MAX_PER_PAGE);
        let html = get_text(&format!(
            "{BASE}/search/data?text={}&sort={order_by}&order={order}&official=Any&anime=Any&adult=Any&display_mode=Full+Display&limit={limit}&offset={}",
            encode(query.trim()),
            (page - 1) * limit
        ))?;
        let items = parse_listings(&html);
        // The site gives no total: a full page means there may be another.
        let total_pages = if items.len() as u32 >= limit { page + 1 } else { page };
        Ok(ListPage { items, total_pages })
    }

    fn series(&self, url: &str) -> Result<SeriesInfo, String> {
        let id = series_id(url).ok_or("not a weebcentral series link")?;
        let mut info = parse_series_page(&get_text(url)?);
        info.url = url.to_string();
        info.issues = chapters(id)?
            .into_iter()
            .rev() // newest first, as the site lists them
            .map(|(n, cid)| Issue { id: cid.clone(), title: format!("Chapter {n}"), number: n, url: format!("weebcentral:{cid}"), ..Default::default() })
            .collect();
        Ok(info)
    }
}

/// Search result cards: one listing per series (each card links its series twice).
fn parse_listings(html: &str) -> Vec<Listing> {
    let doc = Html::parse_document(html);
    let a = Selector::parse(r#"a[href*="/series/"]"#).unwrap();
    let img = Selector::parse(r#"img[alt$=" cover"]"#).unwrap();
    let mut out: Vec<Listing> = Vec::new();
    for a in doc.select(&a) {
        let Some(href) = a.value().attr("href") else { continue };
        let url = if href.starts_with('/') { format!("{BASE}{href}") } else { href.to_string() };
        if out.iter().any(|l| l.url == url) {
            continue;
        }
        let Some(cover) = a.select(&img).next() else { continue };
        out.push(Listing {
            title: html_text(cover.value().attr("alt").unwrap_or_default().trim_end_matches(" cover")),
            url,
            cover: cover.value().attr("src").unwrap_or_default().to_string(),
            subtitle: String::new(),
        });
    }
    out
}

/// Title, cover and synopsis from a series page.
fn parse_series_page(html: &str) -> SeriesInfo {
    let doc = Html::parse_document(html);
    let text = |sel: &str| doc.select(&Selector::parse(sel).unwrap()).next().map(|e| e.text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let cover = doc.select(&Selector::parse(r#"img[alt$=" cover"]"#).unwrap()).next().and_then(|i| i.value().attr("src")).unwrap_or_default().to_string();
    let description = doc
        .select(&Selector::parse("strong").unwrap())
        .find(|s| s.text().collect::<String>().trim() == "Description")
        .and_then(|s| s.next_siblings().filter_map(scraper::ElementRef::wrap).find(|e| e.value().name() == "p"))
        .map(|p| p.text().collect::<String>().trim().to_string())
        .unwrap_or_default();
    SeriesInfo { source: "weebcentral".into(), title: text("h1"), cover, description, ..Default::default() }
}

/// Series id of the search hit whose title (or URL slug) matches one of `names`.
/// The series id in a weebcentral series link.
pub fn series_id(url: &str) -> Option<&str> {
    url.strip_prefix(BASE)?.strip_prefix("/series/")?.split('/').next().filter(|id| !id.is_empty())
}

pub fn find_series(names: &[String]) -> Result<Option<String>, String> {
    let wanted: Vec<String> = names.iter().map(|n| norm_series(n)).collect();
    for name in names.iter().filter(|n| !n.trim().is_empty()).take(3) {
        let html = get_text(&format!(
            "{BASE}/search/data?text={}&sort=Best+Match&order=Ascending&official=Any&anime=Any&adult=Any&display_mode=Full+Display&limit=16&offset=0",
            encode(name.trim())
        ))?;
        if let Some(id) = match_series(&html, &wanted) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn match_series(html: &str, wanted: &[String]) -> Option<String> {
    let doc = Html::parse_document(html);
    let a = Selector::parse(r#"a[href*="/series/"]"#).unwrap();
    let img = Selector::parse("img[alt]").unwrap();
    doc.select(&a).find_map(|a| {
        let href = a.value().attr("href")?;
        let mut parts = href.split("/series/").nth(1)?.split('/');
        let (id, slug) = (parts.next()?, parts.next().unwrap_or(""));
        let alt = a.select(&img).next().and_then(|i| i.value().attr("alt")).map(|t| t.trim_end_matches(" cover").to_string()).unwrap_or_default();
        let titles = [norm_series(&alt), norm_series(&slug.replace('-', " "))];
        titles.iter().any(|t| !t.is_empty() && wanted.contains(t)).then(|| id.to_string())
    })
}

/// Every numbered chapter, oldest first: (chapter number, chapter id).
pub fn chapters(series_id: &str) -> Result<Vec<(String, String)>, String> {
    Ok(parse_chapters(&get_text(&format!("{BASE}/series/{series_id}/full-chapter-list"))?))
}

fn parse_chapters(html: &str) -> Vec<(String, String)> {
    let doc = Html::parse_document(html);
    let a = Selector::parse(r#"a[href*="/chapters/"]"#).unwrap();
    let all: Vec<(bool, String, String)> = doc
        .select(&a)
        .filter_map(|a| {
            let id = a.value().attr("href")?.rsplit('/').next()?.to_string();
            let text = a.text().collect::<String>();
            // "Chapter N", or "Episode N" on series numbered in episodes (webtoons). Never specials.
            let mut words = text.split_whitespace().skip_while(|w| *w != "Chapter" && *w != "Episode");
            let (kind, n) = (words.next()?, words.next()?);
            n.chars().all(|c| c.is_ascii_digit() || c == '.').then(|| (kind == "Chapter", crate::metron::norm_number(n), id))
        })
        .collect();
    // A series with chapters keeps only those: its episode numbers would collide with chapter numbers.
    let chapters = all.iter().any(|c| c.0);
    let mut out: Vec<(String, String)> = all.into_iter().filter(|c| c.0 == chapters).map(|(_, n, id)| (n, id)).collect();
    out.reverse(); // the site lists newest first
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

fn page_urls(html: &str) -> Vec<String> {
    let doc = Html::parse_fragment(html);
    doc.select(&Selector::parse("img[src]").unwrap()).filter_map(|i| i.value().attr("src")).filter(|s| s.starts_with("https://")).map(String::from).collect()
}

/// Download chapters' pages into one CBZ at `dest`. `progress(bytes done, estimated total bytes)`; false cancels.
pub fn download(chapter_ids: &[String], dest: &Path, progress: &dyn Fn(usize, usize) -> bool) -> Result<(), String> {
    let part = dest.with_extension("part");
    let result = (|| {
        // Every chapter's page list first, so the total page count is known for the progress estimate.
        let mut chapters = Vec::new();
        for (ci, id) in chapter_ids.iter().enumerate() {
            if !progress(0, 0) {
                return Err(super::download::CANCELLED.to_string());
            }
            let pages = page_urls(&get_text(&format!("{BASE}/chapters/{id}/images?is_prev=False&current_page=1&reading_style=long_strip"))?);
            if pages.is_empty() {
                return Err(format!("chapter {} of {} has no pages on weebcentral", ci + 1, chapter_ids.len()));
            }
            chapters.push(pages);
        }
        let total_pages: usize = chapters.iter().map(Vec::len).sum();
        let (mut done_pages, mut done_bytes) = (0usize, 0usize);
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&part).map_err(|e| e.to_string())?);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (ci, pages) in chapters.iter().enumerate() {
            for (pi, url) in pages.iter().enumerate() {
                let bytes = get_bytes(url, REFERER)?;
                let ext = url.rsplit('.').next().filter(|e| e.len() <= 4).unwrap_or("jpg");
                zip.start_file(format!("{:03}-{:03}.{ext}", ci + 1, pi + 1), opts).map_err(|e| e.to_string())?;
                zip.write_all(&bytes).map_err(|e| e.to_string())?;
                done_pages += 1;
                done_bytes += bytes.len();
                if !progress(done_bytes, estimate_total(done_bytes, done_pages, total_pages)) {
                    return Err(super::download::CANCELLED.to_string());
                }
            }
            std::thread::sleep(Duration::from_millis(300)); // be gentle with the site
        }
        zip.finish().map_err(|e| e.to_string())?;
        std::fs::rename(&part, dest).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Total size guessed from the average page so far (the site gives no sizes up front).
fn estimate_total(done_bytes: usize, done_pages: usize, total_pages: usize) -> usize {
    done_bytes.checked_div(done_pages).map_or(0, |avg| avg * total_pages)
}

/// Downloader entry point: `issue.url` is "weebcentral:<chapter ids, comma-separated>"; saved as one CBZ.
pub fn download_issue(series: &super::SeriesInfo, issue: &super::Issue, lib_dir: &Path, progress: &dyn Fn(usize, usize) -> bool) -> Result<Vec<PathBuf>, String> {
    let ids: Vec<String> = issue.url.trim_start_matches("weebcentral:").split(',').filter(|s| !s.is_empty()).map(String::from).collect();
    let dir = lib_dir.join(super::download::sanitize(&series.title));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(format!("{}.cbz", super::download::sanitize(&issue.title)));
    download(&ids, &dest, progress)?;
    Ok(vec![dest])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_hit_matches_title_or_slug() {
        let html = r#"<article><a href="https://weebcentral.com/series/01ABC/Sousou-no-Frieren"><img src="x.jpg" alt="Frieren - Beyond Journey&#39;s End cover"></a></article>
                      <article><a href="https://weebcentral.com/series/01XYZ/One-Piece"><img src="y.jpg" alt="One Piece cover"></a></article>"#;
        assert_eq!(match_series(html, &[norm_series("Frieren: Beyond Journey’s End")]), Some("01ABC".into()));
        assert_eq!(match_series(html, &[norm_series("ONE PIECE")]), Some("01XYZ".into()));
        assert_eq!(match_series(html, &[norm_series("Berserk")]), None);
    }

    #[test]
    fn listings_and_series_page() {
        let html = r#"<article><a href="/series/01ABC/Sousou-no-Frieren"><img src="https://temp/c/01ABC.jpg" alt="Frieren - Beyond Journey&#39;s End cover"></a>
                      <a href="/series/01ABC/Sousou-no-Frieren">Frieren</a></article>
                      <article><a href="/series/01XYZ/One-Piece"><img src="https://temp/c/01XYZ.jpg" alt="One Piece cover"></a></article>"#;
        let l = parse_listings(html);
        assert_eq!(l.iter().map(|l| l.title.as_str()).collect::<Vec<_>>(), ["Frieren - Beyond Journey's End", "One Piece"]);
        assert_eq!((l[0].url.as_str(), l[0].cover.as_str()), ("https://weebcentral.com/series/01ABC/Sousou-no-Frieren", "https://temp/c/01ABC.jpg"));

        let page = r#"<h1 class="md:hidden">Frieren - Beyond Journey&#39;s End</h1><img src="https://temp/c/01ABC.jpg" alt="Frieren - Beyond Journey&#39;s End cover">
                      <ul><li><strong>Description</strong>
                      <p class="whitespace-pre-wrap">Frieren is a member of the hero's party.</p></li></ul>"#;
        let s = parse_series_page(page);
        assert_eq!((s.title.as_str(), s.description.as_str()), ("Frieren - Beyond Journey's End", "Frieren is a member of the hero's party."));
        assert_eq!(s.cover, "https://temp/c/01ABC.jpg");
    }

    #[test]
    fn chapter_list_oldest_first() {
        let html = r#"<a href="/chapters/C3"><span class="">Chapter 2</span></a>
                      <a href="/chapters/C2"><span class="">Chapter 1.5</span></a>
                      <a href="/chapters/S1"><span class="">Special 1</span></a>
                      <a href="/chapters/C1"><span class="">Chapter 001</span></a>"#;
        assert_eq!(parse_chapters(html), [("1".to_string(), "C1".to_string()), ("1.5".into(), "C2".into()), ("2".into(), "C3".into())]);
    }

    #[test]
    fn series_id_from_link() {
        assert_eq!(series_id("https://weebcentral.com/series/01JJS59KFNF6MJAEH59CAD0EZ2/magical-girl-dandelion"), Some("01JJS59KFNF6MJAEH59CAD0EZ2"));
        assert_eq!(series_id("https://example.com/series/01JJS59KFNF6MJAEH59CAD0EZ2/x"), None);
    }

    #[test]
    fn episodes_only_on_series_without_chapters() {
        let episodes = r#"<a href="/chapters/E2"><span class="">Episode 2</span></a><a href="/chapters/E1"><span class="">Episode 1</span></a>"#;
        assert_eq!(parse_chapters(episodes), [("1".to_string(), "E1".to_string()), ("2".into(), "E2".into())]);
        let mixed = r#"<a href="/chapters/E1"><span class="">Episode 1</span></a><a href="/chapters/C1"><span class="">Chapter 1</span></a>"#;
        assert_eq!(parse_chapters(mixed), [("1".to_string(), "C1".to_string())]);
    }

    #[test]
    fn progress_total_from_average_page() {
        assert_eq!(estimate_total(0, 0, 40), 0, "unknown before the first page");
        assert_eq!(estimate_total(3_000_000, 2, 40), 60_000_000);
    }

    #[test]
    fn pages_from_images_fragment() {
        let html = r#"<section><img src="https://scans.example/manga/X/0147-001.png" alt="Page 1"><img src="/static/logo.svg"><img src="https://scans.example/manga/X/0147-002.png"></section>"#;
        assert_eq!(page_urls(html).len(), 2);
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Hits the real site: `cargo test weebcentral_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn weebcentral_live() {
        let latest = WeebCentral.latest(1, 10, ListSort::Newest).unwrap();
        println!("latest: {} items, first {:?}", latest.items.len(), latest.items.first().map(|l| &l.title));
        let hits = WeebCentral.search("frieren", 1, 10, ListSort::Relevance).unwrap();
        let s = WeebCentral.series(&hits.items[0].url).unwrap();
        println!("{}: {} chapters, newest {:?}, cover {}", s.title, s.issues.len(), s.issues.first().map(|i| &i.title), !s.cover.is_empty());
    }
}
