use std::collections::HashSet;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use pts_core::PtsError;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey, VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4,
    VK_F5, VK_F6, VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12, VK_HOME, VK_INSERT, VK_LEFT,
    VK_NEXT, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_6, VK_OEM_COMMA, VK_OEM_MINUS,
    VK_OEM_PERIOD, VK_OEM_PLUS, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_APP, WM_HOTKEY, WM_QUIT,
};

const WM_APP_UPDATE_HOTKEYS: u32 = WM_APP + 17;

/// Parsed Windows global hotkey ready for `RegisterHotKey`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub modifiers: u32,
    pub vk: u32,
    pub canonical: String,
}

/// Registration status for a single named global hotkey slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBindResult {
    pub id: i32,
    pub spec: String,
    pub canonical: String,
    pub registered: bool,
    pub error: Option<String>,
}

/// Parses a human-readable hotkey combination such as `"Ctrl+Alt+Space"`, `"Alt+Shift+P"`,
/// or `"Ctrl+Shift+K"` into Win32 `RegisterHotKey` flags and virtual-key code.
///
/// Requires at least one chord modifier (`Ctrl`, `Alt`, or `Win`), or a function key (`F1`–`F12`)
/// with `Shift`, so normal desktop typing is never shadowed.
pub fn parse_hotkey(spec: &str) -> Result<ParsedHotkey, PtsError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(PtsError::InvalidArgument("快捷键不能为空".into()));
    }

    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut win = false;
    let mut key_token: Option<&str> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim();
        if part.is_empty() {
            continue;
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" => alt = true,
            "shift" => shift = true,
            "win" | "super" | "meta" | "cmd" => win = true,
            _ => {
                if key_token.is_some() {
                    return Err(PtsError::InvalidArgument(format!(
                        "快捷键「{trimmed}」包含多个主键，请使用如 Ctrl+Alt+Space 的格式"
                    )));
                }
                key_token = Some(part);
            }
        }
    }

    let Some(main_key) = key_token else {
        return Err(PtsError::InvalidArgument(format!(
            "快捷键「{trimmed}」缺少主键（例如 Space、P、K、R）"
        )));
    };

    let (vk, key_label, is_fn_key) = parse_main_vk(main_key).ok_or_else(|| {
        PtsError::InvalidArgument(format!("暂不支持快捷键按键「{main_key}」"))
    })?;

    if !ctrl && !alt && !win && !(shift && is_fn_key) {
        return Err(PtsError::InvalidArgument(format!(
            "全局快捷键「{trimmed}」至少需要包含 Ctrl、Alt 或 Win 修饰键，以免影响日常打字"
        )));
    }

    let mut modifiers = MOD_NOREPEAT.0;
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if ctrl {
        modifiers |= MOD_CONTROL.0;
        parts.push("Ctrl");
    }
    if alt {
        modifiers |= MOD_ALT.0;
        parts.push("Alt");
    }
    if shift {
        modifiers |= MOD_SHIFT.0;
        parts.push("Shift");
    }
    if win {
        modifiers |= MOD_WIN.0;
        parts.push("Win");
    }
    parts.push(&key_label);

    Ok(ParsedHotkey {
        modifiers,
        vk,
        canonical: parts.join("+"),
    })
}

fn parse_main_vk(token: &str) -> Option<(u32, String, bool)> {
    let upper = token.trim().to_ascii_uppercase();
    if upper.len() == 1 {
        let b = upper.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Some((u32::from(b), upper, false));
        }
    }
    let mapped: (u16, &str, bool) = match upper.as_str() {
        "SPACE" | "SPACEBAR" => (VK_SPACE.0, "Space", false),
        "ENTER" | "RETURN" => (VK_RETURN.0, "Enter", false),
        "TAB" => (VK_TAB.0, "Tab", false),
        "ESC" | "ESCAPE" => (VK_ESCAPE.0, "Esc", false),
        "BACKSPACE" | "BACK" => (VK_BACK.0, "Backspace", false),
        "DELETE" | "DEL" => (VK_DELETE.0, "Delete", false),
        "INSERT" | "INS" => (VK_INSERT.0, "Insert", false),
        "HOME" => (VK_HOME.0, "Home", false),
        "END" => (VK_END.0, "End", false),
        "PAGEUP" | "PGUP" => (VK_PRIOR.0, "PageUp", false),
        "PAGEDOWN" | "PGDN" => (VK_NEXT.0, "PageDown", false),
        "UP" => (VK_UP.0, "Up", false),
        "DOWN" => (VK_DOWN.0, "Down", false),
        "LEFT" => (VK_LEFT.0, "Left", false),
        "RIGHT" => (VK_RIGHT.0, "Right", false),
        "F1" => (VK_F1.0, "F1", true),
        "F2" => (VK_F2.0, "F2", true),
        "F3" => (VK_F3.0, "F3", true),
        "F4" => (VK_F4.0, "F4", true),
        "F5" => (VK_F5.0, "F5", true),
        "F6" => (VK_F6.0, "F6", true),
        "F7" => (VK_F7.0, "F7", true),
        "F8" => (VK_F8.0, "F8", true),
        "F9" => (VK_F9.0, "F9", true),
        "F10" => (VK_F10.0, "F10", true),
        "F11" => (VK_F11.0, "F11", true),
        "F12" => (VK_F12.0, "F12", true),
        "`" | "BACKQUOTE" | "GRAVE" => (VK_OEM_3.0, "`", false),
        "-" | "MINUS" => (VK_OEM_MINUS.0, "-", false),
        "=" | "EQUAL" | "PLUS" => (VK_OEM_PLUS.0, "=", false),
        "[" | "BRACKETLEFT" => (VK_OEM_4.0, "[", false),
        "]" | "BRACKETRIGHT" => (VK_OEM_6.0, "]", false),
        ";" | "SEMICOLON" => (VK_OEM_1.0, ";", false),
        "," | "COMMA" => (VK_OEM_COMMA.0, ",", false),
        "." | "PERIOD" => (VK_OEM_PERIOD.0, ".", false),
        "/" | "SLASH" => (VK_OEM_2.0, "/", false),
        _ => return None,
    };
    Some((u32::from(mapped.0), mapped.1.to_string(), mapped.2))
}

