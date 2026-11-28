use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, TPM_BOTTOMALIGN, TPM_LEFTALIGN, WM_APP,
};

pub const WM_TRAY_ICON: u32 = WM_APP + 20;
pub const CMD_TOGGLE_ENABLED: usize = 1001;
pub const CMD_TOGGLE_MONITOR: usize = 1002;
pub const CMD_TOGGLE_FS_GUARD: usize = 1004;
pub const CMD_QUIT: usize = 1003;

pub struct TrayIcon {
    hwnd: HWND,
    icon: HICON,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        let icon = create_obsidian_tray_icon();
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAY_ICON,
            hIcon: icon,
            ..Default::default()
        };
        let tip: Vec<u16> = "ObsidianTab (Rust Native)".encode_utf16().collect();
        for (i, ch) in tip.iter().take(nid.szTip.len() - 1).enumerate() {
            nid.szTip[i] = *ch;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
        Self { hwnd, icon }
    }

    pub fn show_menu(&self, enabled: bool, monitor_only: bool, fs_guard: bool) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };

            let enabled_label: Vec<u16> = "Enabled\0".encode_utf16().collect();
            let mon_label: Vec<u16> = "Current Monitor Only\0".encode_utf16().collect();
            let fs_label: Vec<u16> = "Hide YASB in Fullscreen\0".encode_utf16().collect();
            let quit_label: Vec<u16> = "Quit ObsidianTab\0".encode_utf16().collect();

            let _ = AppendMenuW(
                menu,
                MF_STRING | if enabled { MF_CHECKED } else { MF_UNCHECKED },
                CMD_TOGGLE_ENABLED,
                PCWSTR(enabled_label.as_ptr()),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING | if monitor_only { MF_CHECKED } else { MF_UNCHECKED },
                CMD_TOGGLE_MONITOR,
                PCWSTR(mon_label.as_ptr()),
            );
            let _ = AppendMenuW(
                menu,
                MF_STRING | if fs_guard { MF_CHECKED } else { MF_UNCHECKED },
                CMD_TOGGLE_FS_GUARD,
                PCWSTR(fs_label.as_ptr()),
            );
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit_label.as_ptr()));

            let mut pt = windows::Win32::Foundation::POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = TrackPopupMenu(
                menu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: 1,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.icon.0.is_null() {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

/// Programmatically builds a crisp 32x32 BGRA Obsidian + #7AA2F7 tray icon (zero external assets).
fn create_obsidian_tray_icon() -> HICON {
    const W: i32 = 32;
    const H: i32 = 32;
    let mut pixels = vec![0u32; (W * H) as usize];

    let bg: u32 = 0xFF0E_0E12;     // #0E0E12 obsidian
    let accent: u32 = 0xFF7A_A2F7; // #7AA2F7 blue
    let dim: u32 = 0xFF6E_6E7D;    // muted rail
    let white: u32 = 0xFFF4_F4F6;  // active preview

    for y in 4..28 {
        for x in 2..30 {
            let is_border = x <= 3 || x >= 28 || y <= 5 || y >= 26;
            let color = if is_border {
                accent
            } else if (6..13).contains(&x) && (9..23).contains(&y) {
                dim
            } else if (16..26).contains(&x) && (9..23).contains(&y) {
                white
            } else {
                bg
            };
            pixels[(y * W + x) as usize] = color;
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: W,
                biHeight: -H, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(color_bmp) = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return HICON::default();
        };
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        }

        let mask_bmp: HBITMAP = CreateBitmap(W, H, 1, 1, None);
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let icon = CreateIconIndirect(&ii).unwrap_or_default();
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        icon
    }
}
