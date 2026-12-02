//! Comic container formats. A `Book` hands out pages as decoded RGBA images.

mod epub;
mod pdf;

use std::cmp::Ordering;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

pub use pdf::{pdfium_available, PDFIUM_LIB};

const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];
pub const BOOK_EXTS: &[&str] = &["cbz", "zip", "cbr", "rar", "pdf", "epub"];

/// Largest page edge kept after decoding; GPUs commonly cap textures at 8192.
const MAX_EDGE: u32 = 4096;

pub fn is_image(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let file = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
    !lower.contains("__macosx")
        && !file.starts_with('.')
        && file.rsplit_once('.').is_some_and(|(_, e)| IMAGE_EXTS.contains(&e))
}

pub fn is_book(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| BOOK_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Natural order: "page2" < "page10", case-insensitive.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let na = a.iter().take_while(|c| c.is_ascii_digit()).count();
                let nb = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let (da, db) = (trim_zeros(&a[..na]), trim_zeros(&b[..nb]));
                let ord = da.len().cmp(&db.len()).then_with(|| da.cmp(db));
                if ord != Ordering::Equal {
                    return ord;
                }
                a = &a[na..];
                b = &b[nb..];
            }
            (Some(x), Some(y)) => {
                let ord = x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a = &a[1..];
                b = &b[1..];
            }
        }
    }
}

fn trim_zeros(d: &[u8]) -> &[u8] {
    let n = d.iter().take_while(|&&c| c == b'0').count();
    &d[n.min(d.len().saturating_sub(1))..]
}

/// A CBZ/EPUB's bytes: a local file or a file on a network folder.
pub type ZipSrc = zip::ZipArchive<Box<dyn crate::remote::ReadSeek>>;

pub enum Book {
    Zip { zip: ZipSrc, pages: Vec<String> },
    /// CBR pages held in memory: RAR is often solid, so random access means re-decompressing.
    // ponytail: whole CBR in RAM (~50-300 MB per book); stream to a temp dir if that hurts.
    Mem(Vec<Vec<u8>>),
    Folder(Vec<PathBuf>),
    Pdf(pdf::Pdf),
}

