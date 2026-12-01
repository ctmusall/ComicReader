#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("ComicReader").with_inner_size([1280.0, 860.0]).with_min_inner_size([480.0, 400.0]),
        ..Default::default()
    };
    // `ComicReader <file>` (or "Open with") adds the file to the library and opens it.
    let open = if comicreader::MOBILE { None } else { std::env::args_os().nth(1).map(Into::into) };
    comicreader::run(options, open)
}
