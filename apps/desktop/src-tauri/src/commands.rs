use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use pts_asr::{
    AsrEngineStatus, InstallMirror, InstallOutcome, InstallProgress, MicDeviceInfo, MicTestResult,
    RetranscribeReport, count_recorded_audio_segments, inspect_asr_status,
    install_sensevoice_bundle, list_mic_devices as asr_list_mic_devices, retranscribe_audio_dir,
    run_mic_probe,
};
use pts_compiler::{
    LocatorPatch, WinHttpTransport, base64_encode, compile_workflow_incremental,
};
use pts_core::{
    LocatorBundle, NodeKind, NodePosition, PrepassConfig, PrivacyPolicy, ProbeSession, RawEvent,
    RedactOptions, SkillPackage, WORKFLOW_SCHEMA_VERSION, WorkflowEdge, WorkflowGraph,
    WorkflowNode, WorkflowOutput, WorkflowVarDef, WorkflowVarType, attach_speech_to_skill,
    render_interleaved_timeline, render_skill_markdown, run_prepass, validate_workflow_dag,
};
use pts_win::{
    ExportReport, HotkeyBindResult, ImportReport, export_skill_bundle, import_skill_bundle,
    pick_open_skill_dialog, pick_save_skill_dialog,
};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::recorder::{BranchInsertTarget, start_recording_session};
use crate::replayer::start_replay_session;
use crate::state::{DesktopState, HumanGateResponse, LlmSettings, SkillSummary};
use crate::tray::{
    hide_launcher_window, open_main_and_select, show_launcher_window, sync_global_hotkeys,
};

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeStatus {
    pub recording: bool,
    pub replaying: bool,
    pub elevated: bool,
    pub home_writable: bool,
}

#[tauri::command]
pub fn get_runtime_status(state: State<DesktopState>) -> RuntimeStatus {
    let recording = state
        .recorder_stop
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some();
    let replaying = state
        .replay_abort
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some();
    let home_writable = state
        .legacy_home_root
        .as_ref()
        .is_some_and(|h| h == &state.data_root);
    RuntimeStatus {
        recording,
        replaying,
        elevated: pts_win::process_is_elevated().unwrap_or(false),
        home_writable,
    }
}

#[tauri::command]
pub fn restart_as_admin(app: AppHandle, state: State<DesktopState>) -> Result<(), String> {
    let mut settings = state.load_settings();
    if !settings.initial_admin_prompted {
        settings.initial_admin_prompted = true;
        let _ = state.save_settings(&settings);
    }
    pts_win::relaunch_as_admin().map_err(|e| e.to_string())?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub fn list_skills(app: AppHandle, state: State<DesktopState>) -> Vec<SkillSummary> {
    let extra = app
        .path()
        .app_local_data_dir()
        .ok()
        .map(|p| p.join("skills"));
    state.scan_skills(extra.as_deref())
}

#[tauri::command]
pub fn load_skill(skill_dir: String) -> Result<SkillPackage, String> {
    let raw = fs::read_to_string(PathBuf::from(&skill_dir).join("skill.json"))
        .map_err(|e| format!("读取 skill.json 失败: {e}"))?;
    let mut pkg: SkillPackage =
        serde_json::from_str(&raw).map_err(|e| format!("解析 skill.json 失败: {e}"))?;
    pkg.ensure_workflow();
    Ok(pkg)
}

#[tauri::command]
pub fn save_skill(skill_dir: String, mut pkg: SkillPackage) -> Result<String, String> {
    if let Some(wf) = &pkg.workflow {
        validate_workflow_dag(wf).map_err(|e| e.to_string())?;
    }
    pkg.sync_from_workflow();
    let dir = PathBuf::from(&skill_dir);
    let json = serde_json::to_string_pretty(&pkg).map_err(|e| e.to_string())?;
    let markdown = render_skill_markdown(&pkg);
    fs::write(dir.join("skill.json"), json).map_err(|e| e.to_string())?;
    fs::write(dir.join("SKILL.md"), &markdown).map_err(|e| e.to_string())?;
    Ok(markdown)
}

#[tauri::command]
pub fn create_blank_workflow(
    state: State<DesktopState>,
    name: Option<String>,
) -> Result<String, String> {
    let skills_root = state.active_skills_dir();
    fs::create_dir_all(&skills_root).map_err(|e| format!("创建技能目录失败: {e}"))?;

    let id = format!("wf-{}", crate::state::timestamp_skill_id());
    let dir = skills_root.join(&id);
    fs::create_dir_all(&dir).map_err(|e| format!("创建工作流目录失败: {e}"))?;

    let display_name = name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "未命名工作流".into());
    let pkg = SkillPackage {
        schema_version: WORKFLOW_SCHEMA_VERSION,
        id: id.clone(),
        name: display_name,
        description: "在画布上自由编排桌面操作、屏幕读取与条件分支。".into(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        steps: Vec::new(),
        workflow: Some(WorkflowGraph::new_blank()),
        privacy: PrivacyPolicy::default(),
    };
    let json = serde_json::to_string_pretty(&pkg).map_err(|e| e.to_string())?;
    let md = render_skill_markdown(&pkg);
    fs::write(dir.join("skill.json"), json).map_err(|e| e.to_string())?;
    fs::write(dir.join("SKILL.md"), md).map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().into_owned())
}

