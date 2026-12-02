#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    let icon = image::load_from_memory(include_bytes!("../assets/icon.png")).map(|i| i.to_rgba8()).ok().map(|i| egui::IconData {
        width: i.width(),
        height: i.height(),
        rgba: i.into_raw(),
    });
    // app_id matches installer/linux/comicreader.desktop, so Wayland docks show the right icon.
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("ComicReader")
        .with_app_id("comicreader")
        .with_inner_size([1280.0, 860.0])
        .with_min_inner_size([480.0, 400.0]);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    // `ComicReader <file>` (or "Open with") adds the file to the library and opens it.
    let open = if comicreader::MOBILE { None } else { std::env::args_os().nth(1).map(Into::into) };
    comicreader::run(options, open)
}
