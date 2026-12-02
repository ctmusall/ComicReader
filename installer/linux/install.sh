#!/bin/sh
# Install ComicReader for the current user (no root): ./install.sh
# Remove it again:                                       ./install.sh --uninstall
# Your library (~/.local/share/ComicReader) and ~/Comics are never touched.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
data=${XDG_DATA_HOME:-$HOME/.local/share}
app_dir=$data/comicreader-app
bin_dir=$HOME/.local/bin
icon=$data/icons/hicolor/256x256/apps/comicreader.png
desktop=$data/applications/comicreader.desktop

refresh() {
    command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$data/applications" || true
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -rf "$app_dir"
    rm -f "$bin_dir/ComicReader" "$icon" "$desktop"
    refresh
    echo "ComicReader removed. Your library in $data/ComicReader was kept."
    exit 0
fi

[ -x "$here/ComicReader" ] || { echo "ComicReader binary not found next to install.sh" >&2; exit 1; }

# Binary and libpdfium.so stay together (the app looks for pdfium next to its real path);
# ~/.local/bin gets a symlink so `ComicReader` works from a terminal.
mkdir -p "$app_dir" "$bin_dir" "$(dirname "$icon")" "$(dirname "$desktop")"
cp "$here/ComicReader" "$app_dir/ComicReader"
chmod 755 "$app_dir/ComicReader"
[ -f "$here/libpdfium.so" ] && cp "$here/libpdfium.so" "$app_dir/"
ln -sf "$app_dir/ComicReader" "$bin_dir/ComicReader"
cp "$here/icon.png" "$icon"
# Absolute Exec path: ~/.local/bin is not on PATH for every desktop session.
sed "s|^Exec=ComicReader|Exec=\"$app_dir/ComicReader\"|" "$here/comicreader.desktop" > "$desktop"
refresh

echo "ComicReader installed. Find it in your applications menu, or run: $bin_dir/ComicReader"
case ":$PATH:" in *":$bin_dir:"*) ;; *) echo "Note: $bin_dir is not on your PATH." ;; esac
