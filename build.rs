// Windows: embed assets/icon.ico so Explorer, the taskbar and shortcuts show the app icon.
fn main() {
    println!("cargo:rerun-if-changed=assets/comicreader.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/comicreader.rc", embed_resource::NONE).manifest_required().unwrap();
    }
}
