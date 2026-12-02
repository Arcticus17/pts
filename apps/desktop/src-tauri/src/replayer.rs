use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use pts_compiler::{LocatorPatch, PatchStore, WinHttpTransport, heal_with_vlm};
use pts_core::{
    AppMatch, RectPx, SafetyLevel, SkillPackage, SkillStep, StepAction, substitute_vars,
};
use pts_win::{
    FrameRingBuffer, HookInputEvent, InputHookGuard, LocateTier, UiaWorker, WindowInfo,
    capture_rect, effective_step_app, enable_per_monitor_v2_dpi, execute_click,
    execute_double_click, execute_hotkey, execute_type_text, extract_dominant_ocr_text,
    find_window_by_app, focus_window, foreground_window, is_desktop_app, is_desktop_window,
    is_windows_search_app, is_windows_search_process, locate_step_with_wait,
    open_windows_search_window, reveal_desktop_if_needed, should_wait_for_launched_app,
    snapshot_visible_hwnds, step_triggers_uac, summon_windows_search,
    wait_for_launched_app_window, window_at_point,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::recorder::{hide_hud_and_restore_main, show_hud_top_center};
use crate::state::{DesktopState, utc_iso_now};
use crate::tray::hide_launcher_window;

#[derive(Debug, Clone, Serialize)]
pub struct ReplayEventPayload {
    pub phase: String,
    pub step_index: usize,
    pub total_steps: usize,
    pub step_id: String,
    pub intent: String,
    pub tier: String,
    pub confidence: f32,
    pub latency_ms: u64,
    pub detail: String,
    pub confirm_reason: Option<String>,
}

fn wait_for_confirmation(
    app: &AppHandle,
    step_idx: usize,
    total_steps: usize,
    step_id: &str,
    intent: &str,
    reason: &str,
    abort_flag: &Arc<std::sync::atomic::AtomicBool>,
) -> bool {
    let (tx, rx) = mpsc::channel();
    {
        let st = app.state::<DesktopState>();
        let mut guard = st.pending_confirm.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(tx);
    }
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
    let _ = app.emit(
        "pts-replay-event",
        ReplayEventPayload {
            phase: "confirm_required".into(),
            step_index: step_idx,
            total_steps,
            step_id: step_id.into(),
            intent: intent.into(),
            tier: "Checkpoint".into(),
            confidence: 1.0,
            latency_ms: 0,
            detail: reason.into(),
            confirm_reason: Some(reason.into()),
        },
    );

    let deadline = Instant::now() + Duration::from_secs(120);
    let approved = loop {
        if abort_flag.load(Ordering::SeqCst) || Instant::now() >= deadline {
            break false;
        }
        match rx.recv_timeout(Duration::from_millis(120)) {
            Ok(decision) => break decision,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break false,
        }
    };
    {
        let st = app.state::<DesktopState>();
        let mut guard = st.pending_confirm.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }
    approved
}

fn app_match_from_window(win: &WindowInfo) -> AppMatch {
    let process = if !win.process_name.is_empty() {
        win.process_name.clone()
    } else if is_desktop_window(win) {
        "explorer.exe".into()
    } else if !win.class_name.is_empty() {
        win.class_name.clone()
    } else {
        "window".into()
    };
    AppMatch {
        process,
        title_pattern: if win.title.is_empty() {
            None
        } else {
            Some(win.title.clone())
        },
        class_name: if win.class_name.is_empty() {
            None
        } else {
            Some(win.class_name.clone())
        },
    }
}

fn is_global_shell_hotkey(keys: &[String]) -> bool {
    keys.iter().any(|k| {
        k.eq_ignore_ascii_case("Win")
            || k.eq_ignore_ascii_case("Alt")
            || k.eq_ignore_ascii_case("Ctrl")
    })
}

/// Ensures non-search keyboard steps (`TypeText` / plain `Hotkey` like `Enter`) never fire blindly
/// onto the Windows Desktop (`Progman` / `WorkerW`), into a closing `SearchHost.exe` flyout, or
/// while a Windows UAC Secure Desktop (`foreground_window() == None`) is blocking input.
fn ensure_non_desktop_focus(
    step_app: Option<&AppMatch>,
    last_app: Option<&AppMatch>,
    allow_desktop: bool,
) -> Result<(), String> {
    if allow_desktop {
        return Ok(());
    }
    let is_safe_fg = |fg: &WindowInfo| {
        !is_desktop_window(fg) && !is_windows_search_process(&fg.process_name)
    };
    if foreground_window().as_ref().is_some_and(is_safe_fg) {
        return Ok(());
    }
    if let Some(target) = step_app
        .filter(|a| !is_desktop_app(a) && !is_windows_search_app(a))
        .or_else(|| last_app.filter(|a| !is_desktop_app(a) && !is_windows_search_app(a)))
    {
        if let Some(w) = find_window_by_app(target) {
            let _ = focus_window(w.hwnd);
            thread::sleep(Duration::from_millis(120));
            if foreground_window().as_ref().is_some_and(is_safe_fg) {
                return Ok(());
            }
        }
    }
    if foreground_window().is_none() {
        return Err(
            "当前无可用前台窗口（可能处于 Windows UAC 确认框或锁屏界面），为防止输入丢失已安全停止"
                .into(),
        );
    }
    Err("目标应用窗口尚未弹出（当前焦点仍在桌面或系统搜索栏），为防止误操作已安全停止".into())
}

enum TeachOutcome {
    Learned {
        detail: String,
        learned_app: AppMatch,
        point: (i32, i32),
        user_already_double_clicked: bool,
    },
    Skipped,
    Aborted(String),
}

#[allow(clippy::too_many_arguments)]
fn wait_for_teach_once(
    app: &AppHandle,
    uia: &UiaWorker,
    hook_guard: &InputHookGuard,
    hook_rx: &Receiver<HookInputEvent>,
    origin: Instant,
    step: &SkillStep,
    is_double_click: bool,
    step_no: usize,
    total_steps: usize,
    skill_dir: &Path,
    abort_flag: &Arc<std::sync::atomic::AtomicBool>,
) -> TeachOutcome {
    // Drain any stale hook events before entering Teach-Once mode.
    while hook_rx.try_recv().is_ok() {}

    let (tx_ctrl, rx_ctrl) = mpsc::channel::<String>();
    {
        let st = app.state::<DesktopState>();
        let mut guard = st.pending_teach.lock().unwrap_or_else(|p| p.into_inner());
        *guard = Some(tx_ctrl);
    }

    // Start pre-click frame buffer BEFORE user clicks so we capture the clean target before UI navigates.
    let ring = FrameRingBuffer::start(origin, 80, 10);
    hook_guard.set_record_clicks(true);
    let self_pid = std::process::id();

    let _ = app.emit(
        "pts-replay-event",
        ReplayEventPayload {
            phase: "teach_required".into(),
            step_index: step_no,
            total_steps,
            step_id: step.id.clone(),
            intent: step.intent.clone(),
            tier: "Tier4 · 示教".into(),
            confidence: 0.0,
            latency_ms: 0,
            detail: if is_double_click {
                "未找到目标，请直接点击或双击正确位置（自动学习并打开）".into()
            } else {
                "未找到目标，请直接点击正确位置（点一次即生效并自动学习）".into()
            },
            confirm_reason: None,
        },
    );

    let deadline = Instant::now() + Duration::from_secs(120);
    let outcome = loop {
        if abort_flag.load(Ordering::SeqCst) {
            break TeachOutcome::Aborted("用户触发急停".into());
        }
        if Instant::now() >= deadline {
            break TeachOutcome::Aborted("Tier 4 示教等待超时（120秒）".into());
        }
        if let Ok(cmd) = rx_ctrl.try_recv() {
            if cmd == "skip" {
                break TeachOutcome::Skipped;
            }
            break TeachOutcome::Aborted("用户在示教点中止了运行".into());
        }

        match hook_rx.recv_timeout(Duration::from_millis(80)) {
            Ok(HookInputEvent::EmergencyAbort { reason }) => {
                break TeachOutcome::Aborted(reason);
            }
            Ok(HookInputEvent::MouseClick { x, y, t_ms, .. }) => {
                let Some(win) = window_at_point(x, y) else {
                    continue;
                };
                // Ignore clicks on our own HUD pill (such as clicking "跳过" or "急停").
                if win.pid == self_pid {
                    continue;
                }

                let pre_frame = ring.frame_before(t_ms, 50);
                let inspected = uia.inspect_point(x, y, Some(win.hwnd), win.rect).ok();
                let elem_rect = inspected.as_ref().and_then(|u| u.element_rect);
                let desktop_click = is_desktop_window(&win);
                let crop_rect = if let Some(er) = elem_rect {
                    if !er.is_oversized_in(&win.rect, 0.40) && er.width >= 16 && er.height >= 16 {
                        RectPx {
                            x: er.x - 6,
                            y: er.y - 6,
                            width: (er.width + 12).min(240),
                            height: (er.height + 12).min(160),
                        }
                    } else if desktop_click {
                        RectPx {
                            x: x - 48,
                            y: y - 28,
                            width: 96,
                            height: 84,
                        }
                    } else {
                        RectPx {
                            x: x - 48,
                            y: y - 28,
                            width: 96,
                            height: 56,
                        }
                    }
                } else if desktop_click {
                    RectPx {
                        x: x - 48,
                        y: y - 28,
                        width: 96,
                        height: 84,
                    }
                } else {
                    RectPx {
                        x: x - 48,
                        y: y - 28,
                        width: 96,
                        height: 56,
                    }
                };

                // For DoubleClick steps, wait briefly (up to 380ms from the 1st click) to see if
                // the user already performed the 2nd click themselves; if they only single-clicked,
                // the replayer will cleanly complete the double-click so the app actually opens.
                let mut user_already_double_clicked = false;
                if is_double_click {
                    let wait_until = Instant::now() + Duration::from_millis(380);
                    while Instant::now() < wait_until {
                        if abort_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        match hook_rx.recv_timeout(Duration::from_millis(40)) {
                            Ok(HookInputEvent::MouseClick {
                                x: x2,
                                y: y2,
                                t_ms: t2,
                                ..
                            }) => {
                                if t2.saturating_sub(t_ms) >= 35
                                    && (x2 - x).abs() <= 20
                                    && (y2 - y).abs() <= 20
                                {
                                    user_already_double_clicked = true;
                                    break;
                                }
                            }
                            Ok(HookInputEvent::EmergencyAbort { reason }) => {
                                hook_guard.set_record_clicks(false);
                                drop(ring);
                                let st = app.state::<DesktopState>();
                                *st.pending_teach.lock().unwrap_or_else(|p| p.into_inner()) = None;
                                return TeachOutcome::Aborted(reason);
                            }
                            _ => {}
                        }
                    }
                }
                hook_guard.set_record_clicks(false);

                let patch_crop_rel = format!("patches/{}-crop.png", step.id);
                let mut saved_crop = None;
                let mut new_ocr_text = None;
                if let Some(frame) = pre_frame {
                    if let Some(crop) = frame.crop_screen_rect(crop_rect) {
                        new_ocr_text = extract_dominant_ocr_text(&crop);
                        if crop.save_png(&skill_dir.join(&patch_crop_rel)).is_ok() {
                            saved_crop = Some(patch_crop_rel);
                        }
                    }
                }

                let learned_app = app_match_from_window(&win);
                let target_rect = elem_rect
                    .filter(|er| !er.is_oversized_in(&win.rect, 0.40))
                    .unwrap_or(crop_rect);
                let uia_name = inspected
                    .as_ref()
                    .and_then(|u| u.locator.name.clone())
                    .filter(|s| !s.trim().is_empty());
                let patch = LocatorPatch {
                    step_id: step.id.clone(),
                    healed_at_iso: utc_iso_now(),
                    reason: "Tier 4 用户单次示教学习".into(),
                    new_app: Some(learned_app.clone()),
                    new_uia: inspected.map(|u| u.locator),
                    new_rel_rect: target_rect.normalize_in(&win.rect),
                    new_crop_path: saved_crop,
                    new_ocr_text: new_ocr_text.clone(),
                };
                let _ = PatchStore::save(skill_dir, &patch);

                let anchor_hint = uia_name
                    .map(|n| format!(" · UIA「{n}」"))
                    .or_else(|| new_ocr_text.map(|t| format!(" · OCR「{t}」")))
                    .unwrap_or_default();
                break TeachOutcome::Learned {
                    detail: format!(
                        "已学习新锚点 ({x}, {y}) [{}]{anchor_hint} 并写入 patches/，下次将 0-Token 自动命中",
                        learned_app.process
                    ),
                    learned_app,
                    point: (x, y),
                    user_already_double_clicked,
                };
            }
            Ok(HookInputEvent::KeyPress { .. }) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break TeachOutcome::Aborted("输入监听通道断开".into());
            }
        }
    };

    hook_guard.set_record_clicks(false);
    drop(ring);
    {
        let st = app.state::<DesktopState>();
        let mut guard = st.pending_teach.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }
    outcome
}