struct UpdateRequest {
    bindings: Vec<(i32, String)>,
    reply: Sender<Vec<HotkeyBindResult>>,
}

/// Manages one or more system-wide Windows hotkeys on a dedicated message-loop thread
/// using Win32 `RegisterHotKey` / `UnregisterHotKey`, supporting live re-binding without restart.
pub struct GlobalHotkeyManager {
    thread_id: u32,
    pending_update: Arc<Mutex<Option<UpdateRequest>>>,
    last_results: Mutex<Vec<HotkeyBindResult>>,
    join: Option<JoinHandle<()>>,
}

impl GlobalHotkeyManager {
    /// Starts the Win32 global hotkey thread and invokes `on_trigger(id)` whenever a
    /// registered hotkey fires.
    pub fn start<F>(on_trigger: F) -> Result<Self, PtsError>
    where
        F: Fn(i32) + Send + 'static,
    {
        let pending_update: Arc<Mutex<Option<UpdateRequest>>> = Arc::new(Mutex::new(None));
        let pending_bg = Arc::clone(&pending_update);
        let (tid_tx, tid_rx) = mpsc::channel::<u32>();

        let join = thread::Builder::new()
            .name("pts-global-hotkey".into())
            .spawn(move || unsafe {
                // Force creation of the thread message queue BEFORE publishing our thread ID.
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let tid = GetCurrentThreadId();
                let _ = tid_tx.send(tid);

                let mut active_ids: HashSet<i32> = HashSet::new();

                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_HOTKEY {
                        let id = msg.wParam.0 as i32;
                        on_trigger(id);
                    } else if msg.message == WM_APP_UPDATE_HOTKEYS {
                        let req = pending_bg
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .take();
                        if let Some(req) = req {
                            for id in active_ids.drain() {
                                let _ = UnregisterHotKey(None, id);
                            }

                            let mut results = Vec::with_capacity(req.bindings.len());
                            for (id, raw_spec) in req.bindings {
                                let trimmed = raw_spec.trim();
                                if trimmed.is_empty() {
                                    results.push(HotkeyBindResult {
                                        id,
                                        spec: String::new(),
                                        canonical: String::new(),
                                        registered: false,
                                        error: None,
                                    });
                                    continue;
                                }
                                match parse_hotkey(trimmed) {
                                    Ok(parsed) => {
                                        match RegisterHotKey(
                                            None,
                                            id,
                                            HOT_KEY_MODIFIERS(parsed.modifiers),
                                            parsed.vk,
                                        ) {
                                            Ok(()) => {
                                                active_ids.insert(id);
                                                results.push(HotkeyBindResult {
                                                    id,
                                                    spec: trimmed.to_string(),
                                                    canonical: parsed.canonical,
                                                    registered: true,
                                                    error: None,
                                                });
                                            }
                                            Err(e) => {
                                                results.push(HotkeyBindResult {
                                                    id,
                                                    spec: trimmed.to_string(),
                                                    canonical: parsed.canonical.clone(),
                                                    registered: false,
                                                    error: Some(format!(
                                                        "快捷键「{}」已被其他程序占用或被系统保留 ({e})",
                                                        parsed.canonical
                                                    )),
                                                });
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        results.push(HotkeyBindResult {
                                            id,
                                            spec: trimmed.to_string(),
                                            canonical: String::new(),
                                            registered: false,
                                            error: Some(e.to_string()),
                                        });
                                    }
                                }
                            }
                            let _ = req.reply.send(results);
                        }
                    }
                }

                for id in active_ids.drain() {
                    let _ = UnregisterHotKey(None, id);
                }
            })
            .map_err(|e| PtsError::CaptureFailed(format!("无法启动全局快捷键线程: {e}")))?;

        let thread_id = tid_rx
            .recv()
            .map_err(|_| PtsError::CaptureFailed("全局快捷键线程初始化失败".into()))?;

        Ok(Self {
            thread_id,
            pending_update,
            last_results: Mutex::new(Vec::new()),
            join: Some(join),
        })
    }

    /// Replaces all active global hotkey bindings atomically and returns each slot's status.
    pub fn set_bindings(&self, bindings: Vec<(i32, String)>) -> Vec<HotkeyBindResult> {
        let (reply_tx, reply_rx) = mpsc::channel();
        {
            let mut slot = self
                .pending_update
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            *slot = Some(UpdateRequest {
                bindings: bindings.clone(),
                reply: reply_tx,
            });
        }
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id,
                WM_APP_UPDATE_HOTKEYS,
                WPARAM(0),
                LPARAM(0),
            );
        }
        let results = reply_rx.recv().unwrap_or_else(|_| {
            bindings
                .into_iter()
                .map(|(id, spec)| HotkeyBindResult {
                    id,
                    spec,
                    canonical: String::new(),
                    registered: false,
                    error: Some("全局快捷键服务未响应".into()),
                })
                .collect()
        });
        {
            let mut cached = self.last_results.lock().unwrap_or_else(|p| p.into_inner());
            *cached = results.clone();
        }
        results
    }

    /// Returns the most recent hotkey registration statuses.
    pub fn statuses(&self) -> Vec<HotkeyBindResult> {
        self.last_results
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

impl Drop for GlobalHotkeyManager {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}
