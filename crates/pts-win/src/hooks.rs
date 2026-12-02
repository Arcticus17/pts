use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use pts_core::{MouseButton, PtsError};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIDEV_INPUTSINK, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MAPVK_VK_TO_CHAR, MapVirtualKeyW, VK_CAPITAL, VK_CONTROL, VK_ESCAPE,
    VK_LBUTTON, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RBUTTON, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetMessageW, HHOOK, HWND_MESSAGE, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PostThreadMessageW,
    RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_DOWN, RI_MOUSE_RIGHT_BUTTON_DOWN,
    RegisterClassW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
};
use windows::core::w;

const DOUBLE_ESC_WINDOW_MS: u64 = 600;
const CORNER_ABORT_ARM_DELAY_MS: u64 = 800;
/// Maximum interval (ms) between `WH_MOUSE_LL` and `WM_INPUT` notifications for the
/// same physical mouse click; kept well below real human double-click cadence (~120–350 ms).
const CROSS_SOURCE_CLICK_DEDUP_MS: u64 = 40;

/// Lightweight event emitted by low-level Win32 hooks (<1ms callback budget).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HookInputEvent {
    MouseClick {
        x: i32,
        y: i32,
        button: MouseButton,
        t_ms: u64,
    },
    KeyPress {
        vk: u32,
        text: Option<String>,
        modifiers: Vec<String>,
        t_ms: u64,
    },
    EmergencyAbort {
        reason: String,
    },
}

fn is_pure_modifier_vk(vk: u32) -> bool {
    let u = vk as u16;
    u == VK_SHIFT.0
        || u == VK_LSHIFT.0
        || u == VK_RSHIFT.0
        || u == VK_CONTROL.0
        || u == VK_LCONTROL.0
        || u == VK_RCONTROL.0
        || u == VK_MENU.0
        || u == VK_LMENU.0
        || u == VK_RMENU.0
        || u == VK_LWIN.0
        || u == VK_RWIN.0
}

unsafe fn current_modifiers() -> (Vec<String>, bool) {
    let mut mods = Vec::new();
    let ctrl = (GetAsyncKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0;
    let alt = (GetAsyncKeyState(i32::from(VK_MENU.0)) as u16 & 0x8000) != 0;
    let shift = (GetAsyncKeyState(i32::from(VK_SHIFT.0)) as u16 & 0x8000) != 0;
    let win = (GetAsyncKeyState(i32::from(VK_LWIN.0)) as u16 & 0x8000) != 0
        || (GetAsyncKeyState(i32::from(VK_RWIN.0)) as u16 & 0x8000) != 0;
    if ctrl {
        mods.push("Ctrl".into());
    }
    if alt {
        mods.push("Alt".into());
    }
    if win {
        mods.push("Win".into());
    }
    if shift && (ctrl || alt || win) {
        mods.push("Shift".into());
    }
    (mods, shift)
}

fn apply_us_shift(ch: char, shift: bool, caps: bool) -> char {
    if ch.is_ascii_alphabetic() {
        let upper = shift ^ caps;
        if upper {
            ch.to_ascii_uppercase()
        } else {
            ch.to_ascii_lowercase()
        }
    } else if shift {
        match ch {
            '1' => '!',
            '2' => '@',
            '3' => '#',
            '4' => '$',
            '5' => '%',
            '6' => '^',
            '7' => '&',
            '8' => '*',
            '9' => '(',
            '0' => ')',
            '-' => '_',
            '=' => '+',
            '[' => '{',
            ']' => '}',
            '\\' => '|',
            ';' => ':',
            '\'' => '"',
            ',' => '<',
            '.' => '>',
            '/' => '?',
            '`' => '~',
            other => other,
        }
    } else {
        ch
    }
}

/// Side-effect-free key decoder safe inside `WH_KEYBOARD_LL` (avoids `ToUnicode` dead-key corruption).
unsafe fn decode_vk(vk: u32, shift: bool, has_chord_mod: bool) -> Option<String> {
    let named = match vk {
        0x08 => Some("Backspace"),
        0x09 => Some("Tab"),
        0x0D => Some("Enter"),
        0x1B => Some("Esc"),
        0x20 => Some(if has_chord_mod { "Space" } else { " " }),
        0x21 => Some("PageUp"),
        0x22 => Some("PageDown"),
        0x23 => Some("End"),
        0x24 => Some("Home"),
        0x25 => Some("Left"),
        0x26 => Some("Up"),
        0x27 => Some("Right"),
        0x28 => Some("Down"),
        0x2E => Some("Delete"),
        0x70 => Some("F1"),
        0x71 => Some("F2"),
        0x72 => Some("F3"),
        0x73 => Some("F4"),
        0x74 => Some("F5"),
        0x75 => Some("F6"),
        0x76 => Some("F7"),
        0x77 => Some("F8"),
        0x78 => Some("F9"),
        0x79 => Some("F10"),
        0x7A => Some("F11"),
        0x7B => Some("F12"),
        _ => None,
    };
    if let Some(n) = named {
        return Some(n.to_string());
    }
    let mapped = MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) & 0xFFFF;
    let ch = char::from_u32(mapped)?;
    if ch.is_control() {
        return None;
    }
    if has_chord_mod {
        return Some(ch.to_ascii_uppercase().to_string());
    }
    let caps = (GetAsyncKeyState(i32::from(VK_CAPITAL.0)) as u16 & 0x0001) != 0;
    Some(apply_us_shift(ch, shift, caps).to_string())
}