#[derive(Debug, Clone, Serialize)]
pub struct PatchSummary {
    pub step_id: String,
    pub healed_at_iso: String,
    pub reason: String,
    pub new_process: Option<String>,
    pub new_title: Option<String>,
}

#[tauri::command]
pub fn get_skill_patches(skill_dir: String) -> HashMap<String, PatchSummary> {
    let mut map = HashMap::new();
    let patches_dir = PathBuf::from(&skill_dir).join("patches");
    let Ok(entries) = fs::read_dir(&patches_dir) else {
        return map;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        if let Ok(patch) = serde_json::from_str::<LocatorPatch>(&raw) {
            let new_process = patch.new_app.as_ref().map(|a| a.process.clone());
            let new_title = patch.new_app.as_ref().and_then(|a| a.title_pattern.clone());
            map.insert(
                patch.step_id.clone(),
                PatchSummary {
                    step_id: patch.step_id,
                    healed_at_iso: patch.healed_at_iso,
                    reason: patch.reason,
                    new_process,
                    new_title,
                },
            );
        }
    }
    map
}

#[tauri::command]
pub fn clear_step_patch(skill_dir: String, step_id: String) -> Result<(), String> {
    if step_id.contains("..") || step_id.contains('/') || step_id.contains('\\') {
        return Err("非法 step_id".into());
    }
    let patches_dir = PathBuf::from(&skill_dir).join("patches");
    let json_path = patches_dir.join(format!("{step_id}.json"));
    let crop_path = patches_dir.join(format!("{step_id}-crop.png"));
    if json_path.is_file() {
        fs::remove_file(&json_path).map_err(|e| format!("清除补丁失败: {e}"))?;
    }
    if crop_path.is_file() {
        let _ = fs::remove_file(&crop_path);
    }
    Ok(())
}

