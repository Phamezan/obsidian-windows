<#
.SYNOPSIS
    Installs prerequisites, builds ObsidianTab and ObsidianMon, and applies the Obsidian YASB theme.
.PARAMETER SkipStartup
    Do not add Startup shortcuts.
.PARAMETER SkipDependencies
    Do not install YASB, THide, the Nerd Font, or Rust.
#>
param(
    [switch]$SkipStartup,
    [switch]$SkipDependencies
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$userHome = $env:USERPROFILE
$userHomeEsc = $userHome -replace '\\', '\\'
$yasbBin = 'C:\Program Files\YASB'
$thideExe = 'C:\Program Files\thide\bin\thide.exe'

function Install-WingetPackage([string]$Id) {
    if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
        throw "winget is required to install $Id. Install 'App Installer' from the Microsoft Store."
    }
    winget install --id $Id --exact --source winget --silent --accept-package-agreements --accept-source-agreements
    if ($LASTEXITCODE -ne 0) { throw "Failed to install $Id (winget exit code $LASTEXITCODE)" }
}

function Install-THide {
    $arch, $hash = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') {
        'arm64', 'BF22C29847EEE17C351ECA137B3815692AF53AFDB185013E4612A9E6E2346FF6'
    } else {
        'x64', 'F969C2BBA9FDAC9A54429A79B1B0903B3D3701EFBBC1D4F517566C5524F3884A'
    }
    $msi = Join-Path $env:TEMP "thide-0.1.3-$arch.msi"
    Invoke-WebRequest "https://github.com/amnweb/thide/releases/download/v0.1.3/thide-0.1.3-$arch.msi" -OutFile $msi -UseBasicParsing
    if ((Get-FileHash $msi -Algorithm SHA256).Hash -ne $hash) { throw 'THide checksum mismatch' }
    $setup = Start-Process msiexec.exe -ArgumentList "/i `"$msi`" /passive /norestart" -Verb RunAs -Wait -PassThru
    if ($setup.ExitCode -notin 0, 3010) { throw "Failed to install THide (exit code $($setup.ExitCode))" }
}

function Install-Prerequisites {
    if (-not (Test-Path "$yasbBin\yasb.exe")) { Install-WingetPackage 'AmN.yasb' }

    $fontDirs = "$env:windir\Fonts", "$env:LOCALAPPDATA\Microsoft\Windows\Fonts"
    if (-not (Get-ChildItem $fontDirs -Filter 'JetBrainsMonoNerdFontPropo*' -ErrorAction SilentlyContinue)) {
        Install-WingetPackage 'DEVCOM.JetBrainsMonoNerdFont'
    }

    if (-not (Test-Path $thideExe)) { Install-THide }

    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Install-WingetPackage 'Rustlang.Rustup'
        $env:Path += ";$userHome\.cargo\bin"
    }

    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $vs = if (Test-Path $vswhere) {
        & $vswhere -products * -latest -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 Microsoft.VisualStudio.Component.VC.Tools.ARM64 -requiresAny -property installationPath
    }
    if (-not $vs) {
        throw "Rust needs the Visual Studio C++ Build Tools. Install them, then rerun this script:`n  winget install Microsoft.VisualStudio.2022.BuildTools --override `"--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended`""
    }
}

if (-not $SkipDependencies) {
    Write-Host "`n[0/4] Checking prerequisites..." -ForegroundColor Cyan
    Install-Prerequisites
}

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

# Timestamped so a rerun never overwrites the user's original config
$bakDir = Join-Path $yasbDir "backup\$(Get-Date -Format 'yyyyMMdd-HHmmss')"
foreach ($name in 'config.yaml', 'styles.css', 'show-desktop.vbs', 'move-bar.ps1') {
    $existing = Join-Path $yasbDir $name
    if (-not (Test-Path $existing)) { continue }
    New-Item -ItemType Directory -Force -Path $bakDir | Out-Null
    Copy-Item $existing $bakDir
}

$cfg = [IO.File]::ReadAllText((Join-Path $root 'yasb\config.yaml'))
$country = [Globalization.RegionInfo]::CurrentRegion.TwoLetterISORegionName
$cfg = $cfg.Replace('{{USERPROFILE_ESC}}', $userHomeEsc).Replace('{{COUNTRY}}', $country)
foreach ($name in 'styles.css', 'show-desktop.vbs', 'move-bar.ps1') {
    Copy-Item (Join-Path $root "yasb\$name") $yasbDir -Force
}
[IO.File]::WriteAllText((Join-Path $yasbDir 'config.yaml'), $cfg)

if (-not $SkipStartup) {
    Write-Host "`n[4/4] Adding Startup shortcuts..." -ForegroundColor Cyan
    $startup = [Environment]::GetFolderPath('Startup')
    $ws = New-Object -ComObject WScript.Shell

    $sc = $ws.CreateShortcut((Join-Path $startup 'ObsidianTab.lnk'))
    $sc.TargetPath = Join-Path $tabBin 'ObsidianTab.exe'
    $sc.WorkingDirectory = $tabBin
    $sc.Description = 'ObsidianTab - Obsidian Alt+Tab Switcher & Fullscreen YASB Guard'
    $sc.Save()

    if (Test-Path "$yasbBin\yasb.exe") {
        $sY = $ws.CreateShortcut((Join-Path $startup 'YASB.lnk'))
        $sY.TargetPath = "$yasbBin\yasb.exe"
        $sY.WorkingDirectory = $yasbBin
        $sY.Save()
    }
    if (Test-Path $thideExe) {
        $sT = $ws.CreateShortcut((Join-Path $startup 'THide.lnk'))
        $sT.TargetPath = $thideExe
        $sT.WorkingDirectory = Split-Path $thideExe
        $sT.Save()
    }
}

Start-Process (Join-Path $tabBin 'ObsidianTab.exe')
if ((Test-Path $thideExe) -and -not (Get-Process thide -ErrorAction SilentlyContinue)) {
    Start-Process $thideExe
}
if (Get-Process yasb -ErrorAction SilentlyContinue) {
    Start-Process "$yasbBin\yasbc.exe" -ArgumentList 'reload' -WindowStyle Hidden
} elseif (Test-Path "$yasbBin\yasb.exe") {
    Start-Process "$yasbBin\yasb.exe"
}

Write-Host "`nDone! Move the mouse to the bottom edge to show the bar.`n" -ForegroundColor Green
