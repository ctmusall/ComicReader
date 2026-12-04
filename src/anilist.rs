//! AniList (graphql.anilist.co) as the manga database, with each volume's chapters on weebcentral. No token needed.
//!
//! Manga live in the Metron tracker tables under negative ids so pulls, wants, lists and ownership work
//! unchanged: series `-anilist_id`, volume `-(anilist_id * 1000 + key)`.
// ponytail: negative ids namespace AniList inside the Metron tables; add a provider column if a third database appears.

use crate::metron::{MIssue, MSeries};
use crate::sources::{html_text, mangadex, weebcentral};
use serde_json::{json, Value};
use std::time::Duration;

const API: &str = "https://graphql.anilist.co";
const FIELDS: &str = "id title { romaji english } synonyms startDate { year month day } endDate { year } volumes genres
    description(asHtml: false) coverImage { large } staff(perPage: 6) { edges { role node { name { full } } } }";

pub fn is_manga(id: i64) -> bool {
    id < 0
}

pub fn volume_id(series_id: i64, key: i64) -> i64 {
    series_id * 1000 - key
}

fn post(query: &str, variables: Value) -> Result<Value, String> {
    for _ in 0..3 {
        let resp = crate::sources::client()
            .post(API)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(json!({ "query": query, "variables": variables }).to_string())
            .timeout(Duration::from_secs(30))
            .send()
            .map_err(|e| format!("AniList: {e}"))?;
        match resp.status().as_u16() {
            200 => return serde_json::from_str(&resp.text().map_err(|e| format!("AniList: {e}"))?).map_err(|e| format!("AniList: bad response: {e}")),
            429 => {
                let wait = resp.headers().get("Retry-After").and_then(|v| v.to_str().ok()?.parse().ok()).unwrap_or(60u64);
                std::thread::sleep(Duration::from_secs(wait.clamp(1, 120)));
            }
            404 => return Err("Not found on AniList.".into()),
            s => return Err(format!("AniList returned HTTP {s}")),
        }
    }
    Err("AniList rate limit: try again in a minute.".into())
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// Series fields from an AniList `Media`, plus its cover and every title it goes by.
fn parse_media(m: &Value) -> (MSeries, String, Vec<String>) {
    let (english, romaji) = (s(&m["title"]["english"]), s(&m["title"]["romaji"]));
    let name = if english.is_empty() { romaji.clone() } else { english.clone() };
    let author = m["staff"]["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| s(&e["role"]).starts_with("Story"))
        .map(|e| s(&e["node"]["name"]["full"]))
        .unwrap_or_default();
    let series = MSeries {
        id: -m["id"].as_i64().unwrap_or(0),
        name,
        year_began: m["startDate"]["year"].as_i64().unwrap_or(0),
        year_end: m["endDate"]["year"].as_i64().unwrap_or(0),
        // Manga have no publisher here; the author fills that slot on cards and the series page.
        publisher: author,
        issue_count: m["volumes"].as_i64().unwrap_or(0),
        description: html_text(&s(&m["description"]).replace("<br>", "\n")),
        genres: m["genres"].as_array().map(|g| g.iter().map(s).collect::<Vec<_>>().join(", ")).unwrap_or_default(),
        ..Default::default()
    };
    let mut names = vec![english, romaji];
    names.extend(m["synonyms"].as_array().into_iter().flatten().map(s));
    names.retain(|n| !n.is_empty());
    names.dedup();
    (series, s(&m["coverImage"]["large"]), names)
}

pub fn search_series(name: &str) -> Result<Vec<(MSeries, String)>, String> {
    let q = format!("query($q: String) {{ Page(perPage: 30) {{ media(search: $q, type: MANGA, sort: SEARCH_MATCH) {{ {FIELDS} }} }} }}");
    let v = post(&q, json!({ "q": name.trim() }))?;
    Ok(v["data"]["Page"]["media"].as_array().into_iter().flatten().map(|m| { let (s, c, _) = parse_media(m); (s, c) }).collect())
}

/// One volume and the weebcentral chapters that make it up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volume {
    pub issue: MIssue,
    /// weebcentral chapter ids in reading order (empty: none of its chapters are there).
    pub chapters: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Manga {
    pub series: MSeries,
    pub volumes: Vec<Volume>,
    /// Chapters past the last known volume: (chapter number, weebcentral chapter id).
    pub loose: Vec<(String, String)>,
}

/// Series detail and its volumes: chapters from weebcentral, grouped by MangaDex's chapter-to-volume map.
/// `series_id` is the negative tracker id; `picked`: the weebcentral series picked in Browse, else one is found by title.
pub fn fetch(series_id: i64, picked: Option<String>) -> Result<Manga, String> {
    let al = -series_id;
    let q = format!("query($id: Int) {{ Media(id: $id, type: MANGA) {{ {FIELDS} }} }}");
    let v = post(&q, json!({ "id": al }))?;
    let (series, cover, names) = parse_media(&v["data"]["Media"]);
    // A down or blocked chapter source must not hide the series; volumes just show as not downloadable.
    let linked = picked.as_deref().and_then(weebcentral::series_id).map(String::from);
    let chapters = linked
        .map_or_else(|| weebcentral::find_series(&names), |id| Ok(Some(id)))
        .and_then(|id| id.map_or(Ok(vec![]), |id| weebcentral::chapters(&id)))
        .unwrap_or_default();
    // Without a volume map every chapter is "loose"; the series still shows.
    let map = mangadex::find(al, &names).ok().flatten().and_then(|id| mangadex::volume_map(&id).ok()).unwrap_or_default();
    let (by_volume, loose) = assign(&map, &chapters);
    let last = by_volume.keys().copied().max().unwrap_or(0).max(series.issue_count as u32);
    let volumes = (1..=last)
        .map(|n| Volume {
            issue: MIssue {
                id: volume_id(series.id, n as i64),
                series_id: series.id,
                series_name: series.name.clone(),
                year_began: series.year_began,
                title: format!("{} Vol. {n}", series.name),
                image: cover.clone(),
                number: n.to_string(),
                ..Default::default()
            },
            chapters: by_volume.get(&n).cloned().unwrap_or_default(),
        })
        .collect();
    Ok(Manga { series, volumes, loose })
}

/// Group chapters (number, id; oldest first) into volumes using `map` (volume, chapter numbers).
/// Chapters the map misses go to the volume whose range holds them; chapters in a run of unmapped volumes are
/// split evenly across that run; chapters past the last mapped volume are returned as loose.
// ponytail: the even split guesses volume boundaries inside unmapped runs; per-volume chapter lists from another source would fix it.
type Grouped = (std::collections::HashMap<u32, Vec<String>>, Vec<(String, String)>);

fn assign(map: &[(u32, Vec<String>)], chapters: &[(String, String)]) -> Grouped {
    let num = |c: &str| c.parse::<f64>().unwrap_or(f64::MAX);
    let ranges: Vec<(u32, f64, f64)> = map
        .iter()
        .filter(|(_, cs)| !cs.is_empty())
        .map(|(v, cs)| (*v, cs.iter().map(|c| num(c)).fold(f64::MAX, f64::min), cs.iter().map(|c| num(c)).fold(f64::MIN, f64::max)))
        .collect();
    let mut out: std::collections::HashMap<u32, Vec<String>> = Default::default();
    let mut gaps: std::collections::BTreeMap<(u32, u32), Vec<String>> = Default::default();
    let mut loose = Vec::new();
    for (n, id) in chapters {
        let c = num(n);
        let exact = map.iter().find(|(_, cs)| cs.contains(n)).map(|(v, _)| *v);
        let within = || ranges.iter().find(|r| r.1 <= c && c <= r.2).map(|r| r.0);
        if let Some(v) = exact.or_else(within) {
            out.entry(v).or_default().push(id.clone());
            continue;
        }
        let prev = ranges.iter().filter(|r| r.2 < c).max_by_key(|r| r.0).map_or(0, |r| r.0);
        match ranges.iter().filter(|r| r.1 > c).min_by_key(|r| r.0) {
            None => loose.push((n.clone(), id.clone())),
            Some(next) if next.0 > prev + 1 => gaps.entry((prev, next.0)).or_default().push(id.clone()),
            // Between two adjacent volumes: an extra chapter of the earlier one.
            Some(next) => out.entry(prev.max(1).min(next.0)).or_default().push(id.clone()),
        }
    }
    for ((mut prev, next), mut ids) in gaps {
        // A volume before the run with far fewer chapters than the run averages is itself only partly mapped
        // (e.g. just its first two chapters): split it along with the run.
        let held = out.get(&prev).map_or(0, Vec::len);
        if prev > 0 && held * 2 * ((next - prev - 1) as usize) < ids.len() {
            let mut own = out.remove(&prev).unwrap_or_default();
            own.append(&mut ids);
            ids = own;
            prev -= 1;
        }
        let (k, len) = ((next - prev - 1) as usize, ids.len());
        for (i, id) in ids.into_iter().enumerate() {
            out.entry(prev + 1 + (i * k / len) as u32).or_default().push(id);
        }
    }
    (out, loose)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_parses() {
        let m: Value = serde_json::from_str(
            r#"{"id":30013,"title":{"romaji":"ONE PIECE","english":null},"synonyms":["OP"],"startDate":{"year":1997},
                "endDate":{"year":null},"volumes":null,"genres":["Action","Adventure"],"description":"Gol D. Roger<br>was known",
                "coverImage":{"large":"https://s4.anilist.co/x.jpg"},
                "staff":{"edges":[{"role":"Story & Art","node":{"name":{"full":"Eiichiro Oda"}}}]}}"#,
        )
        .unwrap();
        let (s, cover, names) = parse_media(&m);
        assert_eq!((s.id, s.name.as_str(), s.year_began, s.year_end), (-30013, "ONE PIECE", 1997, 0));
        assert_eq!((s.publisher.as_str(), s.genres.as_str(), s.issue_count), ("Eiichiro Oda", "Action, Adventure", 0));
        assert_eq!(s.description, "Gol D. Roger was known");
        assert_eq!(cover, "https://s4.anilist.co/x.jpg");
        assert_eq!(names, ["ONE PIECE", "OP"]);
    }

    fn chs(range: std::ops::RangeInclusive<u32>) -> Vec<(String, String)> {
        range.map(|n| (n.to_string(), format!("c{n}"))).collect()
    }

    fn ids(v: &[String]) -> Vec<&str> {
        v.iter().map(String::as_str).collect()
    }

    #[test]
    fn chapters_follow_the_volume_map() {
        let map = vec![(1, vec!["1".into(), "2".into()]), (2, vec!["3".into(), "4".into()])];
        let mut c = chs(1..=6);
        c.insert(2, ("2.5".into(), "c2.5".into()));
        let (v, loose) = assign(&map, &c);
        assert_eq!(ids(&v[&1]), ["c1", "c2", "c2.5"], "unmapped extra between volumes joins the earlier one");
        assert_eq!(ids(&v[&2]), ["c3", "c4"]);
        assert_eq!(loose, chs(5..=6), "past the last mapped volume");
    }

    #[test]
    fn unmapped_run_is_split_evenly() {
        // Volumes 2 and 3 are missing from the map: chapters 3..=6 are shared between them.
        let map = vec![(1, vec!["1".into(), "2".into()]), (4, vec!["7".into()])];
        let (v, loose) = assign(&map, &chs(1..=7));
        assert_eq!((ids(&v[&2]), ids(&v[&3]), ids(&v[&4])), (vec!["c3", "c4"], vec!["c5", "c6"], vec!["c7"]));
        assert!(loose.is_empty());
        // Volumes before the first mapped one count as a run too.
        let (v, _) = assign(&[(3, vec!["5".into()])], &chs(1..=5));
        assert_eq!((ids(&v[&1]), ids(&v[&2])), (vec!["c1", "c2"], vec!["c3", "c4"]));
    }

    #[test]
    fn partly_mapped_volume_joins_the_split() {
        // Volume 1 lists only chapter 1, then nothing until volume 4 (chapter 13).
        let map = vec![(1, vec!["1".into()]), (4, vec!["13".into()])];
        let (v, _) = assign(&map, &chs(1..=13));
        assert_eq!((v[&1].len(), v[&2].len(), v[&3].len(), v[&4].len()), (4, 4, 4, 1));
        // A volume close to the run's average keeps its mapped chapters.
        let (v, _) = assign(&[(1, vec!["1".into(), "2".into()]), (4, vec!["8".into()])], &chs(1..=8));
        assert_eq!(ids(&v[&1]), ["c1", "c2"]);
    }

    #[test]
    fn no_map_means_all_loose() {
        let (v, loose) = assign(&[], &chs(1..=3));
        assert!(v.is_empty());
        assert_eq!(loose.len(), 3);
    }
}

#[cfg(test)]
mod live {
    /// Hits the real services: `cargo test live_fetch -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_fetch() {
        for id in [-118586, -30013] {
            let m = super::fetch(id, None).unwrap();
            let with = m.volumes.iter().filter(|v| !v.chapters.is_empty()).count();
            println!("{}: {} volumes, {with} downloadable, {} loose chapters", m.series.name, m.volumes.len(), m.loose.len());
            if let Some(v) = m.volumes.first() {
                println!("  vol 1: {} chapters", v.chapters.len());
            }
        }
        let m = super::fetch(-118586, None).unwrap();
        let dest = std::env::temp_dir().join("comicreader_live_chapter.cbz");
        crate::sources::weebcentral::download(&m.volumes[0].chapters[..1], &dest, &|_, _| true).unwrap();
        println!("chapter pages: {}", crate::formats::Book::open(&dest).unwrap().page_count());
        let _ = std::fs::remove_file(&dest);
    }
}