#[tauri::command]
pub fn validate_workflow_graph(graph: WorkflowGraph) -> Result<Vec<String>, String> {
    validate_workflow_dag(&graph).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_skill(state: State<DesktopState>, skill_dir: String) -> Result<String, String> {
    let dir = PathBuf::from(&skill_dir);
    if !dir.join("skill.json").is_file() {
        return Err("无效的 Skill 目录".into());
    }
    match fs::remove_dir_all(&dir) {
        Ok(()) => {
            let _ = state.set_skill_archived(&skill_dir, false);
            Ok("已彻底删除该 Skill".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            state.hide_skill(&skill_dir)?;
            let _ = state.set_skill_archived(&skill_dir, false);
            Ok("该旧技能目录受系统权限保护，已从技能库列表中隐藏移除".into())
        }
        Err(e) => Err(format!("删除 Skill 失败: {e}")),
    }
}

#[tauri::command]
pub fn set_skill_archived(
    state: State<DesktopState>,
    skill_dir: String,
    archived: bool,
) -> Result<(), String> {
    state.set_skill_archived(&skill_dir, archived)
}

#[tauri::command]
pub fn read_skill_asset(skill_dir: String, rel_path: String) -> Result<String, String> {
    if rel_path.contains("..") {
        return Err("非法资源路径".into());
    }
    let full = PathBuf::from(&skill_dir).join(&rel_path);
    let bytes = fs::read(&full).map_err(|e| format!("读取截图失败: {e}"))?;
    Ok(format!("data:image/png;base64,{}", base64_encode(&bytes)))
}

#[tauri::command]
pub fn start_recording(
    app: AppHandle,
    skill_name: Option<String>,
    enable_voice: Option<bool>,
    branch_target: Option<BranchInsertTarget>,
) -> Result<String, String> {
    start_recording_session(app, skill_name, enable_voice, branch_target)
}

#[tauri::command]
pub fn get_asr_status(state: State<DesktopState>) -> AsrEngineStatus {
    let cfg = state.resolved_asr_config();
    inspect_asr_status(&cfg)
}

#[tauri::command]
pub fn get_skills_dir(state: State<DesktopState>) -> String {
    state.active_skills_dir().to_string_lossy().into_owned()
}

#[tauri::command]
pub fn set_skills_dir(state: State<DesktopState>, dir: String) -> Result<String, String> {
    state.set_custom_skills_dir(&dir)
}

#[tauri::command]
pub async fn pick_folder(
    title: Option<String>,
    initial_dir: Option<String>,
) -> Result<Option<String>, String> {
    let dialog_title = title.unwrap_or_else(|| "选择文件夹".into());
    let init_path = initial_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    tauri::async_runtime::spawn_blocking(move || {
        pts_win::pick_folder_dialog(&dialog_title, init_path.as_deref())
            .map(|opt| opt.map(|p| p.to_string_lossy().into_owned()))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("目录选择对话框异常: {e}"))?
}

#[tauri::command]
pub fn stop_recording(state: State<DesktopState>) -> Result<(), String> {
    let guard = state
        .recorder_stop
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(flag) = guard.as_ref() {
        flag.store(true, Ordering::SeqCst);
    }
    Ok(())
}

#[tauri::command]
pub async fn compile_skill(
    state: State<'_, DesktopState>,
    skill_dir: String,
) -> Result<SkillPackage, String> {
    let settings = state.load_settings();
    let cfg = settings.to_llm_config()?;
    let asr_cfg = state.resolved_asr_config();
    tauri::async_runtime::spawn_blocking(move || {
        let dir = PathBuf::from(&skill_dir);
        let skill_path = dir.join("skill.json");
        let existing_pkg: Option<SkillPackage> = fs::read_to_string(&skill_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());

        let session_path = dir.join("session.json");
        let (prepass_opt, speech, created_at_iso) = if session_path.is_file() {
            let raw = fs::read_to_string(&session_path)
                .map_err(|e| format!("无法读取 session.json: {e}"))?;
            let mut session: ProbeSession =
                serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            let raw_stream: Vec<RawEvent> = if !session.raw_stream.is_empty() {
                session.raw_stream.clone()
            } else {
                session.events.iter().cloned().map(RawEvent::Click).collect()
            };
            let prepass = run_prepass(&raw_stream, &PrepassConfig::default());

            // If audio clips were recorded before SenseVoice was installed and an ASR engine is
            // now ready, batch-transcribe them automatically before 1-shot LLM compilation.
            let audio_dir = dir.join("assets").join("audio");
            if session.speech.is_empty() && count_recorded_audio_segments(&audio_dir) > 0 {
                if let Ok(report) = retranscribe_audio_dir(&audio_dir, &asr_cfg) {
                    if !report.speech.is_empty() {
                        session.speech = report.speech;
                        if let Ok(updated_json) = serde_json::to_string_pretty(&session) {
                            let _ = fs::write(&session_path, updated_json);
                        }
                        let timeline = render_interleaved_timeline(&prepass.steps, &session.speech);
                        let _ = fs::write(dir.join("timeline.txt"), timeline);
                    }
                }
            }
            (Some(prepass), session.speech, session.created_at_iso)
        } else if existing_pkg.is_some() {
            (None, Vec::new(), crate::state::utc_iso_now())
        } else {
            return Err("缺少 session.json 或 skill.json，无法编译".into());
        };

        let skill_id = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("compiled-skill");

        let transport = WinHttpTransport;
        let mut compiled = compile_workflow_incremental(
            &transport,
            &cfg,
            skill_id,
            existing_pkg.as_ref(),
            prepass_opt.as_ref(),
            &speech,
            &created_at_iso,
        )
        .map_err(|e| e.to_string())?;
        compiled.ensure_workflow();

        let backup = dir.join("skill.draft.json");
        if skill_path.is_file() && !backup.is_file() {
            let _ = fs::copy(&skill_path, &backup);
        }
        fs::write(
            &skill_path,
            serde_json::to_string_pretty(&compiled).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        fs::write(dir.join("SKILL.md"), render_skill_markdown(&compiled))
            .map_err(|e| e.to_string())?;
        Ok(compiled)
    })
    .await
    .map_err(|e| format!("编译线程异常: {e}"))?
}

#[tauri::command]
pub fn start_replay(
    app: AppHandle,
    skill_dir: String,
    dry_run: bool,
    heal: bool,
    vars: HashMap<String, String>,
    start_node_id: Option<String>,
    single_node_only: Option<bool>,
) -> Result<(), String> {
    start_replay_session(
        app,
        skill_dir,
        dry_run,
        heal,
        vars,
        start_node_id,
        single_node_only.unwrap_or(false),
    )
}

#[tauri::command]
pub fn respond_confirmation(state: State<DesktopState>, approved: bool) -> Result<(), String> {
    let mut guard = state
        .pending_confirm
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(tx) = guard.take() {
        let _ = tx.send(approved);
    }
    Ok(())
}

#[tauri::command]
pub fn respond_teach(state: State<DesktopState>, action: String) -> Result<(), String> {
    let mut guard = state
        .pending_teach
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(tx) = guard.take() {
        let _ = tx.send(action);
    }
    Ok(())
}

#[tauri::command]
pub fn respond_human_gate(
    state: State<DesktopState>,
    approved: bool,
    values: HashMap<String, Value>,
) -> Result<(), String> {
    let mut guard = state
        .pending_human_gate
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(tx) = guard.take() {
        let _ = tx.send(HumanGateResponse { approved, values });
    }
    Ok(())
}

#[tauri::command]
pub fn abort_replay(state: State<DesktopState>) -> Result<(), String> {
    {
        let guard = state.replay_abort.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(flag) = guard.as_ref() {
            flag.store(true, Ordering::SeqCst);
        }
    }
    {
        let mut guard = state
            .pending_confirm
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(tx) = guard.take() {
            let _ = tx.send(false);
        }
    }
    {
        let mut guard = state
            .pending_teach
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(tx) = guard.take() {
            let _ = tx.send("abort".into());
        }
    }
    {
        let mut guard = state
            .pending_human_gate
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(tx) = guard.take() {
            let _ = tx.send(HumanGateResponse {
                approved: false,
                values: HashMap::new(),
            });
        }
    }
    Ok(())
}

#[tauri::command]
pub fn load_llm_settings(state: State<DesktopState>) -> LlmSettings {
    state.load_settings()
}

#[tauri::command]
pub fn save_llm_settings(
    app: AppHandle,
    state: State<DesktopState>,
    mut settings: LlmSettings,
) -> Result<Vec<HotkeyBindResult>, String> {
    let prev = state.load_settings();
    if settings.hidden_skills.is_empty() && !prev.hidden_skills.is_empty() {
        settings.hidden_skills = prev.hidden_skills;
    }
    if settings.archived_skills.is_empty() && !prev.archived_skills.is_empty() {
        settings.archived_skills = prev.archived_skills;
    }
    settings.initial_admin_prompted =
        prev.initial_admin_prompted || settings.initial_admin_prompted;

    if !settings.prefer_admin_launch {
        pts_win::remove_elevated_scheduled_task();
        settings.elevated_task_exe.clear();
    } else if pts_win::process_is_elevated() == Some(true) {
        if let Ok(exe) = std::env::current_exe() {
            let exe_clean = exe
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string();
            if pts_win::register_elevated_scheduled_task(std::path::Path::new(&exe_clean)).is_ok() {
                settings.elevated_task_exe = exe_clean;
            } else {
                settings.elevated_task_exe = prev.elevated_task_exe;
            }
        }
    } else {
        settings.elevated_task_exe = prev.elevated_task_exe;
    }

    state.save_settings(&settings)?;
    Ok(sync_global_hotkeys(&app))
}

#[tauri::command]
pub fn open_launcher(app: AppHandle) {
    show_launcher_window(&app);
}

#[tauri::command]
pub fn hide_launcher(app: AppHandle) {
    hide_launcher_window(&app);
}

#[tauri::command]
pub fn open_main_window(app: AppHandle, skill_dir: Option<String>) {
    open_main_and_select(&app, skill_dir.as_deref());
}

#[tauri::command]
pub fn get_hotkey_statuses(state: State<DesktopState>) -> Vec<HotkeyBindResult> {
    let slot = state
        .hotkey_manager
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    slot.as_ref().map(|m| m.statuses()).unwrap_or_default()
}

#[tauri::command]
pub fn open_skill_dir(skill_dir: String) -> Result<(), String> {
    let dir = PathBuf::from(&skill_dir);
    if !dir.is_dir() {
        return Err("目录不存在".into());
    }
    std::process::Command::new("explorer.exe")
        .arg(&dir)
        .spawn()
        .map_err(|e| format!("无法打开文件夹: {e}"))?;
    Ok(())
}

#[tauri::command]
pub async fn export_skill_package(
    state: State<'_, DesktopState>,
    skill_dir: String,
    redact_text: bool,
    blur_screenshots: bool,
) -> Result<Option<ExportReport>, String> {
    let init_dir = state.active_skills_dir();
    tauri::async_runtime::spawn_blocking(move || {
        let dir = PathBuf::from(&skill_dir);
        let raw = fs::read_to_string(dir.join("skill.json"))
            .map_err(|e| format!("读取 skill.json 失败: {e}"))?;
        let pkg: SkillPackage = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        let safe_name: String = pkg
            .name
            .chars()
            .map(|c| match c {
                '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
                _ => c,
            })
            .collect();
        let default_file = format!(
            "{}.skill",
            if safe_name.trim().is_empty() {
                pkg.id.as_str()
            } else {
                safe_name.trim()
            }
        );

        let Some(target_file) =
            pick_save_skill_dialog("导出隐私脱敏 .skill 分享包", &default_file, Some(&init_dir))
                .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };

        let opts = RedactOptions {
            redact_sensitive_text: redact_text,
            blur_context_screenshots: blur_screenshots,
        };
        let report = export_skill_bundle(&dir, &target_file, opts).map_err(|e| e.to_string())?;
        Ok(Some(report))
    })
    .await
    .map_err(|e| format!("导出任务异常: {e}"))?
}

#[tauri::command]
pub async fn import_skill_package(
    state: State<'_, DesktopState>,
) -> Result<Option<ImportReport>, String> {
    let skills_root = state.active_skills_dir();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(chosen) = pick_open_skill_dialog("选择要导入的 .skill 技能包", Some(&skills_root))
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let report = import_skill_bundle(&chosen, &skills_root).map_err(|e| e.to_string())?;
        Ok(Some(report))
    })
    .await
    .map_err(|e| format!("导入任务异常: {e}"))?
}

struct AsrInstallResetGuard {
    app: AppHandle,
}

impl Drop for AsrInstallResetGuard {
    fn drop(&mut self) {
        let st = self.app.state::<DesktopState>();
        let mut guard = st
            .asr_install_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }
}

#[tauri::command]
pub async fn install_sensevoice_asr(
    app: AppHandle,
    state: State<'_, DesktopState>,
    mirror: Option<String>,
) -> Result<InstallOutcome, String> {
    let (model_dir, asr_dir) = state.resolved_asr_paths();
    let mirror_mode = InstallMirror::from_str_lossy(mirror.as_deref().unwrap_or("cn_mirror"));

    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut guard = state
            .asr_install_cancel
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if guard.is_some() {
            return Err("SenseVoice 离线语音引擎正在下载安装中，请稍候".into());
        }
        *guard = Some(Arc::clone(&cancel_flag));
    }

    let app_bg = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let _reset_guard = AsrInstallResetGuard {
            app: app_bg.clone(),
        };
        match install_sensevoice_bundle(
            &model_dir,
            &asr_dir,
            mirror_mode,
            &cancel_flag,
            |progress| {
                let _ = app_bg.emit("pts-asr-install-event", progress);
            },
        ) {
            Ok(out) => {
                // Persist model_dir if it was installed into a fallback directory outside default.
                let st = app_bg.state::<DesktopState>();
                let mut settings = st.load_settings();
                if settings.asr_local_model_dir.trim().is_empty()
                    && model_dir != pts_asr::AsrConfig::default_model_dir()
                {
                    settings.asr_local_model_dir = out.model_dir.clone();
                    let _ = st.save_settings(&settings);
                }
                Ok(out)
            }
            Err(e) => {
                let is_cancel = matches!(e, pts_core::PtsError::AbortedByUser(_));
                let _ = app_bg.emit(
                    "pts-asr-install-event",
                    InstallProgress {
                        stage: if is_cancel { "cancelled" } else { "error" }.into(),
                        message: e.to_string(),
                        downloaded_bytes: 0,
                        total_bytes: 0,
                        percent: 0,
                        overall_percent: 0,
                        done: true,
                    },
                );
                Err(e.to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("安装线程异常: {e}"))??;

    Ok(outcome)
}

#[tauri::command]
pub fn cancel_sensevoice_install(state: State<DesktopState>) -> Result<(), String> {
    let guard = state
        .asr_install_cancel
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if let Some(flag) = guard.as_ref() {
        flag.store(true, Ordering::SeqCst);
    }
    Ok(())
}

#[tauri::command]
pub async fn retranscribe_skill_audio(
    state: State<'_, DesktopState>,
    skill_dir: String,
) -> Result<RetranscribeReport, String> {
    let asr_cfg = state.resolved_asr_config();
    tauri::async_runtime::spawn_blocking(move || {
        let dir = PathBuf::from(&skill_dir);
        let audio_dir = dir.join("assets").join("audio");
        let report = retranscribe_audio_dir(&audio_dir, &asr_cfg).map_err(|e| e.to_string())?;

        let session_path = dir.join("session.json");
        if session_path.is_file() {
            if let Ok(raw) = fs::read_to_string(&session_path) {
                if let Ok(mut session) = serde_json::from_str::<ProbeSession>(&raw) {
                    session.speech = report.speech.clone();
                    let raw_stream: Vec<RawEvent> = if !session.raw_stream.is_empty() {
                        session.raw_stream.clone()
                    } else {
                        session.events.iter().cloned().map(RawEvent::Click).collect()
                    };
                    let prepass = run_prepass(&raw_stream, &PrepassConfig::default());
                    let timeline = render_interleaved_timeline(&prepass.steps, &session.speech);
                    let _ = fs::write(dir.join("timeline.txt"), timeline);
                    if let Ok(updated) = serde_json::to_string_pretty(&session) {
                        let _ = fs::write(&session_path, updated);
                    }
                    let skill_path = dir.join("skill.json");
                    if let Ok(raw_skill) = fs::read_to_string(&skill_path) {
                        if let Ok(mut pkg) = serde_json::from_str::<SkillPackage>(&raw_skill) {
                            attach_speech_to_skill(&mut pkg, &prepass, &session.speech);
                            if let Ok(s_json) = serde_json::to_string_pretty(&pkg) {
                                let _ = fs::write(&skill_path, s_json);
                            }
                            let _ = fs::write(dir.join("SKILL.md"), render_skill_markdown(&pkg));
                        }
                    }
                }
            }
        }

        Ok(report)
    })
    .await
    .map_err(|e| format!("语音转写线程异常: {e}"))?
}

#[tauri::command]
pub fn list_mic_devices() -> Vec<MicDeviceInfo> {
    asr_list_mic_devices()
}

#[tauri::command]
pub async fn test_microphone(
    state: State<'_, DesktopState>,
    device_index: Option<u32>,
) -> Result<MicTestResult, String> {
    let mut asr_cfg = state.resolved_asr_config();
    asr_cfg.mic_device_index = device_index;
    let temp_dir = state
        .data_root
        .join(format!(".mic-test-{}", std::process::id()));
    tauri::async_runtime::spawn_blocking(move || {
        run_mic_probe(2500, temp_dir, &asr_cfg).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("麦克风测试线程异常: {e}"))?
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize)]
pub struct McpServerInfo {
    pub binary_path: String,
    pub binary_exists: bool,
    pub skills_dir: String,
    pub exposed_skill_count: usize,
    pub mcp_config_json: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpProbeReport {
    pub ok: bool,
    pub server_name: String,
    pub server_version: String,
    pub protocol_version: String,
    pub tool_count: usize,
    pub tool_names: Vec<String>,
    pub latency_ms: u64,
}

fn resolve_mcp_binary_path() -> (PathBuf, bool) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("pts-mcp.exe"));
            candidates.push(dir.join("binaries").join("pts-mcp-x86_64-pc-windows-msvc.exe"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.join("release").join("pts-mcp.exe"));
                candidates.push(parent.join("debug").join("pts-mcp.exe"));
            }
        }
    }
    if let Ok(mut cwd) = std::env::current_dir() {
        for _ in 0..5 {
            candidates.push(cwd.join("target").join("release").join("pts-mcp.exe"));
            candidates.push(cwd.join("target").join("debug").join("pts-mcp.exe"));
            if !cwd.pop() {
                break;
            }
        }
    }

    for cand in &candidates {
        if cand.is_file() {
            let normalized = fs::canonicalize(cand).unwrap_or_else(|_| cand.clone());
            let clean = normalized
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string();
            return (PathBuf::from(clean), true);
        }
    }

    let fallback = candidates
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from("pts-mcp.exe"));
    (fallback, false)
}

