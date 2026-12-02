//! Scanning book files for the library: metadata, page count and a cover thumbnail.
//! Runs on worker threads; results go back to the UI thread for the DB insert.

use crate::formats::{is_book, Book};
use crate::meta::ComicInfo;
use std::path::{Path, PathBuf};

pub struct ImportItem {
    pub path: PathBuf,
    pub format: String,
    pub info: ComicInfo,
    pub cover_jpg: Option<Vec<u8>>,
}

pub const COVER_H: u32 = 360;

pub fn scan(path: &Path) -> Result<ImportItem, String> {
    let format = if path.is_dir() {
        "folder".to_string()
    } else {
        path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
    };
    let from_name = ComicInfo::from_filename(path);
    // A network book that can't be streamed would have to be fetched whole: page count and cover wait until it's read.
    let remote = path.to_str().is_some_and(crate::remote::is_remote);
    if remote && !path.to_str().is_some_and(crate::remote::streamable) {
        return Ok(ImportItem { path: path.to_path_buf(), format, info: from_name, cover_jpg: None });
    }
    let mut book = Book::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut info = book.comic_info().unwrap_or_else(|| from_name.clone());
    if info.title.is_empty() {
        info.title = from_name.title;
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
