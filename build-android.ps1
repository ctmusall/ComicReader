# Build the Android APK into dist\android\ComicReader.apk: arm64 (phones) by default; -Abis x86_64 (or both)
# for the emulator.
# Needs: rustup targets aarch64-linux-android (and x86_64-linux-android for -Abis x86_64), cargo-ndk (cargo install cargo-ndk), the Android NDK (ANDROID_NDK_HOME),
# the Android SDK (ANDROID_HOME) with platform 35, JDK 17+, and Gradle 8.9+ on PATH. Runs the same on Linux CI with pwsh.
# On Windows the Rust part builds in WSL (unrar_sys's build script picks Windows sources from the host OS), with
# rustup's aarch64-linux-android target, cargo-ndk and a Linux NDK there ($ANDROID_NDK_HOME, default ~/android/android-ndk-r27c).
param([string]$Distro = "Debian", [string[]]$Abis = @("arm64-v8a"))
$ErrorActionPreference = "Stop"
$jniLibs = Join-Path $PSScriptRoot "android/app/src/main/jniLibs"

Push-Location $PSScriptRoot
try {
    # Built as a cdylib only here, so desktop builds don't also produce a DLL.
    $targets = ($Abis | ForEach-Object { "-t $_" }) -join " "
    $ndkArgs = "ndk $targets --platform 30 -o android/app/src/main/jniLibs rustc --lib --release --crate-type cdylib"
    if ($IsWindows -or $env:OS -eq "Windows_NT") {
        $repo = "/mnt/" + $PSScriptRoot.Substring(0, 1).ToLower() + ($PSScriptRoot.Substring(2) -replace '\\', '/')
        wsl -d $Distro -- bash -lc "cd '$repo' && ANDROID_NDK_HOME=`${ANDROID_NDK_HOME:-`$HOME/android/android-ndk-r27c} cargo $ndkArgs --target-dir ~/.cache/comicreader-android"
    } else {
        Invoke-Expression "cargo $ndkArgs"
    }
    if ($LASTEXITCODE -ne 0) { throw "cargo ndk failed" }

    # PDF support: pdfium from bblanchon/pdfium-binaries, loaded by name at run time.
    foreach ($abi in $Abis) {
        $pdfium = Join-Path $jniLibs "$abi/libpdfium.so"
        if (Test-Path $pdfium) { continue }
        $arch = @{ "arm64-v8a" = "arm64"; "x86_64" = "x64" }[$abi]
        $tmp = Join-Path ([IO.Path]::GetTempPath()) "pdfium-android-$(Get-Random)"
        New-Item -ItemType Directory $tmp | Out-Null
        Invoke-WebRequest "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-android-$arch.tgz" -OutFile "$tmp/pdfium.tgz"
        tar -xzf "$tmp/pdfium.tgz" -C $tmp
        Copy-Item "$tmp/lib/libpdfium.so" $pdfium
        Remove-Item -Recurse -Force $tmp
    }
    # Gradle packages every ABI folder in jniLibs: drop ones from earlier runs with other -Abis.
    Get-ChildItem $jniLibs -Directory | Where-Object Name -notin $Abis | Remove-Item -Recurse -Force

    Push-Location android
    try {
        gradle assembleRelease --no-daemon
        if ($LASTEXITCODE -ne 0) { throw "gradle failed" }
    } finally { Pop-Location }

    New-Item -ItemType Directory -Force dist/android | Out-Null
    Copy-Item android/app/build/outputs/apk/release/app-release.apk dist/android/ComicReader.apk
    Write-Host "Built $PSScriptRoot/dist/android/ComicReader.apk"
} finally { Pop-Location }
