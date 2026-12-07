use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use pts_core::{
    AppMatch, LocatorBundle, MIN_TEMPLATE_STDDEV, MouseButton, PtsError, RelRect, SkillStep,
    UiCheckKind, UiaLocator, find_template,
};
use serde::Deserialize;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F2, VK_F3, VK_F4, VK_F5, VK_F6,
    VK_F7, VK_F8, VK_F9, VK_F10, VK_F11, VK_F12, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

const CF_UNICODETEXT: u32 = 13;

use crate::frame::{RgbaFrame, capture_rect};
use crate::ocr::{find_ocr_target, recognize_frame_ocr};
use crate::uia::{UiaWorker, process_is_elevated};
use crate::window::{
    WindowInfo, find_window_by_app, foreground_window, is_desktop_app, is_desktop_window,
    is_window_cloaked, is_windows_search_app, is_windows_search_process,
    open_windows_search_window,
};

const TIER2_MATCH_THRESHOLD: f32 = 0.72;
const TIER2_OCR_THRESHOLD: f32 = 0.74;

/// Locator tier that resolved a step during replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocateTier {
    Tier1Uia,
    Tier2Template,
    Tier2Ocr,
    NeedsTier3Vlm,
}

/// Resolution result for a single skill step.
#[derive(Debug, Clone)]
pub struct LocateOutcome {
    pub tier: LocateTier,
    pub point: Option<(i32, i32)>,
    pub confidence: f32,
    pub latency_ms: u64,
    pub detail: String,
}

#[derive(Debug, Deserialize)]
struct PatchOverlay {
    #[serde(default)]
    new_app: Option<AppMatch>,
    #[serde(default)]
    new_uia: Option<UiaLocator>,
    new_rel_rect: RelRect,
    #[serde(default)]
    new_crop_path: Option<String>,
    #[serde(default)]
    new_ocr_text: Option<String>,
}

/// Returns the effective `AppMatch` for `step` after applying any local Tier 3/4 patch
/// (`<base_dir>/patches/<step_id>.json`).
pub fn effective_step_app(step: &SkillStep, base_dir: &Path) -> Option<AppMatch> {
    let patch_path = base_dir.join("patches").join(format!("{}.json", step.id));
    if let Ok(raw) = fs::read_to_string(&patch_path) {
        if let Ok(overlay) = serde_json::from_str::<PatchOverlay>(&raw) {
            if let Some(new_app) = overlay.new_app {
                return Some(new_app);
            }
        }
    }
    step.locator.as_ref().map(|b| b.app.clone())
}

/// Returns `true` when `process_name` is a terminal emulator / console host whose child shell
/// needs extra warm-up time and/or clipboard-paste text delivery.
pub fn is_terminal_process(process_name: &str) -> bool {
    matches!(
        process_name.trim().to_ascii_lowercase().as_str(),
        "wezterm-gui.exe"
            | "wezterm.exe"
            | "windowsterminal.exe"
            | "wt.exe"
            | "alacritty.exe"
            | "kitty.exe"
            | "mintty.exe"
            | "tabby.exe"
            | "hyper.exe"
            | "rio.exe"
            | "ghostty.exe"
            | "cmd.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "conhost.exe"
    )
}

/// Returns the paste chord to use for GPU / raw-input terminals that ignore or drop Win32
/// `SendInput(KEYEVENTF_UNICODE)` (`VK_PACKET`) events.
pub fn terminal_paste_chord(process_name: &str) -> Option<&'static [&'static str]> {
    match process_name.trim().to_ascii_lowercase().as_str() {
        "wezterm-gui.exe"
        | "wezterm.exe"
        | "windowsterminal.exe"
        | "wt.exe"
        | "alacritty.exe"
        | "kitty.exe"
        | "tabby.exe"
        | "hyper.exe"
        | "rio.exe"
        | "ghostty.exe" => Some(&["Ctrl", "Shift", "V"]),
        "mintty.exe" => Some(&["Shift", "Insert"]),
        _ => None,
    }
}

fn sleep_interruptible(total_ms: u64, abort: &AtomicBool) -> bool {
    let mut slept = 0u64;
    while slept < total_ms {
        if abort.load(Ordering::SeqCst) {
            return false;
        }
        let slice = (total_ms - slept).min(40);
        thread::sleep(Duration::from_millis(slice));
        slept += slice;
    }
    true
}

