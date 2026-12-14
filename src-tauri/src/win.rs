//! Windows-only: global mouse hook that notices "dragging + Shift held", plus small Win32 helpers.

use std::{
    ffi::c_void,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::Sender,
        OnceLock,
    },
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION},
    },
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT},
        WindowsAndMessaging::{
            CallNextHookEx, GetAncestor, GetCursorPos, GetMessageW, GetWindowThreadProcessId, KillTimer, PostThreadMessageW, SetTimer, SetWindowPos, SetWindowsHookExW,
            UnhookWindowsHookEx, WindowFromPoint, GA_ROOT, HWND_TOPMOST, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, SWP_NOACTIVATE, SWP_SHOWWINDOW, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP,
            WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SYSKEYDOWN, WM_TIMER,
        },
    },
};

pub enum HookEvent {
    /// A drag passed the threshold while Shift was held; `ox, oy` = where it started.
    ShiftDrag { ox: i32, oy: i32 },
    /// The button went up after a Shift-drag was noticed.
    Released,
    /// 1-8 picks a wedge, 0 = Escape (cancel), during a Shift-drag.
    Key { n: u32 },
    /// Ctrl+Space in File Explorer or on the desktop: preview the selected file.
    Peek { root: isize },
    /// Ctrl+Shift+Space in File Explorer: the list of actions for the selected files (the keyboard way).
    Actions { root: isize },
    /// What the wheel's own window is told by the drag it sits under (it is an OLE drop target).
    Ole(Ole),
}

pub enum Ole {
    Enter(Vec<std::path::PathBuf>),
    Over(i32, i32),
    Drop(i32, i32),
    Leave,
}

/// Hands an event to the thread that runs the wheel (from the window's own thread).
pub fn send(ev: HookEvent) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(ev);
    }
}

static TX: OnceLock<Sender<HookEvent>> = OnceLock::new();
const THRESHOLD: i32 = 10;
/// Ctrl+Space is only taken from Explorer while Quick look is on.
static PEEK: AtomicBool = AtomicBool::new(false);
/// Digits are only taken from other apps while the wheel is actually on screen.
static MENU_OPEN: AtomicBool = AtomicBool::new(false);
/// The left button is down / a Shift-drag was noticed since it went down. Atomics, so the watchdog
/// can clear them when the hook missed the button going up (elevated window, lock screen).
static DOWN: AtomicBool = AtomicBool::new(false);
static FIRED: AtomicBool = AtomicBool::new(false);
static DOWN_AT: AtomicU64 = AtomicU64::new(0);
/// Milliseconds since start of the last mouse event the hook saw (it proves the hook is alive).
static BEAT: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn pack(x: i32, y: i32) -> u64 {
    ((x as u32 as u64) << 32) | y as u32 as u64
}

fn unpack(v: u64) -> (i32, i32) {
    ((v >> 32) as u32 as i32, v as u32 as i32)
}

pub fn set_peek(on: bool) {
    PEEK.store(on, Ordering::Relaxed);
}

/// The wheel is on screen with its files: number keys belong to it.
pub fn set_menu_open(open: bool) {
    MENU_OPEN.store(open, Ordering::SeqCst);
}

/// Whether number keys are being taken from other programs right now.
pub fn keys_held_back() -> bool {
    FIRED.load(Ordering::SeqCst) && MENU_OPEN.load(Ordering::SeqCst)
}

/// Forgets a drag in progress, so no key is held back after the wheel has closed.
pub fn reset_drag() {
    MENU_OPEN.store(false, Ordering::SeqCst);
    FIRED.store(false, Ordering::SeqCst);
    DOWN.store(false, Ordering::SeqCst);
}

/// Whether the button that starts a drag is down right now, by asking the system rather than the hook.
pub fn button_down() -> bool {
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{VK_LBUTTON, VK_RBUTTON},
        WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON},
    };
    unsafe {
        let vk = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0
    }
}

pub fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

