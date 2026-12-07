use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pts_asr::{
    AsrConfig, InstallMirror, VadConfig, VoiceRecorder, inspect_asr_status,
    install_sensevoice_bundle, list_mic_devices, retranscribe_audio_dir,
};
use pts_compiler::{LlmConfig, LocatorPatch, PatchStore, WinHttpTransport, compile_with_llm, heal_with_vlm};
use pts_core::{
    AppMatch, GrayImage, LocatorBundle, PrepassConfig, ProbeSession, RawClickEvent, RawEvent,
    RawKeyEvent, RawTextCommit, RectPx, RedactOptions, SafetyLevel, SkillPackage, StepAction,
    VisualLocator, find_template, render_interleaved_timeline, render_skill_markdown, run_prepass,
};
use pts_win::{
    FrameRingBuffer, HookInputEvent, InputHookGuard, LocateTier, UiaWorker, capture_rect,
    diagnose_uia_at, enable_per_monitor_v2_dpi, execute_click, execute_double_click,
    execute_hotkey, execute_type_text, export_skill_bundle, extract_dominant_ocr_text,
    focus_window, foreground_window, import_skill_bundle, locate_step_with_wait, window_at_point,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

fn print_usage() {
    println!(
        "pts-probe — PTS Phase 1 Windows Probe & Compiler CLI\n\n\
         USAGE:\n  \
           pts-probe self-test\n  \
           pts-probe diagnose\n  \
           pts-probe mic-test [--duration <secs>]\n  \
           pts-probe inspect [--once]\n  \
           pts-probe record --out <dir> [--duration <secs>] [--voice]\n  \
           pts-probe compile --dir <dir>\n  \
           pts-probe replay --dir <dir> [--dry-run] [--heal] [--delay-ms <ms>] [--var key=val]\n  \
           pts-probe export --dir <dir> --out <file.skill> [--no-redact] [--no-blur]\n  \
           pts-probe import --file <file.skill> --out <skills_dir>\n  \
           pts-probe asr-install [--mirror cn|official]\n  \
           pts-probe retranscribe --dir <dir>"
    );
}

fn run_mic_test(duration_secs: u64) -> Result<(), String> {
    println!("=== PTS 麦克风 & 本地离线 ASR 诊断 ===");
    let devices = list_mic_devices();
    if devices.is_empty() {
        println!("麦克风设备：未检测到（waveInGetNumDevs=0）");
    } else {
        println!("检测到 {} 个麦克风输入设备：", devices.len());
        for d in &devices {
            println!("  [{}] {} ({} ch)", d.index, d.name, d.channels);
        }
    }

    let asr_cfg = AsrConfig::from_env();
    let status = inspect_asr_status(&asr_cfg);
    println!("\nASR 引擎状态：{}", status.active_backend);
    println!("  本地 SenseVoice 模型目录：{}", status.local_model_dir);
    println!(
        "  本地模型已就绪={} | sherpa-onnx 运行器已就绪={} | 外部 ASR 接口已配置={}",
        status.local_model_installed, status.sherpa_runner_installed, status.api_configured
    );
    println!("  提示：{}", status.hint);

    if devices.is_empty() {
        return Ok(());
    }

    let out_dir = PathBuf::from("probe-runs/mic-test");
    println!("\n开始 {duration_secs} 秒麦克风 + VAD 实时测试，请自然说一句话...");
    let start = Instant::now();
    let recorder = VoiceRecorder::start(start, out_dir.clone(), &asr_cfg, VadConfig::default())
        .map_err(|e| e.to_string())?;
    let telemetry = recorder.telemetry();

    let limit = Duration::from_secs(duration_secs);
    while start.elapsed() < limit {
        let rms = telemetry.rms();
        let bars = ((rms * 80.0).round() as usize).min(24);
        let meter = "#".repeat(bars);
        let state = if telemetry.is_speaking() {
            "SPEAKING"
        } else {
            "idle    "
        };
        print!(
            "\r  [{state}] [{meter:<24}] rms={rms:.3} | 切片={:<2}",
            telemetry.segments_detected()
        );
        let _ = io::stdout().flush();
        std::thread::sleep(Duration::from_millis(80));
    }
    println!("\n正在完成 VAD 收尾与语音转写...");
    let outcome = recorder.stop();
    println!(
        "结果：引擎={} | 检出语音段={} | 转写文本段={}",
        outcome.backend,
        outcome.segments_detected,
        outcome.speech.len()
    );
    for seg in &outcome.speech {
        println!(
            "  [{:.1}s - {:.1}s] \"{}\"",
            seg.start_ms as f64 / 1000.0,
            seg.end_ms as f64 / 1000.0,
            seg.text
        );
    }
    for w in &outcome.warnings {
        println!("  [警告] {w}");
    }
    println!("音频切片已保存至：{}", out_dir.display());
    Ok(())
}

fn run_self_test() -> Result<(), String> {
    let dpi_ok = enable_per_monitor_v2_dpi();
    println!("[1/4] PerMonitorV2 DPI awareness: {}", if dpi_ok { "enabled" } else { "already/fallback" });

    let t_uia_init = Instant::now();
    let uia = UiaWorker::spawn().map_err(|e| format!("UIA init failed: {e}"))?;
    println!(
        "[2/4] COM MTA UiaWorker initialized in {} ms",
        t_uia_init.elapsed().as_millis()
    );

    let t_cap = Instant::now();
    let region = RectPx {
        x: 40,
        y: 40,
        width: 240,
        height: 180,
    };
    let frame = capture_rect(region).map_err(|e| format!("GDI capture_rect failed: {e}"))?;
    println!(
        "[3/4] GDI capture_rect(240x180) succeeded in {} ms ({} bytes)",
        t_cap.elapsed().as_millis(),
        frame.rgba.len()
    );

    let win = window_at_point(100, 100);
    let win_rect = win.as_ref().map(|w| w.rect).unwrap_or(RectPx {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    });
    let t_inspect = Instant::now();
    let inspect = uia.inspect_point(100, 100, win.as_ref().map(|w| w.hwnd), win_rect);
    match inspect {
        Ok(res) => println!(
            "      inspect_point(100, 100) -> {} ({:?}) in {} ms [window={}]",
            res.locator.control_type,
            res.locator.name,
            t_inspect.elapsed().as_millis(),
            win.as_ref().map(|w| w.process_name.as_str()).unwrap_or("<none>")
        ),
        Err(e) => println!("      inspect_point(100, 100) warning: {e}"),
    }

    let t_match = Instant::now();
    let hay = frame.to_gray();
    let needle = hay
        .crop(64, 48, 48, 36)
        .ok_or_else(|| "failed to crop template from captured frame".to_string())?;
    let matched = find_template(&hay, &needle, Some((88, 66)), Some(40))
        .ok_or_else(|| "find_template returned None".to_string())?;
    if matched.score <= 0.95 || matched.x != 64 || matched.y != 48 {
        return Err(format!(
            "template self-test failed: got ({}, {}) score={:.4}",
            matched.x, matched.y, matched.score
        ));
    }
    println!(
        "[4/4] Tier 2 template match round-trip PASS: ({}, {}) score={:.4} in {} ms",
        matched.x,
        matched.y,
        matched.score,
        t_match.elapsed().as_millis()
    );
    println!("SELF-TEST PASS");
    Ok(())
}

fn run_inspect(once: bool) -> Result<(), String> {
    let _ = enable_per_monitor_v2_dpi();
    let uia = UiaWorker::spawn().map_err(|e| e.to_string())?;
    loop {
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let t0 = Instant::now();
        if let Some(win) = window_at_point(pt.x, pt.y) {
            match uia.inspect_point(pt.x, pt.y, Some(win.hwnd), win.rect) {
                Ok(res) => {
                    let ms = t0.elapsed().as_millis();
                    println!(
                        "({},{}) | proc={} | title={:?} | type={} | name={:?} | id={:?} | blackbox={} | {}ms",
                        pt.x,
                        pt.y,
                        win.process_name,
                        win.title,
                        res.locator.control_type,
                        res.locator.name,
                        res.locator.automation_id,
                        res.locator.is_blackbox_pane,
                        ms
                    );
                }
                Err(e) => println!("({}, {}) | proc={} | UIA err: {e}", pt.x, pt.y, win.process_name),
            }
        } else {
            println!("({}, {}) | no window", pt.x, pt.y);
        }
        if once {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}

fn clamped_crop_rect(x: i32, y: i32, element_rect: Option<RectPx>, window_rect: RectPx) -> RectPx {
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
    RectPx {
        x: x - 48,
        y: y - 28,
        width: 96,
        height: 56,
    }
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

fn run_record(out_dir: &Path, duration_secs: Option<u64>, enable_voice: bool) -> Result<(), String> {
    let dpi_aware = enable_per_monitor_v2_dpi();
    fs::create_dir_all(out_dir.join("assets")).map_err(|e| e.to_string())?;

    let uia = UiaWorker::spawn().map_err(|e| e.to_string())?;
    let start = Instant::now();
    let ring = FrameRingBuffer::start(start, 80, 10);
    let (mut hook_guard, rx, abort_flag) =
        InputHookGuard::start(start, true).map_err(|e| e.to_string())?;

    let voice_recorder = if enable_voice {
        let asr_cfg = AsrConfig::from_env();
        let status = inspect_asr_status(&asr_cfg);
        match VoiceRecorder::start(
            start,
            out_dir.join("assets").join("audio"),
            &asr_cfg,
            VadConfig::default(),
        ) {
            Ok(vr) => {
                println!("语音讲解已开启（引擎：{}）— {}", status.active_backend, status.hint);
                Some(vr)
            }
            Err(e) => {
                println!("[警告] 麦克风启动失败，降级为纯键鼠录制：{e}");
                None
            }
        }
    } else {
        None
    };

    println!("录制已启动 -> {}", out_dir.display());
    println!("请正常操作目标软件（支持点击、双击、打字、快捷键，密码框自动脱敏）；双击 Esc 或将鼠标甩至左上角立即停止。");
    if let Some(secs) = duration_secs {
        println!("最大录制时长：{secs} 秒");
    }

    let mut events: Vec<RawClickEvent> = Vec::new();
    let mut raw_stream: Vec<RawEvent> = Vec::new();
    let mut pending_diffs: Vec<(String, RectPx, GrayImage, Instant)> = Vec::new();
    let mut typed_since_commit = false;
    let mut initial_edit_value: Option<String> = None;
    let max_dur = duration_secs.map(Duration::from_secs);

    loop {
        flush_due_diffs(&mut pending_diffs, &mut events, &mut raw_stream, false);

        if abort_flag.load(Ordering::SeqCst) {
            break;
        }
        if let Some(limit) = max_dur {
            if start.elapsed() >= limit {
                println!("达到录制时长上限，停止录制。");
                break;
            }
        }

        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(HookInputEvent::EmergencyAbort { reason }) => {
                println!("停止录制：{reason}");
                break;
            }
            Ok(HookInputEvent::KeyPress {
                vk,
                text,
                modifiers,
                t_ms,
            }) => {
                let win = foreground_window();
                let app_process = win
                    .as_ref()
                    .map(|w| w.process_name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "unknown".into());
                let window_title = win
                    .as_ref()
                    .map(|w| w.title.clone())
                    .filter(|s| !s.is_empty());

                // Right before Enter, snapshot focused input via UIA ValuePattern so Chinese IME
                // composed text replaces raw Pinyin keystrokes (ignoring unchanged/internal NTP URLs).
                let is_enter = modifiers.is_empty() && (vk == 0x0D || text.as_deref() == Some("Enter"));
                if is_enter && typed_since_commit {
                    if let Some((committed, is_pw)) = uia.focused_input_value() {
                        if is_pw || should_accept_committed_text(&committed, initial_edit_value.as_deref()) {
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
                    Some("*".to_string())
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
                if typed_since_commit {
                    if let Some(fg) = foreground_window() {
                        if let Some((committed, is_pw)) = uia.focused_input_value() {
                            if is_pw || should_accept_committed_text(&committed, initial_edit_value.as_deref()) {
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
                let Some(win) = window_at_point(x, y) else {
                    continue;
                };
                let (uia_loc, element_rect) = match uia.inspect_point(x, y, Some(win.hwnd), win.rect) {
                    Ok(res) => (Some(res.locator), res.element_rect),
                    Err(_) => (None, None),
                };
                let latency_ms = t_cap.elapsed().as_millis() as u64;

                let step_idx = events.len() + 1;
                let ev_id = format!("ev_{step_idx:02}");
                let step_tag = format!("step-{step_idx:02}");
                let crop_rel = format!("assets/{step_tag}-crop.png");
                let ctx_rel = format!("assets/{step_tag}-context.png");

                let target_rect = element_rect.unwrap_or(RectPx {
                    x: x - 24,
                    y: y - 16,
                    width: 48,
                    height: 32,
                });
                let crop_rect = clamped_crop_rect(x, y, element_rect, win.rect);

                if let Some(frame) = pre_frame {
                    if let Some(crop) = frame.crop_screen_rect(crop_rect) {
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
                        let box_rect = if element_rect.is_some_and(|er| !er.is_oversized_in(&win.rect, 0.40)) {
                            target_rect
                        } else {
                            crop_rect
                        };
                        ctx.draw_red_box(box_rect, 3);
                        let _ = ctx.save_png(&out_dir.join(&ctx_rel));
                    }
                }

                let blackbox_detected = uia_loc.as_ref().is_some_and(|u| u.is_blackbox_pane);
                let rel_rect = target_rect.normalize_in(&win.rect);
                let locator = LocatorBundle {
                    app: AppMatch {
                        process: win.process_name.clone(),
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
                        ocr_text: None,
                        crop_path: Some(crop_rel),
                        context_path: Some(ctx_rel),
                        rel_rect,
                    },
                };

                println!(
                    "  [{step_tag}] ({x},{y}) app={} type={} name={:?} blackbox={} ({latency_ms}ms)",
                    locator.app.process,
                    locator.uia.as_ref().map(|u| u.control_type.as_str()).unwrap_or("-"),
                    locator.uia.as_ref().and_then(|u| u.name.as_deref()),
                    blackbox_detected
                );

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
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }

    let hook_events_seen = hook_guard.hook_events_seen();
    hook_guard.stop();
    drop(ring);

    if !pending_diffs.is_empty() {
        std::thread::sleep(Duration::from_millis(220));
        flush_due_diffs(&mut pending_diffs, &mut events, &mut raw_stream, true);
    }

    let voice_outcome = voice_recorder.map(|vr| {
        println!("正在完成语音切片与离线转写...");
        vr.stop()
    });
    let speech = voice_outcome
        .as_ref()
        .map(|o| o.speech.clone())
        .unwrap_or_default();

    let created_at = utc_iso_now();
    let prepass = run_prepass(&raw_stream, &PrepassConfig::default());
    let timeline = render_interleaved_timeline(&prepass.steps, &speech);

    let session = ProbeSession {
        created_at_iso: created_at.clone(),
        dpi_aware,
        events,
        raw_stream,
        speech,
    };

    let skill_id = out_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("probe-skill");
    let skill: SkillPackage =
        prepass.to_skill_package(skill_id, &format!("探针技能：{skill_id}"), &created_at);
    let markdown = render_skill_markdown(&skill);

    fs::write(
        out_dir.join("session.json"),
        serde_json::to_string_pretty(&session).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::write(
        out_dir.join("skill.json"),
        serde_json::to_string_pretty(&skill).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::write(out_dir.join("SKILL.md"), markdown).map_err(|e| e.to_string())?;
    fs::write(out_dir.join("timeline.txt"), timeline).map_err(|e| e.to_string())?;

    let count = session.events.len();
    let avg_ms = if count == 0 {
        0.0
    } else {
        session
            .events
            .iter()
            .map(|e| e.capture_latency_ms as f64)
            .sum::<f64>()
            / count as f64
    };
    let max_ms = session
        .events
        .iter()
        .map(|e| e.capture_latency_ms)
        .max()
        .unwrap_or(0);
    let blackbox_count = session
        .events
        .iter()
        .filter(|e| e.blackbox_detected)
        .count();

    println!(
        "\n录制完成：原始点击 {count} 次 | 平均采集 {avg_ms:.1} ms | 最大 {max_ms} ms | 自绘黑盒区 {blackbox_count} 次"
    );
    println!(
        "Stage 1 预清洗：生成 {} 步 | 过滤空白误触 {} | 合并双击 {} | 合并按键 {} | 密码脱敏 {}",
        prepass.steps.len(),
        prepass.dropped_noop_clicks,
        prepass.merged_double_clicks,
        prepass.merged_keystrokes,
        prepass.redacted_passwords
    );
    if let Some(vo) = &voice_outcome {
        println!(
            "语音讲解：引擎={} | 检出语音段={} | 转写文本段={}",
            vo.backend,
            vo.segments_detected,
            vo.speech.len()
        );
        for w in &vo.warnings {
            println!("  [语音警告] {w}");
        }
    }
    if hook_events_seen > 0 {
        println!("钩子模式：WH_MOUSE_LL / WH_KEYBOARD_LL 原生事件={hook_events_seen}");
    } else {
        println!("钩子模式：WH_MOUSE_LL 未收到事件，已自动启用 GetAsyncKeyState 轮询兜底");
    }
    println!("产物已写入：{}（含 skill.json / SKILL.md / timeline.txt）", out_dir.display());
    Ok(())
}

fn run_diagnose() -> Result<(), String> {
    let dpi_ok = enable_per_monitor_v2_dpi();
    println!("=== PTS Windows UIA & Hook 诊断 ===");
    println!("PerMonitorV2 DPI: {}", if dpi_ok { "enabled" } else { "already/fallback" });
    println!("请把鼠标移到目标软件（如 Chrome / 资源管理器 / 微信）上，2 秒后采样...");
    std::thread::sleep(Duration::from_secs(2));

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    if let Some(win) = window_at_point(pt.x, pt.y) {
        println!(
            "Cursor=({}, {}) | hwnd={} | pid={} | proc={} | class={:?} | title={:?}",
            pt.x, pt.y, win.hwnd, win.pid, win.process_name, win.class_name, win.title
        );
        for (label, outcome) in diagnose_uia_at(pt.x, pt.y, win.hwnd) {
            println!("  [{label}] {outcome}");
        }
    } else {
        println!("Cursor=({}, {}) | 未检测到目标窗口", pt.x, pt.y);
    }

    println!("\n正在检测低级键鼠钩子（请在接下来 2 秒内轻微移动鼠标或点击一次）...");
    let start = Instant::now();
    let (mut hook_guard, rx, _abort) =
        InputHookGuard::start(start, true).map_err(|e| format!("InputHookGuard failed: {e}"))?;
    std::thread::sleep(Duration::from_secs(2));
    let mut captured_clicks = 0usize;
    while let Ok(evt) = rx.try_recv() {
        if matches!(evt, HookInputEvent::MouseClick { .. }) {
            captured_clicks += 1;
        }
    }
    let raw_hook_events = hook_guard.hook_events_seen();
    hook_guard.stop();
    println!(
        "Hook 结果：WH_MOUSE_LL/KB_LL 原生回调次数={raw_hook_events} | 2 秒内捕获点击数={captured_clicks}"
    );
    Ok(())
}

fn confirm_action(reason: &str) -> bool {
    print!("  [红灯确认] {reason} — 输入 y 继续，其他跳过/停止: ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
}

fn run_compile(dir: &Path) -> Result<(), String> {
    let cfg = LlmConfig::from_env().map_err(|e| e.to_string())?;
    let raw = fs::read_to_string(dir.join("session.json"))
        .map_err(|e| format!("无法读取 session.json: {e}"))?;
    let session: ProbeSession = serde_json::from_str(&raw).map_err(|e| e.to_string())?;

    let raw_stream: Vec<RawEvent> = if !session.raw_stream.is_empty() {
        session.raw_stream.clone()
    } else {
        session
            .events
            .iter()
            .cloned()
            .map(RawEvent::Click)
            .collect()
    };
    let prepass = run_prepass(&raw_stream, &PrepassConfig::default());
    let skill_id = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("compiled-skill");

    println!(
        "开始单次 LLM 编译 -> model={} ({}) | 预清洗步骤数={}",
        cfg.model,
        cfg.chat_completions_url(),
        prepass.steps.len()
    );
    let t0 = Instant::now();
    let transport = WinHttpTransport;
    let compiled = compile_with_llm(
        &transport,
        &cfg,
        skill_id,
        &prepass,
        &session.speech,
        &session.created_at_iso,
    )
    .map_err(|e| format!("LLM 编译失败：{e}"))?;

    // Back up original Stage-1 draft before writing the compiled Skill.
    let skill_path = dir.join("skill.json");
    let backup_path = dir.join("skill.draft.json");
    if skill_path.is_file() && !backup_path.is_file() {
        let _ = fs::copy(&skill_path, &backup_path);
    }
    let markdown = render_skill_markdown(&compiled);
    fs::write(
        &skill_path,
        serde_json::to_string_pretty(&compiled).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::write(dir.join("SKILL.md"), markdown).map_err(|e| e.to_string())?;

    println!(
        "\n编译完成（{} ms）：「{}」— {}",
        t0.elapsed().as_millis(),
        compiled.name,
        compiled.description
    );
    if !compiled.inputs.is_empty() {
        println!("抽离变量 ({})：", compiled.inputs.len());
        for inp in &compiled.inputs {
            println!(
                "  - {{{{{}}}}} ({}, 类型={}, 示例={:?})",
                inp.key, inp.label, inp.input_type, inp.example
            );
        }
    }
    println!("编译后步骤 ({})：", compiled.steps.len());
    for s in &compiled.steps {
        let flag = match &s.safety {
            SafetyLevel::Safe => "",
            SafetyLevel::ConfirmBefore { .. } => " [红灯确认]",
        };
        println!("  [{}] {}{flag}", s.id, s.intent);
    }
    Ok(())
}

fn substitute_vars(text: &str, vars: &HashMap<String, String>) -> String {
    let mut out = text.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}

fn run_replay(
    dir: &Path,
    dry_run: bool,
    heal: bool,
    delay_ms: u64,
    cli_vars: &HashMap<String, String>,
) -> Result<(), String> {
    let _ = enable_per_monitor_v2_dpi();
    let raw = fs::read_to_string(dir.join("skill.json"))
        .map_err(|e| format!("无法读取 skill.json: {e}"))?;
    let skill: SkillPackage = serde_json::from_str(&raw).map_err(|e| e.to_string())?;

    // Resolve variable defaults/examples overlaid by --var key=val.
    let mut vars: HashMap<String, String> = HashMap::new();
    for inp in &skill.inputs {
        if let Some(val) = inp.default_value.as_ref().or(inp.example.as_ref()) {
            vars.insert(inp.key.clone(), val.clone());
        }
    }
    for (k, v) in cli_vars {
        vars.insert(k.clone(), v.clone());
    }

    let llm_cfg = if heal {
        Some(LlmConfig::from_env().map_err(|e| format!("开启 --heal 需要 LLM 配置：{e}"))?)
    } else {
        None
    };

    let uia = UiaWorker::spawn().map_err(|e| e.to_string())?;
    let start = Instant::now();
    let (mut hook_guard, rx, abort_flag) =
        InputHookGuard::start(start, false).map_err(|e| e.to_string())?;

    println!(
        "开始回放「{}」({} 步){}{} — 双击 Esc 或鼠标甩入左上角随时急停",
        skill.name,
        skill.steps.len(),
        if dry_run { " [DRY-RUN 只定位不点击]" } else { "" },
        if heal { " [Tier3 VLM 自愈已开启]" } else { "" }
    );

    let mut tier1_hits = 0usize;
    let mut tier2_hits = 0usize;
    let mut tier3_healed = 0usize;
    let mut misses = 0usize;

    for step in &skill.steps {
        while let Ok(evt) = rx.try_recv() {
            if let HookInputEvent::EmergencyAbort { reason } = evt {
                println!("回放中止：{reason}");
                hook_guard.stop();
                return Ok(());
            }
        }
        if abort_flag.load(Ordering::SeqCst) {
            println!("回放中止：急停标志已触发");
            break;
        }

        match &step.action {
            StepAction::TypeText { text } => {
                let resolved = substitute_vars(text, &vars);
                println!("  [{}] TypeText | text={:?}", step.id, resolved);
                if !dry_run {
                    if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                        if !confirm_action(reason) {
                            println!("  用户取消该高危步骤，终止回放。");
                            break;
                        }
                    }
                    execute_type_text(&resolved, &abort_flag)
                        .map_err(|e| format!("type_text failed: {e}"))?;
                }
            }
            StepAction::Hotkey { keys, .. } => {
                println!("  [{}] Hotkey | keys={}", step.id, keys.join("+"));
                if !dry_run {
                    if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                        if !confirm_action(reason) {
                            println!("  用户取消该高危步骤，终止回放。");
                            break;
                        }
                    }
                    execute_hotkey(keys, &abort_flag)
                        .map_err(|e| format!("hotkey failed: {e}"))?;
                }
            }
            StepAction::Wait { ms } => {
                println!("  [{}] Wait | {} ms", step.id, ms);
                if !dry_run {
                    std::thread::sleep(Duration::from_millis(*ms));
                }
            }
            StepAction::Click { button } | StepAction::DoubleClick { button } => {
                let is_double = matches!(step.action, StepAction::DoubleClick { .. });
                let Some(bundle) = &step.locator else {
                    continue;
                };
                if let Some(win) = pts_win::find_window_by_app(&bundle.app) {
                    let _ = focus_window(win.hwnd);
                    std::thread::sleep(Duration::from_millis(120));
                }

                let wait_ms = if dry_run { 0 } else { 3500 };
                match locate_step_with_wait(&uia, step, dir, wait_ms, 160, &abort_flag) {
                    Ok((win, mut outcome)) => {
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
                                        match heal_with_vlm(
                                            &transport,
                                            cfg,
                                            step,
                                            &cur_png,
                                            ref_png.as_deref(),
                                            win.rect,
                                        ) {
                                            Ok(healed) if healed.found && healed.confidence >= 0.65 => {
                                                if let Some((hx, hy)) = healed.screen_point {
                                                    let new_uia = uia
                                                        .inspect_point(hx, hy, Some(win.hwnd), win.rect)
                                                        .ok();
                                                    let crop_rect = clamped_crop_rect(
                                                        hx,
                                                        hy,
                                                        new_uia.as_ref().and_then(|u| u.element_rect),
                                                        win.rect,
                                                    );
                                                    let patch_crop_rel =
                                                        format!("patches/{}-crop.png", step.id);
                                                    let crop_img = win_frame.crop_screen_rect(crop_rect);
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
                                                        new_app: None,
                                                        new_uia: new_uia.map(|u| u.locator),
                                                        new_rel_rect: crop_rect.normalize_in(&win.rect),
                                                        new_crop_path: saved_crop,
                                                        new_ocr_text,
                                                    };
                                                    let _ = PatchStore::save(dir, &patch);
                                                    outcome.point = Some((hx, hy));
                                                    outcome.confidence = healed.confidence;
                                                    outcome.latency_ms +=
                                                        t_heal.elapsed().as_millis() as u64;
                                                    outcome.detail = format!(
                                                        "Tier3 VLM healed ({hx},{hy}) & wrote patch: {}",
                                                        healed.reason
                                                    );
                                                    tier3_healed += 1;
                                                } else {
                                                    misses += 1;
                                                }
                                            }
                                            Ok(healed) => {
                                                misses += 1;
                                                outcome.detail = format!(
                                                    "Tier3 VLM not found/low conf ({:.2}): {}",
                                                    healed.confidence, healed.reason
                                                );
                                            }
                                            Err(e) => {
                                                misses += 1;
                                                outcome.detail = format!("Tier3 VLM error: {e}");
                                            }
                                        }
                                    } else {
                                        misses += 1;
                                    }
                                } else {
                                    misses += 1;
                                }
                            } else {
                                misses += 1;
                            }
                        } else {
                            match outcome.tier {
                                LocateTier::Tier1Uia => tier1_hits += 1,
                                LocateTier::Tier2Template | LocateTier::Tier2Ocr => tier2_hits += 1,
                                LocateTier::NeedsTier3Vlm => misses += 1,
                            }
                        }

                        println!(
                            "  [{}] {:?} | conf={:.2} | {} ms | {}",
                            step.id,
                            outcome.tier,
                            outcome.confidence,
                            outcome.latency_ms,
                            outcome.detail
                        );

                        if let Some((px, py)) = outcome.point {
                            if !dry_run {
                                if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                                    if !confirm_action(reason) {
                                        println!("  用户取消该高危步骤，终止回放。");
                                        break;
                                    }
                                }
                                if is_double {
                                    execute_double_click(px, py, *button, &abort_flag)
                                        .map_err(|e| format!("double_click failed: {e}"))?;
                                } else {
                                    execute_click(px, py, *button, &abort_flag)
                                        .map_err(|e| format!("click failed: {e}"))?;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        misses += 1;
                        println!("  [{}] 定位异常：{e}", step.id);
                    }
                }
            }
            other => {
                println!("  [{}] 跳过暂未实机回放的动作：{other:?}", step.id);
            }
        }

        if delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
    }

    hook_guard.stop();
    let total = tier1_hits + tier2_hits + tier3_healed + misses;
    let zero_tok_rate = if total == 0 {
        0.0
    } else {
        ((tier1_hits + tier2_hits) as f64 / total as f64) * 100.0
    };
    println!(
        "\n回放统计：Tier1(UIA)={tier1_hits} | Tier2(视觉)={tier2_hits} | Tier3(VLM自愈)={tier3_healed} | 未命中={misses} | 0-Token 命中率={zero_tok_rate:.1}%"
    );
    Ok(())
}

fn utc_iso_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    // Howard Hinnant's civil_from_days algorithm.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
}

fn parse_cli_vars(args: &[String]) -> HashMap<String, String> {
    let mut vars = HashMap::new();
    for pair in args.windows(2) {
        if pair[0] == "--var" {
            if let Some((k, v)) = pair[1].split_once('=') {
                if !k.trim().is_empty() {
                    vars.insert(k.trim().to_string(), v.to_string());
                }
            }
        }
    }
    vars
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(cmd) = args.first().map(String::as_str) else {
        print_usage();
        std::process::exit(1);
    };

    let result = match cmd {
        "self-test" => run_self_test(),
        "diagnose" => run_diagnose(),
        "mic-test" => {
            let duration = arg_value(&args, "--duration")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(6);
            run_mic_test(duration)
        }
        "inspect" => run_inspect(args.iter().any(|a| a == "--once")),
        "record" => {
            let out = arg_value(&args, "--out")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("probe-runs/latest"));
            let duration = arg_value(&args, "--duration").and_then(|s| s.parse::<u64>().ok());
            let voice = args.iter().any(|a| a == "--voice");
            run_record(&out, duration, voice)
        }
        "compile" => {
            let dir = arg_value(&args, "--dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("probe-runs/latest"));
            run_compile(&dir)
        }
        "replay" => {
            let dir = arg_value(&args, "--dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("probe-runs/latest"));
            let dry_run = args.iter().any(|a| a == "--dry-run");
            let heal = args.iter().any(|a| a == "--heal");
            let delay_ms = arg_value(&args, "--delay-ms")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(500);
            let vars = parse_cli_vars(&args);
            run_replay(&dir, dry_run, heal, delay_ms, &vars)
        }
        "export" => {
            let dir = arg_value(&args, "--dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("probe-runs/latest"));
            let out = arg_value(&args, "--out")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("exported.skill"));
            let opts = RedactOptions {
                redact_sensitive_text: !args.iter().any(|a| a == "--no-redact"),
                blur_context_screenshots: !args.iter().any(|a| a == "--no-blur"),
            };
            export_skill_bundle(&dir, &out, opts)
                .map(|r| {
                    println!(
                        "导出成功 -> {} ({} bytes | {} 步 | 脱敏 {} 处 | 模糊 {} 张截图)",
                        r.output_path, r.total_bytes, r.step_count, r.redacted_fields, r.blurred_images
                    );
                })
                .map_err(|e| e.to_string())
        }
        "import" => match arg_value(&args, "--file") {
            Some(file) => {
                let out_root = arg_value(&args, "--out")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("probe-runs"));
                import_skill_bundle(&PathBuf::from(file), &out_root)
                    .map(|r| {
                        println!(
                            "导入成功：「{}」({} 步) -> {}",
                            r.skill_name, r.step_count, r.skill_dir
                        );
                    })
                    .map_err(|e| e.to_string())
            }
            None => Err("missing --file <path.skill>".into()),
        },
        "asr-install" => {
            let mirror = InstallMirror::from_str_lossy(
                arg_value(&args, "--mirror")
                    .as_deref()
                    .unwrap_or("cn_mirror"),
            );
            let cfg = AsrConfig::from_env();
            let model_dir = cfg.resolved_model_dir();
            let asr_dir = AsrConfig::default_sherpa_bin()
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".pts-data/asr"));
            let cancel = std::sync::atomic::AtomicBool::new(false);
            install_sensevoice_bundle(&model_dir, &asr_dir, mirror, &cancel, |p| {
                println!("[{:>3}%] {}", p.overall_percent, p.message);
            })
            .map(|out| {
                println!(
                    "安装完成：模型={} | 引擎={}",
                    out.model_dir, out.sherpa_binary
                );
            })
            .map_err(|e| e.to_string())
        }
        "retranscribe" => {
            let dir = arg_value(&args, "--dir")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("probe-runs/latest"));
            let cfg = AsrConfig::from_env();
            match retranscribe_audio_dir(&dir.join("assets").join("audio"), &cfg) {
                Ok(report) => {
                    println!(
                        "批量转写完成（{}）：共 {} 段音频，识别出 {} 条讲解：",
                        report.backend, report.total_segments, report.transcribed_count
                    );
                    for seg in &report.speech {
                        println!(
                            "  [{:.1}s..{:.1}s] {}",
                            seg.start_ms as f64 / 1000.0,
                            seg.end_ms as f64 / 1000.0,
                            seg.text
                        );
                    }
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            }
        }
        "-h" | "--help" | "help" => {
            print_usage();
            Ok(())
        }
        other => Err(format!("unknown subcommand: {other}")),
    };

    if let Err(err) = result {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}
