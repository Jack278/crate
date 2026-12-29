# Draws the icon for each Crate program into images\icons.
#
# Only needed after changing a drawing here, because the results are committed.
# Uses nothing beyond Windows itself. Run it with Windows PowerShell:
#
#   powershell -ExecutionPolicy Bypass -File scripts\icons.ps1

param([string] $Out = "$PSScriptRoot\..\images\icons")

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

function Get-Color([string] $hex) { [Drawing.ColorTranslator]::FromHtml($hex) }

function New-RoundedPath($x, $y, $w, $h, $r) {
    $path = New-Object Drawing.Drawing2D.GraphicsPath
    $d = 2 * $r
    $path.AddArc($x, $y, $d, $d, 180, 90)
    $path.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $path.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $path.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $path.CloseFigure()
    $path
}

function Add-Box($g, $brush, $x, $y, $w, $h, $r) {
    $g.FillPath($brush, (New-RoundedPath $x $y $w $h $r))
}

function New-Pen($color, $width) {
    $pen = New-Object Drawing.Pen $color, $width
    $pen.StartCap = $pen.EndCap = "Round"
    $pen.LineJoin = "Round"
    $pen
}

function New-Points([single[]] $xy) {
    $points = for ($i = 0; $i -lt $xy.Count; $i += 2) { New-Object Drawing.PointF $xy[$i], $xy[$i + 1] }
    , [Drawing.PointF[]] $points
}

$white = New-Object Drawing.SolidBrush ([Drawing.Color]::White)

# Every drawing is 256 units square. `Tile` holds the two background colours.
$icons = [ordered]@{
    # The logo, without the rivets, which are too small to see.
    shell    = @{ Tile = $null; Draw = {
        param($g)
        $top = 32
        foreach ($wood in "#fb8a2e", "#ea6a1c", "#d9560f") {
            Add-Box $g (New-Object Drawing.SolidBrush (Get-Color $wood)) 8 $top 240 56 14
            $top += 68
        }
        $post = New-Object Drawing.SolidBrush (Get-Color "#7c2d12")
        Add-Box $g $post 40 12 36 232 12
        Add-Box $g $post 180 12 36 232 12
    } }
    # A screen with a solid bar along the bottom.
    taskbar  = @{ Tile = "#3b82f6", "#1d4ed8"; Draw = {
        param($g)
        $g.DrawPath((New-Pen "White" 18), (New-RoundedPath 49 57 158 142 16))
        $g.FillRectangle($white, 49, 150, 158, 49)
    } }
    # A magnifying glass.
    launcher = @{ Tile = "#a855f7", "#7e22ce"; Draw = {
        param($g)
        $g.DrawEllipse((New-Pen "White" 24), 58, 58, 104, 104)
        $g.DrawLine((New-Pen "White" 30), 152, 152, 196, 196)
    } }
    # A picture: hills under a sun.
    desktop  = @{ Tile = "#22c55e", "#15803d"; Draw = {
        param($g)
        $g.FillEllipse($white, 158, 50, 46, 46)
        $hills = New-Points 44, 196, 104, 92, 146, 156, 168, 130, 212, 196
        $g.FillPolygon($white, $hills)
        $g.DrawPolygon((New-Pen "White" 12), $hills)
    } }
    # A list of names.
    indexer  = @{ Tile = "#64748b", "#334155"; Draw = {
        param($g)
        foreach ($y in 56, 114, 172) {
            Add-Box $g $white 48 $y 30 28 8
            Add-Box $g $white 96 $y 112 28 8
        }
    } }
    # Three sliders.
    settings = @{ Tile = "#14b8a6", "#0f766e"; Draw = {
        param($g)
        foreach ($slider in @(72, 160), @(128, 92), @(184, 146)) {
            $y, $x = $slider
            $g.DrawLine((New-Pen "White" 16), 54, $y, 202, $y)
            $g.FillEllipse($white, ($x - 21), ($y - 21), 42, 42)
        }
    } }
    # A folder.
    files    = @{ Tile = "#fbbf24", "#d97706"; Draw = {
        param($g)
        Add-Box $g $white 48 62 82 60 14
        Add-Box $g $white 48 84 160 112 16
    } }
    # An arrow into a tray.
    setup    = @{ Tile = "#f97316", "#c2410c"; Draw = {
        param($g)
        $pen = New-Pen "White" 24
        $g.DrawLine($pen, 128, 52, 128, 142)
        $g.DrawLines($pen, (New-Points 88, 106, 128, 146, 168, 106))
        $g.DrawLines($pen, (New-Points 56, 160, 56, 200, 200, 200, 200, 160))
    } }
    # A pulse.
    probe    = @{ Tile = "#f43f5e", "#be123c"; Draw = {
        param($g)
        $g.DrawLines((New-Pen "White" 22), (New-Points 42, 134, 84, 134, 108, 66, 148, 194, 172, 134, 214, 134))
    } }
}

