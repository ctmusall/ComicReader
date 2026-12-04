# Build every platform on this PC and publish a GitHub release, without GitHub Actions.
#   1. Bump `version` in Cargo.toml, run `cargo build`, commit on main.
#   2. ./release.ps1              (builds, tags vX.Y.Z, pushes, publishes the release)
#      ./release.ps1 -NoPublish   (builds into dist\release only)
# Needs what build-windows.ps1 and build-android.ps1 need; in WSL (-Distro, default Debian) also libasound2-dev and
# pkg-config for the Linux build; the Android release key in -KeyDir; gh logged in. The key's password comes from
# $env:ANDROID_KEYSTORE_PASSWORD, else it is asked for.
param([string]$Distro = "Debian", [string]$KeyDir = "$env:USERPROFILE\PanelPeeper-signing", [switch]$NoPublish)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$tag = "v$version"
if (-not $NoPublish) {
    if (git status --porcelain) { throw "Commit your changes first: the release is built from the committed tree." }
    if (gh release view $tag 2>$null) { throw "$tag is already released: bump the version in Cargo.toml." }
}
$out = "dist\release"
Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue
New-Item -ItemType Directory $out | Out-Null

# Windows: installer and portable zip.
cargo test --locked
if ($LASTEXITCODE -ne 0) { throw "tests failed" }
./build-windows.ps1
Copy-Item dist\windows\PanelPeeper-setup-x64.exe "$out\PanelPeeper-windows-x64-setup.exe"
$pkg = Join-Path ([IO.Path]::GetTempPath()) "panelpeeper-zip"
Remove-Item -Recurse -Force $pkg -ErrorAction SilentlyContinue
New-Item -ItemType Directory $pkg | Out-Null
Copy-Item dist\windows\app\*, README.md $pkg
Compress-Archive -Path "$pkg\*" -DestinationPath "$out\PanelPeeper-windows-x64.zip"
Remove-Item -Recurse -Force $pkg

# Android, signed with the release key so it installs over earlier releases. versionCode must grow with every release:
# 0.8.3 gives 803, above the last CI-built one (103).
$password = $env:ANDROID_KEYSTORE_PASSWORD
if (-not $password) { $password = [Net.NetworkCredential]::new("", (Read-Host "Android key password" -AsSecureString)).Password }
$parts = $version.Split(".") | ForEach-Object { [int]$_ }
$env:ANDROID_KEYSTORE = "$KeyDir\panelpeeper-release.jks"
$env:ANDROID_KEY_ALIAS = "panelpeeper"
$env:ANDROID_KEYSTORE_PASSWORD = $password
$env:VERSION_NAME = $version
$env:VERSION_CODE = $parts[0] * 10000 + $parts[1] * 100 + $parts[2]
try {
    ./build-android.ps1 -Distro $Distro
} finally {
    "ANDROID_KEYSTORE", "ANDROID_KEY_ALIAS", "ANDROID_KEYSTORE_PASSWORD", "VERSION_NAME", "VERSION_CODE" | ForEach-Object { Remove-Item "env:$_" }
}
Copy-Item dist\android\PanelPeeper.apk "$out\PanelPeeper-android-arm64.apk"

# Linux, built in WSL: binary, pdfium, install.sh, packed the way the in-app updater unpacks it.
$repo = "/mnt/" + $PSScriptRoot.Substring(0, 1).ToLower() + ($PSScriptRoot.Substring(2) -replace '\\', '/')
$linux = @'
set -e
cd "$1"
cargo build --release --locked --target-dir ~/.cache/comicreader-linux
t=$(mktemp -d)
mkdir -p "$t/PanelPeeper" "$t/pdfium"
curl -sSfL https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-linux-x64.tgz | tar -xz -C "$t/pdfium"
cp ~/.cache/comicreader-linux/release/PanelPeeper README.md assets/icon.png installer/linux/install.sh installer/linux/panelpeeper.desktop "$t/pdfium/lib/libpdfium.so" "$t/PanelPeeper/"
chmod +x "$t/PanelPeeper/PanelPeeper" "$t/PanelPeeper/install.sh"
tar -czf dist/release/PanelPeeper-linux-x64.tar.gz -C "$t" PanelPeeper
rm -rf "$t"
'@
wsl -d $Distro --exec bash -lc $linux bash $repo
if ($LASTEXITCODE -ne 0) { throw "Linux build failed" }

Get-ChildItem $out | Format-Table Name, Length
if ($NoPublish) { return }
git tag $tag
git push origin HEAD $tag
gh release create $tag --verify-tag --generate-notes (Get-ChildItem $out).FullName
if ($LASTEXITCODE -ne 0) { throw "gh release create failed" }
Write-Host "Released $tag"
