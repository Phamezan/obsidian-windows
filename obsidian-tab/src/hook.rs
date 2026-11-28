use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::thread;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, KEYEVENTF_KEYUP, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LCONTROL, VK_LEFT,
    VK_LMENU, VK_LSHIFT, VK_MENU, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, IsWindowVisible, PostMessageW,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_UP, MSG, WH_KEYBOARD_LL, WM_APP, WM_KEYUP, WM_QUIT,
    WM_SYSKEYUP,
};

pub const WM_OBSIDIAN_ALTTAB: u32 = WM_APP + 1; // wparam: 1 = reverse, 0 = forward
pub const WM_OBSIDIAN_COMMIT: u32 = WM_APP + 2;
pub const WM_OBSIDIAN_NAV: u32 = WM_APP + 3; // wparam: vk code

pub const VK_Q: u32 = 0x51;
pub const VK_X: u32 = 0x58;
pub const VK_1: u32 = 0x31;
pub const VK_9: u32 = 0x39;
const VK_DUMMY_MENU_CANCEL: u8 = 0xE8;
const SELF_EXTRA_INFO: usize = 0x4F42_5354; // 'OBST'

static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_ENABLED: AtomicBool = AtomicBool::new(true);
static OVERLAY_ACTIVE: AtomicBool = AtomicBool::new(false);
static ALT_DOWN: AtomicBool = AtomicBool::new(false);
static SHIFT_DOWN: AtomicBool = AtomicBool::new(false);
static CTRL_DOWN: AtomicBool = AtomicBool::new(false);
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);

pub struct KeyboardHook {
    join: Option<thread::JoinHandle<()>>,
}

impl KeyboardHook {
    pub fn start(target_hwnd: HWND) -> Self {
        TARGET_HWND.store(target_hwnd.0 as isize, Ordering::SeqCst);
        let join = thread::Builder::new()
            .name("ObsidianTab-KbHook".into())
            .spawn(hook_thread_main)
            .ok();
        Self { join }
    }

    pub fn set_enabled(&self, enabled: bool) {
        HOOK_ENABLED.store(enabled, Ordering::SeqCst);
        if !enabled {
            OVERLAY_ACTIVE.store(false, Ordering::SeqCst);
        }
    }

    pub fn notify_overlay_closed(&self) {
        OVERLAY_ACTIVE.store(false, Ordering::SeqCst);
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn hook_thread_main() {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        HOOK_THREAD_ID.store(GetCurrentThreadId(), Ordering::SeqCst);

        let Ok(hhook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), None, 0) else {
            return;
        };
        HOOK_HANDLE.store(hhook.0 as isize, Ordering::SeqCst);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnhookWindowsHookEx(hhook);
        HOOK_HANDLE.store(0, Ordering::SeqCst);
    }
}

fn cancel_alt_menu_async() {
    thread::spawn(|| unsafe {
        keybd_event(VK_DUMMY_MENU_CANCEL, 0, Default::default(), SELF_EXTRA_INFO);
        keybd_event(VK_DUMMY_MENU_CANCEL, 0, KEYEVENTF_KEYUP, SELF_EXTRA_INFO);
    });
}

unsafe extern "system" fn hook_proc(ncode: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let hhook = HHOOK(HOOK_HANDLE.load(Ordering::Relaxed) as *mut _);

    if ncode >= 0 && HOOK_ENABLED.load(Ordering::Relaxed) {
        let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);

        if kb.dwExtraInfo == SELF_EXTRA_INFO {
            return CallNextHookEx(hhook, ncode, wparam, lparam);
        }

        let vk = kb.vkCode;
        let msg = wparam.0 as u32;
        let is_up = (kb.flags.0 & LLKHF_UP.0) != 0 || msg == WM_KEYUP || msg == WM_SYSKEYUP;
        let is_down = !is_up;
        let target = HWND(TARGET_HWND.load(Ordering::Relaxed) as *mut _);

        // Track modifiers; ALWAYS pass modifier events through to OS (zero sticky keys!)
        if vk == VK_LMENU.0 as u32 || vk == VK_RMENU.0 as u32 || vk == VK_MENU.0 as u32 {
            ALT_DOWN.store(is_down, Ordering::Relaxed);
            if is_up && OVERLAY_ACTIVE.swap(false, Ordering::SeqCst) {
                let _ = PostMessageW(target, WM_OBSIDIAN_COMMIT, WPARAM(0), LPARAM(0));
            }
            return CallNextHookEx(hhook, ncode, wparam, lparam);
        }

        if vk == VK_LSHIFT.0 as u32 || vk == VK_RSHIFT.0 as u32 || vk == VK_SHIFT.0 as u32 {
            SHIFT_DOWN.store(is_down, Ordering::Relaxed);
            return CallNextHookEx(hhook, ncode, wparam, lparam);
        }

        if vk == VK_LCONTROL.0 as u32 || vk == VK_RCONTROL.0 as u32 || vk == VK_CONTROL.0 as u32 {
            CTRL_DOWN.store(is_down, Ordering::Relaxed);
            return CallNextHookEx(hhook, ncode, wparam, lparam);
        }

        // Alt + Tab / Alt + Shift + Tab
        if vk == VK_TAB.0 as u32 && is_down {
            let alt_held = ALT_DOWN.load(Ordering::Relaxed) || (kb.flags.0 & LLKHF_ALTDOWN.0) != 0;
            if alt_held && !CTRL_DOWN.load(Ordering::Relaxed) {
                let was_active = OVERLAY_ACTIVE.swap(true, Ordering::SeqCst);
                if !was_active {
                    cancel_alt_menu_async();
                }
                let rev = if SHIFT_DOWN.load(Ordering::Relaxed) { 1 } else { 0 };
                let _ = PostMessageW(target, WM_OBSIDIAN_ALTTAB, WPARAM(rev), LPARAM(0));
                return LRESULT(1); // Suppress native Windows Alt+Tab
            }
        }

        // Overlay navigation keys ONLY while overlay is genuinely visible
        if OVERLAY_ACTIVE.load(Ordering::Relaxed) && is_down {
            if !IsWindowVisible(target).as_bool() {
                OVERLAY_ACTIVE.store(false, Ordering::SeqCst);
                return CallNextHookEx(hhook, ncode, wparam, lparam);
            }

            let is_nav = vk == VK_LEFT.0 as u32
                || vk == VK_RIGHT.0 as u32
                || vk == VK_UP.0 as u32
                || vk == VK_DOWN.0 as u32
                || vk == VK_ESCAPE.0 as u32
                || vk == VK_RETURN.0 as u32
                || vk == VK_Q
                || vk == VK_SPACE.0 as u32
                || vk == VK_X
                || vk == VK_DELETE.0 as u32
                || (VK_1..=VK_9).contains(&vk);

            if is_nav {
                if vk == VK_ESCAPE.0 as u32
                    || vk == VK_RETURN.0 as u32
                    || (VK_1..=VK_9).contains(&vk)
                {
                    OVERLAY_ACTIVE.store(false, Ordering::SeqCst);
                }
                let _ = PostMessageW(target, WM_OBSIDIAN_NAV, WPARAM(vk as usize), LPARAM(0));
                return LRESULT(1);
            }
        }
    }

    CallNextHookEx(hhook, ncode, wparam, lparam)
}