/// Title of the top-level window under the point (for the test copy's source filter).
pub fn title_at(x: i32, y: i32) -> String {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowTextW;
    let mut buf = [0u16; 128];
    let n = unsafe { GetWindowTextW(root_at(x, y), buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        BEAT.store(now_ms(), Ordering::Relaxed);
        let info = &*(lparam as *const MSLLHOOKSTRUCT);
        let (x, y) = (info.pt.x, info.pt.y);
        match wparam as u32 {
            WM_LBUTTONDOWN => {
                DOWN_AT.store(pack(x, y), Ordering::Relaxed);
                DOWN.store(true, Ordering::Relaxed);
                FIRED.store(false, Ordering::Relaxed);
            }
            WM_MOUSEMOVE => {
                if !FIRED.load(Ordering::Relaxed) && DOWN.load(Ordering::Relaxed) {
                    let (ox, oy) = unpack(DOWN_AT.load(Ordering::Relaxed));
                    let far = (x - ox).abs() > THRESHOLD || (y - oy).abs() > THRESHOLD;
                    if far && GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000 != 0 {
                        FIRED.store(true, Ordering::Relaxed);
                        if let Some(tx) = TX.get() {
                            let _ = tx.send(HookEvent::ShiftDrag { ox, oy });
                        }
                    }
                }
            }
            WM_LBUTTONUP => {
                if FIRED.load(Ordering::Relaxed) {
                    if let Some(tx) = TX.get() {
                        let _ = tx.send(HookEvent::Released);
                    }
                }
                DOWN.store(false, Ordering::Relaxed);
                FIRED.store(false, Ordering::Relaxed);
            }
            _ => {}
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Number keys pick a wedge while the menu is open; Escape cancels it.
/// The focused Explorer window or desktop, only while its file list has the keyboard.
unsafe fn explorer_focused() -> Option<HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GUITHREADINFO};
    let class = |h: HWND| {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    };
    let fg = GetForegroundWindow();
    if !["CabinetWClass", "Progman", "WorkerW"].contains(&class(fg).as_str()) {
        return None;
    }
    let mut info: GUITHREADINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    // Ctrl+Space is only taken where the file list itself has the keyboard. Anywhere else (rename box,
    // address bar, search box, a dialog, a class not known) the key goes through to the app untouched.
    if GetGUIThreadInfo(GetWindowThreadProcessId(fg, std::ptr::null_mut()), &mut info) == 0
        || info.hwndFocus.is_null()
        || !info.hwndCaret.is_null()
        || !["DirectUIHWND", "SysListView32"].contains(&class(info.hwndFocus).as_str())
    {
        return None;
    }
    Some(fg)
}

unsafe extern "system" fn key_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && wparam as u32 == WM_KEYDOWN && (*(lparam as *const KBDLLHOOKSTRUCT)).vkCode == 0x20 && !FIRED.load(Ordering::Relaxed) && PEEK.load(Ordering::Relaxed) {
        // Ctrl+Space (without Shift/Alt) in Explorer opens the preview
        let down = |vk: u16| GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0;
        // Ctrl+Shift+Space opens the list of actions for the selected files, for people who do not drag
        if down(0x11) && !down(0x12) {
            if let (Some(fg), Some(tx)) = (explorer_focused(), TX.get()) {
                let root = fg as isize;
                let _ = tx.send(if down(VK_SHIFT) { HookEvent::Actions { root } } else { HookEvent::Peek { root } });
                return 1;
            }
        }
    }
    if code >= 0 && FIRED.load(Ordering::Relaxed) && matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        let vk = (*(lparam as *const KBDLLHOOKSTRUCT)).vkCode;
        let n = match vk {
            0x31..=0x38 => Some(vk - 0x30),
            0x61..=0x68 => Some(vk - 0x60), // numpad
            0x1B => Some(0),
            _ => None,
        };
        if let (Some(n), Some(tx)) = (n, TX.get()) {
            let _ = tx.send(HookEvent::Key { n });
            if n != 0 && MENU_OPEN.load(Ordering::SeqCst) {
                // keep the digit from reaching Explorer; Escape still cancels its drag
                return 1;
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Every click and key on the PC passes through the hooks, so they must never be slowed down.
/// Windows 11 puts tray apps into "Efficiency mode" (low priority, efficiency cores), which made
/// the whole system's mouse stutter (e.g. right-click menus); opt out for the process and give
/// the hook thread top priority.
unsafe fn keep_fast() {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, ProcessPowerThrottling, SetProcessInformation, SetThreadInformation, SetThreadPriority, ThreadPowerThrottling,
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, THREAD_POWER_THROTTLING_CURRENT_VERSION,
        THREAD_POWER_THROTTLING_EXECUTION_SPEED, THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_TIME_CRITICAL,
    };
    let p = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED, StateMask: 0 };
    SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &p as *const _ as _, std::mem::size_of_val(&p) as u32);
    let t = THREAD_POWER_THROTTLING_STATE { Version: THREAD_POWER_THROTTLING_CURRENT_VERSION, ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED, StateMask: 0 };
    SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &t as *const _ as _, std::mem::size_of_val(&t) as u32);
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
}

