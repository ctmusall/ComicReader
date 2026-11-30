//! Online comic sources. Each site is one file implementing `Source`; everything else is shared.

pub mod download;
mod getcomics;

use std::sync::OnceLock;
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub title: String,
    pub url: String,
    pub cover: String,
    pub subtitle: String,
}

#[derive(Clone, Debug, Default)]
pub struct ListPage {
    pub items: Vec<Listing>,
    pub total_pages: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Issue {
    pub id: String,
    pub title: String,
    pub number: String,
    /// Direct download link (may redirect); empty when the post only offers file hosts.
    pub url: String,
    pub size: String,
    pub date: String,
    /// Other download hosts, opened in the user's browser: (label, url).
    pub links: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct SeriesInfo {
    pub source: String,
    pub title: String,
    pub url: String,
    pub cover: String,
    pub description: String,
    pub genres: Vec<String>,
    pub publisher: String,
    pub writers: Vec<String>,
    pub year: String,
    /// Newest first, as sites list them.
    pub issues: Vec<Issue>,
}

pub trait Source: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// Site home page, for "Open in browser".
    fn home(&self) -> &'static str;
    /// `per_page` is sized to what fits on screen; sources clamp it to their own limits.
    fn latest(&self, page: u32, per_page: u32) -> Result<ListPage, String>;
    fn search(&self, query: &str, page: u32, per_page: u32) -> Result<ListPage, String>;
    fn series(&self, url: &str) -> Result<SeriesInfo, String>;
    /// Referer sent with every request to this site.
    fn referer(&self) -> &'static str;
}

pub fn all() -> Vec<&'static dyn Source> {
    vec![&getcomics::GetComics]
}

pub fn by_id(id: &str) -> Option<&'static dyn Source> {
    all().into_iter().find(|s| s.id() == id)
}

/// Shared client. No overall timeout (comic files can be hundreds of MB); page requests set their own.
fn client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::blocking::Client::builder()
            .user_agent(concat!("ComicReader/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(None)
            .build()
            .expect("HTTP client")
    })
}

fn get(url: &str, referer: &str) -> Result<reqwest::blocking::Response, String> {
    client()
        .get(url)
        .header(reqwest::header::REFERER, referer)
        .timeout(Duration::from_secs(30))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())
}

pub fn get_bytes(url: &str, referer: &str) -> Result<Vec<u8>, String> {
    get(url, referer)?.bytes().map(|b| b.to_vec()).map_err(|e| e.to_string())
}

/// Body text plus one response header (e.g. a total-pages header).
pub fn get_text_and_header(url: &str, referer: &str, header: &str) -> Result<(String, Option<String>), String> {
    let resp = get(url, referer)?;
    let value = resp.headers().get(header).and_then(|v| v.to_str().ok()).map(String::from);
    Ok((resp.text().map_err(|e| e.to_string())?, value))
}

/// Percent-encode a value for use in a URL path segment or query string.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Plain text of an HTML fragment: tags stripped, entities decoded, whitespace collapsed.
pub fn html_text(html: &str) -> String {
    scraper::Html::parse_fragment(html).root_element().text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}
