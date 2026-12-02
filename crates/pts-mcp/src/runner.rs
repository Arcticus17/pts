use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

use pts_compiler::{LocatorPatch, PatchStore, WinHttpTransport, heal_with_vlm};
use pts_core::{
    AppMatch, RectPx, StepAction, substitute_vars, utc_iso_now,
};
use pts_win::{
    HookInputEvent, InputHookGuard, LocateTier, UiaWorker, capture_rect, effective_step_app,
    enable_per_monitor_v2_dpi, execute_click, execute_double_click, execute_hotkey,
    execute_type_text, extract_dominant_ocr_text, find_window_by_app, focus_window,
    foreground_window, is_desktop_app, is_desktop_window, is_windows_search_app,
    is_windows_search_process, locate_step_with_wait, open_windows_search_window,
    reveal_desktop_if_needed, should_wait_for_launched_app, snapshot_visible_hwnds,
    step_triggers_uac, summon_windows_search, wait_for_launched_app_window,
};
use serde::Serialize;

use crate::registry::{McpRegistryConfig, RegisteredSkill, resolve_llm_config};

/// Parameters supplied by an MCP client when executing a PTS desktop skill.
#[derive(Debug, Clone, Default)]
pub struct RunSkillRequest {
    pub vars: HashMap<String, String>,
    pub dry_run: bool,
    pub heal: bool,
    pub approve_confirmations: bool,
}

/// Per-step execution trace returned to the MCP client.
#[derive(Debug, Clone, Serialize)]
pub struct StepExecutionLog {
    pub step_id: String,
    pub intent: String,
    pub tier: String,
    pub confidence: f32,
    pub latency_ms: u64,
    pub detail: String,
}