struct HookSharedState {
    tx: Option<SyncSender<HookInputEvent>>,
    start: Instant,
    last_esc_ms: AtomicU64,
    last_ll_click_ms: Arc<AtomicU64>,
    last_raw_click_ms: Arc<AtomicU64>,
    win_held: AtomicBool,
    win_solo_armed: AtomicBool,
    abort_flag: Arc<AtomicBool>,
    hook_events_seen: Arc<AtomicU64>,
    record_clicks: Arc<AtomicBool>,
}

static HOOK_STATE: OnceLock<std::sync::Mutex<Option<HookSharedState>>> = OnceLock::new();

fn hook_state_cell() -> &'static std::sync::Mutex<Option<HookSharedState>> {
    HOOK_STATE.get_or_init(|| std::sync::Mutex::new(None))
}

unsafe extern "system" fn low_level_mouse_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let info = &*(l_param.0 as *const MSLLHOOKSTRUCT);
        let msg = w_param.0 as u32;
        if let Ok(guard) = hook_state_cell().try_lock() {
            if let Some(state) = guard.as_ref() {
                state.hook_events_seen.fetch_add(1, Ordering::Relaxed);
                let t_ms = state.start.elapsed().as_millis() as u64;
                if msg == WM_MOUSEMOVE
                    && t_ms > CORNER_ABORT_ARM_DELAY_MS
                    && info.pt.x <= 2
                    && info.pt.y <= 2
                    && !state.abort_flag.swap(true, Ordering::SeqCst)
                {
                    if let Some(tx) = &state.tx {
                        let _ = tx.try_send(HookInputEvent::EmergencyAbort {
                            reason: "鼠标甩入左上角急停区".into(),
                        });
                    }
                } else if state.record_clicks.load(Ordering::Relaxed) {
                    let button = match msg {
                        WM_LBUTTONDOWN => Some(MouseButton::Left),
                        WM_RBUTTONDOWN => Some(MouseButton::Right),
                        WM_MBUTTONDOWN => Some(MouseButton::Middle),
                        _ => None,
                    };
                    if let Some(button) = button {
                        state.win_solo_armed.store(false, Ordering::Relaxed);
                        let prev_raw = state.last_raw_click_ms.load(Ordering::SeqCst);
                        state.last_ll_click_ms.store(t_ms.max(1), Ordering::SeqCst);
                        if prev_raw == 0 || t_ms.abs_diff(prev_raw) > CROSS_SOURCE_CLICK_DEDUP_MS {
                            if let Some(tx) = &state.tx {
                                let _ = tx.try_send(HookInputEvent::MouseClick {
                                    x: info.pt.x,
                                    y: info.pt.y,
                                    button,
                                    t_ms,
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), n_code, w_param, l_param)
}

unsafe extern "system" fn low_level_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let msg = w_param.0 as u32;
        let kb = &*(l_param.0 as *const KBDLLHOOKSTRUCT);
        let is_win_vk =
            kb.vkCode == u32::from(VK_LWIN.0) || kb.vkCode == u32::from(VK_RWIN.0);

        if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
            if let Ok(guard) = hook_state_cell().try_lock() {
                if let Some(state) = guard.as_ref() {
                    state.hook_events_seen.fetch_add(1, Ordering::Relaxed);
                    if is_win_vk {
                        if !state.win_held.swap(true, Ordering::Relaxed) {
                            state.win_solo_armed.store(true, Ordering::Relaxed);
                        }
                    } else {
                        state.win_solo_armed.store(false, Ordering::Relaxed);
                    }

                    if kb.vkCode == u32::from(VK_ESCAPE.0) {
                        let now_ms = state.start.elapsed().as_millis() as u64;
                        let prev = state.last_esc_ms.swap(now_ms, Ordering::SeqCst);
                        if prev > 0
                            && now_ms.saturating_sub(prev) <= DOUBLE_ESC_WINDOW_MS
                            && !state.abort_flag.swap(true, Ordering::SeqCst)
                        {
                            if let Some(tx) = &state.tx {
                                let _ = tx.try_send(HookInputEvent::EmergencyAbort {
                                    reason: "双击 Esc 物理急停".into(),
                                });
                            }
                        }
                    } else if state.record_clicks.load(Ordering::Relaxed)
                        && !is_pure_modifier_vk(kb.vkCode)
                    {
                        let t_ms = state.start.elapsed().as_millis() as u64;
                        let (modifiers, shift) = current_modifiers();
                        let has_chord_mod = !modifiers.is_empty();
                        let text = decode_vk(kb.vkCode, shift, has_chord_mod);
                        if text.is_some() {
                            if let Some(tx) = &state.tx {
                                let _ = tx.try_send(HookInputEvent::KeyPress {
                                    vk: kb.vkCode,
                                    text,
                                    modifiers,
                                    t_ms,
                                });
                            }
                        }
                    }
                }
            }
        } else if (msg == WM_KEYUP || msg == WM_SYSKEYUP) && is_win_vk {
            if let Ok(guard) = hook_state_cell().try_lock() {
                if let Some(state) = guard.as_ref() {
                    state.win_held.store(false, Ordering::Relaxed);
                    // A standalone tap of the Windows key (no chord key or mouse click while held)
                    // opens the Start / Search menu and must be recorded as `Hotkey(["Win"])`.
                    if state.win_solo_armed.swap(false, Ordering::Relaxed)
                        && state.record_clicks.load(Ordering::Relaxed)
                    {
                        let t_ms = state.start.elapsed().as_millis() as u64;
                        if let Some(tx) = &state.tx {
                            let _ = tx.try_send(HookInputEvent::KeyPress {
                                vk: u32::from(VK_LWIN.0),
                                text: Some("Win".into()),
                                modifiers: Vec::new(),
                                t_ms,
                            });
                        }
                    }
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), n_code, w_param, l_param)
}

unsafe extern "system" fn raw_input_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if msg == WM_INPUT {
        let mut raw = RAWINPUT::default();
        let mut size = std::mem::size_of::<RAWINPUT>() as u32;
        let read = GetRawInputData(
            HRAWINPUT(l_param.0 as *mut _),
            RID_INPUT,
            Some((&mut raw as *mut RAWINPUT).cast()),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        );
        if read != u32::MAX && raw.header.dwType == RIM_TYPEMOUSE.0 {
            let flags = raw.data.mouse.Anonymous.Anonymous.usButtonFlags;
            let button = if (flags as u32 & RI_MOUSE_LEFT_BUTTON_DOWN) != 0 {
                Some(MouseButton::Left)
            } else if (flags as u32 & RI_MOUSE_RIGHT_BUTTON_DOWN) != 0 {
                Some(MouseButton::Right)
            } else if (flags as u32 & RI_MOUSE_MIDDLE_BUTTON_DOWN) != 0 {
                Some(MouseButton::Middle)
            } else {
                None
            };
            if let Some(button) = button {
                if let Ok(guard) = hook_state_cell().try_lock() {
                    if let Some(state) = guard.as_ref() {
                        if state.record_clicks.load(Ordering::Relaxed) {
                            let t_ms = state.start.elapsed().as_millis() as u64;
                            let prev_ll = state.last_ll_click_ms.load(Ordering::SeqCst);
                            state.last_raw_click_ms.store(t_ms.max(1), Ordering::SeqCst);
                            if prev_ll == 0 || t_ms.abs_diff(prev_ll) > CROSS_SOURCE_CLICK_DEDUP_MS
                            {
                                let mut pt = POINT::default();
                                if GetCursorPos(&mut pt).is_ok() {
                                    if let Some(tx) = &state.tx {
                                        let _ = tx.try_send(HookInputEvent::MouseClick {
                                            x: pt.x,
                                            y: pt.y,
                                            button,
                                            t_ms,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    DefWindowProcW(hwnd, msg, w_param, l_param)
}

unsafe fn create_raw_input_sink(hmod: HINSTANCE) -> Option<HWND> {
    let class_name = w!("PtsRawInputSinkWindow");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(raw_input_wnd_proc),
        hInstance: hmod,
        lpszClassName: class_name,
        ..Default::default()
    };
    let _ = RegisterClassW(&wc);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        class_name,
        w!("PTS RawInput"),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        None,
        hmod,
        None,
    )
    .ok()?;
    let rid = RAWINPUTDEVICE {
        usUsagePage: 0x01, // HID Generic Desktop Controls
        usUsage: 0x02,     // Mouse
        dwFlags: RIDEV_INPUTSINK,
        hwndTarget: hwnd,
    };
    if RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_err() {
        let _ = DestroyWindow(hwnd);
        return None;
    }
    Some(hwnd)
}

/// RAII guard owning the Win32 low-level mouse/keyboard hook thread, a Raw Input
/// (`RIDEV_INPUTSINK`) backup sink, and an automatic `GetAsyncKeyState` fallback poller.
pub struct InputHookGuard {
    thread_id: Arc<AtomicU32>,
    abort_flag: Arc<AtomicBool>,
    hook_events_seen: Arc<AtomicU64>,
    record_clicks: Arc<AtomicBool>,
    poll_stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    poll_handle: Option<JoinHandle<()>>,
}

impl InputHookGuard {
    /// Installs `WH_MOUSE_LL` and `WH_KEYBOARD_LL` on a dedicated Win32 message thread.
    ///
    /// Hook callbacks perform zero COM, UIA, or disk I/O — they only enqueue events
    /// and update atomic emergency-abort flags.
    pub fn start(
        start_instant: Instant,
        record_clicks_initial: bool,
    ) -> Result<(Self, Receiver<HookInputEvent>, Arc<AtomicBool>), PtsError> {
        let (tx, rx) = mpsc::sync_channel(256);
        let abort_flag = Arc::new(AtomicBool::new(false));
        let hook_events_seen = Arc::new(AtomicU64::new(0));
        let last_ll_click_ms = Arc::new(AtomicU64::new(0));
        let last_raw_click_ms = Arc::new(AtomicU64::new(0));
        let record_clicks = Arc::new(AtomicBool::new(record_clicks_initial));
        let poll_stop = Arc::new(AtomicBool::new(false));
        let thread_id = Arc::new(AtomicU32::new(0));

        {
            let mut guard = hook_state_cell()
                .lock()
                .map_err(|_| PtsError::CaptureFailed("hook state mutex poisoned".into()))?;
            if guard.is_some() {
                return Err(PtsError::CaptureFailed(
                    "another InputHookGuard is already active".into(),
                ));
            }
            *guard = Some(HookSharedState {
                tx: Some(tx.clone()),
                start: start_instant,
                last_esc_ms: AtomicU64::new(0),
                last_ll_click_ms: Arc::clone(&last_ll_click_ms),
                last_raw_click_ms: Arc::clone(&last_raw_click_ms),
                win_held: AtomicBool::new(false),
                win_solo_armed: AtomicBool::new(false),
                abort_flag: Arc::clone(&abort_flag),
                hook_events_seen: Arc::clone(&hook_events_seen),
                record_clicks: Arc::clone(&record_clicks),
            });
        }

        let (ready_tx, ready_rx) = mpsc::channel();
        let tid_bg = Arc::clone(&thread_id);
        let handle = thread::spawn(move || unsafe {
            tid_bg.store(GetCurrentThreadId(), Ordering::SeqCst);
            let hmod = GetModuleHandleW(None)
                .map(|m| HINSTANCE(m.0))
                .unwrap_or_default();
            let mouse_hook = match SetWindowsHookExW(WH_MOUSE_LL, Some(low_level_mouse_proc), hmod, 0) {
                Ok(h) => h,
                Err(e) => {
                    let _ = ready_tx.send(Err(PtsError::CaptureFailed(format!(
                        "SetWindowsHookExW(WH_MOUSE_LL) failed: {e}"
                    ))));
                    return;
                }
            };
            let kb_hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(low_level_keyboard_proc), hmod, 0) {
                Ok(h) => h,
                Err(e) => {
                    let _ = UnhookWindowsHookEx(mouse_hook);
                    let _ = ready_tx.send(Err(PtsError::CaptureFailed(format!(
                        "SetWindowsHookExW(WH_KEYBOARD_LL) failed: {e}"
                    ))));
                    return;
                }
            };
            let raw_hwnd = create_raw_input_sink(hmod);
            let _ = ready_tx.send(Ok(()));

            let mut msg = MSG::default();
            loop {
                let res = GetMessageW(&mut msg, None, 0, 0);
                if res.0 <= 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                let _ = DispatchMessageW(&msg);
            }

            if let Some(hwnd) = raw_hwnd {
                let _ = DestroyWindow(hwnd);
            }
            let _ = UnhookWindowsHookEx(mouse_hook);
            let _ = UnhookWindowsHookEx(kb_hook);
        });

        match ready_rx.recv() {
            Ok(Ok(())) => {
                let poll_stop_bg = Arc::clone(&poll_stop);
                let last_ll_bg = Arc::clone(&last_ll_click_ms);
                let last_raw_bg = Arc::clone(&last_raw_click_ms);
                let abort_bg = Arc::clone(&abort_flag);
                let record_clicks_bg = Arc::clone(&record_clicks);
                let poll_handle = thread::spawn(move || {
                    // Seed button state so the click that started recording isn't re-emitted.
                    let mut prev_left = unsafe {
                        (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0
                    };
                    let mut prev_right = unsafe {
                        (GetAsyncKeyState(i32::from(VK_RBUTTON.0)) as u16 & 0x8000) != 0
                    };
                    let mut prev_esc = unsafe {
                        (GetAsyncKeyState(i32::from(VK_ESCAPE.0)) as u16 & 0x8000) != 0
                    };
                    let mut last_esc_ms = 0u64;

                    // Keep GetAsyncKeyState always active as a UIPI/HIPS safety net: even if
                    // WH_MOUSE_LL receives WM_MOUSEMOVE over non-elevated windows, Windows UIPI
                    // silently drops WH_MOUSE_LL clicks over elevated windows. We wait 30ms and
                    // check `last_hook_click_ms` to avoid duplicate events when WH_MOUSE_LL works.
                    while !poll_stop_bg.load(Ordering::Relaxed) {
                        thread::sleep(Duration::from_millis(15));

                        unsafe {
                            let t_ms = start_instant.elapsed().as_millis() as u64;
                            let mut pt = POINT::default();
                            if GetCursorPos(&mut pt).is_ok()
                                && t_ms > CORNER_ABORT_ARM_DELAY_MS
                                && pt.x <= 2
                                && pt.y <= 2
                                && !abort_bg.swap(true, Ordering::SeqCst)
                            {
                                let _ = tx.try_send(HookInputEvent::EmergencyAbort {
                                    reason: "鼠标甩入左上角急停区 (轮询兜底)".into(),
                                });
                            }

                            let esc_down = (GetAsyncKeyState(i32::from(VK_ESCAPE.0)) as u16 & 0x8000) != 0;
                            if esc_down && !prev_esc {
                                if last_esc_ms > 0
                                    && t_ms.saturating_sub(last_esc_ms) <= DOUBLE_ESC_WINDOW_MS
                                    && !abort_bg.swap(true, Ordering::SeqCst)
                                {
                                    let _ = tx.try_send(HookInputEvent::EmergencyAbort {
                                        reason: "双击 Esc 物理急停 (轮询兜底)".into(),
                                    });
                                }
                                last_esc_ms = t_ms;
                            }
                            prev_esc = esc_down;

                            if record_clicks_bg.load(Ordering::Relaxed) {
                                let left_down =
                                    (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0;
                                if left_down && !prev_left {
                                    let click_pt = pt;
                                    let click_t = t_ms;
                                    thread::sleep(Duration::from_millis(35));
                                    let last_ll = last_ll_bg.load(Ordering::SeqCst);
                                    let last_raw = last_raw_bg.load(Ordering::SeqCst);
                                    let seen_ll = last_ll != 0 && click_t.abs_diff(last_ll) <= 120;
                                    let seen_raw = last_raw != 0 && click_t.abs_diff(last_raw) <= 120;
                                    if !seen_ll && !seen_raw {
                                        let _ = tx.try_send(HookInputEvent::MouseClick {
                                            x: click_pt.x,
                                            y: click_pt.y,
                                            button: MouseButton::Left,
                                            t_ms: click_t,
                                        });
                                    }
                                }
                                prev_left = left_down;

                                let right_down =
                                    (GetAsyncKeyState(i32::from(VK_RBUTTON.0)) as u16 & 0x8000) != 0;
                                if right_down && !prev_right {
                                    let click_pt = pt;
                                    let click_t = t_ms;
                                    thread::sleep(Duration::from_millis(35));
                                    let last_ll = last_ll_bg.load(Ordering::SeqCst);
                                    let last_raw = last_raw_bg.load(Ordering::SeqCst);
                                    let seen_ll = last_ll != 0 && click_t.abs_diff(last_ll) <= 120;
                                    let seen_raw = last_raw != 0 && click_t.abs_diff(last_raw) <= 120;
                                    if !seen_ll && !seen_raw {
                                        let _ = tx.try_send(HookInputEvent::MouseClick {
                                            x: click_pt.x,
                                            y: click_pt.y,
                                            button: MouseButton::Right,
                                            t_ms: click_t,
                                        });
                                    }
                                }
                                prev_right = right_down;
                            }
                        }
                    }
                });

                Ok((
                    Self {
                        thread_id,
                        abort_flag: Arc::clone(&abort_flag),
                        hook_events_seen,
                        record_clicks,
                        poll_stop,
                        handle: Some(handle),
                        poll_handle: Some(poll_handle),
                    },
                    rx,
                    abort_flag,
                ))
            }
            Ok(Err(err)) => {
                if let Ok(mut guard) = hook_state_cell().lock() {
                    *guard = None;
                }
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                if let Ok(mut guard) = hook_state_cell().lock() {
                    *guard = None;
                }
                let _ = handle.join();
                Err(PtsError::CaptureFailed(
                    "hook thread terminated during startup".into(),
                ))
            }
        }
    }

    /// Dynamically toggles click/key event capture (used by Tier 4 Teach-Once during replay).
    pub fn set_record_clicks(&self, enabled: bool) {
        self.record_clicks.store(enabled, Ordering::SeqCst);
    }

    /// Returns `true` if emergency abort has been triggered.
    pub fn is_aborted(&self) -> bool {
        self.abort_flag.load(Ordering::SeqCst)
    }

    /// Returns total raw events delivered by `WH_MOUSE_LL` / `WH_KEYBOARD_LL`.
    pub fn hook_events_seen(&self) -> u64 {
        self.hook_events_seen.load(Ordering::Relaxed)
    }

    /// Posts `WM_QUIT` to the hook message loop and releases Win32 hooks.
    pub fn stop(&mut self) {
        self.poll_stop.store(true, Ordering::SeqCst);
        if let Some(poll_handle) = self.poll_handle.take() {
            let _ = poll_handle.join();
        }
        let tid = self.thread_id.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        if let Ok(mut guard) = hook_state_cell().lock() {
            *guard = None;
        }
    }
}

impl Drop for InputHookGuard {
    fn drop(&mut self) {
        self.stop();
    }
}
