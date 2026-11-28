use std::collections::HashSet;
use std::path::Path;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CopyIcon, DestroyIcon, EnumWindows, GetClassLongPtrW, GetClassNameW,
    GetForegroundWindow, GetShellWindow, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    SendMessageTimeoutW, SetForegroundWindow, ShowWindow, GCLP_HICON, GCLP_HICONSM, GWL_EXSTYLE,
    GW_OWNER, HICON, ICON_BIG, ICON_SMALL, ICON_SMALL2, SMTO_ABORTIFHUNG, SW_RESTORE, WM_GETICON,
    WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::Win32::Foundation::CloseHandle;

pub struct WindowEntry {
    pub hwnd: HWND,
    pub monitor: HMONITOR,
    pub title: String,
    pub app_name: String,
    pub process_name: String,
    pub icon: Option<HICON>,
}

impl Drop for WindowEntry {
    fn drop(&mut self) {
        if let Some(h) = self.icon.take() {
            unsafe {
                let _ = DestroyIcon(h);
            }
        }
    }
}

const IGNORED_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "ApplicationFrameWindow_Hidden",
    "ForegroundStaging",
    "MultitaskingViewFrame",
    "TaskListThumbnailWnd",
    "XamlExplorerHostIslandWindow",
    "EdgeUiInputTopWndClass",
    "NativeHWNDHost",
];

const IGNORED_PROCESSES: &[&str] = &[
    "ObsidianTab",
    "yasb",
    "thide",
    "TextInputHost",
    "SearchHost",
    "StartMenuExperienceHost",
    "ShellExperienceHost",
    "LockApp",
    "SystemSettingsBroker",
];

struct EnumCtx {
    self_hwnd: HWND,
    shell_hwnd: HWND,
    seen: HashSet<isize>,
    entries: Vec<WindowEntry>,
}

pub fn enumerate_windows(self_hwnd: HWND) -> Vec<WindowEntry> {
    let mut ctx = EnumCtx {
        self_hwnd,
        shell_hwnd: unsafe { GetShellWindow() },
        seen: HashSet::new(),
        entries: Vec::new(),
    };

    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut EnumCtx as isize));
    }

    ctx.entries
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumCtx);

    if hwnd.0.is_null() || hwnd == ctx.self_hwnd || hwnd == ctx.shell_hwnd {
        return BOOL(1);
    }
    if !ctx.seen.insert(hwnd.0 as isize) {
        return BOOL(1);
    }
    if !is_alt_tab_window(hwnd) {
        return BOOL(1);
    }

    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return BOOL(1);
    }
    let mut title_buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut title_buf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&title_buf[..copied as usize])
        .trim()
        .to_string();
    if title.is_empty() {
        return BOOL(1);
    }

    let mut cls_buf = [0u16; 256];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf);
    let class_name = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    if IGNORED_CLASSES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(&class_name))
    {
        return BOOL(1);
    }

    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    let exe_path = get_process_exe_path(pid);
    let process_name = Path::new(&exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();

    if IGNORED_PROCESSES
        .iter()
        .any(|p| p.eq_ignore_ascii_case(&process_name))
    {
        return BOOL(1);
    }

    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let icon = extract_window_icon(hwnd, &exe_path);
    let app_name = friendly_app_name(&process_name, &title);

    ctx.entries.push(WindowEntry {
        hwnd,
        monitor,
        title,
        app_name,
        process_name,
        icon,
    });

    BOOL(1)
}

unsafe fn is_alt_tab_window(hwnd: HWND) -> bool {
    if !IsWindowVisible(hwnd).as_bool() {
        return false;
    }

    let mut cloaked: u32 = 0;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        &mut cloaked as *mut u32 as *mut _,
        std::mem::size_of::<u32>() as u32,
    )
    .is_ok()
        && cloaked != 0
    {
        return false;
    }

    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if (ex_style & WS_EX_NOACTIVATE.0) != 0 {
        return false;
    }

    let is_app = (ex_style & WS_EX_APPWINDOW.0) != 0;
    let is_tool = (ex_style & WS_EX_TOOLWINDOW.0) != 0;
    if is_tool && !is_app {
        return false;
    }

    let owner = GetWindow(hwnd, GW_OWNER).unwrap_or_default();
    if !owner.0.is_null() && !is_app {
        return false;
    }

    true
}

unsafe fn get_process_exe_path(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return String::new();
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if ok && len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

unsafe fn extract_window_icon(hwnd: HWND, exe_path: &str) -> Option<HICON> {
    let mut hicon = HICON::default();
    let mut result = 0usize;

    for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
        if SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(kind as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            30,
            Some(&mut result),
        ) != windows::Win32::Foundation::LRESULT(0)
            && result != 0
        {
            hicon = HICON(result as *mut _);
            break;
        }
    }

    if hicon.0.is_null() {
        let p = GetClassLongPtrW(hwnd, GCLP_HICON);
        if p != 0 {
            hicon = HICON(p as *mut _);
        }
    }
    if hicon.0.is_null() {
        let p = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        if p != 0 {
            hicon = HICON(p as *mut _);
        }
    }

    if !hicon.0.is_null() {
        // Clone so we own the handle safely for Drop
        if let Ok(cloned) = CopyIcon(hicon) {
            if !cloned.0.is_null() {
                return Some(cloned);
            }
        }
    }

    if !exe_path.is_empty() {
        let wide: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut sfi = SHFILEINFOW::default();
        let res = SHGetFileInfoW(
            PCWSTR(wide.as_ptr()),
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res != 0 && !sfi.hIcon.0.is_null() {
            return Some(sfi.hIcon);
        }
    }

    None
}

fn friendly_app_name(proc_name: &str, fallback_title: &str) -> String {
    if proc_name.is_empty() {
        return fallback_title.to_string();
    }
    if proc_name.eq_ignore_ascii_case("explorer") {
        return "File Explorer".to_string();
    }
    if proc_name.eq_ignore_ascii_case("WindowsTerminal") {
        return "Terminal".to_string();
    }
    if proc_name.eq_ignore_ascii_case("Code") {
        return "VS Code".to_string();
    }
    let mut chars = proc_name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => fallback_title.to_string(),
    }
}

pub fn activate_window(hwnd: HWND) {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() {
            return;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }

        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let target_tid = GetWindowThreadProcessId(hwnd, None);

        let attached_fg = fg_tid != 0 && fg_tid != cur_tid
            && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let attached_target = target_tid != 0 && target_tid != cur_tid && target_tid != fg_tid
            && AttachThreadInput(cur_tid, target_tid, true).as_bool();

        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);

        if attached_target {
            let _ = AttachThreadInput(cur_tid, target_tid, false);
        }
        if attached_fg {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
    }
}
