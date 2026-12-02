#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    let icon = image::load_from_memory(include_bytes!("../assets/icon.png")).map(|i| i.to_rgba8()).ok().map(|i| egui::IconData {
        width: i.width(),
        height: i.height(),
        rgba: i.into_raw(),
    });
    // app_id matches installer/linux/panelpeeper.desktop, so Wayland docks show the right icon.
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Panel Peeper")
        .with_app_id("panelpeeper")
        .with_inner_size([1280.0, 860.0])
        .with_min_inner_size([480.0, 400.0]);
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    // Windows: render through DX12. A Vulkan swapchain can take exclusive control of a full-screen window, and
    // the touch keyboard (or any overlay) then forces a mode switch that flashes black. DX12's flip model hands
    // over to desktop composition without that. `WGPU_BACKEND=vulkan` still overrides.
    #[cfg(windows)]
    if std::env::var_os("WGPU_BACKEND").is_none()
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup
    {
        setup.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
    }
    // `PanelPeeper <file>` (or "Open with") adds the file to the library and opens it.
    let open = if comicreader::MOBILE { None } else { std::env::args_os().nth(1).map(Into::into) };
    comicreader::run(options, open)
}
