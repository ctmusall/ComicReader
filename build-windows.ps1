# Build the Windows release and its installer: dist\windows\PanelPeeper-setup-x64.exe.
# Needs Inno Setup 6 (winget install JRSoftware.InnoSetup). Bundles pdfium.dll (PDF support) from
# github.com/bblanchon/pdfium-binaries unless -NoPdfium.
param([switch]$NoPdfium)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

$app = "dist\windows\app"
New-Item -ItemType Directory -Force $app | Out-Null
Copy-Item target\release\PanelPeeper.exe $app -Force

if (-not $NoPdfium -and -not (Test-Path "$app\pdfium.dll")) {
    # ponytail: latest pdfium build, unpinned; pin a chromium/NNNN tag if a release ever breaks pdfium-render.
    $tgz = Join-Path $env:TEMP "pdfium-win-x64.tgz"
    $out = Join-Path $env:TEMP "pdfium-win-x64"
    Invoke-WebRequest "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-win-x64.tgz" -OutFile $tgz
    New-Item -ItemType Directory -Force $out | Out-Null
    tar -xzf $tgz -C $out
    if ($LASTEXITCODE -ne 0) { throw "could not unpack pdfium" }
    Copy-Item "$out\bin\pdfium.dll" $app -Force
}

$iscc = @(
    (Get-Command iscc -ErrorAction SilentlyContinue).Source,
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 not found. Install it: winget install JRSoftware.InnoSetup" }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
& $iscc /Q "/DAppVersion=$version" "/DSourceDir=$PSScriptRoot\$app" installer\PanelPeeper.iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
Write-Host "Built $PSScriptRoot\dist\windows\PanelPeeper-setup-x64.exe"
