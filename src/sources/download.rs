//! Download one issue's file into the library. Packs (a zip of CBZ/CBR files) are unpacked
//! so each issue lands in the library on its own. Shared by every source.

use super::{Issue, SeriesInfo, Source};
use crate::formats::is_book;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const CANCELLED: &str = "cancelled";

pub fn download_issue(
    src: &dyn Source,
    series: &SeriesInfo,
    issue: &Issue,
    lib_dir: &Path,
    // Returns false to cancel.
    progress: &dyn Fn(usize, usize) -> bool,
) -> Result<Vec<PathBuf>, String> {
    let urls = mirrors(issue);
    if urls.is_empty() {
        return Err("This post has no direct download. Use one of the host buttons to open it in your browser.".into());
    }
    let dir = lib_dir.join(sanitize(&series.title));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;

    // First mirror that answers with a file wins; dead hosts (403) and web pages fall through to the next.
    let mut last_err = String::new();
    let mut resp = None;
    for url in &urls {
        match open_file(url, src.referer()) {
            Ok(r) => {
                resp = Some(r);
                break;
            }
            Err(e) => last_err = e,
        }
    }
    let Some(mut resp) = resp else {
        let tried = if urls.len() > 1 { format!("All {} download mirrors failed", urls.len()) } else { "The download failed".into() };
        return Err(format!("{tried} ({last_err}). Download it in your browser, then use \"Import file for this issue\"."));
    };
    let remote_name = file_name_from(&resp);
    let total = resp.content_length().unwrap_or(0) as usize;

    let part = dir.join(format!("{}.part", sanitize(&issue.title)));
    let result = (|| {
        let mut out = File::create(&part).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0;
        if !progress(0, total) {
            return Err(CANCELLED.into());
        }
        loop {
            let n = resp.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            done += n;
            if !progress(done, total) {
                return Err(CANCELLED.into());
            }
        }
        if total > 0 && done < total {
            return Err(format!("download cut off at {done} of {total} bytes"));
        }
        drop(out);
        place(&part, &dir, remote_name.as_deref(), &issue.title)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Direct link first, then the post's other direct mirrors (a second DOWNLOAD NOW, PIXELDRAIN).
fn mirrors(issue: &Issue) -> Vec<String> {
    let extra = issue
        .links
        .iter()
        .filter(|(label, href)| href.contains("/dls/") && ["DOWNLOAD NOW", "PIXELDRAIN"].iter().any(|l| label.eq_ignore_ascii_case(l)))
        .map(|(_, href)| href.replacen("http://", "https://", 1));
    let mut out: Vec<String> = std::iter::once(issue.url.clone()).filter(|u| !u.is_empty()).chain(extra).collect();
    out.dedup();
    out
}

/// PixelDrain's viewer page ("/u/{id}") as its direct file URL.
fn pixeldrain_file(url: &str) -> Option<String> {
    let id = url.split_once("pixeldrain.com/u/")?.1.split(['/', '?', '#']).next().filter(|s| !s.is_empty())?;
    Some(format!("https://pixeldrain.com/api/file/{id}?download"))
}

fn is_html(resp: &reqwest::blocking::Response) -> bool {
    resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.contains("text/html"))
}

/// GET a mirror and follow it to the file itself; a web page or HTTP error is an Err.
fn open_file(url: &str, referer: &str) -> Result<reqwest::blocking::Response, String> {
    let get = |u: &str| super::client().get(u).header(reqwest::header::REFERER, referer).send().and_then(|r| r.error_for_status()).map_err(|e| e.to_string());
    let mut resp = get(url)?;
    if is_html(&resp)
        && let Some(direct) = pixeldrain_file(resp.url().as_str())
    {
        resp = get(&direct)?;
    }
    if is_html(&resp) {
        return Err("the host returned a web page instead of a file".into());
    }
    Ok(resp)
}

/// Move a finished download into place, unpacking packs. Returns the comic files added.
fn place(part: &Path, dir: &Path, remote_name: Option<&str>, title: &str) -> Result<Vec<PathBuf>, String> {
    let mut magic = [0u8; 8];
    let n = File::open(part).and_then(|mut f| f.read(&mut magic)).map_err(|e| e.to_string())?;
    let ext = match &magic[..n.min(8)] {
        [b'P', b'K', ..] => "cbz",
        [b'R', b'a', b'r', b'!', ..] => "cbr",
        [b'%', b'P', b'D', b'F', ..] => "pdf",
        _ => return Err("downloaded file is not a comic archive (zip/rar/pdf)".into()),
    };

    if ext == "cbz" && let Some(paths) = unpack_if_pack(part, dir)? {
        let _ = std::fs::remove_file(part);
        return Ok(paths);
    }

    let stem = remote_name
        .and_then(|n| Path::new(n).file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| title.to_string());
    let mut dest = dir.join(format!("{}.{ext}", sanitize(&stem)));
    if ext == "cbz" && remote_name.is_some_and(|n| n.to_ascii_lowercase().ends_with(".epub")) {
        dest.set_extension("epub");
    }
    if dest.exists() {
        let _ = std::fs::remove_file(part);
    } else {
        std::fs::rename(part, &dest).map_err(|e| e.to_string())?;
    }
    Ok(vec![dest])
}

/// A zip whose entries are comic files rather than page images is a pack: extract each comic.
fn unpack_if_pack(zip_path: &Path, dir: &Path) -> Result<Option<Vec<PathBuf>>, String> {
    let mut zip = zip::ZipArchive::new(File::open(zip_path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let books: Vec<String> =
        zip.file_names().filter_map(Result::ok).filter(|n| is_book(Path::new(n.as_ref()))).map(|n| n.into_owned()).collect();
    if books.is_empty() {
        return Ok(None);
    }
    let mut out = Vec::new();
    for name in books {
        let file_name = Path::new(&name).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or(name.clone());
        let dest = dir.join(sanitize(&file_name));
        if !dest.exists() {
            let mut entry = zip.by_name(&name).map_err(|e| e.to_string())?;
            let tmp = dest.with_extension("part");
            let mut f = File::create(&tmp).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
            drop(f);
            std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
        }
        out.push(dest);
    }
    Ok(Some(out))
}

/// File name from Content-Disposition, else the last segment of the final (redirected) URL.
fn file_name_from(resp: &reqwest::blocking::Response) -> Option<String> {
    let cd = resp.headers().get(reqwest::header::CONTENT_DISPOSITION).and_then(|v| v.to_str().ok()).unwrap_or("");
    name_from_disposition(cd).or_else(|| {
        let seg = super::percent_decode(resp.url().path_segments()?.next_back()?);
        is_book(Path::new(&seg)).then_some(seg)
    })
}

/// `filename*=UTF-8''<percent-encoded>` (preferred) or `filename="..."` from a Content-Disposition header.
fn name_from_disposition(cd: &str) -> Option<String> {
    let parts: Vec<&str> = cd.split(';').map(str::trim).collect();
    let extended = parts.iter().find_map(|p| p.strip_prefix("filename*=")).map(|v| {
        let v = v.trim_matches('"');
        super::percent_decode(v.split_once("''").map_or(v, |(_, name)| name))
    });
    extended
        .or_else(|| parts.iter().find_map(|p| p.strip_prefix("filename=")).map(|f| super::percent_decode(f.trim_matches('"'))))
        .filter(|n| !n.is_empty())
}

/// Make a string safe as a Windows/Linux file name.
pub fn sanitize(name: &str) -> String {
    let s: String = name.chars().map(|c| if "<>:\"/\\|?*".contains(c) || c.is_control() { '_' } else { c }).collect();
    let s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() { "_".into() } else { s.chars().take(120).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn zip_with(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, body) in entries {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(body).unwrap();
        }
        w.finish().unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn single_issue_is_renamed_from_remote_name() {
        let dir = temp_dir("comicreader_place_single");
        let part = dir.join("x.part");
        zip_with(&part, &[("01.jpg", b"img")]);
        let out = place(&part, &dir, Some("Saga_066_(2026).cbz"), "Saga #66").unwrap();
        assert_eq!(out, [dir.join("Saga_066_(2026).cbz")]);
        assert!(!part.exists());
    }

    #[test]
    fn packs_are_unpacked() {
        let dir = temp_dir("comicreader_place_pack");
        let inner = dir.join("inner.cbz");
        zip_with(&inner, &[("01.jpg", b"img")]);
        let inner_bytes = std::fs::read(&inner).unwrap();
        std::fs::remove_file(&inner).unwrap();
        let part = dir.join("pack.part");
        zip_with(&part, &[("Pack/Saga 001.cbz", &inner_bytes), ("Pack/Saga 002.cbz", &inner_bytes), ("readme.txt", b"hi")]);
        let mut out = place(&part, &dir, None, "Saga pack").unwrap();
        out.sort();
        assert_eq!(out, [dir.join("Saga 001.cbz"), dir.join("Saga 002.cbz")]);
        assert!(!part.exists());
    }

    #[test]
    fn rejects_non_archives() {
        let dir = temp_dir("comicreader_place_bad");
        let part = dir.join("bad.part");
        std::fs::write(&part, b"<html>").unwrap();
        assert!(place(&part, &dir, None, "x").is_err());
    }

    #[test]
    fn file_names_are_decoded() {
        assert_eq!(super::super::percent_decode("Disney_and_Pixar%27s_Cars_%282026%29.cbz"), "Disney_and_Pixar's_Cars_(2026).cbz");
        assert_eq!(super::super::percent_decode("caf%C3%A9 100%"), "café 100%", "UTF-8 and a stray % at the end");
        assert_eq!(name_from_disposition(r#"attachment; filename="A%27s.cbz""#).as_deref(), Some("A's.cbz"));
        assert_eq!(name_from_disposition("attachment; filename=x.cbz; filename*=UTF-8''Caf%C3%A9.cbz").as_deref(), Some("Café.cbz"));
        assert_eq!(name_from_disposition("inline"), None);
    }

    #[test]
    fn mirrors_in_order() {
        let issue = Issue {
            url: "https://getcomics.org/dls/hd".into(),
            links: vec![
                ("TERABOX".into(), "https://1024terabox.com/s/x".into()),
                ("DOWNLOAD NOW".into(), "http://getcomics.org/dls/sd".into()),
                ("MEGA".into(), "https://getcomics.org/dls/mega".into()),
                ("PIXELDRAIN".into(), "https://getcomics.org/dls/pd".into()),
                ("READ ONLINE".into(), "https://readcomicsonline.ru/x".into()),
            ],
            ..Default::default()
        };
        assert_eq!(mirrors(&issue), ["https://getcomics.org/dls/hd", "https://getcomics.org/dls/sd", "https://getcomics.org/dls/pd"]);
        let no_direct = Issue { links: vec![("PIXELDRAIN".into(), "https://getcomics.org/dls/pd".into())], ..Default::default() };
        assert_eq!(mirrors(&no_direct), ["https://getcomics.org/dls/pd"]);
    }

    #[test]
    fn pixeldrain_direct_url() {
        assert_eq!(pixeldrain_file("https://pixeldrain.com/u/Lqmg7maj").as_deref(), Some("https://pixeldrain.com/api/file/Lqmg7maj?download"));
        assert_eq!(pixeldrain_file("https://pixeldrain.com/u/Lqmg7maj?embed").as_deref(), Some("https://pixeldrain.com/api/file/Lqmg7maj?download"));
        assert_eq!(pixeldrain_file("https://pixeldrain.com/u/"), None);
        assert_eq!(pixeldrain_file("https://fs2.comicfiles.ru/a.cbr"), None);
    }

    #[test]
    fn sanitize_names() {
        assert_eq!(sanitize("Batman: Year One #1?"), "Batman_ Year One #1_");
        assert_eq!(sanitize("..."), "_");
    }
}