/// Returns `true` when `step` is expected to trigger a Windows UAC elevation prompt
/// (e.g. clicking "以管理员身份运行" / "Run as administrator" / `pp_RunAs`).
pub fn step_triggers_uac(step: &SkillStep) -> bool {
    let contains_uac_hint = |s: &str| {
        let lower = s.to_ascii_lowercase();
        s.contains("管理员") || lower.contains("administrator") || lower.contains("runas")
    };
    if contains_uac_hint(&step.intent) {
        return true;
    }
    if let Some(bundle) = &step.locator {
        if let Some(uia) = &bundle.uia {
            if uia.name.as_deref().is_some_and(contains_uac_hint)
                || uia.automation_id.as_deref().is_some_and(contains_uac_hint)
            {
                return true;
            }
        }
        if bundle
            .visual
            .ocr_text
            .as_deref()
            .is_some_and(contains_uac_hint)
        {
            return true;
        }
    }
    false
}

/// Returns `true` when completing a click/double-click on `effective_app` launches or switches to
/// another application window before `next_step` runs:
/// - Double-clicking an icon on the Windows Desktop (`Progman` / `WorkerW`)
/// - Clicking an action/result in Windows Search (`SearchHost.exe` / `StartMenuExperienceHost.exe`)
///   when `next_step` no longer targets Windows Search
pub fn should_wait_for_launched_app(
    effective_app: &AppMatch,
    is_double_click: bool,
    next_step: Option<&SkillStep>,
    base_dir: &Path,
) -> bool {
    let Some(next) = next_step else {
        return false;
    };
    if is_double_click && is_desktop_app(effective_app) {
        return true;
    }
    if is_windows_search_app(effective_app) {
        let next_targets_search =
            effective_step_app(next, base_dir).is_some_and(|a| is_windows_search_app(&a));
        return !next_targets_search;
    }
    false
}