#[tauri::command]
pub fn get_mcp_server_info(app: AppHandle, state: State<DesktopState>) -> McpServerInfo {
    let (bin_path, exists) = resolve_mcp_binary_path();
    let bin_str = bin_path.to_string_lossy().into_owned();
    let skills_dir = state.active_skills_dir().to_string_lossy().into_owned();
    let extra = app
        .path()
        .app_local_data_dir()
        .ok()
        .map(|p| p.join("skills"));
    let skill_count = state.scan_skills(extra.as_deref()).len();

    let cfg_obj = serde_json::json!({
        "mcpServers": {
            "pts": {
                "command": bin_str,
                "args": ["--skills-dir", skills_dir]
            }
        }
    });
    let mcp_config_json = serde_json::to_string_pretty(&cfg_obj).unwrap_or_default();

    McpServerInfo {
        binary_path: bin_str,
        binary_exists: exists,
        skills_dir,
        exposed_skill_count: skill_count,
        mcp_config_json,
    }
}

#[tauri::command]
pub async fn test_mcp_server(state: State<'_, DesktopState>) -> Result<McpProbeReport, String> {
    let (bin_path, exists) = resolve_mcp_binary_path();
    let skills_dir = state.active_skills_dir();
    if !exists {
        return Err(format!(
            "未找到 pts-mcp.exe（预期位置：{}）。开发环境下请先运行 `cargo build --release -p pts-mcp`。",
            bin_path.display()
        ));
    }

    tauri::async_runtime::spawn_blocking(move || {
        let t0 = Instant::now();
        let mut child = Command::new(&bin_path)
            .arg("--skills-dir")
            .arg(&skills_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| {
                format!(
                    "启动 pts-mcp.exe 失败（耗时 {} ms）: {e}",
                    t0.elapsed().as_millis()
                )
            })?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| "无法打开 pts-mcp stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法打开 pts-mcp stdout".to_string())?;

        let init_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "pts-desktop-probe", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        let init_notif = serde_json::json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        });
        let list_req = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        });

        let payload = format!("{init_req}\n{init_notif}\n{list_req}\n");
        stdin
            .write_all(payload.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|e| {
                let _ = child.kill();
                format!(
                    "写入 MCP 握手请求失败（耗时 {} ms）: {e}",
                    t0.elapsed().as_millis()
                )
            })?;
        drop(stdin);

        let reader = BufReader::new(stdout);
        let mut init_resp: Option<serde_json::Value> = None;
        let mut list_resp: Option<serde_json::Value> = None;

        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                match val.get("id").and_then(|v| v.as_i64()) {
                    Some(1) => init_resp = Some(val),
                    Some(2) => {
                        list_resp = Some(val);
                        break;
                    }
                    _ => {}
                }
            }
        }
        let _ = child.wait();
        let latency_ms = t0.elapsed().as_millis() as u64;

        let init_val = init_resp.ok_or_else(|| {
            format!("MCP 服务未返回 initialize 响应（耗时 {latency_ms} ms）")
        })?;
        let list_val = list_resp.ok_or_else(|| {
            format!("MCP 服务未返回 tools/list 响应（耗时 {latency_ms} ms）")
        })?;

        let server_name = init_val
            .pointer("/result/serverInfo/name")
            .and_then(|v| v.as_str())
            .unwrap_or("pts-mcp")
            .to_string();
        let server_version = init_val
            .pointer("/result/serverInfo/version")
            .and_then(|v| v.as_str())
            .unwrap_or("0.0.0")
            .to_string();
        let protocol_version = init_val
            .pointer("/result/protocolVersion")
            .and_then(|v| v.as_str())
            .unwrap_or("2024-11-05")
            .to_string();

        let tool_names: Vec<String> = list_val
            .pointer("/result/tools")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        Ok(McpProbeReport {
            ok: true,
            server_name,
            server_version,
            protocol_version,
            tool_count: tool_names.len(),
            tool_names,
            latency_ms,
        })
    })
    .await
    .map_err(|e| format!("MCP 自检线程异常: {e}"))?
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtractSubskillResult {
    pub child_dir: String,
    pub child_id: String,
    pub child_name: String,
    pub inputs: Vec<WorkflowVarDef>,
    pub outputs: Vec<WorkflowOutput>,
}

