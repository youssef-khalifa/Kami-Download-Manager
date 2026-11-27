<#
.SYNOPSIS
    Draws the Sluice mark and writes the app and extension icons.

.DESCRIPTION
    Original artwork, drawn as vectors at every size so small icons stay sharp:
    a down arrow passing between two gate posts onto a line, on a teal tile.

    Writes
      app\src-tauri\icons\icon.ico          16, 24, 32, 48, 64, 128 and 256 px (PNG entries)
      app\src-tauri\icons\32x32.png, 128x128.png, 128x128@2x.png   (listed in tauri.conf.json)
      extension\icons\16.png, 32.png, 48.png, 128.png

    Run from any folder:
      powershell -ExecutionPolicy Bypass -File scripts\make-icon.ps1
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$root = Split-Path -Parent $PSScriptRoot
$appIcons = Join-Path $root 'app\src-tauri\icons'
$extensionIcons = Join-Path $root 'extension\icons'
New-Item -ItemType Directory -Force -Path $appIcons, $extensionIcons | Out-Null

function New-RoundedRectangle {
    param([float]$X, [float]$Y, [float]$Width, [float]$Height, [float]$Radius)
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $Radius * 2
    $path.AddArc($X, $Y, $d, $d, 180, 90)
    $path.AddArc($X + $Width - $d, $Y, $d, $d, 270, 90)
    $path.AddArc($X + $Width - $d, $Y + $Height - $d, $d, $d, 0, 90)
    $path.AddArc($X, $Y + $Height - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    return $path
}

function New-Point {
    param([float]$X, [float]$Y)
    return New-Object System.Drawing.PointF($X, $Y)
}

# Draws the mark on a 1024-unit grid, scaled to $Size pixels.
function New-Mark {
    param([int]$Size)
    $bitmap = New-Object System.Drawing.Bitmap($Size, $Size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
        $graphics.Clear([System.Drawing.Color]::Transparent)
        $scale = $Size / 1024.0
        $graphics.ScaleTransform($scale, $scale)

        $top = [System.Drawing.Color]::FromArgb(255, 21, 151, 184)
        $bottom = [System.Drawing.Color]::FromArgb(255, 11, 88, 116)
        $tile = New-Object System.Drawing.Drawing2D.LinearGradientBrush((New-Point 0 64), (New-Point 0 960), $top, $bottom)
        $graphics.FillPath($tile, (New-RoundedRectangle 64 64 896 896 200))

        $white = New-Object System.Drawing.SolidBrush([System.Drawing.Color]::White)
        $graphics.FillPath($white, (New-RoundedRectangle 232 232 88 520 44))   # left post
        $graphics.FillPath($white, (New-RoundedRectangle 704 232 88 520 44))   # right post
        $graphics.FillPath($white, (New-RoundedRectangle 452 232 120 360 40))  # arrow shaft
        $head = [System.Drawing.PointF[]]@((New-Point 352 540), (New-Point 672 540), (New-Point 512 720))
        $graphics.FillPolygon($white, $head)                                    # arrow head
        $graphics.FillPath($white, (New-RoundedRectangle 232 790 560 64 32))   # the line it lands on
    }
    finally {
        $graphics.Dispose()
    }
    return $bitmap
}

function Get-PngBytes {
    param([int]$Size)
    $bitmap = New-Mark -Size $Size
    $stream = New-Object System.IO.MemoryStream
    try {
        $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
        return , $stream.ToArray()
    }
    finally {
        $bitmap.Dispose()
        $stream.Dispose()
    }
}

function Write-Png {
    param([string]$Path, [int]$Size)
    [System.IO.File]::WriteAllBytes($Path, (Get-PngBytes -Size $Size))
}

# ICO with PNG-compressed entries (supported since Windows Vista).
function Write-Ico {
    param([string]$Path, [int[]]$Sizes)
    $images = @()
    foreach ($size in $Sizes) {
        $images += , @($size, (Get-PngBytes -Size $size))
    }
    $out = New-Object System.IO.MemoryStream
    $writer = New-Object System.IO.BinaryWriter($out)
    try {
        $writer.Write([UInt16]0)               # reserved
        $writer.Write([UInt16]1)               # type: icon
        $writer.Write([UInt16]$images.Count)
        $offset = 6 + 16 * $images.Count
        foreach ($image in $images) {
            $size = [int]$image[0]
            $bytes = [byte[]]$image[1]
            $dimension = if ($size -ge 256) { 0 } else { $size }
            $writer.Write([Byte]$dimension)    # width (0 means 256)
            $writer.Write([Byte]$dimension)    # height
            $writer.Write([Byte]0)             # palette size
            $writer.Write([Byte]0)             # reserved
            $writer.Write([UInt16]1)           # colour planes
            $writer.Write([UInt16]32)          # bits per pixel
            $writer.Write([UInt32]$bytes.Length)
            $writer.Write([UInt32]$offset)
            $offset += $bytes.Length
        }
        foreach ($image in $images) {
            $writer.Write([byte[]]$image[1])
        }
        $writer.Flush()
        [System.IO.File]::WriteAllBytes($Path, $out.ToArray())
    }
    finally {
        $writer.Dispose()
    }
}

Write-Ico -Path (Join-Path $appIcons 'icon.ico') -Sizes @(16, 24, 32, 48, 64, 128, 256)
Write-Png -Path (Join-Path $appIcons '32x32.png') -Size 32
Write-Png -Path (Join-Path $appIcons '128x128.png') -Size 128
Write-Png -Path (Join-Path $appIcons '128x128@2x.png') -Size 256
foreach ($size in @(16, 32, 48, 128)) {
    Write-Png -Path (Join-Path $extensionIcons "$size.png") -Size $size
}
Write-Output "Icons written to $appIcons and $extensionIcons"
