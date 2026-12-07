mod commands;
mod recorder;
mod replayer;
mod state;
mod tray;

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::commands::{
    abort_replay, cancel_sensevoice_install, clear_step_patch, compile_skill,
    create_blank_workflow, delete_skill, export_skill_package, extract_subskill, get_asr_status,
    get_hotkey_statuses, get_mcp_server_info, get_runtime_status, get_skill_patches,
    get_skills_dir, hide_launcher, import_skill_package, install_sensevoice_asr,
    list_mic_devices, list_skills, load_llm_settings, load_skill, open_launcher, open_main_window,
    open_skill_dir, pick_folder, read_skill_asset, respond_confirmation, respond_human_gate,
    respond_teach, restart_as_admin, retranscribe_skill_audio, save_llm_settings, save_skill,
    set_skill_archived, set_skills_dir, start_recording, start_replay, stop_recording,
    test_mcp_server, test_microphone, validate_workflow_graph,
};
use crate::state::{DesktopState, probe_dir_writable};
use crate::tray::{
    init_global_hotkeys, quit_application, setup_system_tray, should_hide_launcher_on_blur,
};

/// Picks the first guaranteed-writable WebView2 `userDataFolder` for `name`.
///
/// Prefers `DesktopState::data_root/webview` (which is already write-probed and lives outside
/// `src-tauri/` so cache updates never trigger `tauri dev` rebuilds).
fn pick_writable_webview_dir(app: &AppHandle, name: &str) -> Option<PathBuf> {
    let st = app.state::<DesktopState>();
    let mut parents: Vec<PathBuf> = vec![st.data_root.join("webview")];
    if let Ok(local_app) = app.path().app_local_data_dir() {
        parents.push(local_app);
    }
    parents.push(std::env::temp_dir().join("pts-desktop"));

    for parent in parents {
        let candidate = parent.join(format!("wv2-{name}"));
        if probe_dir_writable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn build_main_window(
    app: &AppHandle,
    dir: Option<PathBuf>,
) -> tauri::Result<tauri::WebviewWindow> {
    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("PTS — Products to Skills")
        .inner_size(1160.0, 760.0)
        .min_inner_size(900.0, 600.0)
        .decorations(true)
        .resizable(true)
        .center()
        .visible(true);
    if let Some(d) = dir {
        builder = builder.data_directory(d);
    }
    builder.build()
}

fn build_hud_window(app: &AppHandle, dir: Option<PathBuf>) -> tauri::Result<tauri::WebviewWindow> {
    let mut builder = WebviewWindowBuilder::new(app, "hud", WebviewUrl::App("hud.html".into()))
        .title("PTS HUD")
        .inner_size(420.0, 76.0)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .focused(false)
        .resizable(false)
        .skip_taskbar(true)
        .shadow(false)
        .visible(false);
    if let Some(d) = dir {
        builder = builder.data_directory(d);
    }
    builder.build()
}

fn build_launcher_window(
    app: &AppHandle,
    dir: Option<PathBuf>,
) -> tauri::Result<tauri::WebviewWindow> {
    let mut builder =
        WebviewWindowBuilder::new(app, "launcher", WebviewUrl::App("launcher.html".into()))
            .title("PTS Quick Launcher")
            .inner_size(640.0, 470.0)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .resizable(false)
            .skip_taskbar(true)
            .shadow(false)
            .visible(false);
    if let Some(d) = dir {
        builder = builder.data_directory(d);
    }
    builder.build()
}

pub fn run() {
    pts_win::set_normal_process_priority();

    let state = DesktopState::new();
    let ack_path = state.data_root.join(".elevated-ack");
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let from_task = raw_args.iter().any(|a| a == "--from-scheduled-task");
    let granted_admin = raw_args.iter().any(|a| a == "--granted-admin");
    let skip_auto = raw_args.iter().any(|a| a == "--no-auto-elevate");
    let current_exe_str = std::env::current_exe()
        .ok()
        .map(|p| {
            p.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .to_string()
        })
        .unwrap_or_default();

    let is_elevated = pts_win::process_is_elevated().unwrap_or(false);
    if is_elevated {
        if from_task {
            pts_win::write_elevated_launch_ack(&ack_path);
        }
        let mut settings = state.load_settings();
        let mut changed = false;
        if granted_admin || !settings.initial_admin_prompted {
            if !settings.initial_admin_prompted {
                settings.initial_admin_prompted = true;
                changed = true;
            }
            if !settings.prefer_admin_launch {
                settings.prefer_admin_launch = true;
                changed = true;
            }
        }
        if settings.prefer_admin_launch
            && !current_exe_str.is_empty()
            && !settings
                .elevated_task_exe
                .eq_ignore_ascii_case(&current_exe_str)
        {
            if pts_win::register_elevated_scheduled_task(std::path::Path::new(&current_exe_str))
                .is_ok()
            {
                settings.elevated_task_exe = current_exe_str.clone();
                changed = true;
            }
        }
        if changed {
            let _ = state.save_settings(&settings);
        }
    } else if !cfg!(debug_assertions) && !skip_auto && !from_task {
        let mut settings = state.load_settings();
        if settings.prefer_admin_launch
            && !current_exe_str.is_empty()
            && settings
                .elevated_task_exe
                .eq_ignore_ascii_case(&current_exe_str)
        {
            if pts_win::run_elevated_scheduled_task_and_wait_ack(&ack_path, 2600) {
                return;
            }
        }

        let moved_while_preferring_admin = settings.prefer_admin_launch
            && !current_exe_str.is_empty()
            && !settings
                .elevated_task_exe
                .eq_ignore_ascii_case(&current_exe_str);
        if !settings.initial_admin_prompted || moved_while_preferring_admin {
            settings.initial_admin_prompted = true;
            if moved_while_preferring_admin {
                settings.prefer_admin_launch = false;
                settings.elevated_task_exe.clear();
            }
            let _ = state.save_settings(&settings);
            if pts_win::relaunch_as_admin_with_extra_args(&["--granted-admin"]).is_ok() {
                return;
            }
        }
    }

    tauri::Builder::default()
        .manage(state)
        .on_window_event(|window, event| match window.label() {
            "main" => {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let app = window.app_handle();
                    let st = app.state::<DesktopState>();
                    let quitting = st.quitting.load(Ordering::SeqCst);
                    let to_tray = st.load_settings().minimize_to_tray;
                    if !quitting && to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    } else if !quitting {
                        api.prevent_close();
                        quit_application(app);
                    }
                }
            }
            "launcher" => match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                WindowEvent::Focused(false) => {
                    if should_hide_launcher_on_blur(window.app_handle()) {
                        let _ = window.hide();
                    }
                }
                _ => {}
            },
            _ => {}
        })
        .setup(|app| {
            let handle = app.handle();
            let pid = std::process::id();

            // Isolate WebView2 userDataFolder per window so `main`, transparent `hud`, and
            // transparent `launcher` never collide with HRESULT 0x800700AA (ERROR_BUSY).
            let main_dir = pick_writable_webview_dir(handle, "main");
            if let Err(first_err) = build_main_window(handle, main_dir.clone()) {
                eprintln!(
                    "[pts-desktop] primary main webview init failed ({:?}): {first_err}; retrying with per-PID dir",
                    main_dir
                );
                let fallback = pick_writable_webview_dir(handle, &format!("main-{pid}"));
                build_main_window(handle, fallback)?;
            }

            let hud_dir = pick_writable_webview_dir(handle, "hud");
            if let Err(hud_err) = build_hud_window(handle, hud_dir.clone()) {
                eprintln!(
                    "[pts-desktop] primary hud webview init failed ({:?}): {hud_err}; retrying with per-PID dir",
                    hud_dir
                );
                let fallback = pick_writable_webview_dir(handle, &format!("hud-{pid}"));
                if let Err(e2) = build_hud_window(handle, fallback) {
                    eprintln!("[pts-desktop] hud window disabled due to error: {e2}");
                }
            }

            let launcher_dir = pick_writable_webview_dir(handle, "launcher");
            if let Err(l_err) = build_launcher_window(handle, launcher_dir.clone()) {
                eprintln!(
                    "[pts-desktop] primary launcher webview init failed ({:?}): {l_err}; retrying with per-PID dir",
                    launcher_dir
                );
                let fallback = pick_writable_webview_dir(handle, &format!("launcher-{pid}"));
                if let Err(e2) = build_launcher_window(handle, fallback) {
                    eprintln!("[pts-desktop] launcher window disabled due to error: {e2}");
                }
            }

            if let Err(e) = setup_system_tray(handle) {
                eprintln!("[pts-desktop] system tray setup warning: {e}");
            }
            let hk_results = init_global_hotkeys(handle);
            for res in hk_results {
                if let Some(err) = res.error {
                    eprintln!("[pts-desktop] hotkey slot {} warning: {err}", res.id);
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_skills,
            load_skill,
            save_skill,
            create_blank_workflow,
            validate_workflow_graph,
            get_skill_patches,
            clear_step_patch,
            delete_skill,
            set_skill_archived,
            read_skill_asset,
            start_recording,
            stop_recording,
            get_asr_status,
            get_runtime_status,
            restart_as_admin,
            get_skills_dir,
            set_skills_dir,
            pick_folder,
            compile_skill,
            start_replay,
            respond_confirmation,
            respond_teach,
            respond_human_gate,
            abort_replay,
            extract_subskill,
            load_llm_settings,
            save_llm_settings,
            open_launcher,
            hide_launcher,
            open_main_window,
            get_hotkey_statuses,
            get_mcp_server_info,
            test_mcp_server,
            open_skill_dir,
            export_skill_package,
            import_skill_package,
            install_sensevoice_asr,
            cancel_sensevoice_install,
            retranscribe_skill_audio,
            list_mic_devices,
            test_microphone,
        ])
        .run(tauri::generate_context!())
        .expect("error while running PTS desktop application");
}
