//! Metron as a Browse source: series, not downloadable posts. Cards open the series page (`View::MetronSeries`),
//! whose Download buttons look each issue up on GetComics.

use super::{ListPage, ListSort, Listing, SeriesInfo, Source};
use crate::metron::{self, Date};
use std::sync::Mutex;

/// The API token from Settings (`Source` methods take no app state).
static TOKEN: Mutex<String> = Mutex::new(String::new());

pub fn set_token(token: &str) {
    *TOKEN.lock().unwrap() = token.trim().to_string();
}

fn token() -> String {
    TOKEN.lock().unwrap().clone()
}

const PREFIX: &str = "metron:series:";

/// The Metron series id of a Browse card from this source.
pub fn series_id(url: &str) -> Option<i64> {
    url.strip_prefix(PREFIX)?.parse().ok()
}

pub struct Metron;

impl Source for Metron {
    fn id(&self) -> &'static str {
        "metron"
    }
    fn name(&self) -> &'static str {
        "Metron (series)"
    }
    fn home(&self) -> &'static str {
        "https://metron.cloud/"
    }
    fn referer(&self) -> &'static str {
        "https://metron.cloud/"
    }

    /// Page 1 is this week's releases, page 2 last week's, and so on: one card per series.
    fn latest(&self, page: u32, _per_page: u32, _sort: ListSort) -> Result<ListPage, String> {
        let start = Date::today().week_start().add_days(-7 * (page.max(1) as i64 - 1));
        let issues = metron::week(&token(), start)?;
        let mut items: Vec<(Listing, usize)> = Vec::new();
        for is in issues {
            let url = format!("{PREFIX}{}", is.series_id);
            match items.iter_mut().find(|(l, _)| l.url == url) {
                Some((_, n)) => *n += 1,
                None => items.push((Listing { title: is.series_name.clone(), url, cover: is.image.clone(), subtitle: String::new() }, 1)),
            }
        }
        let items = items
            .into_iter()
            .map(|(mut l, n)| {
                l.subtitle = format!("{n} new · week of {start}");
                l
            })
            .collect();
        // Every week back is another page.
        Ok(ListPage { items, total_pages: page.max(1) + 1 })
    }

    fn search(&self, query: &str, _page: u32, _per_page: u32, _sort: ListSort) -> Result<ListPage, String> {
        let items = metron::search_series(&token(), query)?
            .into_iter()
            .map(|(s, cover)| {
                let year = if s.year_began > 0 { s.year_began.to_string() } else { String::new() };
                let subtitle = [s.publisher.as_str(), year.as_str()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
                Listing { title: s.name, url: format!("{PREFIX}{}", s.id), cover, subtitle }
            })
            .collect();
        Ok(ListPage { items, total_pages: 1 })
    }

    fn series(&self, _url: &str) -> Result<SeriesInfo, String> {
        Err("Metron series open on their series page.".into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn card_urls_carry_the_series_id() {
        assert_eq!(super::series_id("metron:series:5811"), Some(5811));
        assert_eq!(super::series_id("https://getcomics.org/x"), None);
    }
}
