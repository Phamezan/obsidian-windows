<#
.SYNOPSIS
    Builds and installs ObsidianTab, ObsidianMon, and the Obsidian YASB theme.
#>
param(
    [switch]$SkipStartup
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$userHome = $env:USERPROFILE
$userHomeEsc = $userHome -replace '\\', '\\'

Write-Host "`n[1/4] Building ObsidianTab (Rust + Direct2D)..." -ForegroundColor Cyan
cargo build --release --manifest-path (Join-Path $root 'obsidian-tab\Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw "Failed to build ObsidianTab" }

Write-Host "`n[2/4] Building ObsidianMon (Rust + Direct2D)..." -ForegroundColor Cyan
cargo build --release --manifest-path (Join-Path $root 'obsidian-mon\Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw "Failed to build ObsidianMon" }

Write-Host "`n[3/4] Deploying binaries and YASB theme..." -ForegroundColor Cyan
Get-Process ObsidianTab, ObsidianMon -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 300

$tabBin = Join-Path $userHome '.config\obsidian-tab\bin'
$monBin = Join-Path $userHome '.config\obsidian-mon\bin'
$yasbDir = Join-Path $userHome '.config\yasb'
$wpDir = Join-Path $userHome 'Pictures\Wallpapers'

New-Item -ItemType Directory -Force -Path $tabBin, $monBin, $yasbDir, $wpDir | Out-Null

Copy-Item (Join-Path $root 'obsidian-tab\target\release\ObsidianTab.exe') (Join-Path $tabBin 'ObsidianTab.exe') -Force
Copy-Item (Join-Path $root 'obsidian-mon\target\release\ObsidianMon.exe') (Join-Path $monBin 'ObsidianMon.exe') -Force

# Backup existing YASB config if present
if (Test-Path (Join-Path $yasbDir 'config.yaml')) {
    $bakDir = Join-Path $yasbDir 'backup'
    New-Item -ItemType Directory -Force -Path $bakDir | Out-Null
    Copy-Item (Join-Path $yasbDir 'config.yaml') (Join-Path $bakDir 'config.yaml.bak') -Force
    if (Test-Path (Join-Path $yasbDir 'styles.css')) {
        Copy-Item (Join-Path $yasbDir 'styles.css') (Join-Path $bakDir 'styles.css.bak') -Force
    }
}

$cfg = Get-Content (Join-Path $root 'yasb\config.yaml') -Raw
$cfg = $cfg.Replace('{{USERPROFILE_ESC}}', $userHomeEsc).Replace('{{USERPROFILE}}', $userHome)
Set-Content -Path (Join-Path $yasbDir 'config.yaml') -Value $cfg -Encoding UTF8 -NoNewline
Copy-Item (Join-Path $root 'yasb\styles.css') (Join-Path $yasbDir 'styles.css') -Force

if (-not $SkipStartup) {
    Write-Host "`n[4/4] Adding Startup shortcuts..." -ForegroundColor Cyan
    $startup = [Environment]::GetFolderPath('Startup')
    $ws = New-Object -ComObject WScript.Shell

    $sc = $ws.CreateShortcut((Join-Path $startup 'ObsidianTab.lnk'))
    $sc.TargetPath = Join-Path $tabBin 'ObsidianTab.exe'
    $sc.WorkingDirectory = $tabBin
    $sc.Description = 'ObsidianTab - Obsidian Alt+Tab Switcher & Fullscreen YASB Guard'
    $sc.Save()

    if (Test-Path 'C:\Program Files\YASB\yasb.exe') {
        $sY = $ws.CreateShortcut((Join-Path $startup 'YASB.lnk'))
        $sY.TargetPath = 'C:\Program Files\YASB\yasb.exe'
        $sY.WorkingDirectory = 'C:\Program Files\YASB'
        $sY.Save()
    }
    if (Test-Path 'C:\Program Files\thide\bin\thide.exe') {
        $sT = $ws.CreateShortcut((Join-Path $startup 'THide.lnk'))
        $sT.TargetPath = 'C:\Program Files\thide\bin\thide.exe'
        $sT.WorkingDirectory = 'C:\Program Files\thide\bin'
        $sT.Save()
    }
}

Write-Host "`nDone! Launch ObsidianTab:" -ForegroundColor Green
Write-Host "  $tabBin\ObsidianTab.exe"
Write-Host "And reload YASB (if running): yasbc reload`n"
