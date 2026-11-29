#![windows_subsystem = "windows"]

mod monitor;
mod renderer;
mod startup;
mod startup_view;

use monitor::{
    end_task, open_file_location, open_windows_taskmgr, RawSnapshot, SortCol, SystemMonitor,
    SystemSnapshot,
};
use renderer::{
    row_selection_key, MonHits, MonRenderer, ViewState, CARDS_H, COL_HEADER_H, FOOTER_H, HEADER_H,
    ROW_H,
};
use startup::StartupEntry;
use startup_view::StartupView;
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
    ReleaseCapture, VK_BACK, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_NEXT, VK_PRIOR, VK_RETURN, VK_UP,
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
const WM_MON_STARTUP: u32 = WM_APP + 11;
const WIN_W_DIP: f32 = 760.0;
const WIN_H_DIP: f32 = 600.0;

/// Result of a background startup-apps load, plus the error of the change that preceded it.
struct StartupUpdate {
    entries: Vec<StartupEntry>,
    error: Option<String>,
}

#[derive(Default)]
struct StartupState {
    open: bool,
    loaded: bool,
    busy: bool,
    entries: Vec<StartupEntry>,
    visible: Vec<usize>,
    selected: Option<String>,
    message: Option<String>,
    shared: Arc<Mutex<Option<StartupUpdate>>>,
}

struct App {
    hwnd: HWND,
    renderer: MonRenderer,
    raw: RawSnapshot,
    snap: SystemSnapshot,
    hits: MonHits,
    latest_shared: Arc<Mutex<Option<RawSnapshot>>>,
    stop_flag: Arc<AtomicBool>,
    nudge_flag: Arc<AtomicBool>,
    startup: StartupState,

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
        let f = self.filter.trim().to_lowercase();
        let st = &mut self.startup;
        st.visible = (0..st.entries.len())
            .filter(|&i| {
                let e = &st.entries[i];
                f.is_empty() || e.title.to_lowercase().contains(&f) || e.name.to_lowercase().contains(&f)
            })
            .collect();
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

