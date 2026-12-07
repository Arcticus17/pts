use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::thread;
use std::time::{Duration, Instant};

use pts_asr::{VadConfig, VoiceRecorder};
use pts_core::{
    AppMatch, GrayImage, LocatorBundle, NodeErrorPolicy, NodeKind, NodePosition, PrepassConfig,
    ProbeSession, RawClickEvent, RawEvent, RawKeyEvent, RawTextCommit, RectPx, VisualLocator,
    WORKFLOW_SCHEMA_VERSION, WorkflowEdge, WorkflowNode, attach_speech_to_skill,
    render_interleaved_timeline, render_skill_markdown, run_prepass,
};
use pts_win::{
    FrameRingBuffer, HookInputEvent, InputHookGuard, UiaWorker, capture_rect,
    enable_per_monitor_v2_dpi, extract_dominant_ocr_text, foreground_window, is_desktop_window,
    process_is_elevated, window_at_point,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

use crate::state::{DesktopState, timestamp_skill_id, utc_iso_now};

#[derive(Debug, Clone, Deserialize)]
pub struct BranchInsertTarget {
    pub parent_skill_dir: String,
    #[serde(default)]
    pub edge_id: Option<String>,
    pub source_node_id: String,
    #[serde(default = "default_branch_out_handle")]
    pub source_handle: String,
    #[serde(default)]
    pub target_node_id: Option<String>,
    #[serde(default)]
    pub target_handle: Option<String>,
    #[serde(default)]
    pub parent_loop_id: Option<String>,
}

fn default_branch_out_handle() -> String {
    "out".to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct RecordEventPayload {
    pub phase: String,
    pub step_count: usize,
    pub elapsed_ms: u64,
    pub last_label: String,
    pub skill_dir: Option<String>,
    pub message: Option<String>,
    pub voice_active: bool,
    pub voice_rms: f32,
    pub voice_speaking: bool,
    pub speech_segments: usize,
}

fn is_internal_browser_ntp_url(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    lower.starts_with("https://ntp.msn.com/")
        || lower.starts_with("edge://newtab")
        || lower.starts_with("chrome://newtab")
        || lower == "about:blank"
}

fn should_accept_committed_text(committed: &str, initial_edit_value: Option<&str>) -> bool {
    let trimmed = committed.trim();
    if trimmed.is_empty() || is_internal_browser_ntp_url(trimmed) {
        return false;
    }
    if let Some(init) = initial_edit_value {
        if init.trim() == trimmed {
            return false;
        }
    }
    true
}

fn clamped_crop_rect(
    x: i32,
    y: i32,
    element_rect: Option<RectPx>,
    window_rect: RectPx,
    is_desktop: bool,
) -> RectPx {
    if let Some(er) = element_rect {
        if !er.is_oversized_in(&window_rect, 0.40) && er.width >= 16 && er.height >= 16 {
            return RectPx {
                x: er.x - 6,
                y: er.y - 6,
                width: (er.width + 12).min(240),
                height: (er.height + 12).min(160),
            };
        }
    }
    if is_desktop {
        // Include space below cursor so both the desktop icon glyph and its caption text are captured.
        return RectPx {
            x: x - 48,
            y: y - 28,
            width: 96,
            height: 84,
        };
    }
    RectPx {
        x: x - 48,
        y: y - 28,
        width: 96,
        height: 56,
    }
}

fn flush_due_diffs(
    pending_diffs: &mut Vec<(String, RectPx, GrayImage, Instant)>,
    events: &mut [RawClickEvent],
    raw_stream: &mut [RawEvent],
    force: bool,
) {
    let now = Instant::now();
    let mut remaining = Vec::new();
    for (ev_id, win_rect, pre_gray, due) in pending_diffs.drain(..) {
        if !force && now < due {
            remaining.push((ev_id, win_rect, pre_gray, due));
            continue;
        }
        let ratio = capture_rect(win_rect)
            .ok()
            .map(|post| pre_gray.frame_diff_ratio(&post.to_gray(), 12));
        if let Some(r) = ratio {
            if let Some(ev) = events.iter_mut().find(|e| e.id == ev_id) {
                ev.post_change_ratio = Some(r);
            }
            for item in raw_stream.iter_mut() {
                if let RawEvent::Click(c) = item {
                    if c.id == ev_id {
                        c.post_change_ratio = Some(r);
                    }
                }
            }
        }
    }
    *pending_diffs = remaining;
}

pub fn show_hud_top_center(app: &AppHandle) {
    if let Some(hud) = app.get_webview_window("hud") {
        if let Ok(Some(monitor)) = hud.primary_monitor() {
            let work = monitor.work_area();
            let scale = monitor.scale_factor();
            let hud_w = (420.0 * scale).round() as i32;
            let hud_h = (76.0 * scale).round() as i32;
            // Anchor to bottom-right of work area so the always-on-top capsule never overlaps
            // top browser address bars / tabs (e.g. Chrome Omnibox) or center-left Windows Search.
            // Extra outer padding inside the 420x76 transparent window prevents drop-shadow clipping.
            let x = work.position.x + work.size.width as i32 - hud_w - (6.0 * scale).round() as i32;
            let y = work.position.y + work.size.height as i32 - hud_h;
            let _ = hud.set_position(PhysicalPosition::new(x, y));
        }
        let _ = hud.show();
    }
}

pub fn hide_hud_and_restore_main(app: &AppHandle) {
    if let Some(hud) = app.get_webview_window("hud") {
        let _ = hud.hide();
    }
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
}

/// RAII guard guaranteeing `recorder_stop` is ALWAYS cleared even if the background thread
/// exits early or panics, so the app can never get stuck in "当前已有录制正在进行".
struct RecorderResetGuard {
    app: AppHandle,
}

impl Drop for RecorderResetGuard {
    fn drop(&mut self) {
        let st = self.app.state::<DesktopState>();
        let mut guard = st.recorder_stop.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }
}

fn prepare_skill_out_dir(app: &AppHandle, skill_id: &str) -> Result<PathBuf, String> {
    let state = app.state::<DesktopState>();
    let active_root = state.active_skills_dir();
    let candidates = [active_root.clone(), state.skills_dir.clone()];
    for base in candidates {
        let dir = base.join(skill_id);
        if fs::create_dir_all(dir.join("assets")).is_ok() {
            return Ok(dir);
        }
    }
    if let Ok(local_app) = app.path().app_local_data_dir() {
        let fallback = local_app.join("skills").join(skill_id);
        if fs::create_dir_all(fallback.join("assets")).is_ok() {
            return Ok(fallback);
        }
    }
    Err(format!(
        "无法在 {} 创建录制目录，请点击左侧「存放目录」选择一个可写文件夹",
        active_root.display()
    ))
}

fn prepare_branch_scratch_dir(app: &AppHandle, branch_id: &str) -> Result<PathBuf, String> {
    let state = app.state::<DesktopState>();
    let dir = state.data_root.join(".branch-rec").join(branch_id);
    fs::create_dir_all(dir.join("assets"))
        .map_err(|e| format!("无法创建局部插录临时目录: {e}"))?;
    Ok(dir)
}

fn splice_recorded_branch_into_parent(
    bt: &BranchInsertTarget,
    branch_dir: &PathBuf,
    recorded: &pts_core::SkillPackage,
) -> Result<(usize, String), String> {
    let parent_dir = PathBuf::from(&bt.parent_skill_dir);
    let skill_path = parent_dir.join("skill.json");
    let raw = fs::read_to_string(&skill_path)
        .map_err(|e| format!("读取目标工作流 skill.json 失败: {e}"))?;
    let mut parent_pkg: pts_core::SkillPackage = serde_json::from_str(&raw)
        .map_err(|e| format!("解析目标工作流失败: {e}"))?;
    parent_pkg.schema_version = WORKFLOW_SCHEMA_VERSION;
    parent_pkg.ensure_workflow();

    let wf = parent_pkg
        .workflow
        .as_mut()
        .ok_or_else(|| "目标技能缺少 workflow 图结构".to_string())?;

    let src_node_pos = wf
        .nodes
        .iter()
        .find(|n| n.id == bt.source_node_id)
        .map(|n| (n.position.x, n.position.y, n.parent_loop_id.clone()));
    let dst_node_pos = bt
        .target_node_id
        .as_deref()
        .and_then(|tid| wf.nodes.iter().find(|n| n.id == tid))
        .map(|n| (n.position.x, n.position.y));

    let effective_loop_parent = bt
        .parent_loop_id
        .clone()
        .or_else(|| src_node_pos.as_ref().and_then(|(_, _, lp)| lp.clone()));

    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        % 1_000_000;
    let prefix = format!("br{millis}");
    fs::create_dir_all(parent_dir.join("assets"))
        .map_err(|e| format!("创建目标 assets 目录失败: {e}"))?;

    let existing_ids: std::collections::HashSet<String> =
        wf.nodes.iter().map(|n| n.id.clone()).collect();
    let mut inserted_ids = Vec::with_capacity(recorded.steps.len());

    let (base_x, base_y) = match (src_node_pos, dst_node_pos) {
        (Some((sx, sy, _)), Some((dx, dy))) => ((sx + dx) / 2.0, (sy + dy) / 2.0 + 36.0),
        (Some((sx, sy, _)), None) => (sx + 300.0, sy + 24.0),
        _ => (280.0, 220.0),
    };

    for (idx, step_orig) in recorded.steps.iter().enumerate() {
        let mut step = step_orig.clone();
        let mut nid = format!("{prefix}_{:02}", idx + 1);
        let mut seq = 1usize;
        while existing_ids.contains(&nid) || inserted_ids.contains(&nid) {
            seq += 1;
            nid = format!("{prefix}_{:02}_{seq}", idx + 1);
        }
        step.id = nid.clone();

        if let Some(loc) = step.locator.as_mut() {
            for rel_slot in [&mut loc.visual.crop_path, &mut loc.visual.context_path] {
                if let Some(rel) = rel_slot.take() {
                    let src_asset = branch_dir.join(&rel);
                    if src_asset.is_file() {
                        let fname = PathBuf::from(&rel)
                            .file_name()
                            .map(|f| f.to_string_lossy().into_owned())
                            .unwrap_or_else(|| format!("step-{idx}.png"));
                        let new_rel = format!("assets/{prefix}-{fname}");
                        let _ = fs::copy(&src_asset, parent_dir.join(&new_rel));
                        *rel_slot = Some(new_rel);
                    }
                }
            }
        }

        let pos = NodePosition {
            x: (base_x + (idx as f64) * 280.0).round(),
            y: base_y.round(),
        };
        let label = if step.intent.trim().is_empty() {
            format!("插录步骤 {}", idx + 1)
        } else {
            step.intent.clone()
        };
        wf.nodes.push(WorkflowNode {
            id: nid.clone(),
            label,
            position: pos,
            group_id: None,
            parent_loop_id: effective_loop_parent.clone(),
            compiled: false,
            error_policy: NodeErrorPolicy::default(),
            kind: NodeKind::UiAction { step },
        });
        inserted_ids.push(nid);
    }

    if inserted_ids.is_empty() {
        return Ok((0, parent_dir.to_string_lossy().into_owned()));
    }

    // Remove the replaced edge if one existed.
    if let Some(eid) = bt.edge_id.as_deref() {
        wf.edges.retain(|e| e.id != eid);
    } else {
        wf.edges.retain(|e| {
            !(e.source == bt.source_node_id && e.source_handle == bt.source_handle)
        });
    }

    // Connect source -> first inserted
    wf.edges.push(WorkflowEdge {
        id: format!("e-{prefix}-in"),
        source: bt.source_node_id.clone(),
        source_handle: bt.source_handle.clone(),
        target: inserted_ids[0].clone(),
        target_handle: "in".into(),
    });
    // Chain inserted[i] -> inserted[i + 1]
    for i in 0..inserted_ids.len().saturating_sub(1) {
        wf.edges.push(WorkflowEdge {
            id: format!("e-{prefix}-mid-{i}"),
            source: inserted_ids[i].clone(),
            source_handle: "out".into(),
            target: inserted_ids[i + 1].clone(),
            target_handle: "in".into(),
        });
    }
    // Connect last inserted -> optional target
    if let Some(tid) = &bt.target_node_id {
        wf.edges.push(WorkflowEdge {
            id: format!("e-{prefix}-out"),
            source: inserted_ids[inserted_ids.len() - 1].clone(),
            source_handle: "out".into(),
            target: tid.clone(),
            target_handle: bt
                .target_handle
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "in".into()),
        });
    }

    parent_pkg.sync_from_workflow();
    let json = serde_json::to_string_pretty(&parent_pkg).map_err(|e| e.to_string())?;
    fs::write(&skill_path, json).map_err(|e| format!("保存主工作流失败: {e}"))?;
    let _ = fs::write(parent_dir.join("SKILL.md"), render_skill_markdown(&parent_pkg));

    Ok((inserted_ids.len(), parent_dir.to_string_lossy().into_owned()))
}

pub fn start_recording_session(
    app: AppHandle,
    skill_name: Option<String>,
    enable_voice: Option<bool>,
    branch_target: Option<BranchInsertTarget>,
) -> Result<String, String> {
    let state = app.state::<DesktopState>();
    let saved_settings = state.load_settings();
    let want_voice = enable_voice.unwrap_or(saved_settings.voice_enabled);
    let asr_cfg = state.resolved_asr_config();

    let skill_id = timestamp_skill_id();
    let display_name = skill_name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("新录制技能 {}", &skill_id[skill_id.len().saturating_sub(4)..]));

    // Prepare output directory BEFORE acquiring `recorder_stop` so directory errors never leak state.
    let out_dir = if branch_target.is_some() {
        prepare_branch_scratch_dir(&app, &skill_id)?
    } else {
        prepare_skill_out_dir(&app, &skill_id)?
    };

    let stop_flag = Arc::new(AtomicBool::new(false));
    {
        let mut guard = state
            .recorder_stop
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if guard.is_some() {
            return Err("当前已有录制正在进行".into());
        }
        *guard = Some(Arc::clone(&stop_flag));
    }

    if let Some(main) = app.get_webview_window("main") {
        let _ = main.hide();
    }
    show_hud_top_center(&app);

    let out_dir_str = out_dir.to_string_lossy().into_owned();
    let app_bg = app.clone();
    thread::spawn(move || {
        let _reset_guard = RecorderResetGuard {
            app: app_bg.clone(),
        };
        let dpi_aware = enable_per_monitor_v2_dpi();
        let start = Instant::now();

        let (voice_recorder, voice_start_err) = if want_voice {
            match VoiceRecorder::start(
                start,
                out_dir.join("assets").join("audio"),
                &asr_cfg,
                VadConfig::default(),
            ) {
                Ok(vr) => (Some(vr), None),
                Err(e) => {
                    eprintln!("[pts-recorder] VoiceRecorder::start failed: {e}");
                    (None, Some(e.to_string()))
                }
            }
        } else {
            (None, None)
        };
        let voice_telemetry = voice_recorder.as_ref().map(|vr| vr.telemetry());
        let voice_active = voice_recorder.is_some();

        let _ = app_bg.emit(
            "pts-record-event",
            RecordEventPayload {
                phase: "started".into(),
                step_count: 0,
                elapsed_ms: 0,
                last_label: if voice_active {
                    "等待操作与讲解…".into()
                } else {
                    "等待操作…".into()
                },
                skill_dir: Some(out_dir.to_string_lossy().into_owned()),
                message: None,
                voice_active,
                voice_rms: 0.0,
                voice_speaking: false,
                speech_segments: 0,
            },
        );

        let uia = match UiaWorker::spawn() {
            Ok(w) => w,
            Err(e) => {
                finish_recording_error(&app_bg, format!("UIA 初始化失败: {e}"));
                return;
            }
        };
        let ring = FrameRingBuffer::start(start, 80, 10);
        let (mut hook_guard, rx, abort_flag) = match InputHookGuard::start(start, true) {
            Ok(pair) => pair,
            Err(e) => {
                finish_recording_error(&app_bg, format!("钩子启动失败: {e}"));
                return;
            }
        };

        let mut events: Vec<RawClickEvent> = Vec::new();
        let mut raw_stream: Vec<RawEvent> = Vec::new();
        let mut pending_diffs: Vec<(String, RectPx, GrayImage, Instant)> = Vec::new();
        let mut typed_since_commit = false;
        let mut initial_edit_value: Option<String> = None;
        let mut last_tick = Instant::now();
        let mut last_label = "请开始演示操作…".to_string();
        let self_pid = std::process::id();

        loop {
            flush_due_diffs(&mut pending_diffs, &mut events, &mut raw_stream, false);

            if stop_flag.load(Ordering::SeqCst) || abort_flag.load(Ordering::SeqCst) {
                break;
            }

            if last_tick.elapsed() >= Duration::from_millis(240) {
                last_tick = Instant::now();
                let (rms, speaking, segs) = voice_telemetry
                    .as_ref()
                    .map(|t| (t.rms(), t.is_speaking(), t.segments_detected()))
                    .unwrap_or((0.0, false, 0));
                let _ = app_bg.emit(
                    "pts-record-event",
                    RecordEventPayload {
                        phase: "tick".into(),
                        step_count: events.len(),
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        last_label: last_label.clone(),
                        skill_dir: None,
                        message: None,
                        voice_active,
                        voice_rms: rms,
                        voice_speaking: speaking,
                        speech_segments: segs,
                    },
                );
            }

            match rx.recv_timeout(Duration::from_millis(80)) {
                Ok(HookInputEvent::EmergencyAbort { .. }) => break,
                Ok(HookInputEvent::KeyPress {
                    vk,
                    text,
                    modifiers,
                    t_ms,
                }) => {
                    let win = foreground_window();
                    if win.as_ref().is_some_and(|w| w.pid == self_pid) {
                        continue;
                    }
                    let app_process = win
                        .as_ref()
                        .map(|w| w.process_name.clone())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "unknown".into());
                    let window_title = win
                        .as_ref()
                        .map(|w| w.title.clone())
                        .filter(|s| !s.is_empty());

                    let is_enter =
                        modifiers.is_empty() && (vk == 0x0D || text.as_deref() == Some("Enter"));
                    if is_enter && typed_since_commit {
                        if let Some((committed, is_pw)) = uia.focused_input_value() {
                            if is_pw
                                || should_accept_committed_text(
                                    &committed,
                                    initial_edit_value.as_deref(),
                                )
                            {
                                raw_stream.push(RawEvent::TextCommit(RawTextCommit {
                                    t_ms,
                                    text: committed,
                                    is_password_field: is_pw,
                                    app_process: app_process.clone(),
                                    window_title: window_title.clone(),
                                }));
                            }
                        }
                        typed_since_commit = false;
                        initial_edit_value = None;
                    } else {
                        if !typed_since_commit {
                            initial_edit_value = uia
                                .focused_input_value()
                                .and_then(|(v, is_pw)| if is_pw { None } else { Some(v) });
                        }
                        typed_since_commit = true;
                    }

                    let is_password_field = uia.is_focused_password();
                    let safe_text = if is_password_field {
                        Some("*".into())
                    } else {
                        text
                    };
                    raw_stream.push(RawEvent::Key(RawKeyEvent {
                        t_ms,
                        vk,
                        text: safe_text,
                        modifiers,
                        is_password_field,
                        app_process,
                        window_title,
                    }));
                }
                Ok(HookInputEvent::MouseClick { x, y, button, t_ms }) => {
                    let Some(win) = window_at_point(x, y) else {
                        continue;
                    };
                    // Ignore clicks on our own HUD pill (such as clicking "完成录制").
                    if win.pid == self_pid {
                        continue;
                    }
                    if typed_since_commit {
                        if let Some(fg) = foreground_window().filter(|w| w.pid != self_pid) {
                            if let Some((committed, is_pw)) = uia.focused_input_value() {
                                if is_pw
                                    || should_accept_committed_text(
                                        &committed,
                                        initial_edit_value.as_deref(),
                                    )
                                {
                                    raw_stream.push(RawEvent::TextCommit(RawTextCommit {
                                        t_ms,
                                        text: committed,
                                        is_password_field: is_pw,
                                        app_process: fg.process_name,
                                        window_title: if fg.title.is_empty() {
                                            None
                                        } else {
                                            Some(fg.title)
                                        },
                                    }));
                                }
                            }
                        }
                        typed_since_commit = false;
                    }
                    initial_edit_value = None;

                    let t_cap = Instant::now();
                    let pre_frame = ring.frame_before(t_ms, 50);
                    let (uia_loc, element_rect) =
                        match uia.inspect_point(x, y, Some(win.hwnd), win.rect) {
                            Ok(res) => (Some(res.locator), res.element_rect),
                            Err(_) => (None, None),
                        };
                    let latency_ms = t_cap.elapsed().as_millis() as u64;

                    let step_idx = events.len() + 1;
                    let ev_id = format!("ev_{step_idx:02}");
                    let step_tag = format!("step-{step_idx:02}");
                    let crop_rel = format!("assets/{step_tag}-crop.png");
                    let ctx_rel = format!("assets/{step_tag}-context.png");
                    let is_desktop = is_desktop_window(&win);
                    let crop_rect = clamped_crop_rect(x, y, element_rect, win.rect, is_desktop);
                    let target_rect = element_rect
                        .filter(|er| !er.is_oversized_in(&win.rect, 0.40))
                        .unwrap_or(crop_rect);

                    let blackbox_detected = uia_loc.as_ref().is_some_and(|u| u.is_blackbox_pane);
                    let needs_ocr = blackbox_detected
                        || uia_loc
                            .as_ref()
                            .and_then(|u| u.name.as_deref())
                            .is_none_or(|n| n.trim().is_empty());
                    let mut ocr_text: Option<String> = None;

                    if let Some(frame) = pre_frame {
                        if let Some(crop) = frame.crop_screen_rect(crop_rect) {
                            if needs_ocr {
                                ocr_text = extract_dominant_ocr_text(&crop);
                            }
                            let _ = crop.save_png(&out_dir.join(&crop_rel));
                        }
                        if let Some(mut ctx) = frame.crop_screen_rect(win.rect) {
                            let pre_gray = ctx.to_gray();
                            pending_diffs.push((
                                ev_id.clone(),
                                win.rect,
                                pre_gray,
                                Instant::now() + Duration::from_millis(220),
                            ));
                            let box_rect = if element_rect
                                .is_some_and(|er| !er.is_oversized_in(&win.rect, 0.40))
                            {
                                target_rect
                            } else {
                                crop_rect
                            };
                            ctx.draw_red_box(box_rect, 3);
                            let _ = ctx.save_png(&out_dir.join(&ctx_rel));
                        }
                    }

                    let rel_rect = target_rect.normalize_in(&win.rect);
                    let proc_name = if !win.process_name.is_empty() {
                        win.process_name.clone()
                    } else if !win.class_name.is_empty() {
                        win.class_name.clone()
                    } else {
                        "window".into()
                    };
                    let label = uia_loc
                        .as_ref()
                        .and_then(|u| u.name.clone())
                        .filter(|n| !n.trim().is_empty())
                        .or_else(|| ocr_text.clone())
                        .unwrap_or_else(|| proc_name.clone());
                    last_label = format!("点击 {label}");

                    let locator = LocatorBundle {
                        app: AppMatch {
                            process: proc_name,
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
                        },
                        uia: uia_loc,
                        visual: VisualLocator {
                            ocr_text,
                            crop_path: Some(crop_rel),
                            context_path: Some(ctx_rel),
                            rel_rect,
                        },
                    };

                    let click_ev = RawClickEvent {
                        id: ev_id,
                        t_ms,
                        x,
                        y,
                        button,
                        window_rect: win.rect,
                        element_rect,
                        locator,
                        capture_latency_ms: latency_ms,
                        blackbox_detected,
                        post_change_ratio: None,
                    };
                    events.push(click_ev.clone());
                    raw_stream.push(RawEvent::Click(click_ev));

                    let (rms, speaking, segs) = voice_telemetry
                        .as_ref()
                        .map(|t| (t.rms(), t.is_speaking(), t.segments_detected()))
                        .unwrap_or((0.0, false, 0));
                    let _ = app_bg.emit(
                        "pts-record-event",
                        RecordEventPayload {
                            phase: "step".into(),
                            step_count: events.len(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            last_label: last_label.clone(),
                            skill_dir: None,
                            message: None,
                            voice_active,
                            voice_rms: rms,
                            voice_speaking: speaking,
                            speech_segments: segs,
                        },
                    );
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }

        let hook_events_seen = hook_guard.hook_events_seen();
        hook_guard.stop();
        drop(ring);
        if !pending_diffs.is_empty() {
            thread::sleep(Duration::from_millis(220));
            flush_due_diffs(&mut pending_diffs, &mut events, &mut raw_stream, true);
        }

        let voice_outcome = voice_recorder.map(|vr| vr.stop());
        let speech = voice_outcome
            .as_ref()
            .map(|o| o.speech.clone())
            .unwrap_or_default();
        let voice_segs_detected = voice_outcome
            .as_ref()
            .map(|o| o.segments_detected)
            .unwrap_or(0);
        let voice_peak_rms = voice_outcome.as_ref().map(|o| o.peak_rms).unwrap_or(0.0);
        let voice_warnings = voice_outcome
            .as_ref()
            .map(|o| o.warnings.clone())
            .unwrap_or_default();
        let speech_count = speech.len();

        let created_at = utc_iso_now();
        let mut prepass = run_prepass(&raw_stream, &PrepassConfig::default());
        // Never turn a real multi-click demonstration into an empty 0-step skill just because
        // blackbox visual diffs were small.
        if !events.is_empty() && prepass.steps.is_empty() {
            let lenient = PrepassConfig {
                min_visual_change_for_blank_click: 0.0,
                ..PrepassConfig::default()
            };
            prepass = run_prepass(&raw_stream, &lenient);
        }

        if prepass.steps.is_empty() && speech.is_empty() {
            let elev = process_is_elevated().unwrap_or(false);
            eprintln!(
                "[pts-recorder] empty recording: events={} raw_stream={} hook_events_seen={} elevated={}",
                events.len(),
                raw_stream.len(),
                hook_events_seen,
                elev
            );
            let _ = fs::remove_dir_all(&out_dir);
            {
                let st = app_bg.state::<DesktopState>();
                let mut guard = st.recorder_stop.lock().unwrap_or_else(|p| p.into_inner());
                *guard = None;
            }
            hide_hud_and_restore_main(&app_bg);
            let diag = if !elev {
                format!(
                    "未捕获到键鼠操作（hook事件={hook_events_seen}）：当前非管理员或处于受限终端，Windows 拦截了全局输入捕获。请点击顶部「以管理员身份重启」后再录制。"
                )
            } else {
                format!(
                    "未捕获到任何点击或按键（hook事件={hook_events_seen}），已自动取消空技能保存"
                )
            };
            let _ = app_bg.emit(
                "pts-record-event",
                RecordEventPayload {
                    phase: "stopped".into(),
                    step_count: 0,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    last_label: "未捕获到操作".into(),
                    skill_dir: None,
                    message: Some(diag),
                    voice_active,
                    voice_rms: 0.0,
                    voice_speaking: false,
                    speech_segments: 0,
                },
            );
            return;
        }

        let mut skill = prepass.to_skill_package(&skill_id, &display_name, &created_at);
        attach_speech_to_skill(&mut skill, &prepass, &speech);
        skill.ensure_workflow();

        if let Some(bt) = &branch_target {
            if skill.steps.is_empty() {
                let _ = fs::remove_dir_all(&out_dir);
                {
                    let st = app_bg.state::<DesktopState>();
                    let mut guard = st.recorder_stop.lock().unwrap_or_else(|p| p.into_inner());
                    *guard = None;
                }
                hide_hud_and_restore_main(&app_bg);
                let _ = app_bg.emit(
                    "pts-record-event",
                    RecordEventPayload {
                        phase: "stopped".into(),
                        step_count: 0,
                        elapsed_ms: start.elapsed().as_millis() as u64,
                        last_label: "未插录新步骤".into(),
                        skill_dir: Some(bt.parent_skill_dir.clone()),
                        message: Some("局部插录未捕获有效界面动作，原画布未改动".into()),
                        voice_active,
                        voice_rms: 0.0,
                        voice_speaking: false,
                        speech_segments: 0,
                    },
                );
                return;
            }
            let splice_res = splice_recorded_branch_into_parent(bt, &out_dir, &skill);
            let _ = fs::remove_dir_all(&out_dir);
            {
                let st = app_bg.state::<DesktopState>();
                let mut guard = st.recorder_stop.lock().unwrap_or_else(|p| p.into_inner());
                *guard = None;
            }
            hide_hud_and_restore_main(&app_bg);
            match splice_res {
                Ok((count, parent_dir_str)) => {
                    let _ = app_bg.emit(
                        "pts-record-event",
                        RecordEventPayload {
                            phase: "stopped".into(),
                            step_count: count,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            last_label: format!("已局部插录 {count} 步"),
                            skill_dir: Some(parent_dir_str),
                            message: Some(format!(
                                "局部插录完成：新增 {count} 个步骤节点并已自动接入目标分支"
                            )),
                            voice_active,
                            voice_rms: 0.0,
                            voice_speaking: false,
                            speech_segments: 0,
                        },
                    );
                }
                Err(err_msg) => {
                    let _ = app_bg.emit(
                        "pts-record-event",
                        RecordEventPayload {
                            phase: "error".into(),
                            step_count: 0,
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            last_label: "插录写入失败".into(),
                            skill_dir: Some(bt.parent_skill_dir.clone()),
                            message: Some(err_msg),
                            voice_active,
                            voice_rms: 0.0,
                            voice_speaking: false,
                            speech_segments: 0,
                        },
                    );
                }
            }
            return;
        }

        let timeline = render_interleaved_timeline(&prepass.steps, &speech);
        let markdown = render_skill_markdown(&skill);
        let session = ProbeSession {
            created_at_iso: created_at,
            dpi_aware,
            events,
            raw_stream,
            speech,
        };

        let _ = fs::write(
            out_dir.join("session.json"),
            serde_json::to_string_pretty(&session).unwrap_or_default(),
        );
        let _ = fs::write(
            out_dir.join("skill.json"),
            serde_json::to_string_pretty(&skill).unwrap_or_default(),
        );
        let _ = fs::write(out_dir.join("SKILL.md"), markdown);
        let _ = fs::write(out_dir.join("timeline.txt"), timeline);

        {
            let st = app_bg.state::<DesktopState>();
            let mut guard = st.recorder_stop.lock().unwrap_or_else(|p| p.into_inner());
            *guard = None;
        }
        hide_hud_and_restore_main(&app_bg);
        let voice_summary = if let Some(err) = &voice_start_err {
            format!(" · 麦克风启动失败：{err}")
        } else if voice_active {
            if speech_count > 0 {
                format!(" · 语音 {voice_segs_detected} 段，离线转写 {speech_count} 条")
            } else if voice_peak_rms < 0.0015 {
                format!(
                    " · 麦克风未收到声音（peak={:.1}%，请在「模型与目录配置」切换正确的麦克风设备）",
                    voice_peak_rms * 100.0
                )
            } else if !voice_warnings.is_empty() {
                format!(
                    " · 语音 {voice_segs_detected} 段，转写异常：{}",
                    voice_warnings.join("；")
                )
            } else {
                format!(
                    " · 语音 {voice_segs_detected} 段（未识别出有效口述，peak={:.1}%）",
                    voice_peak_rms * 100.0
                )
            }
        } else {
            String::new()
        };
        let _ = app_bg.emit(
            "pts-record-event",
            RecordEventPayload {
                phase: "stopped".into(),
                step_count: skill.steps.len(),
                elapsed_ms: start.elapsed().as_millis() as u64,
                last_label: format!("已保存 {} 步", skill.steps.len()),
                skill_dir: Some(out_dir.to_string_lossy().into_owned()),
                message: Some(format!(
                    "预清洗完成：生成 {} 步（过滤空白 {} · 合并按键 {}{}）",
                    skill.steps.len(),
                    prepass.dropped_noop_clicks,
                    prepass.merged_keystrokes,
                    voice_summary
                )),
                voice_active,
                voice_rms: 0.0,
                voice_speaking: false,
                speech_segments: speech_count,
            },
        );
    });

    Ok(out_dir_str)
}

fn finish_recording_error(app: &AppHandle, msg: String) {
    let st = app.state::<DesktopState>();
    let mut guard = st.recorder_stop.lock().unwrap_or_else(|p| p.into_inner());
    *guard = None;
    hide_hud_and_restore_main(app);
    let _ = app.emit(
        "pts-record-event",
        RecordEventPayload {
            phase: "error".into(),
            step_count: 0,
            elapsed_ms: 0,
            last_label: "录制失败".into(),
            skill_dir: None,
            message: Some(msg),
            voice_active: false,
            voice_rms: 0.0,
            voice_speaking: false,
            speech_segments: 0,
        },
    );
}
