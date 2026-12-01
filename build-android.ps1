# Build the Android arm64 APK into dist\android\ComicReader.apk.
# Needs: rustup target aarch64-linux-android, cargo-ndk (cargo install cargo-ndk), the Android NDK (ANDROID_NDK_HOME),
# the Android SDK (ANDROID_HOME) with platform 35, JDK 17+, and Gradle 8.9+ on PATH. Runs the same on Linux CI with pwsh.
$ErrorActionPreference = "Stop"
$jniLibs = Join-Path $PSScriptRoot "android/app/src/main/jniLibs"
$abiDir = Join-Path $jniLibs "arm64-v8a"
New-Item -ItemType Directory -Force $abiDir | Out-Null

Push-Location $PSScriptRoot
try {
    # Built as a cdylib only here, so desktop builds don't also produce a DLL.
    cargo ndk -t arm64-v8a --platform 30 -o $jniLibs rustc --lib --release --crate-type cdylib
    if ($LASTEXITCODE -ne 0) { throw "cargo ndk failed" }

    # PDF support: pdfium from bblanchon/pdfium-binaries, loaded by name at run time.
    $pdfium = Join-Path $abiDir "libpdfium.so"
    if (-not (Test-Path $pdfium)) {
        $tmp = Join-Path ([IO.Path]::GetTempPath()) "pdfium-android-$(Get-Random)"
        New-Item -ItemType Directory $tmp | Out-Null
        Invoke-WebRequest "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-android-arm64.tgz" -OutFile "$tmp/pdfium.tgz"
        tar -xzf "$tmp/pdfium.tgz" -C $tmp
        Copy-Item "$tmp/lib/libpdfium.so" $pdfium
        Remove-Item -Recurse -Force $tmp
    }

    Push-Location android
    try {
        gradle assembleRelease --no-daemon
        if ($LASTEXITCODE -ne 0) { throw "gradle failed" }
    } finally { Pop-Location }

    New-Item -ItemType Directory -Force dist/android | Out-Null
    Copy-Item android/app/build/outputs/apk/release/app-release.apk dist/android/ComicReader.apk
    Write-Host "Built $PSScriptRoot/dist/android/ComicReader.apk"
} finally { Pop-Location }