function New-Image($icon, [int] $size) {
    $bitmap = New-Object Drawing.Bitmap $size, $size, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = "AntiAlias"
    $g.PixelOffsetMode = "HighQuality"
    $g.ScaleTransform($size / 256, $size / 256)
    if ($icon.Tile) {
        $fill = New-Object Drawing.Drawing2D.LinearGradientBrush `
            (New-Object Drawing.Point 0, 0), (New-Object Drawing.Point 0, 256),
            (Get-Color $icon.Tile[0]), (Get-Color $icon.Tile[1])
        Add-Box $g $fill 8 8 240 240 52
    }
    & $icon.Draw $g
    $g.Dispose()
    $bitmap
}

# Small images are stored as plain pixels, which every program can read. The
# large one is a PNG to keep the file small.
function Get-ImageBytes($bitmap) {
    $stream = New-Object IO.MemoryStream
    $size = $bitmap.Width
    if ($size -ge 256) {
        $bitmap.Save($stream, [Drawing.Imaging.ImageFormat]::Png)
        return , $stream.ToArray()
    }
    $writer = New-Object IO.BinaryWriter $stream
    # The height counts the colours and the old 1-bit mask, which stays empty.
    foreach ($value in 40, $size, (2 * $size)) { $writer.Write([int] $value) }
    $writer.Write([int16] 1)
    $writer.Write([int16] 32)
    foreach ($value in 0, 0, 0, 0, 0, 0) { $writer.Write([int] $value) }
    for ($y = $size - 1; $y -ge 0; $y--) {
        for ($x = 0; $x -lt $size; $x++) { $writer.Write($bitmap.GetPixel($x, $y).ToArgb()) }
    }
    $writer.Write((New-Object byte[] ([int] [Math]::Ceiling($size / 32) * 4 * $size)))
    , $stream.ToArray()
}

$sizes = 16, 20, 24, 32, 40, 48, 64, 256
foreach ($name in $icons.Keys) {
    $images = foreach ($size in $sizes) { , (Get-ImageBytes (New-Image $icons[$name] $size)) }
    $file = [IO.File]::Create("$Out\$name.ico")
    $writer = New-Object IO.BinaryWriter $file
    foreach ($value in 0, 1, $sizes.Count) { $writer.Write([int16] $value) }
    $offset = 6 + 16 * $sizes.Count
    for ($i = 0; $i -lt $sizes.Count; $i++) {
        $side = [byte] ($sizes[$i] % 256) # 0 means 256
        $writer.Write([byte[]] ($side, $side, 0, 0))
        $writer.Write([int16] 1)
        $writer.Write([int16] 32)
        $writer.Write([int] $images[$i].Length)
        $writer.Write([int] $offset)
        $offset += $images[$i].Length
    }
    foreach ($image in $images) { $writer.Write([byte[]] $image) }
    $writer.Dispose()
    Write-Host "$name.ico"
}
