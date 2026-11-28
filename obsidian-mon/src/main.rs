#![windows_subsystem = "windows"]

mod monitor;
mod renderer;

use monitor::{
    end_task, open_file_location, open_windows_taskmgr, RawSnapshot, SortCol, SystemMonitor,
    SystemSnapshot,
};
use renderer::{
    row_selection_key, MonHits, MonRenderer, ViewState, CARDS_H, COL_HEADER_H, FOOTER_H, HEADER_H,
    ROW_H,
};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWCP_ROUND, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ValidateRect, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_NEXT, VK_PRIOR, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetForegroundWindow,
    SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HTCAPTION, HWND_TOPMOST,
    IDC_ARROW, MSG, SWP_SHOWWINDOW, SW_SHOW, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CLOSE,
    WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCLBUTTONDOWN,
    WM_PAINT, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const WM_MON_SNAPSHOT: u32 = WM_APP + 10;
const WIN_W_DIP: f32 = 760.0;
const WIN_H_DIP: f32 = 600.0;

struct App {
    hwnd: HWND,
    renderer: MonRenderer,
    raw: RawSnapshot,
    snap: SystemSnapshot,
    hits: MonHits,
    latest_shared: Arc<Mutex<Option<RawSnapshot>>>,
    stop_flag: Arc<AtomicBool>,
    nudge_flag: Arc<AtomicBool>,

    filter: String,
    grouped: bool,
    pinned: bool,
    sort_col: SortCol,
    sort_desc: bool,
    selected_key: Option<String>,
    hovered_row: Option<usize>,
    scroll_offset: f32,

    width_dip: f32,
    height_dip: f32,
    dpi_scale: f32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

impl App {
    fn rebuild_view_instant(&mut self) {
        self.snap = self
            .raw
            .build_view(self.grouped, &self.filter, self.sort_col, self.sort_desc);
        self.clamp_scroll();
        self.repaint();
    }

    fn consume_background_snapshot(&mut self) {
        let next = self.latest_shared.lock().ok().and_then(|mut g| g.take());
        if let Some(raw) = next {
            self.raw = raw;
            self.rebuild_view_instant();
        }
    }

