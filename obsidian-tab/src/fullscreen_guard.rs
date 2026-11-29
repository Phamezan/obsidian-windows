use std::collections::HashMap;
use std::path::Path;
use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, SetWindowPos,
    ShowWindow, GWL_STYLE, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SW_HIDE, WS_CAPTION, WS_THICKFRAME,
};

const IGNORED_FS_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "ObsidianTabOverlayClass",
    "ObsidianMonWindowClass",
];

// Well-known game engine window classes that are always fullscreen games when covering a monitor,
// even if anti-cheat (e.g. Riot Vanguard) blocks OpenProcess or the game uses unusual styles.
const KNOWN_GAME_CLASSES: &[&str] = &[
    "RiotWindowClass",
    "UnrealWindow",
    "UnityWndClass",
    "SDL_app",
    "Valve001",
    "LWJGL",
    "GLFW30",
    "D3DWindowClass",
    "CryENGINE",
];

// Desktop, chat, browser-shell, and utility apps that should never suppress the YASB taskbar
// even when maximized or frameless full-monitor (e.g. Electron/Tauri/WebView2 apps with THide).
const IGNORED_FS_PROCS: &[&str] = &[
    "yasb",
    "thide",
    "ObsidianTab",
    "ObsidianMon",
    "explorer",
    "discord",
    "swapper",
    "spotify",
    "steam",
    "steamwebhelper",
    "code",
    "cursor",
    "windowsterminal",
    "wt",
    "t3 code",
    "t3-code",
    "obsidian",
    "notion",
    "slack",
    "telegram",
    "teams",
    "ms-teams",
    "signal",
    "onecommander",
    "notepad",
    "taskmgr",
    "applicationframehost",
    "shellexperiencehost",
    "searchhost",
    "startmenuexperiencehost",
    "lockapp",
    "snippingtool",
];

pub struct FullscreenGuard {
    pub enabled: bool,
    /// Per monitor: list of (yasb_hwnd, is_autohide_zone) currently suppressed by this guard
    suppressed: HashMap<isize, Vec<(HWND, bool)>>,
    last_fg: HWND,
}

impl FullscreenGuard {
    pub fn new() -> Self {
        Self {
            enabled: true,
            suppressed: HashMap::new(),
            last_fg: HWND::default(),
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.restore_all();
        }
    }

    pub fn tick(&mut self) {
        if !self.enabled {
            return;
        }

        let fg = unsafe { GetForegroundWindow() };
        let fg_changed = fg != self.last_fg;
        self.last_fg = fg;

        let fs_monitor = detect_fullscreen_monitor(fg);

        // Restore any monitors that are no longer fullscreen
        let active_key = fs_monitor.map(|m| m.0 as isize);
        let to_restore: Vec<isize> = self
            .suppressed
            .keys()
            .copied()
            .filter(|&k| Some(k) != active_key)
            .collect();

        for key in to_restore {
            if let Some(wins) = self.suppressed.remove(&key) {
                restore_yasb_windows(&wins);
            }
        }

        // Suppress YASB bar + 1px AutoHideZone on the fullscreen monitor
        if let Some(mon) = fs_monitor {
            let key = mon.0 as isize;
            let yasb_wins = find_visible_yasb_windows_on_monitor(mon);
            if !yasb_wins.is_empty() {
                let entry = self.suppressed.entry(key).or_default();
                for (hwnd, is_zone) in yasb_wins {
                    unsafe {
                        let _ = ShowWindow(hwnd, SW_HIDE);
                    }
                    if !entry.iter().any(|(h, _)| *h == hwnd) {
                        entry.push((hwnd, is_zone));
                    }
                }
            }
        } else if fg_changed && !fg.0.is_null() {
            // When switching to a normal/maximized desktop app (like Discord or Swapper),
            // re-assert HWND_TOPMOST on YASB's 1px AutoHideZone so DWM never buries the
            // hover trigger strip underneath a full-monitor frameless window.
            let mon = unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) };
            let key = mon.0 as isize;
            if !self.suppressed.contains_key(&key) {
                raise_yasb_zones_on_monitor(mon);
            }
        }
    }

    pub fn restore_all(&mut self) {
        let all: Vec<Vec<(HWND, bool)>> = self.suppressed.drain().map(|(_, v)| v).collect();
        for wins in all {
            restore_yasb_windows(&wins);
        }
    }
}

impl Drop for FullscreenGuard {
    fn drop(&mut self) {
        self.restore_all();
    }
}