/// Full execution report returned from a skill invocation.
#[derive(Debug, Clone, Serialize)]
pub struct SkillRunReport {
    pub status: String,
    pub skill_id: String,
    pub skill_name: String,
    pub dry_run: bool,
    pub total_steps: usize,
    pub executed_steps: usize,
    pub elapsed_ms: u64,
    pub summary: String,
    pub steps: Vec<StepExecutionLog>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pending_confirmations: Vec<PendingConfirmationInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingConfirmationInfo {
    pub step_id: String,
    pub intent: String,
    pub reason: String,
}

/// Abstraction over desktop skill execution so MCP protocol handling can be thoroughly
/// unit-tested without moving the live Windows cursor.
pub trait SkillExecutor: Send + Sync {
    fn execute(
        &self,
        reg: &RegisteredSkill,
        req: &RunSkillRequest,
        cfg: &McpRegistryConfig,
    ) -> Result<SkillRunReport, String>;
}

/// Production Windows foreground executor backed by `pts-win` + `pts-compiler`.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsSkillExecutor;

impl SkillExecutor for WindowsSkillExecutor {
    fn execute(
        &self,
        reg: &RegisteredSkill,
        req: &RunSkillRequest,
        cfg: &McpRegistryConfig,
    ) -> Result<SkillRunReport, String> {
        let t_total = Instant::now();
        let skill = &reg.package;
        let dir = &reg.dir_path;

        // Enforce red-light confirmation guardrail BEFORE moving mouse or typing anything.
        if !req.dry_run && !req.approve_confirmations && !reg.checkpoints.is_empty() {
            let pending: Vec<PendingConfirmationInfo> = reg
                .checkpoints
                .iter()
                .map(|c| PendingConfirmationInfo {
                    step_id: c.step_id.clone(),
                    intent: c.intent.clone(),
                    reason: c.reason.clone(),
                })
                .collect();
            return Ok(SkillRunReport {
                status: "confirmation_required".into(),
                skill_id: skill.id.clone(),
                skill_name: skill.name.clone(),
                dry_run: false,
                total_steps: skill.steps.len(),
                executed_steps: 0,
                elapsed_ms: t_total.elapsed().as_millis() as u64,
                summary: format!(
                    "技能「{}」包含 {} 个红灯确认点，已阻止自动点击。请向人类用户确认后，再携带 approve_confirmations=true 重新调用（或先使用 dry_run=true 预演定位）。",
                    skill.name,
                    pending.len()
                ),
                steps: Vec::new(),
                pending_confirmations: pending,
            });
        }

        let llm_cfg = if req.heal {
            Some(resolve_llm_config(cfg)?)
        } else {
            None
        };

        let mut vars: HashMap<String, String> = HashMap::new();
        for inp in &skill.inputs {
            if let Some(val) = inp.default_value.as_ref().or(inp.example.as_ref()) {
                vars.insert(inp.key.clone(), val.clone());
            }
        }
        for (k, v) in &req.vars {
            vars.insert(k.clone(), v.clone());
        }

        let _ = enable_per_monitor_v2_dpi();
        let uia = UiaWorker::spawn().map_err(|e| format!("UIA 初始化失败: {e}"))?;
        let start = Instant::now();
        let (mut hook_guard, rx, abort_flag) = InputHookGuard::start(start, false)
            .map_err(|e| format!("急停钩子启动失败: {e}"))?;

        let mut tier1 = 0usize;
        let mut tier2 = 0usize;
        let mut tier3 = 0usize;
        let mut missed = 0usize;
        let mut logs: Vec<StepExecutionLog> = Vec::new();
        let mut aborted_reason: Option<String> = None;
        let mut last_app: Option<AppMatch> = None;

        for (idx, step) in skill.steps.iter().enumerate() {
            while let Ok(evt) = rx.try_recv() {
                if let HookInputEvent::EmergencyAbort { reason } = evt {
                    aborted_reason = Some(reason);
                }
            }
            if abort_flag.load(Ordering::SeqCst) {
                aborted_reason.get_or_insert_with(|| "用户触发急停（双击 Esc 或左上角急停）".into());
                break;
            }

            let t_step = Instant::now();
            match &step.action {
                StepAction::TypeText { text } => {
                    let resolved = substitute_vars(text, &vars);
                    let targets_win_search = step
                        .locator
                        .as_ref()
                        .is_some_and(|b| is_windows_search_app(&b.app))
                        || skill
                            .steps
                            .get(idx + 1)
                            .and_then(|next| effective_step_app(next, dir))
                            .is_some_and(|a| is_windows_search_app(&a));
                    if !req.dry_run {
                        if targets_win_search {
                            if let Err(e) = summon_windows_search(&abort_flag) {
                                aborted_reason = Some(e.to_string());
                                break;
                            }
                        } else {
                            if let Some(app_match) = step
                                .locator
                                .as_ref()
                                .map(|b| &b.app)
                                .filter(|a| !is_desktop_app(a) && !is_windows_search_app(a))
                                .or_else(|| {
                                    last_app
                                        .as_ref()
                                        .filter(|a| !is_desktop_app(a) && !is_windows_search_app(a))
                                })
                            {
                                if let Some(w) = find_window_by_app(app_match) {
                                    let _ = focus_window(w.hwnd);
                                    thread::sleep(Duration::from_millis(80));
                                }
                            }
                            if foreground_window().is_none_or(|fg| {
                                is_desktop_window(&fg)
                                    || is_windows_search_process(&fg.process_name)
                            }) {
                                aborted_reason = Some(
                                    "目标应用窗口尚未弹出（当前焦点仍在桌面、系统搜索栏或 UAC 界面），为防止误操作已安全停止"
                                        .into(),
                                );
                                break;
                            }
                        }
                        if let Err(e) = execute_type_text(&resolved, &abort_flag) {
                            aborted_reason = Some(e.to_string());
                            break;
                        }
                        if targets_win_search {
                            thread::sleep(Duration::from_millis(650));
                        }
                    }
                    logs.push(StepExecutionLog {
                        step_id: step.id.clone(),
                        intent: step.intent.clone(),
                        tier: "TypeText".into(),
                        confidence: 1.0,
                        latency_ms: t_step.elapsed().as_millis() as u64,
                        detail: format!("输入「{resolved}」"),
                    });
                }
                StepAction::Hotkey { keys } => {
                    if !req.dry_run {
                        let is_shell_chord = keys.iter().any(|k| {
                            k.eq_ignore_ascii_case("Win")
                                || k.eq_ignore_ascii_case("Alt")
                                || k.eq_ignore_ascii_case("Ctrl")
                        });
                        if !is_shell_chord
                            && foreground_window().is_some_and(|fg| is_desktop_window(&fg))
                        {
                            aborted_reason = Some(
                                "目标应用窗口尚未弹出（当前焦点仍在桌面），为防止误打开桌面其他图标已安全停止"
                                    .into(),
                            );
                            break;
                        }
                        if let Err(e) = execute_hotkey(keys, &abort_flag) {
                            aborted_reason = Some(e.to_string());
                            break;
                        }
                    }
                    logs.push(StepExecutionLog {
                        step_id: step.id.clone(),
                        intent: step.intent.clone(),
                        tier: "Hotkey".into(),
                        confidence: 1.0,
                        latency_ms: t_step.elapsed().as_millis() as u64,
                        detail: format!("快捷键 {}", keys.join("+")),
                    });
                }
                StepAction::Wait { ms } => {
                    if !req.dry_run {
                        thread::sleep(Duration::from_millis(*ms));
                    }
                    logs.push(StepExecutionLog {
                        step_id: step.id.clone(),
                        intent: step.intent.clone(),
                        tier: "Wait".into(),
                        confidence: 1.0,
                        latency_ms: t_step.elapsed().as_millis() as u64,
                        detail: format!("等待 {ms} ms"),
                    });
                }
                StepAction::Click { button } | StepAction::DoubleClick { button } => {
                    let is_double = matches!(step.action, StepAction::DoubleClick { .. });
                    let Some(bundle) = &step.locator else {
                        continue;
                    };
                    let effective_app =
                        effective_step_app(step, dir).unwrap_or_else(|| bundle.app.clone());
                    last_app = Some(effective_app.clone());
                    if !req.dry_run && is_desktop_app(&effective_app) {
                        reveal_desktop_if_needed();
                    } else if !req.dry_run && is_windows_search_app(&effective_app) {
                        if open_windows_search_window().is_none() {
                            let _ = summon_windows_search(&abort_flag);
                        }
                    } else if let Some(win) = find_window_by_app(&effective_app) {
                        let _ = focus_window(win.hwnd);
                        thread::sleep(Duration::from_millis(120));
                    }

                    let pre_hwnds = if !req.dry_run {
                        snapshot_visible_hwnds()
                    } else {
                        HashSet::new()
                    };
                    let wait_ms = if req.dry_run { 0 } else { 3500 };
                    let mut step_clicked = false;
                    match locate_step_with_wait(&uia, step, dir, wait_ms, 160, &abort_flag) {
                        Ok((win, mut outcome)) => {
                            let mut tier_label = match outcome.tier {
                                LocateTier::Tier1Uia => {
                                    tier1 += 1;
                                    "Tier1·UIA".to_string()
                                }
                                LocateTier::Tier2Template => {
                                    tier2 += 1;
                                    "Tier2·视觉".to_string()
                                }
                                LocateTier::Tier2Ocr => {
                                    tier2 += 1;
                                    "Tier2.5·OCR".to_string()
                                }
                                LocateTier::NeedsTier3Vlm => "NeedsTier3".to_string(),
                            };

                            if outcome.tier == LocateTier::NeedsTier3Vlm {
                                if let Some(lcfg) = &llm_cfg {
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
                                                lcfg,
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
                                                            new_app: Some(AppMatch {
                                                                process: if win.process_name.is_empty() {
                                                                    "explorer.exe".into()
                                                                } else {
                                                                    win.process_name.clone()
                                                                },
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
                                                            }),
                                                            new_uia: new_uia.map(|u| u.locator),
                                                            new_rel_rect: crop_rect
                                                                .normalize_in(&win.rect),
                                                            new_crop_path: saved_crop,
                                                            new_ocr_text,
                                                        };
                                                        let _ = PatchStore::save(dir, &patch);
                                                        outcome.point = Some((hx, hy));
                                                        outcome.confidence = healed.confidence;
                                                        outcome.latency_ms +=
                                                            t_heal.elapsed().as_millis() as u64;
                                                        outcome.detail = format!(
                                                            "VLM 自愈并写入补丁：{}",
                                                            healed.reason
                                                        );
                                                        tier_label = "Tier3·VLM".into();
                                                        tier3 += 1;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            if outcome.point.is_none() {
                                missed += 1;
                                logs.push(StepExecutionLog {
                                    step_id: step.id.clone(),
                                    intent: step.intent.clone(),
                                    tier: "Miss".into(),
                                    confidence: outcome.confidence,
                                    latency_ms: outcome.latency_ms,
                                    detail: outcome.detail.clone(),
                                });
                                // Guardrail: NEVER skip a missed click to blindly run subsequent
                                // TypeText into the wrong window during a real run.
                                if !req.dry_run {
                                    aborted_reason = Some(format!(
                                        "步骤 {}（{}）定位未命中，为防止误操作已安全停止：{}",
                                        step.id, step.intent, outcome.detail
                                    ));
                                    break;
                                }
                            } else {
                                let (px, py) = outcome.point.unwrap();
                                if !req.dry_run {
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
                                }
                                logs.push(StepExecutionLog {
                                    step_id: step.id.clone(),
                                    intent: step.intent.clone(),
                                    tier: tier_label,
                                    confidence: outcome.confidence,
                                    latency_ms: outcome.latency_ms,
                                    detail: outcome.detail,
                                });
                            }
                        }
                        Err(pts_core::PtsError::AbortedByUser(reason)) => {
                            aborted_reason = Some(reason);
                            break;
                        }
                        Err(e) => {
                            missed += 1;
                            let elapsed = t_step.elapsed().as_millis() as u64;
                            logs.push(StepExecutionLog {
                                step_id: step.id.clone(),
                                intent: step.intent.clone(),
                                tier: "Miss".into(),
                                confidence: 0.0,
                                latency_ms: elapsed,
                                detail: e.to_string(),
                            });
                            if !req.dry_run {
                                aborted_reason = Some(format!(
                                    "步骤 {}（{}）目标窗口或元素未找到，已安全停止：{e}",
                                    step.id, step.intent
                                ));
                                break;
                            }
                        }
                    }

                    let next_step = skill.steps.get(idx + 1);
                    if step_clicked
                        && !req.dry_run
                        && should_wait_for_launched_app(&effective_app, is_double, next_step, dir)
                    {
                        let requires_uac = step_triggers_uac(step);
                        let launch_timeout = if requires_uac { 25_000 } else { 8_500 };
                        match wait_for_launched_app_window(
                            &pre_hwnds,
                            launch_timeout,
                            requires_uac,
                            &abort_flag,
                        ) {
                            Some(opened) => {
                                last_app = Some(AppMatch {
                                    process: opened.process_name,
                                    title_pattern: if opened.title.is_empty() {
                                        None
                                    } else {
                                        Some(opened.title)
                                    },
                                    class_name: if opened.class_name.is_empty() {
                                        None
                                    } else {
                                        Some(opened.class_name)
                                    },
                                });
                            }
                            None if next_step.is_some_and(|n| n.locator.is_none()) => {
                                aborted_reason = Some(if requires_uac {
                                    "等待管理员应用窗口启动超时（若弹出了 UAC 确认框请点击「是」；已安全停止后续键盘输入）"
                                        .into()
                                } else {
                                    "等待新应用窗口启动超时，已安全停止后续键盘输入".into()
                                });
                                break;
                            }
                            None => {}
                        }
                    }
                }
                _ => {}
            }

            if !req.dry_run {
                thread::sleep(Duration::from_millis(380));
            }
        }

        hook_guard.stop();
        let elapsed_ms = t_total.elapsed().as_millis() as u64;
        let executed_steps = logs.len();

        if let Some(reason) = aborted_reason {
            Ok(SkillRunReport {
                status: "aborted".into(),
                skill_id: skill.id.clone(),
                skill_name: skill.name.clone(),
                dry_run: req.dry_run,
                total_steps: skill.steps.len(),
                executed_steps,
                elapsed_ms,
                summary: reason,
                steps: logs,
                pending_confirmations: Vec::new(),
            })
        } else {
            Ok(SkillRunReport {
                status: "ok".into(),
                skill_id: skill.id.clone(),
                skill_name: skill.name.clone(),
                dry_run: req.dry_run,
                total_steps: skill.steps.len(),
                executed_steps,
                elapsed_ms,
                summary: format!(
                    "{}完成（{} ms）：Tier1(UIA)={tier1} · Tier2(视觉/OCR)={tier2} · Tier3(VLM)={tier3} · 未命中={missed}",
                    if req.dry_run { "预演" } else { "执行" },
                    elapsed_ms
                ),
                steps: logs,
                pending_confirmations: Vec::new(),
            })
        }
    }
}