fn copy_locator_assets(parent_dir: &Path, child_dir: &Path, locator: Option<&LocatorBundle>) {
    let Some(loc) = locator else {
        return;
    };
    for rel_opt in [&loc.visual.crop_path, &loc.visual.context_path] {
        if let Some(rel) = rel_opt {
            let clean = rel.trim();
            if clean.is_empty() {
                continue;
            }
            let src = parent_dir.join(clean);
            let dst = child_dir.join(clean);
            if src.is_file() {
                if let Some(parent) = dst.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = fs::copy(&src, &dst);
            }
        }
    }
}

fn collect_mustache_roots(text: &str, out: &mut Vec<String>) {
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let inner = after[..end].trim();
        if !inner.is_empty() {
            let root = inner.split('.').next().unwrap_or(inner).trim();
            if !root.is_empty() && !out.iter().any(|x| x == root) {
                out.push(root.to_string());
            }
        }
        rest = &after[end + 2..];
    }
}

fn collect_produced_vars(node: &WorkflowNode, out: &mut Vec<String>) {
    let mut push = |name: &str| {
        let clean = name.trim();
        if !clean.is_empty() && !out.iter().any(|x| x == clean) {
            out.push(clean.to_string());
        }
    };
    match &node.kind {
        NodeKind::Extract { save_as, .. } => push(save_as),
        NodeKind::Transform { save_as, .. } => push(save_as),
        NodeKind::Condition { .. } => {}
        NodeKind::Loop {
            item_var,
            index_var,
            save_as,
            ..
        } => {
            push(item_var);
            push(index_var);
            if let Some(s) = save_as {
                push(s);
            }
        }
        NodeKind::Llm { output_vars, .. } => {
            for v in output_vars {
                push(v);
            }
        }
        NodeKind::HumanGate { input_fields, .. } => {
            for f in input_fields {
                push(&f.key);
            }
        }
        NodeKind::SubSkill { output_prefix, .. } => {
            if !output_prefix.trim().is_empty() {
                push(output_prefix);
            }
        }
        NodeKind::Start { .. }
        | NodeKind::End { .. }
        | NodeKind::UiAction { .. }
        | NodeKind::Comment { .. } => {}
    }
}