static HOOK_THREAD: AtomicU64 = AtomicU64::new(0);
const WM_REINSTALL: u32 = WM_APP + 1;
/// Test copies only: unhook silently, as Windows does to a hook that answers too slowly.
const WM_TEST_KILL: u32 = WM_APP + 2;
const HOOK_TIMER: usize = 0x524f;

type Hooks = (windows_sys::Win32::UI::WindowsAndMessaging::HHOOK, windows_sys::Win32::UI::WindowsAndMessaging::HHOOK);

unsafe fn install() -> Option<Hooks> {
    let module = GetModuleHandleW(std::ptr::null());
    let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), module, 0);
    if mouse.is_null() {
        return None;
    }
    // same thread, so the keyboard hook sees whether a Shift-drag is in progress
    let key = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_proc), module, 0);
    BEAT.store(now_ms(), Ordering::Relaxed);
    Some((mouse, key))
}

unsafe fn remove(h: Hooks) {
    UnhookWindowsHookEx(h.0);
    if !h.1.is_null() {
        UnhookWindowsHookEx(h.1);
    }
}

/// True when the cursor has travelled while the hook heard nothing: Windows drops a hook that
/// stalls past its time limit and never says so.
pub fn hook_looks_dead(silent_ms: u64, moved_px: i32) -> bool {
    silent_ms > 1500 && moved_px > 40
}

/// Test copies only: the hook disappears without a word.
pub fn test_kill_hook() {
    let t = HOOK_THREAD.load(Ordering::Relaxed) as u32;
    if t != 0 {
        unsafe { PostThreadMessageW(t, WM_TEST_KILL, 0, 0) };
    }
}

/// Installs the low-level mouse hook on its own thread (it needs a message loop). The same thread
/// checks once a second that the hook still hears the mouse, and installs it again when it does not.
pub fn start_hook(tx: Sender<HookEvent>) {
    let _ = TX.set(tx);
    std::thread::spawn(|| unsafe {
        keep_fast();
        HOOK_THREAD.store(windows_sys::Win32::System::Threading::GetCurrentThreadId() as u64, Ordering::Relaxed);
        let Some(first) = install() else {
            crate::log("mouse hook failed");
            return;
        };
        crate::log("mouse hook installed");
        let mut hooks = Some(first);
        SetTimer(std::ptr::null_mut(), HOOK_TIMER, 1000, None);
        let mut last = cursor().unwrap_or((0, 0));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            match msg.message {
                WM_TIMER => {
                    let Some(now) = cursor() else { continue };
                    let moved = (now.0 - last.0).abs().max((now.1 - last.1).abs());
                    last = now;
                    let silent = now_ms().saturating_sub(BEAT.load(Ordering::Relaxed));
                    // hooks is None when the last attempt to install them failed
                    if hook_looks_dead(silent, moved) || hooks.is_none() {
                        crate::log(&format!("mouse hook silent for {silent} ms while the cursor moved {moved} px; installing it again"));
                        PostThreadMessageW(HOOK_THREAD.load(Ordering::Relaxed) as u32, WM_REINSTALL, 0, 0);
                    }
                }
                WM_REINSTALL => {
                    if let Some(h) = hooks.take() {
                        remove(h);
                    }
                    hooks = install();
                    crate::log(if hooks.is_some() { "mouse hook installed again" } else { "mouse hook could not be installed again" });
                    reset_drag();
                }
                WM_TEST_KILL => {
                    if let Some(h) = hooks.take() {
                        remove(h);
                    }
                    // silent: the code keeps believing it has hooks; only the silence gives it away
                    hooks = Some((std::ptr::null_mut(), std::ptr::null_mut()));
                    crate::log("test: hook removed");
                }
                _ => {}
            }
        }
        KillTimer(std::ptr::null_mut(), HOOK_TIMER);
    });
}