/// Polls until a newly launched application window (optionally after a Windows UAC Secure Desktop
/// prompt) appears in the foreground and finishes initializing its UI / terminal shell.
///
/// `pre_hwnds` contains the top-level windows visible BEFORE the launch click so background windows
/// briefly exposed when `SearchHost.exe` closes are not mistaken for the newly launched app.
pub fn wait_for_launched_app_window(
    pre_hwnds: &HashSet<isize>,
    timeout_ms: u64,
    requires_uac: bool,
    abort: &AtomicBool,
) -> Option<WindowInfo> {
    let self_pid = std::process::id();
    let start = Instant::now();
    let base_deadline = start + Duration::from_millis(timeout_ms);
    let uac_deadline = start + Duration::from_millis(timeout_ms.max(25_000));
    let mut saw_secure_desktop = false;
    let mut existing_stable_since: Option<(isize, Instant)> = None;
    let mut opened: Option<WindowInfo> = None;

    while Instant::now()
        < if saw_secure_desktop || requires_uac {
            uac_deadline
        } else {
            base_deadline
        }
    {
        if abort.load(Ordering::SeqCst) {
            return None;
        }
        match foreground_window() {
            None => {
                // `GetForegroundWindow()` returns NULL while the Windows UAC Secure Desktop
                // (`consent.exe`) is active; keep waiting for the user to approve elevation.
                if start.elapsed() >= Duration::from_millis(120) {
                    saw_secure_desktop = true;
                }
                existing_stable_since = None;
            }
            Some(fg) => {
                if fg.pid == self_pid
                    || is_desktop_window(&fg)
                    || is_windows_search_process(&fg.process_name)
                    || is_window_cloaked(fg.hwnd)
                    || fg.rect.width < 120
                    || fg.rect.height < 80
                {
                    existing_stable_since = None;
                } else {
                    let is_new_hwnd = pre_hwnds.is_empty() || !pre_hwnds.contains(&fg.hwnd);
                    if is_new_hwnd {
                        opened = Some(fg);
                        break;
                    } else if !requires_uac
                        && !saw_secure_desktop
                        && start.elapsed() >= Duration::from_millis(1200)
                    {
                        // Single-instance app that was already open before SearchHost launched it:
                        // accept once it stays stably focused for >= 600ms after SearchHost closes.
                        match existing_stable_since {
                            Some((h, since))
                                if h == fg.hwnd && since.elapsed() >= Duration::from_millis(600) =>
                            {
                                opened = Some(fg);
                                break;
                            }
                            Some((h, _)) if h == fg.hwnd => {}
                            _ => {
                                existing_stable_since = Some((fg.hwnd, Instant::now()));
                            }
                        }
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(80));
    }

    let mut win = opened?;

    if is_terminal_process(&win.process_name) {
        // GPU terminals like WezTerm create their window frame ~150ms before ConPTY + PowerShell
        // finish booting and updating the window title. Wait for the title to populate (up to 2.4s)
        // and then let the shell profile & PSReadLine mount the prompt.
        let title_deadline = Instant::now() + Duration::from_millis(2400);
        while win.title.trim().is_empty() && Instant::now() < title_deadline {
            if abort.load(Ordering::SeqCst) {
                return None;
            }
            thread::sleep(Duration::from_millis(80));
            if let Some(fg) = foreground_window() {
                if fg.hwnd == win.hwnd {
                    win = fg;
                }
            }
        }
        if !sleep_interruptible(1050, abort) {
            return None;
        }
    } else if !sleep_interruptible(650, abort) {
        return None;
    }

    Some(win)
}

/// Polls up to `timeout_ms` after double-clicking a Windows Desktop icon until a newly
/// launched non-desktop foreground window appears and finishes initializing its shell/UI
/// (interruptible by `abort`).
pub fn wait_for_app_window_after_desktop_launch(
    timeout_ms: u64,
    abort: &AtomicBool,
) -> Option<WindowInfo> {
    wait_for_launched_app_window(&HashSet::new(), timeout_ms, false, abort)
}

/// Opens the Windows 10/11 Search flyout (`SearchHost.exe` / `SearchApp.exe`) via `Win+S` if it
/// is not already active in the foreground, and waits until its XAML/WebView2 search box is focused.
pub fn summon_windows_search(abort: &AtomicBool) -> Result<WindowInfo, PtsError> {
    if let Some(open) = open_windows_search_window() {
        if foreground_window().is_some_and(|fg| fg.hwnd == open.hwnd) {
            let _ = sleep_interruptible(120, abort);
            return Ok(open);
        }
    }
    execute_hotkey(&["Win".into(), "S".into()], abort)?;
    let deadline = Instant::now() + Duration::from_millis(3200);
    while Instant::now() < deadline {
        if abort.load(Ordering::SeqCst) {
            return Err(PtsError::AbortedByUser("急停已触发，停止等待系统搜索框".into()));
        }
        if let Some(open) = open_windows_search_window() {
            // Allow XAML `SearchTextBox` and hosted WebView2 inside `SearchHost.exe` to finish
            // mounting focus so the leading keystroke is never swallowed during flyout animation.
            let _ = sleep_interruptible(500, abort);
            return Ok(open);
        }
        thread::sleep(Duration::from_millis(60));
    }
    Err(PtsError::LocatorNotFound(
        "已发送 Win+S，但 Windows 搜索框（SearchHost.exe）未能在预期时间内弹出".into(),
    ))
}

/// Runs Tier 1 (UIA) → Tier 2 (local template match) → Tier 2.5 (local WinRT OCR) for `step`,
/// automatically applying any local self-healing / Teach-Once patch from `<base_dir>/patches/<step_id>.json`.
pub fn locate_step(
    uia: &UiaWorker,
    step: &SkillStep,
    base_dir: &Path,
) -> Result<(WindowInfo, LocateOutcome), PtsError> {
    let t0 = Instant::now();
    let mut bundle = step
        .locator
        .clone()
        .ok_or_else(|| PtsError::LocatorNotFound(format!("step {} has no locator", step.id)))?;

    let mut patched = false;
    let patch_path = base_dir.join("patches").join(format!("{}.json", step.id));
    if let Ok(raw) = fs::read_to_string(&patch_path) {
        if let Ok(overlay) = serde_json::from_str::<PatchOverlay>(&raw) {
            if let Some(new_app) = overlay.new_app {
                bundle.app = new_app;
            }
            if let Some(new_uia) = overlay.new_uia {
                bundle.uia = Some(new_uia);
            }
            bundle.visual.rel_rect = overlay.new_rel_rect;
            if let Some(crop) = overlay.new_crop_path {
                bundle.visual.crop_path = Some(crop);
            }
            if let Some(ocr) = overlay.new_ocr_text {
                bundle.visual.ocr_text = Some(ocr);
            }
            patched = true;
        }
    }

    let window = find_window_by_app(&bundle.app).ok_or_else(|| {
        PtsError::LocatorNotFound(format!(
            "target window '{}' ({:?}) not visible",
            bundle.app.process, bundle.app.title_pattern
        ))
    })?;

    // Tier 1: Deterministic UIA semantic lookup (skipped for known blackbox panes).
    if let Some(uia_loc) = bundle.uia.as_ref().filter(|u| !u.is_blackbox_pane) {
        if let Ok(Some(found)) =
            uia.find_target(window.hwnd, uia_loc, &bundle.visual.rel_rect, &window.rect)
        {
            let center = found.candidate.rect.center();
            return Ok((
                window,
                LocateOutcome {
                    tier: LocateTier::Tier1Uia,
                    point: Some(center),
                    confidence: (found.score as f32 / 155.0).clamp(0.0, 1.0),
                    latency_ms: t0.elapsed().as_millis() as u64,
                    detail: format!(
                        "{}UIA score={} (inspected {} elements)",
                        if patched { "[patched] " } else { "" },
                        found.score,
                        found.inspected_count
                    ),
                },
            ));
        }
    }

    // Tier 2: Local 0-Token template matching inside the target window.
    let mut cached_win_frame: Option<RgbaFrame> = None;
    let mut crop_was_flat = false;
    let mut tier2_note = "Tier 1 UIA & Tier 2 template did not meet confidence threshold".to_string();
    if let Some(crop_rel) = bundle.visual.crop_path.as_deref() {
        let crop_path = base_dir.join(crop_rel);
        if crop_path.is_file() {
            let needle = RgbaFrame::load_png(&crop_path)?.to_gray();
            let sd = needle.stddev();
            if sd < MIN_TEMPLATE_STDDEV {
                crop_was_flat = true;
                tier2_note = format!(
                    "Tier 2 skipped: flat/low-texture crop (stddev={sd:.1} < {MIN_TEMPLATE_STDDEV:.1})"
                );
            } else {
                let win_frame = capture_rect(window.rect)?;
                let haystack = win_frame.to_gray();

                let expected = bundle.visual.rel_rect.center_in(&window.rect);
                let local_cx = (expected.0 - window.rect.x).max(0) as u32;
                let local_cy = (expected.1 - window.rect.y).max(0) as u32;

                let local_hit =
                    find_template(&haystack, &needle, Some((local_cx, local_cy)), Some(160));
                let matched = match local_hit {
                    Some(m) if m.score >= TIER2_MATCH_THRESHOLD => Some(m),
                    _ => find_template(&haystack, &needle, None, None),
                };

                if let Some(m) = matched {
                    if m.score >= TIER2_MATCH_THRESHOLD {
                        let hit_x = window.rect.x + m.x as i32 + (m.width as i32 / 2);
                        let hit_y = window.rect.y + m.y as i32 + (m.height as i32 / 2);
                        return Ok((
                            window,
                            LocateOutcome {
                                tier: LocateTier::Tier2Template,
                                point: Some((hit_x, hit_y)),
                                confidence: m.score,
                                latency_ms: t0.elapsed().as_millis() as u64,
                                detail: format!(
                                    "{}Template NCC={:.3} at ({hit_x}, {hit_y})",
                                    if patched { "[patched] " } else { "" },
                                    m.score
                                ),
                            },
                        ));
                    }
                    tier2_note = format!(
                        "Tier 2 best NCC={:.3} below threshold {:.2}",
                        m.score, TIER2_MATCH_THRESHOLD
                    );
                }
                cached_win_frame = Some(win_frame);
            }
        }
    }

    // Tier 2.5: Local 0-Token Windows WinRT OCR anchor lookup (resilient to theme/layout drift).
    let ocr_query = bundle
        .visual
        .ocr_text
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            bundle
                .uia
                .as_ref()
                .and_then(|u| u.name.as_deref())
                .filter(|s| !s.trim().is_empty() && s.chars().count() <= 40)
        });
    if let Some(query) = ocr_query {
        let frame = match cached_win_frame {
            Some(f) => Ok(f),
            None => capture_rect(window.rect),
        };
        if let Ok(win_frame) = frame {
            if let Ok(boxes) = recognize_frame_ocr(&win_frame) {
                let expected = bundle.visual.rel_rect.center_in(&window.rect);
                if let Some((rect, score, matched_text)) =
                    find_ocr_target(&boxes, query, expected, window.rect)
                {
                    if score >= TIER2_OCR_THRESHOLD {
                        let center = rect.center();
                        return Ok((
                            window,
                            LocateOutcome {
                                tier: LocateTier::Tier2Ocr,
                                point: Some(center),
                                confidence: score,
                                latency_ms: t0.elapsed().as_millis() as u64,
                                detail: format!(
                                    "{}WinRT OCR「{matched_text}」conf={score:.2} at ({}, {})",
                                    if patched { "[patched] " } else { "" },
                                    center.0,
                                    center.1
                                ),
                            },
                        ));
                    }
                }
            }
        }
    }

    // Terminal canvas focus fallback: if the step clicks inside a terminal window's blackbox
    // canvas (`Window`/`Pane`, flat background crop) solely to focus the terminal, resolve to its
    // relative interior point rather than forcing Tier 4 Teach-Once on a solid-color terminal pane.
    if crop_was_flat
        && is_terminal_process(&window.process_name)
        && bundle.uia.as_ref().is_some_and(|u| {
            u.is_blackbox_pane && matches!(u.control_type.as_str(), "Window" | "Pane")
        })
        && window.rect.width >= 120
        && window.rect.height >= 90
    {
        let (raw_x, raw_y) = bundle.visual.rel_rect.center_in(&window.rect);
        let safe_x = raw_x.clamp(window.rect.x + 24, window.rect.x + window.rect.width - 24);
        let safe_y = raw_y.clamp(window.rect.y + 44, window.rect.y + window.rect.height - 24);
        return Ok((
            window,
            LocateOutcome {
                tier: LocateTier::Tier2Template,
                point: Some((safe_x, safe_y)),
                confidence: 0.85,
                latency_ms: t0.elapsed().as_millis() as u64,
                detail: format!("终端画布焦点定位 ({safe_x}, {safe_y})"),
            },
        ));
    }

    Ok((
        window,
        LocateOutcome {
            tier: LocateTier::NeedsTier3Vlm,
            point: None,
            confidence: 0.0,
            latency_ms: t0.elapsed().as_millis() as u64,
            detail: tier2_note,
        },
    ))
}

/// Smart polling locator: retries Tier 1 → Tier 2 → Tier 2.5 until a 0-Token hit is found,
/// `timeout_ms` elapses, or `abort` is triggered. Eliminates flaky failures on async UI loads.
pub fn locate_step_with_wait(
    uia: &UiaWorker,
    step: &SkillStep,
    base_dir: &Path,
    timeout_ms: u64,
    poll_interval_ms: u64,
    abort: &AtomicBool,
) -> Result<(WindowInfo, LocateOutcome), PtsError> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let interval = poll_interval_ms.max(40);
    let mut last_res = locate_step(uia, step, base_dir);

    while Instant::now() < deadline {
        if abort.load(Ordering::SeqCst) {
            return Err(PtsError::AbortedByUser("急停已触发，停止等待目标".into()));
        }
        if let Ok((_, outcome)) = &last_res {
            if outcome.tier != LocateTier::NeedsTier3Vlm {
                return last_res;
            }
        }
        // Sleep in small 30ms slices so physical emergency abort responds immediately.
        let mut slept = 0u64;
        while slept < interval {
            if abort.load(Ordering::SeqCst) {
                return Err(PtsError::AbortedByUser("急停已触发，停止等待目标".into()));
            }
            let slice = (interval - slept).min(30);
            thread::sleep(Duration::from_millis(slice));
            slept += slice;
        }
        last_res = locate_step(uia, step, base_dir);
    }
    last_res
}

