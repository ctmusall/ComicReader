# Regenerates assets/icon.png (256 px, window icon) and assets/icon.ico (16-256 px, exe and installer icon).
# Windows only (System.Drawing). Run from anywhere: pwsh assets/make-icon.ps1
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
$dir = $PSScriptRoot

function New-IconBitmap([int]$size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = "AntiAlias"
    $g.TextRenderingHint = "AntiAliasGridFit"
    $s = $size / 256.0

    # Rounded square with a warm comic-book gradient.
    $r = 56 * $s; $m = 8 * $s; $w = $size - 2 * $m
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $path.AddArc($m, $m, $r, $r, 180, 90)
    $path.AddArc($m + $w - $r, $m, $r, $r, 270, 90)
    $path.AddArc($m + $w - $r, $m + $w - $r, $r, $r, 0, 90)
    $path.AddArc($m, $m + $w - $r, $r, $r, 90, 90)
    $path.CloseFigure()
    $bg = New-Object System.Drawing.Drawing2D.LinearGradientBrush ([System.Drawing.PointF]::new(0, 0)), ([System.Drawing.PointF]::new($size, $size)),
        ([System.Drawing.Color]::FromArgb(255, 255, 94, 58)), ([System.Drawing.Color]::FromArgb(255, 196, 30, 92))
    $g.FillPath($bg, $path)

    # Speech bubble with a tail, outlined in near-black like comic lettering.
    $bubble = New-Object System.Drawing.Drawing2D.GraphicsPath
    $bubble.AddEllipse(36 * $s, 44 * $s, 184 * $s, 140 * $s)
    $tail = New-Object System.Drawing.Drawing2D.GraphicsPath
    $tail.AddPolygon([System.Drawing.PointF[]]@(
        [System.Drawing.PointF]::new(78 * $s, 160 * $s),
        [System.Drawing.PointF]::new(58 * $s, 218 * $s),
        [System.Drawing.PointF]::new(122 * $s, 176 * $s)))
    $ink = [System.Drawing.Color]::FromArgb(255, 28, 20, 36)
    $pen = New-Object System.Drawing.Pen $ink, ([Math]::Max(1.5, 9 * $s))
    $pen.LineJoin = "Round"
    $g.FillPath([System.Drawing.Brushes]::White, $tail)
    $g.DrawPath($pen, $tail)
    $g.FillPath([System.Drawing.Brushes]::White, $bubble)
    $g.DrawPath($pen, $bubble)
    # Cover the tail's join so bubble and tail read as one shape.
    $g.FillEllipse([System.Drawing.Brushes]::White, 70 * $s, 120 * $s, 70 * $s, 50 * $s)

    # "PP" lettering (dropped at tiny sizes, where it would only be noise).
    if ($size -ge 32) {
        $font = New-Object System.Drawing.Font "Arial Black", (68 * $s), ([System.Drawing.FontStyle]::Bold), ([System.Drawing.GraphicsUnit]::Pixel)
        $fmt = New-Object System.Drawing.StringFormat
        $fmt.Alignment = "Center"; $fmt.LineAlignment = "Center"
        $brush = New-Object System.Drawing.SolidBrush $ink
        $g.DrawString("PP", $font, $brush, [System.Drawing.RectangleF]::new(36 * $s, 50 * $s, 184 * $s, 130 * $s), $fmt)
    }
    $g.Dispose()
    return $bmp
}

$pngs = @()
foreach ($size in 16, 24, 32, 48, 64, 128, 256) {
    $bmp = New-IconBitmap $size
    $file = Join-Path $env:TEMP "panelpeeper-icon-$size.png"
    $bmp.Save($file, [System.Drawing.Imaging.ImageFormat]::Png)
    if ($size -eq 256) { Copy-Item $file (Join-Path $dir "icon.png") }
    $pngs += $file
    $bmp.Dispose()
}

# ICO with PNG-compressed entries (supported since Windows Vista).
$out = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter $out
$bw.Write([UInt16]0); $bw.Write([UInt16]1); $bw.Write([UInt16]$pngs.Count)
$offset = 6 + 16 * $pngs.Count
$datas = $pngs | ForEach-Object { , [System.IO.File]::ReadAllBytes($_) }
for ($i = 0; $i -lt $pngs.Count; $i++) {
    $size = [int]([regex]::Match($pngs[$i], '(\d+)\.png$').Groups[1].Value)
    $dim = if ($size -ge 256) { 0 } else { $size }
    $bw.Write([byte]$dim); $bw.Write([byte]$dim); $bw.Write([byte]0); $bw.Write([byte]0)
    $bw.Write([UInt16]1); $bw.Write([UInt16]32)
    $bw.Write([UInt32]$datas[$i].Length); $bw.Write([UInt32]$offset)
    $offset += $datas[$i].Length
}
foreach ($d in $datas) { $bw.Write($d) }
[System.IO.File]::WriteAllBytes((Join-Path $dir "icon.ico"), $out.ToArray())
$pngs | Remove-Item
Write-Host "Wrote $dir\icon.png and $dir\icon.ico"
