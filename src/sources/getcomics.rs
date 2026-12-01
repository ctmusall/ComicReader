//! getcomics.org via its WordPress REST API. Each post is one issue (or a pack) offered as a file:
//! "DOWNLOAD NOW" (`/dls/...`) redirects to the file itself; other hosts are browser-only links.
//! Structure verified 2026-11-30.

use super::{encode, get_text_and_header, html_text, Issue, ListPage, ListSort, Listing, SeriesInfo, Source};
use scraper::{Html, Selector};
use serde::Deserialize;

const API: &str = "https://getcomics.org/wp-json/wp/v2/posts";
const FIELDS: &str = "_fields=id,date,link,title,content,jetpack_featured_media_url";
/// WordPress REST caps per_page at 100.
const MAX_PER_PAGE: u32 = 100;

pub struct GetComics;

#[derive(Deserialize)]
struct Rendered {
    rendered: String,
}

#[derive(Deserialize)]
struct Post {
    id: u64,
    date: String,
    link: String,
    title: Rendered,
    content: Rendered,
    #[serde(default)]
    jetpack_featured_media_url: String,
}

impl Source for GetComics {
    fn id(&self) -> &'static str {
        "getcomics"
    }
    fn name(&self) -> &'static str {
        "GetComics"
    }
    fn home(&self) -> &'static str {
        "https://getcomics.org/"
    }
    fn referer(&self) -> &'static str {
        "https://getcomics.org/"
    }

    fn latest(&self, page: u32, per_page: u32, sort: ListSort) -> Result<ListPage, String> {
        let order = order_params(if sort == ListSort::Relevance { ListSort::Newest } else { sort });
        self.list(&format!("{API}?page={}&per_page={}&{order}&{FIELDS}", page.max(1), per_page.clamp(1, MAX_PER_PAGE)))
    }

    fn search(&self, query: &str, page: u32, per_page: u32, sort: ListSort) -> Result<ListPage, String> {
        let per_page = per_page.clamp(1, MAX_PER_PAGE);
        let order = order_params(sort);
        self.list(&format!("{API}?search={}&page={}&per_page={per_page}&{order}&{FIELDS}", encode(query.trim()), page.max(1)))
    }

    fn series(&self, url: &str) -> Result<SeriesInfo, String> {
        let slug = url.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        let (body, _) = get_text_and_header(&format!("{API}?slug={}&{FIELDS}", encode(slug)), self.referer(), "x-wp-total")?;
        let post = parse_posts(&body)?.into_iter().next().ok_or("post not found")?;
        Ok(to_series(&post))
    }
}

impl GetComics {
    fn list(&self, url: &str) -> Result<ListPage, String> {
        let (body, total) = get_text_and_header(url, self.referer(), "x-wp-totalpages")?;
        let items = parse_posts(&body)?.iter().map(to_listing).collect();
        Ok(ListPage { items, total_pages: total.and_then(|t| t.parse().ok()).unwrap_or(1), open_ended: false })
    }
}

/// WordPress REST `orderby`/`order` for a sort.
fn order_params(sort: ListSort) -> &'static str {
    match sort {
        ListSort::Newest => "orderby=date&order=desc",
        ListSort::Oldest => "orderby=date&order=asc",
        ListSort::TitleAz => "orderby=title&order=asc",
        ListSort::TitleZa => "orderby=title&order=desc",
        ListSort::Relevance => "orderby=relevance&order=desc",
    }
}

/// Series name folded for comparison: lowercase, punctuation/dashes to spaces, "&" = "and", no leading "the".
pub(crate) fn norm_series(s: &str) -> String {
    let s = s.to_lowercase().replace('&', " and ");
    let s: String = s.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let words: Vec<&str> = s.split_whitespace().collect();
    let words = if words.first() == Some(&"the") { &words[1..] } else { &words[..] };
    words.join(" ")
}

/// Whether a GetComics post title is this issue: same series (normalized) and same number.
fn matches_issue(post_title: &str, series_name: &str, number: &str) -> bool {
    let (series, num) = split_title(post_title);
    !num.is_empty()
        && crate::metron::norm_number(&num) == crate::metron::norm_number(number)
        && norm_series(&series) == norm_series(series_name)
}

/// Find a specific issue on GetComics and load its post (with the download link).
/// `year` (the release year) breaks ties between volumes that share a name.
pub fn find_issue(series_name: &str, year: Option<i32>, number: &str) -> Result<Option<SeriesInfo>, String> {
    let page = GetComics.search(&format!("{series_name} #{number}"), 1, 30, ListSort::Relevance)?;
    let mut hits: Vec<&Listing> = page.items.iter().filter(|l| matches_issue(&l.title, series_name, number)).collect();
    if let Some(y) = year {
        // Prefer posts tagged with the release year (or the year before, for late-December releases).
        hits.sort_by_key(|l| !(l.title.contains(&format!("({y})")) || l.title.contains(&format!("({})", y - 1))));
    }
    match hits.first() {
        Some(l) => GetComics.series(&l.url).map(Some),
        None => Ok(None),
    }
}