fn normalize_virtual_screen(x: i32, y: i32) -> (i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = (GetSystemMetrics(SM_CXVIRTUALSCREEN) - 1).max(1);
        let vh = (GetSystemMetrics(SM_CYVIRTUALSCREEN) - 1).max(1);

        let nx = (((x - vx) as f64 / vw as f64) * 65535.0)
            .round()
            .clamp(0.0, 65535.0) as i32;
        let ny = (((y - vy) as f64 / vh as f64) * 65535.0)
            .round()
            .clamp(0.0, 65535.0) as i32;
        (nx, ny)
    }
}

/// Moves the cursor to `(x, y)` in physical virtual-screen coordinates and clicks `button`.
pub fn execute_click(
    x: i32,
    y: i32,
    button: MouseButton,
    abort: &AtomicBool,
) -> Result<(), PtsError> {
    if abort.load(Ordering::SeqCst) {
        return Err(PtsError::AbortedByUser("急停已触发，跳过点击".into()));
    }

    let (nx, ny) = normalize_virtual_screen(x, y);
    let (down_flag, up_flag) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };

    let move_input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let down_input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: down_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let up_input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: nx,
                dy: ny,
                mouseData: 0,
                dwFlags: up_flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let inputs = [move_input];
    let sent_move = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent_move != 1 {
        return Err(format_send_input_failure(
            "SendInput(mouse move)",
            sent_move,
            1,
        ));
    }
    thread::sleep(Duration::from_millis(20));

    let down_arr = [down_input];
    let sent_down = unsafe { SendInput(&down_arr, std::mem::size_of::<INPUT>() as i32) };
    if sent_down != 1 {
        return Err(format_send_input_failure(
            "SendInput(mouse down)",
            sent_down,
            1,
        ));
    }
    thread::sleep(Duration::from_millis(32));

    let up_arr = [up_input];
    let sent_up = unsafe { SendInput(&up_arr, std::mem::size_of::<INPUT>() as i32) };
    if sent_up != 1 {
        return Err(format_send_input_failure(
            "SendInput(mouse up)",
            sent_up,
            1,
        ));
    }
    thread::sleep(Duration::from_millis(45));
    Ok(())
}