fn root_at(x: i32, y: i32) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}

fn pid_at(x: i32, y: i32) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(root_at(x, y), &mut pid) };
    pid
}

pub fn is_own_window_at(x: i32, y: i32) -> bool {
    pid_at(x, y) == unsafe { GetCurrentProcessId() }
}

/// True when the window under the point belongs to explorer.exe (desktop, File Explorer).
pub fn is_explorer_at(x: i32, y: i32) -> bool {
    let pid = pid_at(x, y);
    if pid == 0 {
        return false;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        ok && String::from_utf16_lossy(&buf[..len as usize]).to_lowercase().ends_with("\\explorer.exe")
    }
}

/// Moves, sizes and shows a window on top without taking focus from the app being dragged from.
pub fn show_no_activate(hwnd: *mut c_void, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// A copy of the screen inside the rectangle, as JPEG bytes: what the wheel's glass bends. It must be
/// taken before the wheel appears.
pub fn capture(x: i32, y: i32, w: i32, h: i32, shrink: i32) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::*;
    let (sw, sh) = ((w / shrink).max(1), (h / shrink).max(1));
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, sw, sh);
        let old = SelectObject(dc, bmp);
        SetStretchBltMode(dc, HALFTONE);
        StretchBlt(dc, 0, 0, sw, sh, screen, x, y, w, h, SRCCOPY);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = sw;
        info.bmiHeader.biHeight = -sh; // top-down rows
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bgra = vec![0u8; (sw * sh * 4) as usize];
        let rows = GetDIBits(dc, bmp, 0, sh as u32, bgra.as_mut_ptr() as _, &mut info, DIB_RGB_COLORS);
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        if rows == 0 {
            return None;
        }
        if looks_blank(&bgra) {
            return None;
        }
        let rgb: Vec<u8> = bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0]]).collect();
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80).encode(&rgb, sw as u32, sh as u32, image::ExtendedColorType::Rgb8).ok()?;
        Some(out)
    }
}

/// A copy of the screen that came back all black (or all one value with no alpha) is what protected video, an
/// HDR surface or a locked desktop gives. A real screen is never that flat, so the wheel uses plain glass.
pub(crate) fn looks_blank(bgra: &[u8]) -> bool {
    let mut px = bgra.as_chunks::<4>().0.iter().step_by(7);
    let Some(first) = px.next() else { return true };
    px.all(|p| p[..3] == first[..3]) && first[..3].iter().all(|&c| c < 8)
}

#[cfg(test)]
mod capture_tests {
    use super::looks_blank;

    #[test]
    fn black_is_blank_and_a_picture_is_not() {
        assert!(looks_blank(&vec![0u8; 4 * 1000]));
        assert!(looks_blank(&[]));
        let mut pic = vec![0u8; 4 * 1000];
        pic[4 * 7 + 1] = 200;
        assert!(!looks_blank(&pic));
        assert!(!looks_blank(&vec![240u8; 4 * 1000]), "an all-white page is a real screen");
    }
}
