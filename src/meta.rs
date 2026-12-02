//! ComicInfo.xml (the ComicRack schema) and file-name fallback parsing.

use std::fs::File;
use std::io::Write;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComicInfo {
    pub series: String,
    pub number: String,
    pub title: String,
    pub summary: String,
    pub year: String,
    pub publisher: String,
    pub writer: String,
    pub penciller: String,
    pub genre: String,
    pub web: String,
    pub page_count: usize,
}

const FIELDS: &[&str] = &["Series", "Number", "Title", "Summary", "Year", "Publisher", "Writer", "Penciller", "Genre", "Web"];

impl ComicInfo {
    fn field_mut(&mut self, name: &str) -> &mut String {
        match name {
            "Series" => &mut self.series,
            "Number" => &mut self.number,
            "Title" => &mut self.title,
            "Summary" => &mut self.summary,
            "Year" => &mut self.year,
            "Publisher" => &mut self.publisher,
            "Writer" => &mut self.writer,
            "Penciller" => &mut self.penciller,
            "Genre" => &mut self.genre,
            _ => &mut self.web,
        }
    }

    pub fn from_xml(xml: &str) -> ComicInfo {
        let mut info = ComicInfo::default();
        for &f in FIELDS {
            if let Some(v) = element(xml, f) {
                *info.field_mut(f) = v;
            }
        }
        info.page_count = element(xml, "PageCount").and_then(|v| v.parse().ok()).unwrap_or(0);
        info
    }

    pub fn to_xml(&self) -> String {
        let mut me = self.clone();
        let mut s = String::from(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">\n",
        );
        for &f in FIELDS {
            let v = me.field_mut(f);
            if !v.is_empty() {
                s += &format!("  <{f}>{}</{f}>\n", escape(v));
            }
        }
        if self.page_count > 0 {
            s += &format!("  <PageCount>{}</PageCount>\n", self.page_count);
        }
        s + "</ComicInfo>\n"
    }

    /// Guess from names like `Batman (2016) #012.cbz`, `Saga 054`, `X-Men v2 001 (1991)`.
    pub fn from_filename(path: &Path) -> ComicInfo {
        // Downloads may carry URL escapes in the name ("Pixar%27s"); decode before parsing.
        let stem = path.file_stem().map(|s| crate::sources::percent_decode(&s.to_string_lossy()).replace('_', " ")).unwrap_or_default();
        let mut info = ComicInfo { title: stem.clone(), ..Default::default() };
        let mut rest = stem.trim().to_string();
        if let Some(start) = rest.find('(')
            && let Some(len) = rest[start..].find(')')
        {
            let inside = &rest[start + 1..start + len];
            if inside.len() >= 4 && inside[..4].chars().all(|c| c.is_ascii_digit()) {
                info.year = inside[..4].to_string();
            }
        }
        // Drop every "(...)" and "[...]" group, they hold years, scanners, editions.
        for (open, close) in [('(', ')'), ('[', ']')] {
            while let Some(a) = rest.find(open) {
                let Some(b) = rest[a..].find(close) else { break };
                rest.replace_range(a..a + b + 1, " ");
            }
        }
        let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some((series, num)) = rest.rsplit_once('#') {
            info.series = series.trim().to_string();
            info.number = num.trim().split(' ').next().unwrap_or("").to_string();
        } else if let Some((series, num)) = rest.rsplit_once(' ')
            && num.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            info.series = series.trim().to_string();
            let trimmed = num.trim_start_matches('0');
            info.number = if trimmed.is_empty() { "0".into() } else { trimmed.to_string() };
        } else {
            info.series = rest;
        }
        info
    }
}

/// Read ComicInfo.xml from a CBZ, if it has one.
#[cfg(test)]
pub fn read_from_zip(path: &Path) -> Option<ComicInfo> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(File::open(path).ok()?).ok()?;
    let name = zip.file_names().filter_map(Result::ok).find(|n| n.eq_ignore_ascii_case("ComicInfo.xml"))?.into_owned();
    let mut s = String::new();
    zip.by_name(&name).ok()?.read_to_string(&mut s).ok()?;
    Some(ComicInfo::from_xml(&s))
}

/// Rewrite a CBZ with a new ComicInfo.xml, replacing any existing one. Atomic via temp + rename.
pub fn write_to_zip(path: &Path, info: &ComicInfo) -> Result<(), String> {
    let tmp = path.with_extension("cbz.part");
    {
        let mut src = zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let mut out = zip::ZipWriter::new(File::create(&tmp).map_err(|e| e.to_string())?);
        for i in 0..src.len() {
            let f = src.by_index_raw(i).map_err(|e| e.to_string())?;
            if !f.name().is_ok_and(|n| n.eq_ignore_ascii_case("ComicInfo.xml")) {
                out.raw_copy_file(f).map_err(|e| e.to_string())?;
            }
        }
        out.start_file("ComicInfo.xml", zip::write::SimpleFileOptions::default()).map_err(|e| e.to_string())?;
        out.write_all(info.to_xml().as_bytes()).map_err(|e| e.to_string())?;
        out.finish().map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn element(xml: &str, name: &str) -> Option<String> {
    let open = format!("<{name}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&format!("</{name}>"))?;
    Some(unescape(xml[start..end].trim()))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_round_trip() {
        let info = ComicInfo {
            series: "Tom & Jerry <Classic>".into(),
            number: "12".into(),
            summary: "Line one\nline two".into(),
            year: "1991".into(),
            genre: "Action, Comedy".into(),
            page_count: 24,
            ..Default::default()
        };
        assert_eq!(ComicInfo::from_xml(&info.to_xml()), info);
    }

    #[test]
    fn filename_guess() {
        let g = |s: &str| {
            let i = ComicInfo::from_filename(Path::new(s));
            (i.series, i.number, i.year)
        };
        assert_eq!(g("Batman (2016) #012.cbz"), ("Batman".into(), "012".into(), "2016".into()));
        assert_eq!(g("Saga 054 (2018) (Digital) [Zone].cbr"), ("Saga".into(), "54".into(), "2018".into()));
        assert_eq!(g("Watchmen.cbz"), ("Watchmen".into(), "".into(), "".into()));
        assert_eq!(g("Annual 000.cbz"), ("Annual".into(), "0".into(), "".into()));
        assert_eq!(g("Disney_and_Pixar%27s_Cars_001_(2026).cbz"), ("Disney and Pixar's Cars".into(), "1".into(), "2026".into()));
    }

    #[test]
    fn zip_write_replaces_info() {
        let path = std::env::temp_dir().join("comicreader_meta_test.cbz");
        {
            let mut w = zip::ZipWriter::new(File::create(&path).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("01.jpg", o).unwrap();
            w.write_all(b"img").unwrap();
            w.start_file("ComicInfo.xml", o).unwrap();
            w.write_all(b"<ComicInfo><Series>Old</Series></ComicInfo>").unwrap();
            w.finish().unwrap();
        }
        let new = ComicInfo { series: "New".into(), ..Default::default() };
        write_to_zip(&path, &new).unwrap();
        assert_eq!(read_from_zip(&path).unwrap().series, "New");
        let zip = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        assert_eq!(zip.len(), 2);
    }
}