/// Performs a double-click at `(x, y)` in physical virtual-screen coordinates.
pub fn execute_double_click(
    x: i32,
    y: i32,
    button: MouseButton,
    abort: &AtomicBool,
) -> Result<(), PtsError> {
    execute_click(x, y, button, abort)?;
    std::thread::sleep(std::time::Duration::from_millis(60));
    execute_click(x, y, button, abort)
}

fn format_send_input_failure(action_desc: &str, sent: u32, expected: usize) -> PtsError {
    if sent == 0 {
        if foreground_window().is_none() {
            return PtsError::CaptureFailed(format!(
                "{action_desc} 失败：当前处于 Windows UAC 安全桌面或锁屏状态，系统禁止跨安全桌面注入输入"
            ));
        }
        if process_is_elevated() == Some(false) {
            return PtsError::CaptureFailed(format!(
                "{action_desc} 被系统拦截（UIPI）：当前前台窗口为管理员权限，请点击 PTS 顶部提示「以管理员身份重启」后再运行"
            ));
        }
    }
    PtsError::CaptureFailed(format!(
        "{action_desc} only sent {sent}/{expected} events"
    ))
}

fn open_clipboard_with_retry() -> bool {
    for _ in 0..12 {
        if unsafe { OpenClipboard(None).is_ok() } {
            return true;
        }
        thread::sleep(Duration::from_millis(15));
    }
    false
}

