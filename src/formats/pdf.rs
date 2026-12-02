//! PDF via pdfium. Needs the pdfium library (`pdfium.dll` / `libpdfium.so`) next to the exe or on the system path; without it PDFs fail to open
//! with a clear message and everything else keeps working.

use pdfium_render::prelude::*;
use std::path::Path;
use std::sync::OnceLock;

pub const PDFIUM_LIB: &str = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };

fn pdfium() -> Option<&'static Pdfium> {
    static PDFIUM: OnceLock<Option<Pdfium>> = OnceLock::new();
    PDFIUM
        .get_or_init(|| {
            let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
            let bindings = Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path(&exe_dir))
                .or_else(|_| Pdfium::bind_to_system_library())
                .ok()?;
            Some(Pdfium::new(bindings))
        })
        .as_ref()
}

pub fn pdfium_available() -> bool {
    pdfium().is_some()
}

pub struct Pdf(PdfDocument<'static>);

impl Pdf {
    pub fn open(path: &Path) -> Result<Pdf, String> {
        let pdfium = pdfium().ok_or_else(|| format!("PDF support needs {PDFIUM_LIB} next to the Panel Peeper executable"))?;
        pdfium.load_pdf_from_file(path, None).map(Pdf).map_err(|e| e.to_string())
    }

    pub fn page_count(&self) -> usize {
        self.0.pages().len() as usize
    }

    pub fn render(&self, i: usize, max_h: u32) -> Result<image::RgbaImage, String> {
        let page = self.0.pages().get(i as _).map_err(|e| e.to_string())?;
        let config = PdfRenderConfig::new().set_target_height(max_h as _).set_maximum_width(4096);
        let bitmap = page.render_with_config(&config).map_err(|e| e.to_string())?;
        Ok(bitmap.as_image().map_err(|e| e.to_string())?.to_rgba8())
    }
}
