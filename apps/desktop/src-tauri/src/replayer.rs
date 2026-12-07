use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use pts_compiler::{
    LlmNodeOutput, LocatorPatch, LlmConfig, PatchStore, WinHttpTransport, heal_with_vlm,
    run_llm_workflow_node,
};
use pts_core::{
    AppMatch, HumanGateMode, LlmResponseFormat, RectPx, SkillPackage, SkillStep, WorkflowVarDef,
};
use pts_win::{
    FrameRingBuffer, HookInputEvent, InputHookGuard, UiaWorker, WindowInfo,
    enable_per_monitor_v2_dpi, extract_dominant_ocr_text, is_desktop_window, window_at_point,
};
use pts_workflow::{
    VlmHealResult, WorkflowHost, WorkflowRunEvent, WorkflowRunOptions, WorkflowTeachOutcome,
    execute_workflow,
};
use serde::Serialize;
use serde_json::Value;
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

#[derive(Debug, Clone, Serialize)]
pub struct HumanGatePromptPayload {
    pub node_id: String,
    pub node_label: String,
    pub step_index: usize,
    pub total_steps: usize,
    pub mode: HumanGateMode,
    pub prompt: String,
    pub input_fields: Vec<WorkflowVarDef>,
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

struct TauriWorkflowHost<'a> {
    app: &'a AppHandle,
    uia: &'a UiaWorker,
    hook_guard: &'a InputHookGuard,
    hook_rx: &'a Receiver<pts_win::HookInputEvent>,
    origin: Instant,
    skill_dir: &'a Path,
    llm_cfg: Option<&'a LlmConfig>,
    dry_run: bool,
}

impl<'a> WorkflowHost for TauriWorkflowHost<'a> {
    fn emit_event(&self, event: WorkflowRunEvent) {
        let _ = self.app.emit("pts-workflow-event", &event);

        let legacy_phase = match event.phase.as_str() {
            "node_finish" => "step_progress",
            other => other,
        };
        if matches!(
            legacy_phase,
            "started" | "step_progress" | "confirm_required" | "waiting_launch" | "teach_required"
        ) {
            let _ = self.app.emit(
                "pts-replay-event",
                ReplayEventPayload {
                    phase: legacy_phase.into(),
                    step_index: event.step_index,
                    total_steps: event.total_steps,
                    step_id: event.node_id,
                    intent: event.node_label,
                    tier: event.tier,
                    confidence: event.confidence,
                    latency_ms: event.latency_ms,
                    detail: event.detail,
                    confirm_reason: event.confirm_reason,
                },
            );
        }
    }

    fn hide_main_window(&self) {
        if let Some(main) = self.app.get_webview_window("main") {
            let _ = main.hide();
        }
    }

    fn wait_confirmation(
        &self,
        node_id: &str,
        step_index: usize,
        total_steps: usize,
        intent: &str,
        reason: &str,
        abort_flag: &Arc<AtomicBool>,
    ) -> bool {
        wait_for_confirmation(
            self.app,
            step_index,
            total_steps,
            node_id,
            intent,
            reason,
            abort_flag,
        )
    }

    fn wait_teach_once(
        &self,
        _node_id: &str,
        step_index: usize,
        total_steps: usize,
        step: &SkillStep,
        is_double: bool,
        abort_flag: &Arc<AtomicBool>,
    ) -> Option<WorkflowTeachOutcome> {
        let out = wait_for_teach_once(
            self.app,
            self.uia,
            self.hook_guard,
            self.hook_rx,
            self.origin,
            step,
            is_double,
            step_index,
            total_steps,
            self.skill_dir,
            abort_flag,
        );
        Some(match out {
            TeachOutcome::Learned {
                detail,
                learned_app,
                point,
                user_already_double_clicked,
            } => WorkflowTeachOutcome::Learned {
                detail,
                learned_app,
                point,
                user_already_double_clicked,
            },
            TeachOutcome::Skipped => WorkflowTeachOutcome::Skipped,
            TeachOutcome::Aborted(r) => WorkflowTeachOutcome::Aborted(r),
        })
    }

    fn vlm_heal(
        &self,
        step: &SkillStep,
        win_rect: RectPx,
        cur_png: &[u8],
        ref_png: Option<&[u8]>,
    ) -> Option<VlmHealResult> {
        let cfg = self.llm_cfg?;
        let transport = WinHttpTransport;
        let healed = heal_with_vlm(&transport, cfg, step, cur_png, ref_png, win_rect).ok()?;
        if !healed.found {
            return None;
        }
        let screen_point = healed.screen_point?;
        Some(VlmHealResult {
            screen_point,
            confidence: healed.confidence,
            reason: healed.reason,
        })
    }

    fn run_llm_node(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        response_format: LlmResponseFormat,
        output_vars: &[String],
        screenshot_png: Option<&[u8]>,
    ) -> Result<LlmNodeOutput, String> {
        let cfg = self.llm_cfg.ok_or_else(|| {
            "当前未配置大模型 API Key 或接口地址，请先在「设置 → AI 模型」中完善配置".to_string()
        })?;
        let transport = WinHttpTransport;
        run_llm_workflow_node(
            &transport,
            cfg,
            system_prompt,
            user_prompt,
            response_format,
            output_vars,
            screenshot_png,
        )
        .map_err(|e| e.to_string())
    }

