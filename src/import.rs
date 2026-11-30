//! Scanning book files for the library: metadata, page count and a cover thumbnail.
//! Runs on worker threads; results go back to the UI thread for the DB insert.

use crate::formats::{is_book, Book};
use crate::meta::{self, ComicInfo};
use std::path::{Path, PathBuf};

pub struct ImportItem {
    pub path: PathBuf,
    pub format: String,
    pub info: ComicInfo,
    pub cover_jpg: Option<Vec<u8>>,
}

pub const COVER_H: u32 = 360;

pub fn scan(path: &Path) -> Result<ImportItem, String> {
    let mut book = Book::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let format = if path.is_dir() {
        "folder".to_string()
    } else {
        path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
    };
    let mut info = meta::read_from_zip(path).unwrap_or_else(|| ComicInfo::from_filename(path));
    if info.title.is_empty() {
        info.title = ComicInfo::from_filename(path).title;
    }
    info.page_count = book.page_count();
    let cover_jpg = book.page(0, COVER_H).ok().and_then(|img| thumbnail_jpg(&img));
    Ok(ImportItem { path: path.to_path_buf(), format, info, cover_jpg })
}

pub fn thumbnail_jpg(img: &image::RgbaImage) -> Option<Vec<u8>> {
    let rgb = image::DynamicImage::ImageRgba8(img.clone()).thumbnail(COVER_H, COVER_H).to_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    rgb.write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
    Some(out.into_inner())
}

/// Every book file under `dir` (recursive). A folder of loose images counts as one book.
pub fn find_books(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    let mut has_images = false;
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(find_books(&p));
        } else if is_book(&p) {
            out.push(p);
        } else if crate::formats::is_image(&p.to_string_lossy()) {
            has_images = true;
        }
    }
    if has_images {
        out.push(dir.to_path_buf());
    }
    out
}