#[tauri::command]
pub fn extract_subskill(
    state: State<DesktopState>,
    parent_skill_dir: String,
    name: String,
    node_ids: Vec<String>,
    graph: WorkflowGraph,
) -> Result<ExtractSubskillResult, String> {
    let mut selected_ids: HashSet<String> = HashSet::new();
    for nid in &node_ids {
        if let Some(node) = graph.nodes.iter().find(|n| &n.id == nid) {
            if !matches!(node.kind, NodeKind::Start { .. } | NodeKind::End { .. }) {
                selected_ids.insert(node.id.clone());
            }
        }
    }
    // Expand any selected Loop container to include its inner children automatically.
    let mut added_children = true;
    while added_children {
        added_children = false;
        for node in &graph.nodes {
            if let Some(parent_id) = &node.parent_loop_id {
                if selected_ids.contains(parent_id) && !selected_ids.contains(&node.id) {
                    if !matches!(node.kind, NodeKind::Start { .. } | NodeKind::End { .. }) {
                        selected_ids.insert(node.id.clone());
                        added_children = true;
                    }
                }
            }
        }
    }

    if selected_ids.is_empty() {
        return Err("请至少选择一个非 Start / End 节点用于抽离为子技能".into());
    }

    let parent_inputs: Vec<WorkflowVarDef> = graph
        .nodes
        .iter()
        .find_map(|n| match &n.kind {
            NodeKind::Start { inputs } => Some(inputs.clone()),
            _ => None,
        })
        .unwrap_or_default();

    let mut selected_nodes: Vec<WorkflowNode> = graph
        .nodes
        .iter()
        .filter(|n| selected_ids.contains(&n.id))
        .cloned()
        .collect();

    for node in &mut selected_nodes {
        node.group_id = None;
        if let Some(pid) = &node.parent_loop_id {
            if !selected_ids.contains(pid) {
                node.parent_loop_id = None;
            }
        }
    }

    let mut produced_vars = Vec::new();
    let mut top_level_outputs = Vec::new();
    for node in &selected_nodes {
        collect_produced_vars(node, &mut produced_vars);
        if node.parent_loop_id.is_none() {
            collect_produced_vars(node, &mut top_level_outputs);
        }
    }

    let serialized = serde_json::to_string(&selected_nodes).unwrap_or_default();
    let mut referenced_roots = Vec::new();
    collect_mustache_roots(&serialized, &mut referenced_roots);

    let child_inputs: Vec<WorkflowVarDef> = referenced_roots
        .into_iter()
        .filter(|root| {
            root != "loop"
                && root != "sys"
                && !selected_ids.contains(root)
                && !produced_vars.iter().any(|p| p == root)
        })
        .map(|root| {
            parent_inputs
                .iter()
                .find(|inp| inp.key == root)
                .cloned()
                .unwrap_or_else(|| WorkflowVarDef {
                    key: root.clone(),
                    label: root,
                    var_type: WorkflowVarType::String,
                    example: None,
                    default_value: None,
                    required: true,
                })
        })
        .collect();

    let child_outputs: Vec<WorkflowOutput> = top_level_outputs
        .into_iter()
        .map(|var_name| WorkflowOutput {
            key: var_name.clone(),
            label: var_name.clone(),
            value_expr: format!("{{{{{var_name}}}}}"),
        })
        .collect();

    let min_x = selected_nodes
        .iter()
        .map(|n| n.position.x)
        .fold(f64::INFINITY, f64::min);
    let max_x = selected_nodes
        .iter()
        .map(|n| n.position.x)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_y = selected_nodes
        .iter()
        .map(|n| n.position.y)
        .fold(f64::INFINITY, f64::min);

    let start_node = WorkflowNode {
        id: "start".into(),
        label: "开始".into(),
        position: NodePosition {
            x: (min_x - 320.0).max(40.0),
            y: min_y.max(120.0),
        },
        group_id: None,
        parent_loop_id: None,
        compiled: true,
        error_policy: Default::default(),
        kind: NodeKind::Start {
            inputs: child_inputs.clone(),
        },
    };
    let end_node = WorkflowNode {
        id: "end".into(),
        label: "结束输出".into(),
        position: NodePosition {
            x: max_x + 360.0,
            y: min_y.max(120.0),
        },
        group_id: None,
        parent_loop_id: None,
        compiled: true,
        error_policy: Default::default(),
        kind: NodeKind::End {
            outputs: child_outputs.clone(),
        },
    };

    let mut child_edges: Vec<WorkflowEdge> = graph
        .edges
        .iter()
        .filter(|e| selected_ids.contains(&e.source) && selected_ids.contains(&e.target))
        .cloned()
        .collect();

    let top_selected_ids: Vec<String> = selected_nodes
        .iter()
        .filter(|n| n.parent_loop_id.is_none() && !matches!(n.kind, NodeKind::Comment { .. }))
        .map(|n| n.id.clone())
        .collect();

    for (idx, nid) in top_selected_ids.iter().enumerate() {
        let has_in = child_edges
            .iter()
            .any(|e| &e.target == nid && selected_ids.contains(&e.source));
        if !has_in {
            child_edges.push(WorkflowEdge {
                id: format!("e-sub-in-{idx}"),
                source: "start".into(),
                source_handle: "out".into(),
                target: nid.clone(),
                target_handle: "in".into(),
            });
        }
        let has_out = child_edges
            .iter()
            .any(|e| &e.source == nid && selected_ids.contains(&e.target));
        if !has_out {
            child_edges.push(WorkflowEdge {
                id: format!("e-sub-out-{idx}"),
                source: nid.clone(),
                source_handle: "out".into(),
                target: "end".into(),
                target_handle: "in".into(),
            });
        }
    }

    let mut all_nodes = Vec::with_capacity(selected_nodes.len() + 2);
    all_nodes.push(start_node);
    all_nodes.extend(selected_nodes.clone());
    all_nodes.push(end_node);

    let child_graph = WorkflowGraph {
        nodes: all_nodes,
        edges: child_edges,
        groups: Vec::new(),
    };
    validate_workflow_dag(&child_graph).map_err(|e| format!("抽离的子流程校验失败: {e}"))?;

    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let child_id = format!("skill-sub-{millis}");
    let child_dir = state.active_skills_dir().join(&child_id);
    fs::create_dir_all(child_dir.join("assets"))
        .map_err(|e| format!("创建子技能目录失败: {e}"))?;

    let parent_dir = Path::new(&parent_skill_dir);
    for node in &selected_nodes {
        match &node.kind {
            NodeKind::UiAction { step } => {
                copy_locator_assets(parent_dir, &child_dir, step.locator.as_ref());
            }
            NodeKind::Extract { locator, .. } => {
                copy_locator_assets(parent_dir, &child_dir, locator.as_ref());
            }
            _ => {}
        }
    }

    let trimmed_name = name.trim();
    let child_name = if trimmed_name.is_empty() {
        format!("子技能 {child_id}")
    } else {
        trimmed_name.to_string()
    };

    let mut pkg = SkillPackage {
        schema_version: WORKFLOW_SCHEMA_VERSION,
        id: child_id.clone(),
        name: child_name.clone(),
        description: format!(
            "从工作流选区抽离的可复用子技能（{} 个节点）",
            selected_nodes.len()
        ),
        inputs: Vec::new(),
        outputs: Vec::new(),
        steps: Vec::new(),
        workflow: Some(child_graph),
        privacy: PrivacyPolicy::default(),
    };
    pkg.sync_from_workflow();

    let json = serde_json::to_string_pretty(&pkg).map_err(|e| e.to_string())?;
    fs::write(child_dir.join("skill.json"), json).map_err(|e| format!("写入子技能失败: {e}"))?;
    fs::write(child_dir.join("SKILL.md"), render_skill_markdown(&pkg))
        .map_err(|e| format!("写入子技能说明失败: {e}"))?;

    Ok(ExtractSubskillResult {
        child_dir: child_dir.to_string_lossy().into_owned(),
        child_id,
        child_name,
        inputs: child_inputs,
        outputs: child_outputs,
    })
}
