# Obsidian Windows

A minimal, OLED-friendly, Linux-inspired (Omarchy / Hyprland / Waybar) desktop customization suite for Windows 11. Built around a neutral pitch-black obsidian palette (`#070709`) with `#7aa2f7` blue strictly for active highlights, featuring two ultra-lightweight native **Rust + Direct2D** companion apps and a matching **YASB** taskbar theme.

---

## Components

| Component | Stack | Binary Size | Idle RAM (Task Manager) | What it does |
| :--- | :--- | :---: | :---: | :--- |
| **`obsidian-tab/`** | Rust + Direct2D + DirectWrite + DWM | ~239 KB | **~0.4 MB** | Custom split-pane `Alt + Tab` window switcher + automatic Fullscreen YASB Guard |
| **`obsidian-mon/`** | Rust + Direct2D + DirectWrite + PDH | ~288 KB | **0 MB** *(on-demand)* | Taskbar popup Mini Task Manager with CPU, RAM, GPU, and VRAM sparklines |
| **`yasb/`** | YASB Reborn 2.0+ YAML + CSS | — | ~48 MB | Flush bottom OLED auto-hiding taskbar with Hero Clock, media player, and wallpaper picker |

---

## 1. ObsidianTab (`obsidian-tab/`)

A zero-injection, anti-cheat friendly (no DLL injection into `explorer.exe` or games) `Alt + Tab` replacement inspired by **Omarchy / Walker / Hyprshell**:

- **Split-pane HUD:** Clean borderless vertical window list on the left (`3px` `#7aa2f7` active bar) paired with a full edge-to-edge **live hardware-composited DWM window preview** (`DwmRegisterThumbnail`) on the right.
- **Monitor filter:** Toggle live between **All Monitors** and **Current Monitor Only** with `Q` / `Space` or the clickable `ALL | MONITOR` pill (saved to `~/.config/obsidian-tab/settings.json`).
- **Built-in Fullscreen YASB Guard:** Automatically hides YASB's 1px bottom-edge auto-hide trigger strip on any monitor running an exclusive or borderless fullscreen game (e.g. League of Legends, CS2, Valorant) or `F11` video, and restores it the moment you switch out.
- **Multi-DPI aware:** Scales cleanly on 1440p and 1080p monitors and trims working set on hide (`K32EmptyWorkingSet`).

### Shortcuts
| Key | Action |
| :--- | :--- |
| `Alt + Tab` / `Alt + Shift + Tab` | Cycle forward / backward |
| `Q` or `Space` | Toggle `ALL` / `MONITOR` filter |
| `1`–`9` *(while holding `Alt`)* | Jump straight to window #1–9 |
| `X` / `Delete` / Middle-click / hover `×` | Close selected window |
| `Esc` | Cancel without switching |

---

## 2. ObsidianMon (`obsidian-mon/`)

An instant-opening native Mini Task Manager launched directly from YASB's **CPU** or **RAM** widgets:

- **Zero-wait startup:** Shows the window immediately and streams telemetry from a background sampler thread so scrolling, searching, and sorting never stutter.
- **Live 60-sample sparkline cards:** Real-time **CPU %**, **Memory (GB / %)**, and **GPU % + Dedicated VRAM (GB)** via Windows PDH (`\GPU Engine(*)` & `\GPU Process Memory(*)`).
- **Task Manager parity:** Shows Task Manager's exact **Private Working Set** per process, per-process CPU %, GPU %, and VRAM, with **`GROUP | FLAT`** toggle, sortable columns, instant type-to-filter search, **End Task** (`Delete`), **Open Folder**, **PIN** (stay on top + draggable header), and a **Taskmgr** shortcut.
- **Toggle on click:** Clicking `CPU` or `RAM` in YASB opens ObsidianMon sorted by that metric; clicking again closes it.

---

## 3. Obsidian YASB Theme (`yasb/`)

Designed for OLED monitors with [YASB Reborn](https://yasb.dev/) + [THide](https://github.com/amnweb/thide) (to cleanly hide the native Windows taskbar):

- **Flush edge-to-edge bottom bar** (`50px` height) with slide auto-hide (`220ms`) and `hide_on_fullscreen: true`.
- **Neutral obsidian black** (`rgba(6, 6, 7, 0.94)`) with crisp white Windows button and `#7aa2f7` reserved for highlights (zero-glitter razor-straight bottom indicator line on active apps).
- **Dead-center Hero Clock** (`23px` bold time + `12px` date pill opening a dark calendar upward).
- **Built-in Wallpaper Picker:** Horizontal `strip` gallery with `diamond` wipe transitions — left-click to open gallery (double-click thumbnail to apply, right-click thumbnail to pick monitor), right-click bar icon to open `~/Pictures/Wallpapers`.
- **Media player** with album art, scrolling title, controls, and bottom progress bar (auto-hides when idle).

---

## Prerequisites

- **Windows 11** (x64)
- **[Rust toolchain](https://rustup.rs/)** (`stable-x86_64-pc-windows-msvc`)
- **[YASB Reborn 2.0+](https://yasb.dev/)**
- **[THide](https://github.com/amnweb/thide/releases)** *(recommended to hide the default Windows taskbar)*
- **[JetBrainsMono Nerd Font](https://www.nerdfonts.com/)** (`JetBrainsMono NFP`)

## Quick Install

```powershell
git clone https://github.com/Phamezan/obsidian-windows.git
cd obsidian-windows
.\install.ps1
```

`install.ps1` compiles both Rust release binaries, installs them to `~/.config/obsidian-tab/bin` and `~/.config/obsidian-mon/bin`, backs up and installs the YASB theme with your user paths resolved, and creates Startup folder shortcuts.

*(To pin favorite apps like Brave, Discord, or Steam into YASB's unified taskbar, right-click any open app icon on the bar → **Pin to taskbar**.)*
