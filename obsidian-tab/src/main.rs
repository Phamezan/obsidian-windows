#![windows_subsystem = "windows"]

mod fullscreen_guard;
mod hook;
mod renderer;
mod settings;
mod tray;
mod windows_enum;

use fullscreen_guard::FullscreenGuard;
use hook::{KeyboardHook, VK_1, VK_9, VK_Q, VK_X, WM_OBSIDIAN_ALTTAB, WM_OBSIDIAN_COMMIT, WM_OBSIDIAN_NAV};
use renderer::{LayoutHits, PaintState, Renderer, FOOTER_H, RAIL_HEADER_H, ROW_GAP, ROW_H};
use settings::UserSettings;
use std::cell::RefCell;
use tray::{
    TrayIcon, CMD_QUIT, CMD_TOGGLE_ENABLED, CMD_TOGGLE_FS_GUARD, CMD_TOGGLE_MONITOR, WM_TRAY_ICON,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmSetWindowAttribute,
    DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWMWCP_ROUND, DWMWA_BORDER_COLOR,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWM_THUMBNAIL_PROPERTIES,
    DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MonitorFromPoint, ValidateRect, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_LMENU, VK_RETURN, VK_RIGHT,
    VK_RMENU, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, KillTimer,
    LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, SetWindowPos,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, IDC_ARROW, MSG,
    SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_enum::{activate_window, enumerate_windows, WindowEntry};

const TIMER_ALT_WATCHDOG: usize = 1;
const TIMER_FS_GUARD: usize = 2;
const BASE_MODAL_W: f32 = 1280.0;
const MIN_MODAL_H: f32 = 520.0;
const MAX_MODAL_H: f32 = 720.0;

struct AppState {
    hwnd: HWND,
    settings: UserSettings,
    enabled: bool,
    visible: bool,
    renderer: Renderer,
    hook: Option<KeyboardHook>,
    tray: Option<TrayIcon>,
    fs_guard: FullscreenGuard,

    all_entries: Vec<WindowEntry>,
    filtered_indices: Vec<usize>,
    selected: usize,
    hovered_row: Option<usize>,
    hovered_close: Option<usize>,
    scroll_offset: f32,

    active_monitor: HMONITOR,
    width_dip: f32,
    height_dip: f32,
    dpi_scale: f32,
    hits: LayoutHits,

    thumb_id: isize,
    thumb_src: HWND,

    open_cursor: POINT,
    mouse_moved: bool,
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

impl AppState {
    fn filtered_entries(&self) -> Vec<&WindowEntry> {
        self.filtered_indices
            .iter()
            .filter_map(|&i| self.all_entries.get(i))
            .collect()
    }

    fn selected_entry(&self) -> Option<&WindowEntry> {
        self.filtered_indices
            .get(self.selected)
            .and_then(|&i| self.all_entries.get(i))
    }

    fn handle_alt_tab(&mut self, reverse: bool) {
        if !self.visible {
            self.open_overlay(reverse);
        } else if !self.filtered_indices.is_empty() {
            self.move_selection(if reverse { -1 } else { 1 });
        }
    }

    fn open_overlay(&mut self, reverse: bool) {
        self.all_entries = enumerate_windows(self.hwnd);
        if self.all_entries.is_empty() {
            if let Some(h) = &self.hook {
                h.notify_overlay_closed();
            }
            return;
        }

        unsafe {
            let _ = GetCursorPos(&mut self.open_cursor);
            self.active_monitor = MonitorFromPoint(self.open_cursor, MONITOR_DEFAULTTONEAREST);
        }
        self.mouse_moved = false;
        self.hovered_row = None;
        self.hovered_close = None;
        self.scroll_offset = 0.0;

        self.apply_monitor_filter(true);

        let count = self.filtered_indices.len();
        self.selected = if count <= 1 {
            0
        } else if reverse {
            count - 1
        } else {
            1
        };

        // Determine monitor bounds & DPI
        let (x, y, phys_w, phys_h, dpi) = self.compute_window_placement();
        self.dpi_scale = dpi / 96.0;
        self.width_dip = phys_w as f32 / self.dpi_scale;
        self.height_dip = phys_h as f32 / self.dpi_scale;

        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                x,
                y,
                phys_w as i32,
                phys_h as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.visible = true;

        let _ = self.renderer.ensure_target(self.hwnd, phys_w, phys_h, dpi);
        self.rebuild_renderer_icons();
        self.ensure_selected_visible();
        self.switch_hero_thumbnail();
        self.repaint();

        unsafe {
            let _ = SetTimer(self.hwnd, TIMER_ALT_WATCHDOG, 40, None);
        }
    }

    fn compute_window_placement(&self) -> (i32, i32, u32, u32, f32) {
        unsafe {
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            let _ = GetDpiForMonitor(self.active_monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let dpi = dpi_x.max(96) as f32;
            let scale = dpi / 96.0;

            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(self.active_monitor, &mut mi);
            let mon_w = (mi.rcWork.right - mi.rcWork.left) as f32 / scale;
            let mon_h = (mi.rcWork.bottom - mi.rcWork.top) as f32 / scale;

            let target_w = BASE_MODAL_W.min(mon_w * 0.68).clamp(860.0, BASE_MODAL_W);
            let desired_h = (150.0 + self.filtered_indices.len() as f32 * (ROW_H + ROW_GAP))
                .clamp(MIN_MODAL_H, MAX_MODAL_H);
            let target_h = desired_h.min(mon_h * 0.72);

            let phys_w = (target_w * scale).round() as u32;
            let phys_h = (target_h * scale).round() as u32;
            let x = mi.rcWork.left + ((mi.rcWork.right - mi.rcWork.left) - phys_w as i32) / 2;
            let y = mi.rcWork.top + ((mi.rcWork.bottom - mi.rcWork.top) - phys_h as i32) / 2;
            (x, y, phys_w, phys_h, dpi)
        }
    }

    fn apply_monitor_filter(&mut self, allow_empty_fallback: bool) {
        if !self.settings.current_monitor_only || self.active_monitor.0.is_null() {
            self.filtered_indices = (0..self.all_entries.len()).collect();
            return;
        }
        let filtered: Vec<usize> = self
            .all_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.monitor == self.active_monitor)
            .map(|(i, _)| i)
            .collect();

        if filtered.is_empty() && allow_empty_fallback {
            self.filtered_indices = (0..self.all_entries.len()).collect();
        } else {
            self.filtered_indices = filtered;
        }
    }

    fn rebuild_renderer_icons(&mut self) {
        let mut owned_slice: Vec<WindowEntry> = Vec::new();
        // Renderer only reads icon handles from slice; build temporary view
        let refs: Vec<&WindowEntry> = self.filtered_entries();
        let _ = &mut owned_slice;
        // Convert directly via a tiny helper
        let temp_entries: Vec<WindowEntry> = refs
            .iter()
            .map(|e| WindowEntry {
                hwnd: e.hwnd,
                monitor: e.monitor,
                title: String::new(),
                app_name: String::new(),
                process_name: String::new(),
                icon: e.icon.and_then(|h| unsafe { windows::Win32::UI::WindowsAndMessaging::CopyIcon(h).ok() }),
            })
            .collect();
        self.renderer.rebuild_icons(&temp_entries);
    }

    fn set_monitor_only(&mut self, current_only: bool) {
        if self.settings.current_monitor_only == current_only {
            return;
        }
        self.settings.current_monitor_only = current_only;
        self.settings.save();

        if !self.visible {
            return;
        }

        let prev_hwnd = self.selected_entry().map(|e| e.hwnd).unwrap_or_default();
        self.apply_monitor_filter(false);
        self.scroll_offset = 0.0;
        self.hovered_row = None;
        self.hovered_close = None;

        self.selected = self
            .filtered_indices
            .iter()
            .position(|&i| self.all_entries[i].hwnd == prev_hwnd)
            .unwrap_or(0);

        self.rebuild_renderer_icons();
        self.ensure_selected_visible();
        self.switch_hero_thumbnail();
        self.repaint();
    }

    fn move_selection(&mut self, delta: i32) {
        let n = self.filtered_indices.len();
        if n == 0 {
            return;
        }
        let next = ((self.selected as i32 + delta).rem_euclid(n as i32)) as usize;
        self.selected = next;
        self.ensure_selected_visible();
        self.switch_hero_thumbnail();
        self.repaint();
    }

    fn ensure_selected_visible(&mut self) {
        let list_h = (self.height_dip - FOOTER_H - RAIL_HEADER_H - 12.0).max(ROW_H);
        let row_y = (self.selected as f32) * (ROW_H + ROW_GAP);
        if row_y < self.scroll_offset {
            self.scroll_offset = row_y;
        } else if row_y + ROW_H > self.scroll_offset + list_h {
            self.scroll_offset = (row_y + ROW_H - list_h).max(0.0);
        }
    }

    fn handle_nav(&mut self, vk: u32) {
        if !self.visible {
            return;
        }
        if vk == VK_Q || vk == VK_SPACE.0 as u32 {
            self.set_monitor_only(!self.settings.current_monitor_only);
            return;
        }
        if vk == VK_ESCAPE.0 as u32 {
            self.close_overlay();
            return;
        }
        if self.filtered_indices.is_empty() {
            return;
        }
        if (VK_1..=VK_9).contains(&vk) {
            let idx = (vk - VK_1) as usize;
            if idx < self.filtered_indices.len() {
                self.selected = idx;
                self.commit_selection();
            }
            return;
        }
        if vk == VK_DOWN.0 as u32 || vk == VK_RIGHT.0 as u32 {
            self.move_selection(1);
        } else if vk == VK_UP.0 as u32 || vk == VK_LEFT.0 as u32 {
            self.move_selection(-1);
        } else if vk == VK_RETURN.0 as u32 {
            self.commit_selection();
        } else if vk == VK_X || vk == VK_DELETE.0 as u32 {
            self.close_window_at(self.selected);
        }
    }

    fn close_window_at(&mut self, filtered_idx: usize) {
        let Some(&all_idx) = self.filtered_indices.get(filtered_idx) else {
            return;
        };
        let target_hwnd = self.all_entries[all_idx].hwnd;
        unsafe {
            let _ = PostMessageW(target_hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        self.unregister_thumbnail();
        self.all_entries.remove(all_idx);

        if self.all_entries.is_empty() {
            self.close_overlay();
            return;
        }

        self.apply_monitor_filter(false);
        if self.selected >= self.filtered_indices.len() {
            self.selected = self.filtered_indices.len().saturating_sub(1);
        }
        self.hovered_row = None;
        self.hovered_close = None;
        self.rebuild_renderer_icons();
        self.ensure_selected_visible();
        self.switch_hero_thumbnail();
        self.repaint();
    }

    fn commit_selection(&mut self) {
        if !self.visible {
            if let Some(h) = &self.hook {
                h.notify_overlay_closed();
            }
            return;
        }
        let target = self.selected_entry().map(|e| e.hwnd).unwrap_or_default();
        self.close_overlay();
        if !target.0.is_null() {
            activate_window(target);
        }
    }

    fn close_overlay(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_ALT_WATCHDOG);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
        self.unregister_thumbnail();
        self.all_entries.clear();
        self.filtered_indices.clear();
        self.renderer.clear_session_resources();
        if let Some(h) = &self.hook {
            h.notify_overlay_closed();
        }
        // Trim working set when idle so idle RAM stays tiny (~2-5 MB)
        unsafe {
            let _ = K32EmptyWorkingSet(GetCurrentProcess());
        }
    }

    fn switch_hero_thumbnail(&mut self) {
        let Some(cur) = self.selected_entry() else {
            self.unregister_thumbnail();
            return;
        };
        let target = cur.hwnd;
        if self.thumb_id != 0 && self.thumb_src == target {
            self.update_hero_thumbnail();
            return;
        }
        self.unregister_thumbnail();
        unsafe {
            if let Ok(id) = DwmRegisterThumbnail(self.hwnd, target) {
                if id != 0 {
                    self.thumb_id = id;
                    self.thumb_src = target;
                    self.update_hero_thumbnail();
                }
            }
        }
    }

    fn update_hero_thumbnail(&mut self) {
        if self.thumb_id == 0 {
            return;
        }
        let box_r = self
            .renderer
            .compute_preview_phys_rect(self.width_dip, self.height_dip, self.dpi_scale);
        let box_w = (box_r.right - box_r.left).max(1);
        let box_h = (box_r.bottom - box_r.top).max(1);

        let mut dst = box_r;
        unsafe {
            if let Ok(src_sz) = DwmQueryThumbnailSourceSize(self.thumb_id) {
                if src_sz.cx > 0 && src_sz.cy > 0 {
                    let scale =
                        (box_w as f64 / src_sz.cx as f64).min(box_h as f64 / src_sz.cy as f64);
                    let fit_w = ((src_sz.cx as f64 * scale).round() as i32).max(1);
                    let fit_h = ((src_sz.cy as f64 * scale).round() as i32).max(1);
                    dst.left = box_r.left + (box_w - fit_w) / 2;
                    dst.top = box_r.top + (box_h - fit_h) / 2;
                    dst.right = dst.left + fit_w;
                    dst.bottom = dst.top + fit_h;
                }
            }

            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION
                    | DWM_TNP_VISIBLE
                    | DWM_TNP_OPACITY
                    | DWM_TNP_SOURCECLIENTAREAONLY,
                rcDestination: dst,
                fVisible: true.into(),
                opacity: 255,
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            };
            let _ = DwmUpdateThumbnailProperties(self.thumb_id, &props);
        }
    }

    fn unregister_thumbnail(&mut self) {
        if self.thumb_id != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(self.thumb_id);
            }
            self.thumb_id = 0;
            self.thumb_src = HWND::default();
        }
    }

    fn repaint(&mut self) {
        if !self.visible {
            return;
        }
        // Build temporary owned slice for paint (lightweight clones of strings only)
        let entries_view: Vec<WindowEntry> = self
            .filtered_indices
            .iter()
            .map(|&i| {
                let e = &self.all_entries[i];
                WindowEntry {
                    hwnd: e.hwnd,
                    monitor: e.monitor,
                    title: e.title.clone(),
                    app_name: e.app_name.clone(),
                    process_name: e.process_name.clone(),
                    icon: None, // Renderer already holds cached ID2D1Bitmaps
                }
            })
            .collect();

        let state = PaintState {
            entries: &entries_view,
            selected: self.selected,
            hovered_row: self.hovered_row,
            hovered_close: self.hovered_close,
            monitor_only: self.settings.current_monitor_only,
            scroll_offset: self.scroll_offset,
            width_dip: self.width_dip,
            height_dip: self.height_dip,
            dpi_scale: self.dpi_scale,
            has_live_thumb: self.thumb_id != 0,
        };
        self.hits = self.renderer.paint(&state);
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn has_mouse_moved(&mut self) -> bool {
        if self.mouse_moved {
            return true;
        }
        let mut cur = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut cur);
        }
        if (cur.x - self.open_cursor.x).abs() >= 6 || (cur.y - self.open_cursor.y).abs() >= 6 {
            self.mouse_moved = true;
            return true;
        }
        false
    }

    fn on_mouse_move(&mut self, px_phys: i32, py_phys: i32) {
        if !self.visible {
            return;
        }
        let x = px_phys as f32 / self.dpi_scale;
        let y = py_phys as f32 / self.dpi_scale;

        let mut new_row = None;
        let mut new_close = None;
        for (i, r) in self.hits.row_rects.iter().enumerate() {
            if r.contains(x, y) {
                new_row = Some(i);
                if self.hits.close_rects.get(i).is_some_and(|c| c.contains(x, y)) {
                    new_close = Some(i);
                }
                break;
            }
        }

        let moved = self.has_mouse_moved();
        let mut changed = new_row != self.hovered_row || new_close != self.hovered_close;
        self.hovered_row = new_row;
        self.hovered_close = new_close;

        if moved {
            if let Some(idx) = new_row {
                if idx != self.selected {
                    self.selected = idx;
                    self.switch_hero_thumbnail();
                    changed = true;
                }
            }
        }

        if changed {
            self.repaint();
        }
    }

    fn on_left_click(&mut self, px_phys: i32, py_phys: i32) {
        if !self.visible {
            return;
        }
        let x = px_phys as f32 / self.dpi_scale;
        let y = py_phys as f32 / self.dpi_scale;

        if self.hits.pill_all.contains(x, y) {
            self.set_monitor_only(false);
            return;
        }
        if self.hits.pill_monitor.contains(x, y) {
            self.set_monitor_only(true);
            return;
        }
        for (i, c) in self.hits.close_rects.iter().enumerate() {
            if self.hovered_row == Some(i) && c.contains(x, y) {
                self.close_window_at(i);
                return;
            }
        }
        for (i, r) in self.hits.row_rects.iter().enumerate() {
            if r.contains(x, y) {
                self.selected = i;
                self.commit_selection();
                return;
            }
        }
    }

    fn on_middle_click(&mut self, px_phys: i32, py_phys: i32) {
        if !self.visible {
            return;
        }
        let x = px_phys as f32 / self.dpi_scale;
        let y = py_phys as f32 / self.dpi_scale;
        for (i, r) in self.hits.row_rects.iter().enumerate() {
            if r.contains(x, y) {
                self.close_window_at(i);
                return;
            }
        }
    }

    fn on_wheel(&mut self, delta: i16) {
        if !self.visible || self.filtered_indices.is_empty() {
            return;
        }
        let total_h = self.filtered_indices.len() as f32 * (ROW_H + ROW_GAP);
        let view_h = (self.height_dip - FOOTER_H - RAIL_HEADER_H - 12.0).max(ROW_H);
        let max_scroll = (total_h - view_h).max(0.0);
        let step = if delta > 0 { -(ROW_H + ROW_GAP) } else { ROW_H + ROW_GAP };
        let next = (self.scroll_offset + step).clamp(0.0, max_scroll);
        if (next - self.scroll_offset).abs() > 0.5 {
            self.scroll_offset = next;
            self.repaint();
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_OBSIDIAN_ALTTAB => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.handle_alt_tab(wparam.0 != 0);
                }
            });
            LRESULT(0)
        }
        WM_OBSIDIAN_COMMIT => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.commit_selection();
                }
            });
            LRESULT(0)
        }
        WM_OBSIDIAN_NAV => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.handle_nav(wparam.0 as u32);
                }
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_FS_GUARD => {
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.fs_guard.tick();
                }
            });
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ALT_WATCHDOG => {
            let alt_down = ((GetAsyncKeyState(VK_LMENU.0 as i32) as u16) & 0x8000) != 0
                || ((GetAsyncKeyState(VK_RMENU.0 as i32) as u16) & 0x8000) != 0;
            if !alt_down {
                STATE.with(|s| {
                    if let Some(st) = s.borrow_mut().as_mut() {
                        if st.visible {
                            st.commit_selection();
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.on_mouse_move(x, y);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.on_left_click(x, y);
                }
            });
            LRESULT(0)
        }
        WM_MBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.on_middle_click(x, y);
                }
            });
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            STATE.with(|s| {
                if let Some(st) = s.borrow_mut().as_mut() {
                    st.on_wheel(delta);
                }
            });
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            if (lparam.0 as u32) == WM_RBUTTONUP {
                STATE.with(|s| {
                    if let Some(st) = s.borrow().as_ref() {
                        if let Some(tray) = &st.tray {
                            tray.show_menu(
                                st.enabled,
                                st.settings.current_monitor_only,
                                st.fs_guard.enabled,
                            );
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let cmd = wparam.0 & 0xFFFF;
            match cmd {
                CMD_TOGGLE_ENABLED => {
                    STATE.with(|s| {
                        if let Some(st) = s.borrow_mut().as_mut() {
                            st.enabled = !st.enabled;
                            if let Some(h) = &st.hook {
                                h.set_enabled(st.enabled);
                            }
                            if !st.enabled && st.visible {
                                st.close_overlay();
                            }
                        }
                    });
                }
                CMD_TOGGLE_MONITOR => {
                    STATE.with(|s| {
                        if let Some(st) = s.borrow_mut().as_mut() {
                            let next = !st.settings.current_monitor_only;
                            st.set_monitor_only(next);
                        }
                    });
                }
                CMD_TOGGLE_FS_GUARD => {
                    STATE.with(|s| {
                        if let Some(st) = s.borrow_mut().as_mut() {
                            let next = !st.fs_guard.enabled;
                            st.fs_guard.set_enabled(next);
                        }
                    });
                }
                CMD_QUIT => {
                    PostQuitMessage(0);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        // Single instance mutex
        let _mutex = CreateMutexW(None, true, w!("Local\\ObsidianTab_SingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("ObsidianTabOverlayClass");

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
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name,
            PCWSTR(w!("ObsidianTab").as_ptr()),
            WS_POPUP,
            0,
            0,
            100,
            100,
            None,
            None,
            hinst,
            None,
        )
        .expect("CreateWindowExW failed");

        // Native Windows 11 dark rounded window + subtle obsidian hairline border (#26262C)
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

        let renderer = Renderer::new().expect("Direct2D/DirectWrite init failed");
        let settings = UserSettings::load();
        let tray = TrayIcon::new(hwnd);
        let hook = KeyboardHook::start(hwnd);

        STATE.with(|s| {
            *s.borrow_mut() = Some(AppState {
                hwnd,
                settings,
                enabled: true,
                visible: false,
                renderer,
                hook: Some(hook),
                tray: Some(tray),
                fs_guard: FullscreenGuard::new(),
                all_entries: Vec::new(),
                filtered_indices: Vec::new(),
                selected: 0,
                hovered_row: None,
                hovered_close: None,
                scroll_offset: 0.0,
                active_monitor: HMONITOR::default(),
                width_dip: BASE_MODAL_W,
                height_dip: 620.0,
                dpi_scale: 1.0,
                hits: LayoutHits::default(),
                thumb_id: 0,
                thumb_src: HWND::default(),
                open_cursor: POINT::default(),
                mouse_moved: false,
            });
        });

        // Start 400ms fullscreen guard (hides YASB's 1px AutoHideZone while gaming fullscreen)
        let _ = SetTimer(hwnd, TIMER_FS_GUARD, 400, None);

        // Trim initial startup working set right away
        let _ = K32EmptyWorkingSet(GetCurrentProcess());

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        // Clean shutdown (drop hook & tray icon cleanly)
        STATE.with(|s| {
            *s.borrow_mut() = None;
        });
    }
}