impl Book {
    pub fn open(path: &Path) -> Result<Book, String> {
        if let Some(url) = path.to_str().filter(|p| crate::remote::is_remote(p)) {
            return open_remote(url);
        }
        if path.is_dir() {
            return open_folder(path);
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let book = match ext.as_str() {
            "cbz" | "zip" => open_zip(local(path)?).or_else(|e| open_rar(path).map_err(|_| e)),
            // Mislabelled files are common: a .cbr that is really a zip.
            "cbr" | "rar" => open_rar(path).or_else(|e| local(path).and_then(open_zip).map_err(|_| e)),
            "epub" => epub::open(local(path)?),
            "pdf" => pdf::Pdf::open(path).map(Book::Pdf),
            _ => Err(format!("unsupported file type: .{ext}")),
        }?;
        if book.page_count() == 0 {
            return Err("no pages found".into());
        }
        Ok(book)
    }

    /// ComicInfo.xml of a CBZ, if it has one.
    pub fn comic_info(&mut self) -> Option<crate::meta::ComicInfo> {
        let Book::Zip { zip, .. } = self else { return None };
        let name = zip.file_names().filter_map(Result::ok).find(|n| n.eq_ignore_ascii_case("ComicInfo.xml"))?.into_owned();
        let mut s = String::new();
        zip.by_name(&name).ok()?.read_to_string(&mut s).ok()?;
        Some(crate::meta::ComicInfo::from_xml(&s))
    }

    pub fn page_count(&self) -> usize {
        match self {
            Book::Zip { pages, .. } => pages.len(),
            Book::Mem(p) => p.len(),
            Book::Folder(p) => p.len(),
            Book::Pdf(p) => p.page_count(),
        }
    }

    /// Raw encoded bytes of an image page (not available for PDF).
    pub fn page_bytes(&mut self, i: usize) -> Result<Vec<u8>, String> {
        match self {
            Book::Zip { zip, pages } => {
                let name = pages.get(i).ok_or("page out of range")?;
                let mut f = zip.by_name(name).map_err(|e| e.to_string())?;
                let mut buf = Vec::with_capacity(f.size() as usize);
                f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
                Ok(buf)
            }
            Book::Mem(p) => p.get(i).cloned().ok_or_else(|| "page out of range".into()),
            Book::Folder(p) => std::fs::read(p.get(i).ok_or("page out of range")?).map_err(|e| e.to_string()),
            Book::Pdf(_) => Err("PDF pages have no image bytes".into()),
        }
    }

    /// Decoded page, scaled down so its height is at most `max_h` (and no edge exceeds MAX_EDGE).
    pub fn page(&mut self, i: usize, max_h: u32) -> Result<image::RgbaImage, String> {
        let max_h = max_h.clamp(64, MAX_EDGE);
        if let Book::Pdf(p) = self {
            return p.render(i, max_h);
        }
        let bytes = self.page_bytes(i)?;
        let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
        Ok(fit(img, max_h).to_rgba8())
    }
}

fn fit(img: image::DynamicImage, max_h: u32) -> image::DynamicImage {
    let (w, h) = (img.width(), img.height());
    let scale = (max_h as f32 / h as f32).min(MAX_EDGE as f32 / w as f32);
    if scale >= 1.0 {
        return img;
    }
    let (nw, nh) = (((w as f32 * scale) as u32).max(1), ((h as f32 * scale) as u32).max(1));
    img.resize_exact(nw, nh, image::imageops::FilterType::Triangle)
}

fn local(path: &Path) -> Result<Box<dyn crate::remote::ReadSeek>, String> {
    Ok(Box::new(File::open(path).map_err(|e| e.to_string())?))
}

/// CBZ/EPUB over SMB or WebDAV are read in place. Anything else, or a server that can't send parts of files,
/// is read from a cached copy (fetched here if the caller hasn't already).
fn open_remote(url: &str) -> Result<Book, String> {
    if crate::remote::streamable(url) {
        let epub = url.to_ascii_lowercase().ends_with(".epub");
        if let Ok(book) = crate::remote::open(url).and_then(|src| if epub { epub::open(src) } else { open_zip(src) }).and_then(non_empty) {
            return Ok(book);
        }
    }
    Book::open(&crate::remote::cached(url, &mut |_, _| true)?)
}

fn non_empty(book: Book) -> Result<Book, String> {
    if book.page_count() == 0 { Err("no pages found".into()) } else { Ok(book) }
}

fn open_zip(src: Box<dyn crate::remote::ReadSeek>) -> Result<Book, String> {
    let zip = zip::ZipArchive::new(src).map_err(|e| e.to_string())?;
    let mut pages: Vec<String> = zip.file_names().filter_map(Result::ok).filter(|n| is_image(n)).map(|n| n.into_owned()).collect();
    pages.sort_by(|a, b| natural_cmp(a, b));
    Ok(Book::Zip { zip, pages })
}

fn open_rar(path: &Path) -> Result<Book, String> {
    let mut entries = Vec::new();
    let mut arc = unrar::Archive::new(path).open_for_processing().map_err(|e| e.to_string())?;
    while let Some(header) = arc.read_header().map_err(|e| e.to_string())? {
        let name = header.entry().filename.to_string_lossy().into_owned();
        arc = if header.entry().is_file() && is_image(&name) {
            let (data, rest) = header.read().map_err(|e| e.to_string())?;
            entries.push((name, data));
            rest
        } else {
            header.skip().map_err(|e| e.to_string())?
        };
    }
    entries.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    Ok(Book::Mem(entries.into_iter().map(|(_, d)| d).collect()))
}

fn open_folder(path: &Path) -> Result<Book, String> {
    let mut pages: Vec<PathBuf> = std::fs::read_dir(path)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && is_image(&p.to_string_lossy()))
        .collect();
    pages.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    Ok(Book::Folder(pages))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["p10.jpg", "p2.jpg", "P1.jpg", "p02b.jpg", "cover.jpg"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["cover.jpg", "P1.jpg", "p2.jpg", "p02b.jpg", "p10.jpg"]);
    }

    #[test]
    fn image_filter() {
        assert!(is_image("Batman 001/01.JPG"));
        assert!(!is_image("__MACOSX/._01.jpg"));
        assert!(!is_image("ComicInfo.xml"));
        assert!(!is_image(".thumb.png"));
    }
}
