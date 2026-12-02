# Build the Linux x86_64 release binary from Windows via WSL, then copy it to dist\linux\.
# Needs a WSL distro with Rust (rustup) and a C/C++ compiler (build-essential). Default distro: Debian.
param([string]$Distro = "Debian")
$ErrorActionPreference = "Stop"
# C:\x\y -> /mnt/c/x/y (wslpath mangles backslashes when called through wsl.exe).
$repo = "/mnt/" + $PSScriptRoot.Substring(0, 1).ToLower() + ($PSScriptRoot.Substring(2) -replace '\\', '/')
# Build outside /mnt/c: the Windows filesystem is slow from WSL and the target dirs must not mix.
wsl -d $Distro -- bash -lc "cd '$repo' && cargo build --release --target-dir ~/.cache/comicreader-target && mkdir -p dist/linux && cp ~/.cache/comicreader-target/release/PanelPeeper dist/linux/"
if ($LASTEXITCODE -ne 0) { throw "Linux build failed" }
Write-Host "Built $PSScriptRoot\dist\linux\PanelPeeper"
