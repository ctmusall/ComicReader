//! MangaDex (api.mangadex.org), used only as a map of which chapters make up each volume.
//! `/manga/{id}/aggregate` covers uploads in every language, including chapters MangaDex no longer hosts.
//! Each manga lists its AniList id (`links.al`), which is how tracked series are matched. Verified 2026-12-01.

use serde_json::Value;
use std::time::Duration;

const API: &str = "https://api.mangadex.org";

fn get_json(url: &str) -> Result<Value, String> {
    let resp = super::client().get(url).timeout(Duration::from_secs(30)).send().and_then(|r| r.error_for_status()).map_err(|e| format!("MangaDex: {e}"))?;
    serde_json::from_str(&resp.text().map_err(|e| format!("MangaDex: {e}"))?).map_err(|e| format!("MangaDex: bad response: {e}"))
}

/// MangaDex id of the manga linked to AniList `al_id`, searched by its titles.
pub fn find(al_id: i64, names: &[String]) -> Result<Option<String>, String> {
    for name in names.iter().filter(|n| !n.trim().is_empty()).take(3) {
        let v = get_json(&format!("{API}/manga?limit=10&title={}", super::encode(name.trim())))?;
        if let Some(id) = match_anilist(&v, al_id) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn match_anilist(search: &Value, al_id: i64) -> Option<String> {
    search["data"].as_array()?.iter().find(|m| m["attributes"]["links"]["al"].as_str() == Some(&al_id.to_string())).and_then(|m| m["id"].as_str()).map(String::from)
}

/// (volume number, its chapter numbers), volumes ascending. Chapters with no volume are left out.
pub fn volume_map(manga_id: &str) -> Result<Vec<(u32, Vec<String>)>, String> {
    Ok(parse_aggregate(&get_json(&format!("{API}/manga/{manga_id}/aggregate"))?))
}

fn parse_aggregate(v: &Value) -> Vec<(u32, Vec<String>)> {
    let mut out: Vec<(u32, Vec<String>)> = v["volumes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(vol, data)| {
            let n: u32 = vol.parse().ok().filter(|n| *n > 0)?;
            let mut chapters: Vec<String> = data["chapters"].as_object()?.keys().map(|c| crate::metron::norm_number(c)).collect();
            chapters.sort_by(|a, b| crate::formats::natural_cmp(a, b));
            chapters.dedup();
            Some((n, chapters))
        })
        .collect();
    out.sort_by_key(|v| v.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_by_anilist_link() {
        let v = serde_json::json!({"data": [{"id": "a", "attributes": {"links": null}}, {"id": "b", "attributes": {"links": {"al": "30013"}}}]});
        assert_eq!(match_anilist(&v, 30013), Some("b".into()));
        assert_eq!(match_anilist(&v, 1), None);
    }

    #[test]
    fn aggregate_to_volume_map() {
        let v = serde_json::json!({"volumes": {
            "none": {"chapters": {"1191": {}}},
            "2": {"chapters": {"10": {}, "9": {}}},
            "1": {"chapters": {"1": {}, "2": {}, "02": {}}}
        }});
        assert_eq!(parse_aggregate(&v), [(1, vec!["1".to_string(), "2".into()]), (2, vec!["9".into(), "10".into()])]);
    }
}