fn restore_yasb_windows(wins: &[(HWND, bool)]) {
    unsafe {
        // Restore YASB's 1px AutoHideZone trigger windows first and re-assert HWND_TOPMOST
        // so hover-to-reveal works immediately above maximized desktop windows.
        let mut restored_any_zone = false;
        for &(hwnd, is_zone) in wins {
            if is_zone && IsWindow(hwnd).as_bool() {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                restored_any_zone = true;
            }
        }
        // If no AutoHideZone was captured (e.g. non-autohide bar), restore the bar window itself
        if !restored_any_zone {
            for &(hwnd, _) in wins {
                if IsWindow(hwnd).as_bool() {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            }
        }
    }
}

fn raise_yasb_zones_on_monitor(mon: HMONITOR) {
    let yasb_wins = find_visible_yasb_windows_on_monitor(mon);
    unsafe {
        for (hwnd, is_zone) in yasb_wins {
            if is_zone && IsWindow(hwnd).as_bool() {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

fn detect_fullscreen_monitor(fg: HWND) -> Option<HMONITOR> {
    unsafe {
        if fg.0.is_null() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return None;
        }

        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(fg, &mut cls_buf);
        let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
        if IGNORED_FS_CLASSES
            .iter()
            .any(|c| c.eq_ignore_ascii_case(&cls))
        {
            return None;
        }

        let proc_name = get_hwnd_proc_name(fg);
        if IGNORED_FS_PROCS
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&proc_name))
        {
            return None;
        }

        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }

        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() {
            return None;
        }

        let m = mi.rcMonitor;
        let covers_monitor =
            r.left <= m.left + 2 && r.top <= m.top + 2 && r.right >= m.right - 2 && r.bottom >= m.bottom - 2;
        if !covers_monitor {
            return None;
        }

        // Only trust true Direct3D exclusive fullscreen from SHQueryUserNotificationState.
        // Do NOT treat QUNS_BUSY as fullscreen: with THide hiding the Windows taskbar,
        // rcWork == rcMonitor so Windows reports QUNS_BUSY for normal maximized desktop apps.
        let quns_d3d_fs = SHQueryUserNotificationState()
            .map(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
            .unwrap_or(false);

        // Detect borderless fullscreen games (and browser F11/HTML5 fullscreen video) without
        // falsely catching normal maximized or resizable frameless desktop apps.
        let style = GetWindowLongPtrW(fg, GWL_STYLE) as u32;
        let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
        let has_thickframe = (style & WS_THICKFRAME.0) != 0;
        let is_zoomed = IsZoomed(fg).as_bool();
        let borderless_fs = !is_zoomed && !has_caption && !has_thickframe;

        let known_game_class = KNOWN_GAME_CLASSES
            .iter()
            .any(|c| c.eq_ignore_ascii_case(&cls));

        if known_game_class || quns_d3d_fs || borderless_fs {
            Some(mon)
        } else {
            None
        }
    }
}

struct YasbFindCtx {
    target_mon: HMONITOR,
    found: Vec<(HWND, bool)>,
}

fn find_visible_yasb_windows_on_monitor(mon: HMONITOR) -> Vec<(HWND, bool)> {
    let mut ctx = YasbFindCtx {
        target_mon: mon,
        found: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(Some(yasb_enum_cb), LPARAM(&mut ctx as *mut YasbFindCtx as isize));
    }
    ctx.found
}

unsafe extern "system" fn yasb_enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut YasbFindCtx);
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }

    let proc_name = get_hwnd_proc_name(hwnd);
    if !proc_name.eq_ignore_ascii_case("yasb") {
        return BOOL(1);
    }

    let win_mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if win_mon != ctx.target_mon {
        return BOOL(1);
    }

    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_ok() {
        let h = r.bottom - r.top;
        let w = r.right - r.left;
        // YASB's AutoHideZone is 1-4 logical px tall (up to ~12px at high DPI);
        // the bar itself is ~30-140px tall and spans across the monitor.
        if w >= 200 && h >= 1 && h <= 140 {
            let is_zone = h <= 12;
            ctx.found.push((hwnd, is_zone));
        }
    }

    BOOL(1)
}

unsafe fn get_hwnd_proc_name(hwnd: HWND) -> String {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return String::new();
    }
    let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return String::new();
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        .is_ok();
    let _ = CloseHandle(h);
    if ok && len > 0 {
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string()
    } else {
        String::new()
    }
}
