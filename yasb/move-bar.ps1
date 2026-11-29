# Moves the YASB bar between the top and bottom edge. YASB reloads itself when config.yaml changes.
$ErrorActionPreference = 'Stop'
$path = Join-Path $PSScriptRoot 'config.yaml'
$text = [IO.File]::ReadAllText($path)

$isBottom = $text -match '(?m)^\s+position: "bottom"\s*$'
if (-not $isBottom -and $text -notmatch '(?m)^\s+position: "top"\s*$') { throw 'Bar position not found in config.yaml' }

$swaps = if ($isBottom) {
    @('position: "bottom"', 'position: "top"'), @('direction: "up"', 'direction: "down"'),
    @('class_name: "yasb-bar"', 'class_name: "yasb-bar edge-top"'), @('\uE74A</td>', '\uE74B</td>'),
    @('Move Bar to Top', 'Move Bar to Bottom')
} else {
    @('position: "top"', 'position: "bottom"'), @('direction: "down"', 'direction: "up"'),
    @('class_name: "yasb-bar edge-top"', 'class_name: "yasb-bar"'), @('\uE74B</td>', '\uE74A</td>'),
    @('Move Bar to Bottom', 'Move Bar to Top')
}
foreach ($swap in $swaps) { $text = $text.Replace($swap[0], $swap[1]) }
[IO.File]::WriteAllText($path, $text)