struct ReplayResetGuard {
    app: AppHandle,
}

impl Drop for ReplayResetGuard {
    fn drop(&mut self) {
        let st = self.app.state::<DesktopState>();
        let mut guard = st.replay_abort.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }
}

pub fn start_replay_session(
    app: AppHandle,
    skill_dir: String,
    dry_run: bool,
    heal: bool,
    user_vars: HashMap<String, String>,
) -> Result<(), String> {
    {
        let st = app.state::<DesktopState>();
        let guard = st.replay_abort.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_some() {
            return Err("当前已有回放正在运行".into());
        }
    }

    let dir = PathBuf::from(&skill_dir);
    let raw = fs::read_to_string(dir.join("skill.json"))
        .map_err(|e| format!("无法读取 skill.json: {e}"))?;
    let skill: SkillPackage = serde_json::from_str(&raw).map_err(|e| e.to_string())?;

    let llm_cfg = if heal {
        let st = app.state::<DesktopState>();
        let settings = st.load_settings();
        Some(settings.to_llm_config()?)
    } else {
        None
    };

    let mut vars: HashMap<String, String> = HashMap::new();
    for inp in &skill.inputs {
        if let Some(val) = inp.default_value.as_ref().or(inp.example.as_ref()) {
            vars.insert(inp.key.clone(), val.clone());
        }
    }
    for (k, v) in user_vars {
        vars.insert(k, v);
    }

    hide_launcher_window(&app);
    let main_was_visible = app
        .get_webview_window("main")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    if !dry_run {
        if let Some(main) = app.get_webview_window("main") {
            let _ = main.hide();
        }
    }
    show_hud_top_center(&app);

    let app_bg = app.clone();
    thread::spawn(move || {
        let _reset_guard = ReplayResetGuard {
            app: app_bg.clone(),
        };
        let _ = enable_per_monitor_v2_dpi();
        let total = skill.steps.len();
        let _ = app_bg.emit(
            "pts-replay-event",
            ReplayEventPayload {
                phase: "started".into(),
                step_index: 0,
                total_steps: total,
                step_id: String::new(),
                intent: skill.name.clone(),
                tier: String::new(),
                confidence: 0.0,
                latency_ms: 0,
                detail: if dry_run {
                    "预演定位模式（只检测不点击）".into()
                } else {
                    "开始前台执行，双击 Esc 随时急停".into()
                },
                confirm_reason: None,
            },
        );

        let uia = match UiaWorker::spawn() {
            Ok(w) => w,
            Err(e) => {
                finish_replay(&app_bg, "error", total, format!("UIA 启动失败: {e}"), true);
                return;
            }
        };
        let start = Instant::now();
        let (mut hook_guard, rx, abort_flag) = match InputHookGuard::start(start, false) {
            Ok(tuple) => tuple,
            Err(e) => {
                finish_replay(&app_bg, "error", total, format!("急停钩子启动失败: {e}"), true);
                return;
            }
        };

        {
            let st = app_bg.state::<DesktopState>();
            let mut guard = st.replay_abort.lock().unwrap_or_else(|p| p.into_inner());
            *guard = Some(Arc::clone(&abort_flag));
        }

        let mut tier1 = 0usize;
        let mut tier2 = 0usize;
        let mut tier3 = 0usize;
        let mut tier4 = 0usize;
        let mut missed = 0usize;
        let mut aborted_reason: Option<String> = None;
        let mut last_app: Option<AppMatch> = None;
        let mut last_search_query: Option<String> = None;
        let mut extra_wait_next_ms: u64 = 0;

        for (idx, step) in skill.steps.iter().enumerate() {
            while let Ok(evt) = rx.try_recv() {
                if let HookInputEvent::EmergencyAbort { reason } = evt {
                    aborted_reason = Some(reason);
                }
            }
            if abort_flag.load(Ordering::SeqCst) {
                aborted_reason.get_or_insert_with(|| "用户触发急停".into());
                break;
            }

            let step_no = idx + 1;
            match &step.action {
                StepAction::TypeText { text } => {
                    let t_step = Instant::now();
                    let resolved = substitute_vars(text, &vars);
                    let targets_win_search = step
                        .locator
                        .as_ref()
                        .is_some_and(|b| is_windows_search_app(&b.app))
                        || skill
                            .steps
                            .get(idx + 1)
                            .and_then(|next| effective_step_app(next, &dir))
                            .is_some_and(|a| is_windows_search_app(&a));
                    if !dry_run {
                        if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                            if !wait_for_confirmation(
                                &app_bg,
                                step_no,
                                total,
                                &step.id,
                                &step.intent,
                                reason,
                                &abort_flag,
                            ) {
                                aborted_reason = Some("用户在红灯确认点中止了运行".into());
                                break;
                            }
                            if let Some(main) = app_bg.get_webview_window("main") {
                                let _ = main.hide();
                            }
                            if !targets_win_search {
                                if let Some(app_match) =
                                    step.locator.as_ref().map(|b| &b.app).or(last_app.as_ref())
                                {
                                    if let Some(w) = find_window_by_app(app_match) {
                                        let _ = focus_window(w.hwnd);
                                        thread::sleep(Duration::from_millis(100));
                                    }
                                }
                            }
                        }
                        if targets_win_search {
                            match summon_windows_search(&abort_flag) {
                                Ok(sw) => {
                                    last_app = Some(app_match_from_window(&sw));
                                }
                                Err(e) => {
                                    aborted_reason = Some(e.to_string());
                                    break;
                                }
                            }
                        } else if let Err(e) = ensure_non_desktop_focus(
                            step.locator.as_ref().map(|b| &b.app),
                            last_app.as_ref(),
                            false,
                        ) {
                            aborted_reason = Some(e);
                            break;
                        }
                        if let Err(e) = execute_type_text(&resolved, &abort_flag) {
                            aborted_reason = Some(e.to_string());
                            break;
                        }
                        if targets_win_search {
                            last_search_query = Some(resolved.clone());
                            // Let `SearchHost.exe` WebView2 finish rendering the right-hand preview pane.
                            thread::sleep(Duration::from_millis(650));
                        }
                    }
                    let _ = app_bg.emit(
                        "pts-replay-event",
                        ReplayEventPayload {
                            phase: "step_progress".into(),
                            step_index: step_no,
                            total_steps: total,
                            step_id: step.id.clone(),
                            intent: step.intent.clone(),
                            tier: "TypeText".into(),
                            confidence: 1.0,
                            latency_ms: t_step.elapsed().as_millis() as u64,
                            detail: format!("输入「{resolved}」"),
                            confirm_reason: None,
                        },
                    );
                }
                StepAction::Hotkey { keys } => {
                    let t_step = Instant::now();
                    if !dry_run {
                        if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                            if !wait_for_confirmation(
                                &app_bg,
                                step_no,
                                total,
                                &step.id,
                                &step.intent,
                                reason,
                                &abort_flag,
                            ) {
                                aborted_reason = Some("用户在红灯确认点中止了运行".into());
                                break;
                            }
                            if let Some(main) = app_bg.get_webview_window("main") {
                                let _ = main.hide();
                            }
                            if let Some(app_match) =
                                step.locator.as_ref().map(|b| &b.app).or(last_app.as_ref())
                            {
                                if let Some(w) = find_window_by_app(app_match) {
                                    let _ = focus_window(w.hwnd);
                                    thread::sleep(Duration::from_millis(100));
                                }
                            }
                        }
                        if let Err(e) = ensure_non_desktop_focus(
                            step.locator.as_ref().map(|b| &b.app),
                            last_app.as_ref(),
                            is_global_shell_hotkey(keys),
                        ) {
                            aborted_reason = Some(e);
                            break;
                        }
                        if let Err(e) = execute_hotkey(keys, &abort_flag) {
                            aborted_reason = Some(e.to_string());
                            break;
                        }
                    }
                    let _ = app_bg.emit(
                        "pts-replay-event",
                        ReplayEventPayload {
                            phase: "step_progress".into(),
                            step_index: step_no,
                            total_steps: total,
                            step_id: step.id.clone(),
                            intent: step.intent.clone(),
                            tier: "Hotkey".into(),
                            confidence: 1.0,
                            latency_ms: t_step.elapsed().as_millis() as u64,
                            detail: format!("快捷键 {}", keys.join("+")),
                            confirm_reason: None,
                        },
                    );
                }
                StepAction::Wait { ms } => {
                    if !dry_run {
                        thread::sleep(Duration::from_millis(*ms));
                    }
                }
                StepAction::Click { button } | StepAction::DoubleClick { button } => {
                    let is_double = matches!(step.action, StepAction::DoubleClick { .. });
                    let Some(bundle) = &step.locator else {
                        continue;
                    };
                    let mut effective_app =
                        effective_step_app(step, &dir).unwrap_or_else(|| bundle.app.clone());
                    last_app = Some(effective_app.clone());

                    // When a step inside transient `SearchHost.exe` requires red-light confirmation,
                    // ask confirmation BEFORE summoning/locating in SearchHost so focusing the PTS
                    // window does not force closing & re-opening SearchHost twice.
                    let mut confirm_already_approved = false;
                    if !dry_run && is_windows_search_app(&effective_app) {
                        if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                            if !wait_for_confirmation(
                                &app_bg,
                                step_no,
                                total,
                                &step.id,
                                &step.intent,
                                reason,
                                &abort_flag,
                            ) {
                                aborted_reason = Some("用户在红灯确认点中止了运行".into());
                                break;
                            }
                            confirm_already_approved = true;
                            if let Some(main) = app_bg.get_webview_window("main") {
                                let _ = main.hide();
                            }
                            thread::sleep(Duration::from_millis(80));
                        }
                    }

                    if !dry_run && is_desktop_app(&effective_app) {
                        reveal_desktop_if_needed();
                    } else if !dry_run && is_windows_search_app(&effective_app) {
                        if open_windows_search_window().is_none()
                            || foreground_window()
                                .is_none_or(|fg| !is_windows_search_process(&fg.process_name))
                        {
                            match summon_windows_search(&abort_flag) {
                                Ok(sw) => {
                                    last_app = Some(app_match_from_window(&sw));
                                    if let Some(q) = &last_search_query {
                                        let _ = execute_type_text(q, &abort_flag);
                                        thread::sleep(Duration::from_millis(650));
                                    }
                                }
                                Err(e) => {
                                    aborted_reason = Some(e.to_string());
                                    break;
                                }
                            }
                        }
                    } else if let Some(win) = find_window_by_app(&effective_app) {
                        let _ = focus_window(win.hwnd);
                        thread::sleep(Duration::from_millis(120));
                    }

                    let pre_hwnds = if !dry_run {
                        snapshot_visible_hwnds()
                    } else {
                        HashSet::new()
                    };
                    let t_step = Instant::now();
                    let bonus_wait = std::mem::take(&mut extra_wait_next_ms);
                    let wait_ms = if dry_run { 0 } else { 3500 + bonus_wait };
                    let mut step_clicked = false;
                    match locate_step_with_wait(&uia, step, &dir, wait_ms, 160, &abort_flag) {
                        Ok((win, mut outcome)) => {
                            let mut tier_label = match outcome.tier {
                                LocateTier::Tier1Uia => {
                                    tier1 += 1;
                                    "Tier1 · UIA".to_string()
                                }
                                LocateTier::Tier2Template => {
                                    tier2 += 1;
                                    "Tier2 · 视觉".to_string()
                                }
                                LocateTier::Tier2Ocr => {
                                    tier2 += 1;
                                    "Tier2.5 · OCR".to_string()
                                }
                                LocateTier::NeedsTier3Vlm => "NeedsTier3".to_string(),
                            };

                            if outcome.tier == LocateTier::NeedsTier3Vlm {
                                if let Some(cfg) = &llm_cfg {
                                    let t_heal = Instant::now();
                                    if let Ok(win_frame) = capture_rect(win.rect) {
                                        if let Ok(cur_png) = win_frame.encode_png_bytes() {
                                            let ref_png = bundle
                                                .visual
                                                .context_path
                                                .as_deref()
                                                .and_then(|rel| fs::read(dir.join(rel)).ok());
                                            let transport = WinHttpTransport;
                                            if let Ok(healed) = heal_with_vlm(
                                                &transport,
                                                cfg,
                                                step,
                                                &cur_png,
                                                ref_png.as_deref(),
                                                win.rect,
                                            ) {
                                                if healed.found && healed.confidence >= 0.65 {
                                                    if let Some((hx, hy)) = healed.screen_point {
                                                        let new_uia = uia
                                                            .inspect_point(
                                                                hx,
                                                                hy,
                                                                Some(win.hwnd),
                                                                win.rect,
                                                            )
                                                            .ok();
                                                        let crop_rect = RectPx {
                                                            x: hx - 48,
                                                            y: hy - 28,
                                                            width: 96,
                                                            height: 56,
                                                        };
                                                        let patch_crop_rel = format!(
                                                            "patches/{}-crop.png",
                                                            step.id
                                                        );
                                                        let crop_img =
                                                            win_frame.crop_screen_rect(crop_rect);
                                                        let new_ocr_text = crop_img
                                                            .as_ref()
                                                            .and_then(extract_dominant_ocr_text);
                                                        let saved_crop = crop_img.and_then(|c| {
                                                            c.save_png(&dir.join(&patch_crop_rel))
                                                                .ok()
                                                                .map(|()| patch_crop_rel.clone())
                                                        });
                                                        let patch = LocatorPatch {
                                                            step_id: step.id.clone(),
                                                            healed_at_iso: utc_iso_now(),
                                                            reason: healed.reason.clone(),
                                                            new_app: Some(app_match_from_window(&win)),
                                                            new_uia: new_uia.map(|u| u.locator),
                                                            new_rel_rect: crop_rect
                                                                .normalize_in(&win.rect),
                                                            new_crop_path: saved_crop,
                                                            new_ocr_text,
                                                        };
                                                        let _ = PatchStore::save(&dir, &patch);
                                                        outcome.point = Some((hx, hy));
                                                        outcome.confidence = healed.confidence;
                                                        outcome.latency_ms +=
                                                            t_heal.elapsed().as_millis() as u64;
                                                        outcome.detail = format!(
                                                            "VLM 自愈并写入补丁：{}",
                                                            healed.reason
                                                        );
                                                        tier_label = "Tier3 · VLM自愈".into();
                                                        tier3 += 1;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Tier 4 Teach-Once: if all automated tiers missed during real run,
                            // pause gracefully so the user can click/double-click once to teach & continue.
                            let mut skip_synthetic_click = false;
                            if outcome.point.is_none() {
                                if !dry_run {
                                    match wait_for_teach_once(
                                        &app_bg,
                                        &uia,
                                        &hook_guard,
                                        &rx,
                                        start,
                                        step,
                                        is_double,
                                        step_no,
                                        total,
                                        &dir,
                                        &abort_flag,
                                    ) {
                                        TeachOutcome::Learned {
                                            detail,
                                            learned_app,
                                            point,
                                            user_already_double_clicked,
                                        } => {
                                            tier4 += 1;
                                            effective_app = learned_app.clone();
                                            last_app = Some(learned_app);
                                            tier_label = "Tier4 · 示教学习".into();
                                            outcome.confidence = 1.0;
                                            outcome.detail = detail;
                                            if is_double && !user_already_double_clicked {
                                                // User clicked once on a DoubleClick step: complete
                                                // the double-click so the target app actually launches.
                                                outcome.point = Some(point);
                                                skip_synthetic_click = false;
                                            } else {
                                                skip_synthetic_click = true;
                                                step_clicked = true;
                                            }
                                        }
                                        TeachOutcome::Skipped => {
                                            missed += 1;
                                            skip_synthetic_click = true;
                                            tier_label = "已跳过".into();
                                            outcome.detail = "用户在 Tier 4 示教时选择跳过此步".into();
                                        }
                                        TeachOutcome::Aborted(reason) => {
                                            aborted_reason = Some(reason);
                                            break;
                                        }
                                    }
                                } else {
                                    missed += 1;
                                }
                            }

                            let _ = app_bg.emit(
                                "pts-replay-event",
                                ReplayEventPayload {
                                    phase: "step_progress".into(),
                                    step_index: step_no,
                                    total_steps: total,
                                    step_id: step.id.clone(),
                                    intent: step.intent.clone(),
                                    tier: tier_label,
                                    confidence: outcome.confidence,
                                    latency_ms: outcome.latency_ms,
                                    detail: outcome.detail.clone(),
                                    confirm_reason: None,
                                },
                            );

                            if !skip_synthetic_click {
                                if let Some((mut px, mut py)) = outcome.point {
                                    if !dry_run {
                                        if !confirm_already_approved {
                                            if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                                                if !wait_for_confirmation(
                                                    &app_bg,
                                                    step_no,
                                                    total,
                                                    &step.id,
                                                    &step.intent,
                                                    reason,
                                                    &abort_flag,
                                                ) {
                                                    aborted_reason = Some("用户在红灯确认点中止了运行".into());
                                                    break;
                                                }
                                                if let Some(main) = app_bg.get_webview_window("main") {
                                                    let _ = main.hide();
                                                }
                                                if is_desktop_app(&effective_app) {
                                                    reveal_desktop_if_needed();
                                                } else if is_windows_search_app(&effective_app) {
                                                    if open_windows_search_window().is_none() {
                                                        match summon_windows_search(&abort_flag) {
                                                            Ok(_) => {
                                                                if let Some(q) = &last_search_query {
                                                                    let _ = execute_type_text(
                                                                        q,
                                                                        &abort_flag,
                                                                    );
                                                                    thread::sleep(
                                                                        Duration::from_millis(650),
                                                                    );
                                                                }
                                                                if let Ok((_, refreshed)) =
                                                                    locate_step_with_wait(
                                                                        &uia,
                                                                        step,
                                                                        &dir,
                                                                        3500,
                                                                        140,
                                                                        &abort_flag,
                                                                    )
                                                                {
                                                                    if let Some(pt) = refreshed.point
                                                                    {
                                                                        px = pt.0;
                                                                        py = pt.1;
                                                                    }
                                                                }
                                                            }
                                                            Err(e) => {
                                                                aborted_reason = Some(e.to_string());
                                                                break;
                                                            }
                                                        }
                                                    }
                                                } else if let Some(w) =
                                                    find_window_by_app(&effective_app)
                                                {
                                                    let _ = focus_window(w.hwnd);
                                                    thread::sleep(Duration::from_millis(100));
                                                }
                                            }
                                        }
                                        let res = if is_double {
                                            execute_double_click(px, py, *button, &abort_flag)
                                        } else {
                                            execute_click(px, py, *button, &abort_flag)
                                        };
                                        if let Err(e) = res {
                                            aborted_reason = Some(e.to_string());
                                            break;
                                        }
                                        step_clicked = true;
                                        if step_triggers_uac(step) {
                                            extra_wait_next_ms = 8500;
                                        }
                                    }
                                }
                            }
                        }
                        Err(pts_core::PtsError::AbortedByUser(reason)) => {
                            aborted_reason = Some(reason);
                            break;
                        }
                        Err(e) => {
                            let elapsed = t_step.elapsed().as_millis() as u64;
                            if !dry_run {
                                match wait_for_teach_once(
                                    &app_bg,
                                    &uia,
                                    &hook_guard,
                                    &rx,
                                    start,
                                    step,
                                    is_double,
                                    step_no,
                                    total,
                                    &dir,
                                    &abort_flag,
                                ) {
                                    TeachOutcome::Learned {
                                        detail,
                                        learned_app,
                                        point: (px, py),
                                        user_already_double_clicked,
                                    } => {
                                        tier4 += 1;
                                        effective_app = learned_app.clone();
                                        last_app = Some(learned_app);
                                        let _ = app_bg.emit(
                                            "pts-replay-event",
                                            ReplayEventPayload {
                                                phase: "step_progress".into(),
                                                step_index: step_no,
                                                total_steps: total,
                                                step_id: step.id.clone(),
                                                intent: step.intent.clone(),
                                                tier: "Tier4 · 示教学习".into(),
                                                confidence: 1.0,
                                                latency_ms: elapsed,
                                                detail,
                                                confirm_reason: None,
                                            },
                                        );
                                        if is_double && !user_already_double_clicked {
                                            if let Err(click_err) =
                                                execute_double_click(px, py, *button, &abort_flag)
                                            {
                                                aborted_reason = Some(click_err.to_string());
                                                break;
                                            }
                                        }
                                        step_clicked = true;
                                        if step_triggers_uac(step) {
                                            extra_wait_next_ms = 8500;
                                        }
                                    }
                                    TeachOutcome::Skipped => {
                                        missed += 1;
                                        let _ = app_bg.emit(
                                            "pts-replay-event",
                                            ReplayEventPayload {
                                                phase: "step_progress".into(),
                                                step_index: step_no,
                                                total_steps: total,
                                                step_id: step.id.clone(),
                                                intent: step.intent.clone(),
                                                tier: "已跳过".into(),
                                                confidence: 0.0,
                                                latency_ms: elapsed,
                                                detail: format!("窗口未命中，用户跳过 ({e})"),
                                                confirm_reason: None,
                                            },
                                        );
                                    }
                                    TeachOutcome::Aborted(reason) => {
                                        aborted_reason = Some(reason);
                                        break;
                                    }
                                }
                            } else {
                                missed += 1;
                                let _ = app_bg.emit(
                                    "pts-replay-event",
                                    ReplayEventPayload {
                                        phase: "step_progress".into(),
                                        step_index: step_no,
                                        total_steps: total,
                                        step_id: step.id.clone(),
                                        intent: step.intent.clone(),
                                        tier: "Miss".into(),
                                        confidence: 0.0,
                                        latency_ms: elapsed,
                                        detail: e.to_string(),
                                        confirm_reason: None,
                                    },
                                );
                            }
                        }
                    }

                    // After launching an app from Desktop or Windows Search (including UAC
                    // "Run as administrator"), wait until the new app window + terminal shell are ready
                    // before firing subsequent keyboard/mouse steps.
                    let next_step = skill.steps.get(idx + 1);
                    if step_clicked
                        && !dry_run
                        && should_wait_for_launched_app(&effective_app, is_double, next_step, &dir)
                    {
                        let requires_uac = step_triggers_uac(step);
                        let _ = app_bg.emit(
                            "pts-replay-event",
                            ReplayEventPayload {
                                phase: "waiting_launch".into(),
                                step_index: step_no,
                                total_steps: total,
                                step_id: step.id.clone(),
                                intent: if requires_uac {
                                    "等待管理员窗口启动（请在 UAC 弹窗点击「是」）".into()
                                } else {
                                    "等待目标应用窗口启动…".into()
                                },
                                tier: String::new(),
                                confidence: 1.0,
                                latency_ms: 0,
                                detail: String::new(),
                                confirm_reason: None,
                            },
                        );
                        let launch_timeout = if requires_uac { 25_000 } else { 8_500 };
                        match wait_for_launched_app_window(
                            &pre_hwnds,
                            launch_timeout,
                            requires_uac,
                            &abort_flag,
                        ) {
                            Some(opened) => {
                                last_app = Some(app_match_from_window(&opened));
                            }
                            None => {
                                if abort_flag.load(Ordering::SeqCst) {
                                    aborted_reason = Some("用户触发急停".into());
                                    break;
                                }
                                if next_step.is_some_and(|n| n.locator.is_none()) {
                                    aborted_reason = Some(if requires_uac {
                                        "等待管理员应用窗口启动超时（若弹出了 Windows UAC 确认框请点击「是」；已安全停止后续键盘输入）".into()
                                    } else {
                                        "等待新应用窗口启动超时，已安全停止后续键盘输入".into()
                                    });
                                    break;
                                }
                            }
                        }
                    }
                }
                _ => {}
            }

            thread::sleep(Duration::from_millis(450));
        }

        hook_guard.stop();
        let summary = if let Some(reason) = aborted_reason {
            finish_replay(&app_bg, "aborted", total, reason, main_was_visible);
            return;
        } else {
            format!(
                "完成：Tier1(UIA)={tier1} · Tier2(视觉/OCR)={tier2} · Tier3(VLM)={tier3} · Tier4(示教)={tier4} · 跳过/未命中={missed}"
            )
        };
        finish_replay(&app_bg, "finished", total, summary, main_was_visible);
    });

    Ok(())
}

fn finish_replay(app: &AppHandle, phase: &str, total: usize, detail: String, restore_main: bool) {
    {
        let st = app.state::<DesktopState>();
        let mut guard = st.replay_abort.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }
    if restore_main {
        hide_hud_and_restore_main(app);
    } else if let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.hide();
    }
    let _ = app.emit(
        "pts-replay-event",
        ReplayEventPayload {
            phase: phase.into(),
            step_index: total,
            total_steps: total,
            step_id: String::new(),
            intent: String::new(),
            tier: String::new(),
            confidence: 0.0,
            latency_ms: 0,
            detail,
            confirm_reason: None,
        },
    );
}
