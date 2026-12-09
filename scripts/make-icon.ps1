# Draws NovaDroid's own icon (a gradient tile with a four-point star) into assets\novadroid.ico.
Add-Type -AssemblyName System.Drawing
$repo = Split-Path -Parent $PSScriptRoot
$sizes = 16, 24, 32, 48, 64, 128, 256
$images = foreach ($size in $sizes) {
    $bitmap = New-Object System.Drawing.Bitmap $size, $size
    $g = [System.Drawing.Graphics]::FromImage($bitmap)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([System.Drawing.Color]::Transparent)
    $rect = New-Object System.Drawing.RectangleF 0, 0, $size, $size
    $path = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = [single]($size * 0.46)
    $path.AddArc(0, 0, $d, $d, 180, 90)
    $path.AddArc($size - $d - 0.5, 0, $d, $d, 270, 90)
    $path.AddArc($size - $d - 0.5, $size - $d - 0.5, $d, $d, 0, 90)
    $path.AddArc(0, $size - $d - 0.5, $d, $d, 90, 90)
    $path.CloseFigure()
    $brush = New-Object System.Drawing.Drawing2D.LinearGradientBrush $rect,
        ([System.Drawing.Color]::FromArgb(255, 124, 92, 255)), ([System.Drawing.Color]::FromArgb(255, 20, 184, 214)), 45.0
    $g.FillPath($brush, $path)
    $c = $size / 2.0
    $r = $size * 0.36
    $w = $size * 0.09
    $points = [System.Drawing.PointF[]]@(
        (New-Object System.Drawing.PointF $c, ($c - $r)), (New-Object System.Drawing.PointF ($c + $w), ($c - $w)),
        (New-Object System.Drawing.PointF ($c + $r), $c), (New-Object System.Drawing.PointF ($c + $w), ($c + $w)),
        (New-Object System.Drawing.PointF $c, ($c + $r)), (New-Object System.Drawing.PointF ($c - $w), ($c + $w)),
        (New-Object System.Drawing.PointF ($c - $r), $c), (New-Object System.Drawing.PointF ($c - $w), ($c - $w)))
    $g.FillPolygon([System.Drawing.Brushes]::White, $points)
    $g.Dispose()
    $stream = New-Object System.IO.MemoryStream
    $bitmap.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    $bitmap.Dispose()
    , $stream.ToArray()
}
$out = New-Object System.IO.MemoryStream
$writer = New-Object System.IO.BinaryWriter $out
$writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $dimension = if ($sizes[$i] -ge 256) { 0 } else { $sizes[$i] }
    $writer.Write([byte]$dimension); $writer.Write([byte]$dimension); $writer.Write([byte]0); $writer.Write([byte]0)
    $writer.Write([uint16]1); $writer.Write([uint16]32)
    $writer.Write([uint32]$images[$i].Length); $writer.Write([uint32]$offset)
    $offset += $images[$i].Length
}
foreach ($image in $images) { $writer.Write($image) }
[System.IO.File]::WriteAllBytes((Join-Path $repo 'assets\novadroid.ico'), $out.ToArray())
Write-Host "wrote assets\novadroid.ico ($($out.Length) bytes)"
