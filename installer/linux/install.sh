#!/bin/sh
# Install Panel Peeper for the current user (no root): ./install.sh
# Remove it again:                                        ./install.sh --uninstall
# Your library (~/.local/share/PanelPeeper) and ~/Comics are never touched.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
app_dir=$data/panelpeeper-app
bin_dir=$HOME/.local/bin
icon=$data/icons/hicolor/256x256/apps/panelpeeper.png
desktop=$data/applications/panelpeeper.desktop

refresh() {
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$data/applications" || true
}

# The app was called ComicReader before 0.7; its library folder is moved by the app itself.
remove_old() {
    rm -rf "$data/comicreader-app"
    rm -f "$bin_dir/ComicReader" "$data/icons/hicolor/256x256/apps/comicreader.png" "$data/applications/comicreader.desktop"
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -rf "$app_dir"
    rm -f "$bin_dir/PanelPeeper" "$icon" "$desktop"
    remove_old
    refresh
    echo "Panel Peeper removed. Your library in $data/PanelPeeper was kept."
    exit 0
fi

[ -x "$here/PanelPeeper" ] || { echo "PanelPeeper binary not found next to install.sh" >&2; exit 1; }

# Binary and libpdfium.so stay together (the app looks for pdfium next to its real path);
# ~/.local/bin gets a symlink so `PanelPeeper` works from a terminal.
remove_old
mkdir -p "$app_dir" "$bin_dir" "$(dirname "$icon")" "$(dirname "$desktop")"
# Copy then rename: overwriting a running binary in place fails ("Text file busy"), which the in-app updater would hit.
cp "$here/PanelPeeper" "$app_dir/PanelPeeper.new"
chmod 755 "$app_dir/PanelPeeper.new"
mv -f "$app_dir/PanelPeeper.new" "$app_dir/PanelPeeper"
if [ -f "$here/libpdfium.so" ]; then
    cp "$here/libpdfium.so" "$app_dir/libpdfium.so.new" && mv -f "$app_dir/libpdfium.so.new" "$app_dir/libpdfium.so"
fi
ln -sf "$app_dir/PanelPeeper" "$bin_dir/PanelPeeper"
cp "$here/icon.png" "$icon"
# Absolute Exec path: ~/.local/bin is not on PATH for every desktop session.
sed "s|^Exec=PanelPeeper|Exec=\"$app_dir/PanelPeeper\"|" "$here/panelpeeper.desktop" > "$desktop"
refresh

echo "Panel Peeper installed. Find it in your applications menu, or run: $bin_dir/PanelPeeper"
case ":$PATH:" in *":$bin_dir:"*) ;; *) echo "Note: $bin_dir is not on your PATH." ;; esac