    fn wait_human_gate(
        &self,
        node_id: &str,
        step_index: usize,
        total_steps: usize,
        node_label: &str,
        mode: HumanGateMode,
        prompt: &str,
        input_fields: &[WorkflowVarDef],
        abort_flag: &Arc<AtomicBool>,
    ) -> Result<HashMap<String, Value>, String> {
        let (tx, rx) = mpsc::channel();
        {
            let st = self.app.state::<DesktopState>();
            let mut guard = st
                .pending_human_gate
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            *guard = Some(tx);
        }

        if let Some(main) = self.app.get_webview_window("main") {
            let _ = main.unminimize();
            let _ = main.show();
            let _ = main.set_focus();
        }
        let _ = self.app.emit(
            "pts-human-gate-required",
            HumanGatePromptPayload {
                node_id: node_id.into(),
                node_label: node_label.into(),
                step_index,
                total_steps,
                mode,
                prompt: prompt.into(),
                input_fields: input_fields.to_vec(),
            },
        );

        let deadline = Instant::now() + Duration::from_secs(300);
        let outcome = loop {
            if abort_flag.load(Ordering::SeqCst) {
                break Err("用户在人工介入节点中止了运行".to_string());
            }
            if Instant::now() >= deadline {
                break Err("人工介入节点等待超时（300 秒）".to_string());
            }
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(resp) => {
                    if resp.approved {
                        break Ok(resp.values);
                    }
                    break Err("用户在人工介入节点选择中止运行".to_string());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err("人工介入等待通道已关闭".to_string());
                }
            }
        };

        {
            let st = self.app.state::<DesktopState>();
            let mut guard = st
                .pending_human_gate
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            *guard = None;
        }
        if outcome.is_ok() && !self.dry_run {
            if let Some(main) = self.app.get_webview_window("main") {
                let _ = main.hide();
            }
            thread::sleep(Duration::from_millis(160));
        }
        outcome
    }

    fn load_subskill(&self, skill_id: &str) -> Result<(SkillPackage, PathBuf), String> {
        let trimmed = skill_id.trim();
        if trimmed.is_empty() {
            return Err("子技能节点未选择目标 Skill ID".into());
        }
        let st = self.app.state::<DesktopState>();
        let mut candidate_dirs = vec![
            st.active_skills_dir().join(trimmed),
            st.skills_dir.join(trimmed),
        ];
        if let Some(home) = &st.legacy_home_root {
            candidate_dirs.push(home.join("skills").join(trimmed));
        }
        if let Some(probe_dir) = &st.probe_runs_dir {
            candidate_dirs.push(probe_dir.join(trimmed));
        }

        let matched_dir = candidate_dirs
            .into_iter()
            .find(|d| d.join("skill.json").is_file())
            .or_else(|| {
                st.scan_skills(None)
                    .into_iter()
                    .find(|s| s.id == trimmed || s.dir_path == trimmed)
                    .map(|s| PathBuf::from(s.dir_path))
            })
            .ok_or_else(|| format!("找不到子技能「{trimmed}」，请确认其未被删除"))?;

        let raw = fs::read_to_string(matched_dir.join("skill.json"))
            .map_err(|e| format!("读取子技能 {trimmed} 失败: {e}"))?;
        let mut pkg: SkillPackage = serde_json::from_str(&raw)
            .map_err(|e| format!("解析子技能 {trimmed} skill.json 失败: {e}"))?;
        pkg.ensure_workflow();
        Ok((pkg, matched_dir))
    }
}

pub fn start_replay_session(
    app: AppHandle,
    skill_dir: String,
    dry_run: bool,
    heal: bool,
    user_vars: HashMap<String, String>,
    start_node_id: Option<String>,
    single_node_only: bool,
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
    let mut skill: SkillPackage = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    skill.ensure_workflow();

    let llm_cfg = {
        let st = app.state::<DesktopState>();
        let settings = st.load_settings();
        if heal {
            Some(settings.to_llm_config()?)
        } else {
            settings.to_llm_config().ok()
        }
    };

    let mut vars: HashMap<String, Value> = HashMap::new();
    for inp in &skill.inputs {
        if let Some(val) = inp.default_value.as_ref().or(inp.example.as_ref()) {
            vars.insert(inp.key.clone(), Value::String(val.clone()));
        }
    }
    for (k, v) in user_vars {
        vars.insert(k, Value::String(v));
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
        let total = skill
            .workflow
            .as_ref()
            .map(|w| w.nodes.len())
            .unwrap_or(skill.steps.len());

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

        let host = TauriWorkflowHost {
            app: &app_bg,
            uia: &uia,
            hook_guard: &hook_guard,
            hook_rx: &rx,
            origin: start,
            skill_dir: &dir,
            llm_cfg: llm_cfg.as_ref(),
            dry_run,
        };
        let opts = WorkflowRunOptions {
            skill_dir: dir.clone(),
            dry_run,
            heal,
            start_node_id,
            single_node_only,
            user_vars: vars,
        };
        let report = execute_workflow(&skill, &opts, &uia, Some(&rx), &abort_flag, &host);
        hook_guard.stop();

        let phase = match report.status.as_str() {
            "finished" => "finished",
            "aborted" => "aborted",
            _ => "error",
        };
        finish_replay(&app_bg, phase, total, report.summary, main_was_visible);
    });

    Ok(())
}

fn finish_replay(app: &AppHandle, phase: &str, total: usize, detail: String, restore_main: bool) {
    {
        let st = app.state::<DesktopState>();
        let mut guard = st.replay_abort.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
        let mut gate_guard = st
            .pending_human_gate
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *gate_guard = None;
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