    fn repaint(&mut self) {
        let view = ViewState {
            snap: &self.snap,
            filter: &self.filter,
            grouped: self.grouped,
            pinned: self.pinned,
            sort_col: self.sort_col,
            sort_desc: self.sort_desc,
            selected_key: self.selected_key.as_deref(),
            hovered_row: self.hovered_row,
            scroll_offset: self.scroll_offset,
            width: self.width_dip,
            height: self.height_dip,
        };
        self.hits = self.renderer.paint(&view);
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn list_view_height(&self) -> f32 {
        (self.height_dip - FOOTER_H - HEADER_H - CARDS_H - COL_HEADER_H).max(ROW_H)
    }

    fn clamp_scroll(&mut self) {
        let total = self.snap.rows.len() as f32 * ROW_H;
        let max_s = (total - self.list_view_height()).max(0.0);
        self.scroll_offset = self.scroll_offset.clamp(0.0, max_s);
    }

    fn selected_index(&self) -> Option<usize> {
        let sk = self.selected_key.as_deref()?;
        self.snap
            .rows
            .iter()
            .position(|r| row_selection_key(r, self.grouped) == sk)
    }

    fn move_selection(&mut self, delta: i32) {
        if self.snap.rows.is_empty() {
            return;
        }
        let next = match self.selected_index() {
            Some(cur) => (cur as i32 + delta).clamp(0, self.snap.rows.len() as i32 - 1) as usize,
            None => 0,
        };
        self.selected_key = Some(row_selection_key(&self.snap.rows[next], self.grouped));

        let row_y = next as f32 * ROW_H;
        let view_h = self.list_view_height();
        if row_y < self.scroll_offset {
            self.scroll_offset = row_y;
        } else if row_y + ROW_H > self.scroll_offset + view_h {
            self.scroll_offset = (row_y + ROW_H - view_h).max(0.0);
        }
        self.repaint();
    }

    fn toggle_sort(&mut self, col: SortCol) {
        if self.sort_col == col {
            self.sort_desc = !self.sort_desc;
        } else {
            self.sort_col = col;
            self.sort_desc = col != SortCol::Name;
        }
        self.scroll_offset = 0.0;
        self.rebuild_view_instant();
    }

    fn end_selected_task(&mut self) {
        if let Some(idx) = self.selected_index() {
            let pids = self.snap.rows[idx].pids.clone();
            end_task(&pids);
            self.raw.flat_rows.retain(|r| !r.pids.iter().any(|p| pids.contains(p)));
            self.selected_key = None;
            self.nudge_flag.store(true, Ordering::SeqCst);
            self.rebuild_view_instant();
        }
    }

    fn open_selected_location(&self) {
        if let Some(idx) = self.selected_index() {
            open_file_location(&self.snap.rows[idx].exe_path);
        }
    }

    fn on_mouse_move(&mut self, px: i32, py: i32) {
        let x = px as f32 / self.dpi_scale;
        let y = py as f32 / self.dpi_scale;
        let mut new_hov = None;
        for &(idx, r) in &self.hits.row_rects {
            if r.contains(x, y) {
                new_hov = Some(idx);
                break;
            }
        }
        if new_hov != self.hovered_row {
            self.hovered_row = new_hov;
            self.repaint();
        }
    }

    fn on_left_click(&mut self, px: i32, py: i32) {
        let x = px as f32 / self.dpi_scale;
        let y = py as f32 / self.dpi_scale;

        if self.hits.btn_close.contains(x, y) {
            unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        if self.hits.btn_pin.contains(x, y) {
            self.pinned = !self.pinned;
            self.repaint();
            return;
        }
        if self.hits.btn_group.contains(x, y) && !self.grouped {
            self.grouped = true;
            self.selected_key = None;
            self.scroll_offset = 0.0;
            self.rebuild_view_instant();
            return;
        }
        if self.hits.btn_flat.contains(x, y) && self.grouped {
            self.grouped = false;
            self.selected_key = None;
            self.scroll_offset = 0.0;
            self.rebuild_view_instant();
            return;
        }
        if !self.filter.is_empty() && self.hits.search_clear.contains(x, y) {
            self.filter.clear();
            self.scroll_offset = 0.0;
            self.rebuild_view_instant();
            return;
        }
        if self.hits.header_drag.contains(x, y) {
            unsafe {
                let _ = ReleaseCapture();
                SendMessageW(self.hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
            }
            return;
        }

        if self.hits.col_name.contains(x, y) {
            self.toggle_sort(SortCol::Name);
            return;
        }
        if self.hits.col_cpu.contains(x, y) {
            self.toggle_sort(SortCol::Cpu);
            return;
        }
        if self.hits.col_ram.contains(x, y) {
            self.toggle_sort(SortCol::Ram);
            return;
        }
        if self.hits.col_gpu.contains(x, y) {
            self.toggle_sort(SortCol::Gpu);
            return;
        }
        if self.hits.col_vram.contains(x, y) {
            self.toggle_sort(SortCol::Vram);
            return;
        }

        if self.hits.btn_end_task.contains(x, y) {
            self.end_selected_task();
            return;
        }
        if self.hits.btn_open_loc.contains(x, y) {
            self.open_selected_location();
            return;
        }
        if self.hits.btn_taskmgr.contains(x, y) {
            open_windows_taskmgr();
            if !self.pinned {
                unsafe {
                    let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            return;
        }

        for &(idx, r) in &self.hits.row_rects {
            if r.contains(x, y) {
                if let Some(row) = self.snap.rows.get(idx) {
                    self.selected_key = Some(row_selection_key(row, self.grouped));
                    self.repaint();
                }
                return;
            }
        }
    }

    fn on_wheel(&mut self, delta: i16) {
        let step = if delta > 0 { -(ROW_H * 3.0) } else { ROW_H * 3.0 };
        self.scroll_offset += step;
        self.clamp_scroll();
        self.repaint();
    }

    fn on_key_down(&mut self, vk: u16) {
        match vk {
            v if v == VK_ESCAPE.0 => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.scroll_offset = 0.0;
                    self.rebuild_view_instant();
                } else {
                    unsafe {
                        let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
            }
            v if v == VK_UP.0 => self.move_selection(-1),
            v if v == VK_DOWN.0 => self.move_selection(1),
            v if v == VK_PRIOR.0 => self.move_selection(-8),
            v if v == VK_NEXT.0 => self.move_selection(8),
            v if v == VK_DELETE.0 => self.end_selected_task(),
            v if v == VK_BACK.0 => {
                if self.filter.pop().is_some() {
                    self.scroll_offset = 0.0;
                    self.rebuild_view_instant();
                }
            }
            _ => {}
        }
    }

    fn on_char(&mut self, ch: char) {
        if ch.is_control() {
            return;
        }
        if self.filter.len() < 40 {
            self.filter.push(ch);
            self.scroll_offset = 0.0;
            self.rebuild_view_instant();
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MON_SNAPSHOT => {
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    app.consume_background_snapshot();
                }
            });
            LRESULT(0)
        }
        WM_PAINT => {
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    app.on_mouse_move(x, y);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    app.on_left_click(x, y);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    app.on_wheel(delta);
                }
            });
            LRESULT(0)
        }
        WM_KEYDOWN => {
            APP.with(|a| {
                if let Some(app) = a.borrow_mut().as_mut() {
                    app.on_key_down(wparam.0 as u16);
                }
            });
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                APP.with(|a| {
                    if let Some(app) = a.borrow_mut().as_mut() {
                        app.on_char(ch);
                    }
                });
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                let should_close = APP.with(|a| a.borrow().as_ref().is_some_and(|app| !app.pinned));
                if should_close {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            APP.with(|a| {
                if let Some(app) = a.borrow().as_ref() {
                    app.stop_flag.store(true, Ordering::SeqCst);
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn spawn_sampler_thread(
    hwnd_raw: isize,
    latest: Arc<Mutex<Option<RawSnapshot>>>,
    stop: Arc<AtomicBool>,
    nudge: Arc<AtomicBool>,
) {
    let _ = thread::Builder::new()
        .name("ObsidianMon-Sampler".into())
        .spawn(move || {
            let hwnd = HWND(hwnd_raw as *mut _);
            let mut mon = SystemMonitor::new_fast();

            // 1. Instant fast snapshot (RAM + process list, NO slow PDH wait!)
            let first = mon.sample_raw(false);
            if let Ok(mut g) = latest.lock() {
                *g = Some(first);
            }
            unsafe {
                let _ = PostMessageW(hwnd, WM_MON_SNAPSHOT, WPARAM(0), LPARAM(0));
            }

            if stop.load(Ordering::Relaxed) {
                return;
            }

            // 2. Initialize GPU PDH counters asynchronously off the UI thread
            mon.init_gpu_pdh();

            // 3. Fast second sample (~250ms) so live CPU% + GPU% + VRAM populate immediately
            thread::sleep(Duration::from_millis(250));

            while !stop.load(Ordering::Relaxed) {
                let snap = mon.sample_raw(true);
                if let Ok(mut g) = latest.lock() {
                    *g = Some(snap);
                }
                unsafe {
                    let _ = PostMessageW(hwnd, WM_MON_SNAPSHOT, WPARAM(0), LPARAM(0));
                }

                // Sleep 1s in 100ms increments so stop/end-task nudge wakes instantly
                for _ in 0..10 {
                    if stop.load(Ordering::Relaxed) || nudge.swap(false, Ordering::SeqCst) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
}

fn parse_initial_sort() -> SortCol {
    let args: Vec<String> = std::env::args().collect();
    for pair in args.windows(2) {
        if pair[0].eq_ignore_ascii_case("--sort") {
            return match pair[1].to_ascii_lowercase().as_str() {
                "cpu" => SortCol::Cpu,
                "ram" | "mem" | "memory" => SortCol::Ram,
                "gpu" => SortCol::Gpu,
                "vram" => SortCol::Vram,
                "name" => SortCol::Name,
                _ => SortCol::Cpu,
            };
        }
    }
    SortCol::Cpu
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let class_name = w!("ObsidianMonWindowClass");

        // Toggle: if already open, close cleanly and exit immediately
        if let Ok(existing) = FindWindowW(class_name, PCWSTR::null()) {
            if !existing.0.is_null() {
                let _ = PostMessageW(existing, WM_CLOSE, WPARAM(0), LPARAM(0));
                return;
            }
        }

        let sort_col = parse_initial_sort();

        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let hmon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let dpi = dpi_x.max(96) as f32;
        let scale = dpi / 96.0;

        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(hmon, &mut mi);

        let mon_w_dip = (mi.rcMonitor.right - mi.rcMonitor.left) as f32 / scale;
        let mon_h_dip = (mi.rcMonitor.bottom - mi.rcMonitor.top) as f32 / scale;
        let width_dip = WIN_W_DIP.min(mon_w_dip - 24.0).max(580.0);
        let height_dip = WIN_H_DIP.min(mon_h_dip - 88.0).max(420.0);

        let phys_w = (width_dip * scale).round() as i32;
        let phys_h = (height_dip * scale).round() as i32;

        let margin_r = (14.0 * scale).round() as i32;
        let bar_clearance = (60.0 * scale).round() as i32;
        let x = mi.rcMonitor.right - phys_w - margin_r;
        let y = mi.rcMonitor.bottom - phys_h - bar_clearance;

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name,
            PCWSTR(w!("ObsidianMon").as_ptr()),
            WS_POPUP,
            x,
            y,
            phys_w,
            phys_h,
            None,
            None,
            hinst,
            None,
        )
        .expect("CreateWindowExW failed");

        let dark: u32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let round = DWMWCP_ROUND.0 as u32;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );
        let border_color: u32 = 0x002C_2626;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_color as *const u32 as *const _,
            std::mem::size_of::<u32>() as u32,
        );

        let mut renderer = MonRenderer::new().expect("Direct2D init failed");
        let _ = renderer.ensure_target(hwnd, phys_w as u32, phys_h as u32, dpi);

        // ZERO-WAIT first frame: show the window IMMEDIATELY before any PDH or process scan!
        let raw = RawSnapshot::empty_instant();
        let snap = raw.build_view(true, "", sort_col, true);
        let latest_shared = Arc::new(Mutex::new(None));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let nudge_flag = Arc::new(AtomicBool::new(false));

        let mut app = App {
            hwnd,
            renderer,
            raw,
            snap,
            hits: MonHits::default(),
            latest_shared: Arc::clone(&latest_shared),
            stop_flag: Arc::clone(&stop_flag),
            nudge_flag: Arc::clone(&nudge_flag),
            filter: String::new(),
            grouped: true,
            pinned: false,
            sort_col,
            sort_desc: true,
            selected_key: None,
            hovered_row: None,
            scroll_offset: 0.0,
            width_dip,
            height_dip,
            dpi_scale: scale,
        };
        app.repaint();

        APP.with(|a| {
            *a.borrow_mut() = Some(app);
        });

        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, phys_w, phys_h, SWP_SHOWWINDOW);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);

        // Kick off background sampler thread AFTER the window is already visible on screen!
        spawn_sampler_thread(hwnd.0 as isize, latest_shared, stop_flag, nudge_flag);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        APP.with(|a| {
            *a.borrow_mut() = None;
        });
    }
}
