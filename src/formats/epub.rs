//! Image-based (comic / fixed-layout) EPUB: pages are the first image of each spine document.

use super::{is_image, Book};
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub fn open(path: &Path) -> Result<Book, String> {
    let mut zip = zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let pages = spine_images(&mut zip)?;
    if pages.is_empty() {
        return Err("text EPUB not supported (no page images found)".into());
    }
    Ok(Book::Zip { zip, pages })
}

fn read_text(zip: &mut zip::ZipArchive<File>, name: &str) -> Result<String, String> {
    let mut f = zip.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    let mut s = String::new();
    f.read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

fn spine_images(zip: &mut zip::ZipArchive<File>) -> Result<Vec<String>, String> {
    let container = read_text(zip, "META-INF/container.xml")?;
    let opf_path = tags(&container, "rootfile")
        .find_map(|t| attr(t, "full-path"))
        .ok_or("container.xml has no rootfile")?;
    let opf = read_text(zip, &opf_path)?;
    let base = dir_of(&opf_path);

    let manifest: Vec<(String, String)> = tags(&opf, "item")
        .filter_map(|t| Some((attr(t, "id")?, resolve(&base, &attr(t, "href")?))))
        .collect();
    let mut pages = Vec::new();
    for idref in tags(&opf, "itemref").filter_map(|t| attr(t, "idref")) {
        let Some((_, href)) = manifest.iter().find(|(id, _)| *id == idref) else { continue };
        if is_image(href) {
            pages.push(href.clone());
            continue;
        }
        let Ok(doc) = read_text(zip, href) else { continue };
        let src = tags(&doc, "img")
            .find_map(|t| attr(t, "src"))
            .or_else(|| tags(&doc, "image").find_map(|t| attr(t, "xlink:href").or_else(|| attr(t, "href"))));
        if let Some(src) = src {
            let p = resolve(&dir_of(href), &src);
            if is_image(&p) && !pages.contains(&p) {
                pages.push(p);
            }
        }
    }
    Ok(pages)
}

/// Start tags `<name ...>` (namespace prefixes ignored), yielding the text inside the brackets.
fn tags<'a>(xml: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    xml.split('<').skip(1).filter_map(move |chunk| {
        let tag = &chunk[..chunk.find('>')?];
        let tag_name = tag.split(|c: char| c.is_whitespace() || c == '/').next()?;
        let local = tag_name.rsplit(':').next()?;
        (local == name).then_some(tag)
    })
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    while let Some(i) = rest.find(name) {
        let before_ok = i == 0 || rest.as_bytes()[i - 1].is_ascii_whitespace();
        let after = rest[i + name.len()..].trim_start();
        if before_ok && let Some(after) = after.strip_prefix('=') {
            let after = after.trim_start();
            let q = after.chars().next()?;
            if q == '"' || q == '\'' {
                let end = after[1..].find(q)?;
                return Some(unescape(&after[1..1 + end]));
            }
        }
        rest = &rest[i + name.len()..];
    }
    None
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn dir_of(path: &str) -> String {
    path.rfind('/').map(|i| path[..=i].to_string()).unwrap_or_default()
}

/// Join a relative href onto a zip directory, resolving `..` and dropping `#fragment`.
fn resolve(base: &str, href: &str) -> String {
    let href = crate::sources::percent_decode(href.split('#').next().unwrap_or(""));
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn spine_order_and_resolution() {
        let path = std::env::temp_dir().join("comicreader_test.epub");
        {
            let mut w = zip::ZipWriter::new(File::create(&path).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            let mut add = |name: &str, body: &str| {
                w.start_file(name, o).unwrap();
                w.write_all(body.as_bytes()).unwrap();
            };
            add("META-INF/container.xml", r#"<container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#);
            add(
                "OEBPS/content.opf",
                r#"<package><manifest>
                <item id="p1" href="text/p1.xhtml"/><item id="p2" href="text/p2.xhtml"/>
                <item id="img2" href="images/b.jpg"/></manifest>
                <spine><itemref idref="p2"/><itemref idref="p1"/></spine></package>"#,
            );
            add("OEBPS/text/p1.xhtml", r#"<html><body><img class="x" src="../images/a.jpg"/></body></html>"#);
            add("OEBPS/text/p2.xhtml", r#"<svg><image width="1" xlink:href="../images/b.jpg"/></svg>"#);
            add("OEBPS/images/a.jpg", "x");
            add("OEBPS/images/b.jpg", "x");
            w.finish().unwrap();
        }
        let mut zip = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        assert_eq!(spine_images(&mut zip).unwrap(), ["OEBPS/images/b.jpg", "OEBPS/images/a.jpg"]);
    }
}