fn read_clipboard_unicode_text() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
        let hglobal = HGLOBAL(handle.0);
        let byte_len = GlobalSize(hglobal);
        if byte_len < 2 {
            return None;
        }
        let ptr = GlobalLock(hglobal) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr, byte_len / 2);
        let nul_pos = slice.iter().position(|&u| u == 0).unwrap_or(slice.len());
        let text = String::from_utf16_lossy(&slice[..nul_pos]);
        let _ = GlobalUnlock(hglobal);
        Some(text)
    }
}

fn write_clipboard_unicode_text(text: &str) -> Result<(), PtsError> {
    unsafe {
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let byte_len = wide.len() * std::mem::size_of::<u16>();

        EmptyClipboard()
            .map_err(|e| PtsError::CaptureFailed(format!("EmptyClipboard failed: {e}")))?;
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len)
            .map_err(|e| PtsError::CaptureFailed(format!("GlobalAlloc failed: {e}")))?;
        let dst = GlobalLock(hmem) as *mut u16;
        if dst.is_null() {
            let _ = GlobalFree(hmem);
            return Err(PtsError::CaptureFailed("GlobalLock returned null".into()));
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        let _ = GlobalUnlock(hmem);

        if let Err(e) = SetClipboardData(CF_UNICODETEXT, HANDLE(hmem.0)) {
            let _ = GlobalFree(hmem);
            return Err(PtsError::CaptureFailed(format!(
                "SetClipboardData failed: {e}"
            )));
        }
        // Ownership of `hmem` transfers to the OS once SetClipboardData succeeds.
        Ok(())
    }
}