    /// Queues a paint; Windows merges bursts of these into one WM_PAINT.
    fn repaint(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn paint_now(&mut self) {
        let st = &self.startup;
        let startup = st.open.then(|| StartupView {
            rows: st.visible.iter().map(|&i| &st.entries[i]).collect(),
            total: st.entries.len(),
            loaded: st.loaded,
            busy: st.busy,
            selected: st.selected.as_deref(),
            message: st.message.as_deref(),
        });
        let view = ViewState {
            snap: &self.snap,
            startup,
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
    }

    fn row_count(&self) -> usize {
        if self.startup.open { self.startup.visible.len() } else { self.snap.rows.len() }
    }

    fn set_startup_open(&mut self, open: bool) {
        self.startup.open = open;
        self.startup.message = None;
        self.hovered_row = None;
        self.scroll_offset = 0.0;
        if open && !self.startup.busy {
            spawn_startup_job(self.hwnd, Arc::clone(&self.startup.shared), None);
        }
        self.rebuild_view_instant();
    }

    fn consume_startup_update(&mut self) {
        let Some(update) = self.startup.shared.lock().ok().and_then(|mut g| g.take()) else {
            return;
        };
        let was_busy = std::mem::take(&mut self.startup.busy);
        self.startup.loaded = true;
        self.startup.entries = update.entries;
        self.startup.message = update.error;
        self.rebuild_view_instant();
        if was_busy {
            unsafe {
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
    }

    fn startup_index(&self) -> Option<usize> {
        let id = self.startup.selected.as_deref()?;
        self.startup.visible.iter().position(|&i| self.startup.entries[i].id() == id)
    }

    fn toggle_startup(&mut self, row: usize) {
        if self.startup.busy {
            return;
        }
        let Some(&i) = self.startup.visible.get(row) else { return };
        let entry = self.startup.entries[i].clone();
        self.startup.selected = Some(entry.id());
        if entry.locked {
            self.startup.message = Some("Managed by group policy".into());
        } else {
            self.startup.busy = true;
            self.startup.message = None;
            let enable = !entry.enabled;
            spawn_startup_job(self.hwnd, Arc::clone(&self.startup.shared), Some((entry, enable)));
        }
        self.repaint();
    }

    fn list_view_height(&self) -> f32 {
        (self.height_dip - FOOTER_H - HEADER_H - CARDS_H - COL_HEADER_H).max(ROW_H)
    }

    fn clamp_scroll(&mut self) {
        let total = self.row_count() as f32 * ROW_H;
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
        let count = self.row_count();
        if count == 0 {
            return;
        }
        let current = if self.startup.open { self.startup_index() } else { self.selected_index() };
        let next = current.map_or(0, |cur| (cur as i32 + delta).clamp(0, count as i32 - 1) as usize);
        self.select_row(next);

        let row_y = next as f32 * ROW_H;
        let view_h = self.list_view_height();
        if row_y < self.scroll_offset {
            self.scroll_offset = row_y;
        } else if row_y + ROW_H > self.scroll_offset + view_h {
            self.scroll_offset = (row_y + ROW_H - view_h).max(0.0);
        }
        self.repaint();
    }

    fn select_row(&mut self, row: usize) {
        if self.startup.open {
            if let Some(&i) = self.startup.visible.get(row) {
                self.startup.selected = Some(self.startup.entries[i].id());
                self.startup.message = None;
            }
        } else if let Some(r) = self.snap.rows.get(row) {
            self.selected_key = Some(row_selection_key(r, self.grouped));
        }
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
        // Del must never end the process picked before switching to the startup list
        if self.startup.open {
            return;
        }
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
        let path = if self.startup.open {
            self.startup_index().map(|r| self.startup.entries[self.startup.visible[r]].exe_path.clone())
        } else {
            self.selected_index().map(|i| self.snap.rows[i].exe_path.to_string())
        };
        if let Some(path) = path {
            spawn_shell(move || open_file_location(&path));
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

    /// Returns true when the click should start a window drag.
    fn on_left_click(&mut self, px: i32, py: i32) -> bool {
        let x = px as f32 / self.dpi_scale;
        let y = py as f32 / self.dpi_scale;

        if self.hits.btn_close.contains(x, y) {
            unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return false;
        }
        if self.hits.btn_pin.contains(x, y) {
            self.pinned = !self.pinned;
            self.repaint();
            return false;
        }
        if self.hits.btn_group.contains(x, y) && (!self.grouped || self.startup.open) {
            self.grouped = true;
            self.set_startup_open(false);
            self.selected_key = None;
            self.scroll_offset = 0.0;
            self.rebuild_view_instant();
            return false;
        }
        if self.hits.btn_flat.contains(x, y) && (self.grouped || self.startup.open) {
            self.grouped = false;
            self.set_startup_open(false);
            self.selected_key = None;
            self.scroll_offset = 0.0;
            self.rebuild_view_instant();
            return false;
        }
        if self.hits.btn_startup.contains(x, y) {
            if !self.startup.open {
                self.set_startup_open(true);
            }
            return false;
        }
        if !self.filter.is_empty() && self.hits.search_clear.contains(x, y) {
            self.filter.clear();
            self.scroll_offset = 0.0;
            self.rebuild_view_instant();
            return false;
        }
        if self.hits.header_drag.contains(x, y) {
            return true;
        }

        if self.hits.col_name.contains(x, y) {
            self.toggle_sort(SortCol::Name);
            return false;
        }
        if self.hits.col_cpu.contains(x, y) {
            self.toggle_sort(SortCol::Cpu);
            return false;
        }
        if self.hits.col_ram.contains(x, y) {
            self.toggle_sort(SortCol::Ram);
            return false;
        }
        if self.hits.col_gpu.contains(x, y) {
            self.toggle_sort(SortCol::Gpu);
            return false;
        }
        if self.hits.col_vram.contains(x, y) {
            self.toggle_sort(SortCol::Vram);
            return false;
        }

        if self.hits.btn_end_task.contains(x, y) {
            self.end_selected_task();
            return false;
        }
        if self.hits.btn_open_loc.contains(x, y) {
            self.open_selected_location();
            return false;
        }
        if self.hits.btn_taskmgr.contains(x, y) {
            spawn_shell(open_windows_taskmgr);
            if !self.pinned {
                unsafe {
                    let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            return false;
        }

        if self.startup.open {
            if self.hits.btn_startup_toggle.contains(x, y) {
                if let Some(row) = self.startup_index() {
                    self.toggle_startup(row);
                }
                return false;
            }
            // Rows scroll under the header and action bar, so only accept clicks inside the list
            let list_top = HEADER_H + CARDS_H + COL_HEADER_H;
            let in_list = y >= list_top && y < self.height_dip - FOOTER_H;
            let pill = self.hits.startup_pills.iter().find(|(_, r)| r.contains(x, y)).map(|p| p.0);
            if let (true, Some(row)) = (in_list, pill) {
                self.toggle_startup(row);
                return false;
            }
        }

        for &(idx, r) in &self.hits.row_rects {
            if r.contains(x, y) {
                self.select_row(idx);
                self.repaint();
                return false;
            }
        }
        false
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
            v if v == VK_RETURN.0 && self.startup.open => {
                if let Some(row) = self.startup_index() {
                    self.toggle_startup(row);
                }
            }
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

/// Skips the call when a nested message arrives while the app is already in use,
/// because a double borrow would abort the process.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let x = (lparam.0 & 0xFFFF) as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
    match msg {
        WM_MON_SNAPSHOT => {
            with_app(|app| app.consume_background_snapshot());
        }
        WM_MON_STARTUP => {
            with_app(|app| app.consume_startup_update());
        }
        WM_PAINT => {
            let _ = ValidateRect(hwnd, None);
            with_app(|app| app.paint_now());
        }
        WM_MOUSEMOVE => {
            with_app(|app| app.on_mouse_move(x, y));
        }
        WM_LBUTTONDOWN => {
            // The drag loop pumps messages, so it must start after the borrow ends
            if with_app(|app| app.on_left_click(x, y)) == Some(true) {
                let _ = ReleaseCapture();
                SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
            }
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            with_app(|app| app.on_wheel(delta));
        }
        WM_KEYDOWN => {
            with_app(|app| app.on_key_down(wparam.0 as u16));
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                with_app(|app| app.on_char(ch));
            }
        }
        WM_ACTIVATE => {
            let inactive = (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE;
            // Stay open behind the administrator prompt
            if inactive && with_app(|app| !app.pinned && !app.startup.busy) == Some(true) {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        WM_DESTROY => {
            with_app(|app| app.stop_flag.store(true, Ordering::SeqCst));
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

/// Shell calls can pump messages, so they run off the UI thread.
fn spawn_shell(f: impl FnOnce() + Send + 'static) {
    let _ = thread::Builder::new().name("ObsidianMon-Shell".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        f();
    });
}

/// Applies an optional change, then reloads the list from Windows so the UI shows the real state.
fn spawn_startup_job(hwnd: HWND, shared: Arc<Mutex<Option<StartupUpdate>>>, change: Option<(StartupEntry, bool)>) {
    let hwnd_raw = hwnd.0 as isize;
    spawn_shell(move || {
        let error = change.and_then(|(entry, on)| startup::apply(&entry, on).err());
        let update = StartupUpdate { entries: startup::list(), error };
        if let Ok(mut g) = shared.lock() {
            *g = Some(update);
        }
        unsafe {
            let _ = PostMessageW(HWND(hwnd_raw as *mut _), WM_MON_STARTUP, WPARAM(0), LPARAM(0));
        }
    });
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

        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.first().is_some_and(|a| a == startup::ELEVATED_ARG) {
            std::process::exit(startup::run_elevated(&args[1..]));
        }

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
        // Opened from the bar, so the cursor tells which edge the bar is on
        let y = if cursor.y < (mi.rcMonitor.top + mi.rcMonitor.bottom) / 2 {
            mi.rcMonitor.top + bar_clearance
        } else {
            mi.rcMonitor.bottom - phys_h - bar_clearance
        };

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
            startup: StartupState::default(),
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
        if args.iter().any(|a| a == "--startup") {
            app.set_startup_open(true);
        }
        app.paint_now();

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