fn parse_posts(json: &str) -> Result<Vec<Post>, String> {
    serde_json::from_str(json).map_err(|e| format!("unexpected API response: {e}"))
}

/// Text of each paragraph, one per line, so info fields don't run into the buttons after them.
fn paragraphs(html: &str) -> String {
    let doc = Html::parse_fragment(html);
    let p = Selector::parse("p").unwrap();
    doc.select(&p).map(|e| e.text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("
")
}

/// Value after a "Label :" in the post's info line ("Year : 2026 | Size : 87 MB").
fn info_field(text: &str, label: &str) -> String {
    let Some(i) = text.find(&format!("{label} :")) else { return String::new() };
    let rest = &text[i + label.len() + 2..];
    let end = rest.find(['|', '\n']).unwrap_or(rest.len());
    rest[..end].trim_matches(|c: char| c.is_whitespace()).chars().take(40).collect()
}

fn to_listing(p: &Post) -> Listing {
    let text = paragraphs(&p.content.rendered);
    let meta: Vec<String> = [info_field(&text, "Year"), info_field(&text, "Size"), p.date.chars().take(10).collect()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    Listing { title: html_text(&p.title.rendered), url: p.link.clone(), cover: p.jetpack_featured_media_url.clone(), subtitle: meta.join(" · ") }
}

/// "Batman – Bad Seeds #2 (2026)" -> ("Batman – Bad Seeds", "2"). Packs keep their whole title.
pub(super) fn split_title(title: &str) -> (String, String) {
    if let Some((series, rest)) = title.rsplit_once(" #") {
        let number: String = rest.chars().take_while(|c| !c.is_whitespace() && *c != '(').collect();
        return (series.trim().to_string(), number);
    }
    let series = match title.rfind(" (") {
        Some(i) if title[i + 2..].starts_with(|c: char| c.is_ascii_digit()) => &title[..i],
        _ => title,
    };
    (series.trim().to_string(), String::new())
}

fn publisher_from_link(link: &str) -> String {
    let seg = link.split('/').nth(3).unwrap_or_default();
    match seg {
        "dc" => "DC Comics".into(),
        "marvel" => "Marvel".into(),
        "image" => "Image Comics".into(),
        "dark-horse" => "Dark Horse".into(),
        "idw" => "IDW".into(),
        "boom" => "BOOM! Studios".into(),
        _ => String::new(),
    }
}

fn to_series(p: &Post) -> SeriesInfo {
    let title = html_text(&p.title.rendered);
    let (series_title, number) = split_title(&title);
    let doc = Html::parse_fragment(&p.content.rendered);
    let text = paragraphs(&p.content.rendered);

    // Synopsis: the paragraph after the "The Story" heading, minus its "Title :" lead-in.
    let mut description = String::new();
    let h2 = Selector::parse("h2").unwrap();
    if let Some(h) = doc.select(&h2).find(|h| h.text().collect::<String>().contains("The Story"))
        && let Some(p) = h.next_siblings().filter_map(scraper::ElementRef::wrap).find(|e| e.value().name() == "p")
    {
        let t = p.text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
        description = t.split_once(" : ").map(|(_, d)| d.to_string()).unwrap_or(t);
    }

    let mut url = String::new();
    let mut links = Vec::new();
    for a in doc.select(&Selector::parse(r#"a[class^="aio-"]"#).unwrap()) {
        let href = a.value().attr("href").unwrap_or_default().to_string();
        let label = a.value().attr("title").map(String::from).unwrap_or_else(|| a.text().collect());
        if url.is_empty() && label.eq_ignore_ascii_case("DOWNLOAD NOW") && href.contains("/dls/") {
            url = href.replacen("http://", "https://", 1);
        } else if !href.is_empty() {
            links.push((label, href));
        }
    }

    let year = info_field(&text, "Year");
    let issue = Issue {
        id: p.id.to_string(),
        title: title.clone(),
        number,
        url,
        size: info_field(&text, "Size"),
        date: p.date.chars().take(10).collect(),
        links,
    };
    SeriesInfo {
        source: "getcomics".into(),
        title: series_title,
        url: p.link.clone(),
        cover: p.jetpack_featured_media_url.clone(),
        description,
        genres: vec![],
        publisher: publisher_from_link(&p.link),
        writers: vec![],
        year: year.chars().filter(|c| c.is_ascii_digit()).take(4).collect(),
        issues: vec![issue],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shape copied from the live API (2026-11-30), trimmed.
    const POSTS: &str = r#"[{"id":411797,"date":"2026-11-25T11:58:54","link":"https:\/\/getcomics.org\/dc\/batman-bad-seeds-gotham-general-2-2026\/",
      "title":{"rendered":"Batman &#8211; Bad Seeds &#8211; Gotham General #2 (2026)"},
      "content":{"rendered":"\n<h2>The Story &#8211; Batman &#8211; Bad Seeds &#8211; Gotham General #2 (2026)<\/h2>\n<p style=\"text-align: justify;\"><strong>Batman &#8211; Bad Seeds &#8211; Gotham General #2 (2026) : <\/strong>A hero is delivered to the ED.<\/p>\n<h2>Download<\/h2>\n<p style=\"text-align: center;\"><strong>Batman &#8211; Bad Seeds &#8211; Gotham General #2<\/strong><br \/>\n<strong>Language :<\/strong> English | <strong>Image Format :<\/strong> JPG | <strong>Year :<\/strong> 2026 | <strong>Size :<\/strong> 87 MB<\/p>\n<div class=\"aio-button-center\"><div class=\"aio-pulse\"><a rel=\"nofollow\" href=\"http:\/\/getcomics.org\/dls\/0JZ3OZlK+Nk9\" class=\"aio-red\" title=\"DOWNLOAD NOW\"><i class=\"glyphicons\"><\/i>DOWNLOAD NOW<\/a><\/div><\/div>\n<div class=\"aio-button-center\"><div class=\"aio-pulse\"><a href=\"https:\/\/vikingfile.com\/f\/CXzj\" class=\"aio-purple\" title=\"VIKINGFILE\" rel=\"nofollow\">VIKINGFILE<\/a><\/div><\/div>\n<div class=\"aio-button-center\"><div class=\"aio-pulse\"><a href=\"https:\/\/readcomicsonline.ru\/comic\/x\/2\" class=\"aio-red\" title=\"READ ONLINE\" rel=\"nofollow\">READ ONLINE<\/a><\/div><\/div>"},
      "jetpack_featured_media_url":"https:\/\/i0.wp.com\/getcomics.org\/share\/uploads\/2026\/11\/x.jpg?fit=400%2C615&ssl=1"}]"#;

    #[test]
    fn listing_from_api() {
        let posts = parse_posts(POSTS).unwrap();
        let l = to_listing(&posts[0]);
        assert_eq!(l.title, "Batman – Bad Seeds – Gotham General #2 (2026)");
        assert_eq!(l.subtitle, "2026 · 87 MB · 2026-11-25");
        assert!(l.cover.starts_with("https://i0.wp.com/"));
    }

    #[test]
    fn series_from_post() {
        let s = to_series(&parse_posts(POSTS).unwrap()[0]);
        assert_eq!(s.title, "Batman – Bad Seeds – Gotham General");
        assert_eq!((s.year.as_str(), s.publisher.as_str()), ("2026", "DC Comics"));
        assert_eq!(s.description, "A hero is delivered to the ED.");
        let i = &s.issues[0];
        assert_eq!((i.number.as_str(), i.size.as_str(), i.id.as_str()), ("2", "87 MB", "411797"));
        assert_eq!(i.url, "https://getcomics.org/dls/0JZ3OZlK+Nk9");
        assert_eq!(i.links.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["VIKINGFILE", "READ ONLINE"]);
    }

    #[test]
    fn matching_metron_issues_to_posts() {
        assert!(matches_issue("Batman – Bad Seeds – Gotham General #2 (2026)", "Batman: Bad Seeds - Gotham General", "2"));
        assert!(matches_issue("The Amazing Spider-Man #1 (2026)", "Amazing Spider-Man", "001"));
        assert!(matches_issue("Fantastic Four & Friends #3 (2026)", "Fantastic Four and Friends", "3"));
        assert!(!matches_issue("Saga #66 (2026)", "Saga", "6"));
        assert!(!matches_issue("Batman Beyond #2 (2026)", "Batman", "2"));
        assert!(!matches_issue("Saga Vol. 12 (2026)", "Saga", "12"), "trades are not issues");
    }

    #[test]
    fn titles() {
        assert_eq!(split_title("Saga #66 (2026)"), ("Saga".into(), "66".into()));
        assert_eq!(split_title("X-Men Omnibus Vol. 2 (2024)"), ("X-Men Omnibus Vol. 2".into(), "".into()));
        assert_eq!(split_title("Absolute Batman #12.5 (2026)"), ("Absolute Batman".into(), "12.5".into()));
    }
}