fn paste_text_via_clipboard(
    text: &str,
    chord: &[&str],
    abort: &AtomicBool,
) -> Result<(), PtsError> {
    if !open_clipboard_with_retry() {
        return Err(PtsError::CaptureFailed(
            "无法打开 Windows 剪贴板（可能被其他程序临时占用）".into(),
        ));
    }
    let previous = read_clipboard_unicode_text();
    let set_res = write_clipboard_unicode_text(text);
    unsafe {
        let _ = CloseClipboard();
    }
    set_res?;

    thread::sleep(Duration::from_millis(30));
    let keys: Vec<String> = chord.iter().map(|s| (*s).to_string()).collect();
    let paste_res = execute_hotkey(&keys, abort);
    // Give newly spawned elevated GPU terminals plenty of time to read CF_UNICODETEXT before restoring.
    thread::sleep(Duration::from_millis(220));

    // Best-effort restore of the user's previous clipboard text.
    if let Some(prev) = previous {
        if open_clipboard_with_retry() {
            let _ = write_clipboard_unicode_text(&prev);
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    paste_res
}

/// Delivers `text` via temporary Windows clipboard backup, `Ctrl+V` hardware scan-code paste,
/// and clipboard restore. Useful as fallback when an input control ignores `KEYEVENTF_UNICODE`.
pub fn paste_text_via_clipboard_ctrl_v(text: &str, abort: &AtomicBool) -> Result<(), PtsError> {
    if abort.load(Ordering::SeqCst) {
        return Err(PtsError::AbortedByUser("急停已触发，跳过粘贴输入".into()));
    }
    if text.is_empty() {
        return Ok(());
    }
    paste_text_via_clipboard(text, &["Ctrl", "V"], abort)
}

/// Types arbitrary Unicode text (Chinese, English, symbols) into the foreground window.
///
/// Automatically detects GPU / raw-input terminal emulators (WezTerm, Windows Terminal,
/// Alacritty, Kitty, Mintty, etc.) where Windows `KEYEVENTF_UNICODE` (`VK_PACKET`) is dropped,
/// delivering text cleanly via temporary clipboard backup/paste/restore so both ASCII commands
/// and Chinese text work regardless of active IME state.
pub fn execute_type_text(text: &str, abort: &AtomicBool) -> Result<(), PtsError> {
    if abort.load(Ordering::SeqCst) {
        return Err(PtsError::AbortedByUser("急停已触发，跳过输入".into()));
    }
    if text.is_empty() {
        return Ok(());
    }

    let mut pace_search_box = false;
    if let Some(fg) = foreground_window() {
        if let Some(chord) = terminal_paste_chord(&fg.process_name) {
            if paste_text_via_clipboard(text, chord, abort).is_ok() {
                return Ok(());
            }
        } else if is_windows_search_process(&fg.process_name) {
            pace_search_box = true;
        }
    }

    let char_delay_ms = if pace_search_box {
        18
    } else if text.encode_utf16().count() <= 60 {
        12
    } else {
        4
    };

    // Pace UTF-16 pairs per character so Chromium (`OmniboxViewViews` / WebView2) and TSF IMEs
    // process focus & `WM_CHAR` cleanly instead of dropping a single 0ms burst.
    for unit in text.encode_utf16() {
        if abort.load(Ordering::SeqCst) {
            return Err(PtsError::AbortedByUser("急停已触发，跳过输入".into()));
        }
        let pair = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        let sent = unsafe { SendInput(&pair, std::mem::size_of::<INPUT>() as i32) };
        if sent != pair.len() as u32 {
            return Err(format_send_input_failure(
                "SendInput(unicode)",
                sent,
                pair.len(),
            ));
        }
        thread::sleep(Duration::from_millis(char_delay_ms));
    }
    Ok(())
}

fn is_extended_vk(vk: VIRTUAL_KEY) -> bool {
    vk == VK_INSERT
        || vk == VK_DELETE
        || vk == VK_HOME
        || vk == VK_END
        || vk == VK_PRIOR
        || vk == VK_NEXT
        || vk == VK_LEFT
        || vk == VK_RIGHT
        || vk == VK_UP
        || vk == VK_DOWN
        || vk == VK_LWIN
}

fn vk_from_key_name(name: &str) -> Option<VIRTUAL_KEY> {
    match name.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(VK_CONTROL),
        "shift" => Some(VK_SHIFT),
        "alt" => Some(VK_MENU),
        "win" | "meta" => Some(VK_LWIN),
        "enter" | "return" => Some(VK_RETURN),
        "tab" => Some(VK_TAB),
        "backspace" => Some(VK_BACK),
        "delete" | "del" => Some(VK_DELETE),
        "insert" | "ins" => Some(VK_INSERT),
        "esc" | "escape" => Some(VK_ESCAPE),
        "space" => Some(VK_SPACE),
        "up" => Some(VK_UP),
        "down" => Some(VK_DOWN),
        "left" => Some(VK_LEFT),
        "right" => Some(VK_RIGHT),
        "home" => Some(VK_HOME),
        "end" => Some(VK_END),
        "pageup" => Some(VK_PRIOR),
        "pagedown" => Some(VK_NEXT),
        "f1" => Some(VK_F1),
        "f2" => Some(VK_F2),
        "f3" => Some(VK_F3),
        "f4" => Some(VK_F4),
        "f5" => Some(VK_F5),
        "f6" => Some(VK_F6),
        "f7" => Some(VK_F7),
        "f8" => Some(VK_F8),
        "f9" => Some(VK_F9),
        "f10" => Some(VK_F10),
        "f11" => Some(VK_F11),
        "f12" => Some(VK_F12),
        other => {
            let mut chars = other.chars();
            let ch = chars.next()?;
            if chars.next().is_some() || !ch.is_ascii_alphanumeric() {
                return None;
            }
            Some(VIRTUAL_KEY(ch.to_ascii_uppercase() as u16))
        }
    }
}

/// Sends a keyboard chord (e.g. `["Ctrl", "Shift", "V"]` or `["Enter"]`) via `SendInput`
/// with real hardware scan codes (`MapVirtualKeyW`) so GPU terminals and games resolve bindings reliably.
pub fn execute_hotkey(keys: &[String], abort: &AtomicBool) -> Result<(), PtsError> {
    if abort.load(Ordering::SeqCst) {
        return Err(PtsError::AbortedByUser("急停已触发，跳过快捷键".into()));
    }
    let vks: Vec<VIRTUAL_KEY> = keys.iter().filter_map(|k| vk_from_key_name(k)).collect();
    if vks.is_empty() {
        return Err(PtsError::InvalidArgument(format!(
            "unsupported hotkey sequence: {keys:?}"
        )));
    }

    let make_input = |vk: VIRTUAL_KEY, key_up: bool| -> INPUT {
        let scan = unsafe { MapVirtualKeyW(u32::from(vk.0), MAPVK_VK_TO_VSC) as u16 };
        let mut flags = if key_up {
            KEYEVENTF_KEYUP
        } else {
            KEYBD_EVENT_FLAGS(0)
        };
        if is_extended_vk(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    };

    let downs: Vec<INPUT> = vks.iter().map(|&vk| make_input(vk, false)).collect();
    let ups: Vec<INPUT> = vks.iter().rev().map(|&vk| make_input(vk, true)).collect();

    let sent_down = unsafe { SendInput(&downs, std::mem::size_of::<INPUT>() as i32) };
    if sent_down != downs.len() as u32 {
        return Err(format_send_input_failure(
            "SendInput(hotkey down)",
            sent_down,
            downs.len(),
        ));
    }
    if vks.len() > 1 || vks[0] == VK_LWIN {
        thread::sleep(Duration::from_millis(24));
    }
    let sent_up = unsafe { SendInput(&ups, std::mem::size_of::<INPUT>() as i32) };
    if sent_up != ups.len() as u32 {
        return Err(format_send_input_failure(
            "SendInput(hotkey up)",
            sent_up,
            ups.len(),
        ));
    }
    Ok(())
}

/// Safely reads plain Unicode text from the Windows clipboard.
pub fn read_clipboard_text() -> Option<String> {
    if !open_clipboard_with_retry() {
        return None;
    }
    let text = read_clipboard_unicode_text();
    unsafe {
        let _ = CloseClipboard();
    }
    text
}

/// Reads text/value from a UIA element matching `locator` (falls back to focused input if no UIA spec).
pub fn read_uia_locator_text(
    uia: &UiaWorker,
    locator: Option<&LocatorBundle>,
) -> Result<String, PtsError> {
    if let Some(bundle) = locator {
        let win = find_window_by_app(&bundle.app).ok_or_else(|| {
            PtsError::LocatorNotFound(format!("未找到目标窗口: {}", bundle.app.process))
        })?;
        if let Some(uia_loc) = &bundle.uia {
            if let Some(txt) =
                uia.read_target_text(win.hwnd, uia_loc, &bundle.visual.rel_rect, &win.rect)?
            {
                return Ok(txt);
            }
        }
    }
    if let Some((txt, is_pw)) = uia.focused_input_value() {
        if is_pw {
            return Err(PtsError::InvalidArgument("密码输入框受隐私保护，禁止提取文本".into()));
        }
        return Ok(txt);
    }
    Err(PtsError::LocatorNotFound("未能读取到目标 UIA 控件文本".into()))
}

/// Runs Windows WinRT offline OCR on either the specified `locator` region or current foreground window.
pub fn read_ocr_locator_text(locator: Option<&LocatorBundle>) -> Result<String, PtsError> {
    let win = if let Some(bundle) = locator {
        find_window_by_app(&bundle.app).ok_or_else(|| {
            PtsError::LocatorNotFound(format!("未找到目标窗口: {}", bundle.app.process))
        })?
    } else {
        foreground_window()
            .ok_or_else(|| PtsError::LocatorNotFound("当前无可用前台窗口用于 OCR 读屏".into()))?
    };
    let target_rect = match locator {
        Some(b) => {
            let r = b.visual.rel_rect.to_rect_in(&win.rect);
            if r.width >= 12 && r.height >= 12 {
                r
            } else {
                win.rect
            }
        }
        None => win.rect,
    };
    let frame = capture_rect(target_rect)?;
    let boxes = recognize_frame_ocr(&frame)?;
    let lines: Vec<String> = boxes
        .into_iter()
        .filter(|b| b.is_line)
        .map(|b| crate::ocr::normalize_ocr_text(&b.text))
        .filter(|s| !s.is_empty())
        .collect();
    Ok(lines.join("\n"))
}

/// Evaluates a zero-token live UI condition (`WindowExists`, `UiaExists`, `OcrContains`).
pub fn check_ui_condition(
    uia: &UiaWorker,
    check: UiCheckKind,
    app: Option<&AppMatch>,
    uia_loc: Option<&UiaLocator>,
    text: &str,
) -> bool {
    match check {
        UiCheckKind::WindowExists => app.is_some_and(|a| find_window_by_app(a).is_some()),
        UiCheckKind::UiaExists => {
            let Some(a) = app else {
                return false;
            };
            let Some(win) = find_window_by_app(a) else {
                return false;
            };
            let Some(loc) = uia_loc else {
                return false;
            };
            let full_rel = RelRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            };
            uia.find_target(win.hwnd, loc, &full_rel, &win.rect)
                .ok()
                .flatten()
                .is_some()
        }
        UiCheckKind::OcrContains => {
            let needle = crate::ocr::normalize_ocr_text(text);
            if needle.is_empty() {
                return false;
            }
            let win = app
                .and_then(find_window_by_app)
                .or_else(foreground_window);
            let Some(win) = win else {
                return false;
            };
            let Ok(frame) = capture_rect(win.rect) else {
                return false;
            };
            let Ok(boxes) = recognize_frame_ocr(&frame) else {
                return false;
            };
            find_ocr_target(&boxes, text, win.rect.center(), win.rect).is_some()
        }
    }
}
