use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use pts_win::{GlobalHotkeyManager, HotkeyBindResult};
use tauri::menu::MenuBuilder;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};

use crate::recorder::start_recording_session;
use crate::state::DesktopState;

pub const HOTKEY_ID_LAUNCHER: i32 = 1;
pub const HOTKEY_ID_RECORD: i32 = 2;

const LAUNCHER_BLUR_GRACE: Duration = Duration::from_millis(320);

pub fn show_main_window(app: &AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.unminimize();
        let _ = main.show();
        let _ = main.set_focus();
    }
}

pub fn open_main_and_select(app: &AppHandle, skill_dir: Option<&str>) {
    hide_launcher_window(app);
    show_main_window(app);
    if let Some(dir) = skill_dir.filter(|s| !s.trim().is_empty()) {
        let _ = app.emit("pts-open-skill", dir.to_string());
    }
}

pub fn show_launcher_window(app: &AppHandle) {
    let st = app.state::<DesktopState>();
    let busy = st
        .recorder_stop
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some()
        || st
            .replay_abort
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some();
    if busy {
        return;
    }

    if let Some(launcher) = app.get_webview_window("launcher") {
        if let Ok(Some(monitor)) = launcher.primary_monitor() {
            let work = monitor.work_area();
            let scale = monitor.scale_factor();
            let win_w = (640.0 * scale).round() as i32;
            let x = work.position.x + (work.size.width as i32 - win_w) / 2;
            let y = work.position.y + ((work.size.height as f64) * 0.16).round() as i32;
            let _ = launcher.set_position(PhysicalPosition::new(x, y));
        }
        {
            let mut ts = st
                .launcher_shown_at
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            *ts = Some(Instant::now());
        }
        let _ = launcher.unminimize();
        let _ = launcher.show();
        let _ = launcher.set_focus();
        let _ = app.emit("pts-launcher-opened", ());
    }
}

pub fn hide_launcher_window(app: &AppHandle) {
    if let Some(launcher) = app.get_webview_window("launcher") {
        let _ = launcher.hide();
    }
}

pub fn should_hide_launcher_on_blur(app: &AppHandle) -> bool {
    let st = app.state::<DesktopState>();
    let ts = st
        .launcher_shown_at
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    match *ts {
        Some(shown) => shown.elapsed() >= LAUNCHER_BLUR_GRACE,
        None => true,
    }
}

pub fn toggle_launcher_window(app: &AppHandle) {
    if let Some(launcher) = app.get_webview_window("launcher") {
        if launcher.is_visible().unwrap_or(false) {
            hide_launcher_window(app);
        } else {
            show_launcher_window(app);
        }
    }
}

pub fn toggle_record_from_shortcut(app: &AppHandle) {
    let st = app.state::<DesktopState>();
    {
        let guard = st.recorder_stop.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(flag) = guard.as_ref() {
            flag.store(true, Ordering::SeqCst);
            return;
        }
    }
    {
        let guard = st.replay_abort.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_some() {
            return;
        }
    }
    hide_launcher_window(app);
    let voice_enabled = st.load_settings().voice_enabled;
    if let Err(err) = start_recording_session(app.clone(), None, Some(voice_enabled), None) {
        eprintln!("[pts-tray] shortcut start_recording failed: {err}");
        show_main_window(app);
    }
}

pub fn quit_application(app: &AppHandle) {
    let st = app.state::<DesktopState>();
    st.quitting.store(true, Ordering::SeqCst);
    {
        let guard = st.recorder_stop.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(flag) = guard.as_ref() {
            flag.store(true, Ordering::SeqCst);
        }
    }
    {
        let guard = st.replay_abort.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(flag) = guard.as_ref() {
            flag.store(true, Ordering::SeqCst);
        }
    }
    // Drop global hotkey manager cleanly so Win32 hotkeys are unregistered before exit.
    {
        let mut hk = st.hotkey_manager.lock().unwrap_or_else(|p| p.into_inner());
        *hk = None;
    }
    app.exit(0);
}

pub fn setup_system_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .text("tray_launcher", "打开快速启动器")
        .text("tray_record", "开始 / 停止演示录制")
        .text("tray_show", "显示 PTS 主工作台")
        .separator()
        .text("tray_quit", "退出 PTS")
        .build()?;

    let mut builder = TrayIconBuilder::with_id("pts-tray")
        .tooltip("PTS — Products to Skills")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app_handle, event| match event.id().as_ref() {
            "tray_launcher" => show_launcher_window(app_handle),
            "tray_record" => toggle_record_from_shortcut(app_handle),
            "tray_show" => show_main_window(app_handle),
            "tray_quit" => quit_application(app_handle),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            } else if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    let _tray = builder.build(app)?;
    Ok(())
}

pub fn init_global_hotkeys(app: &AppHandle) -> Vec<HotkeyBindResult> {
    let app_cb = app.clone();
    match GlobalHotkeyManager::start(move |id| match id {
        HOTKEY_ID_LAUNCHER => toggle_launcher_window(&app_cb),
        HOTKEY_ID_RECORD => toggle_record_from_shortcut(&app_cb),
        _ => {}
    }) {
        Ok(mgr) => {
            let st = app.state::<DesktopState>();
            let mut slot = st.hotkey_manager.lock().unwrap_or_else(|p| p.into_inner());
            *slot = Some(mgr);
            drop(slot);
            sync_global_hotkeys(app)
        }
        Err(e) => {
            eprintln!("[pts-tray] GlobalHotkeyManager init failed: {e}");
            Vec::new()
        }
    }
}

pub fn sync_global_hotkeys(app: &AppHandle) -> Vec<HotkeyBindResult> {
    let st = app.state::<DesktopState>();
    let settings = st.load_settings();
    let slot = st.hotkey_manager.lock().unwrap_or_else(|p| p.into_inner());
    let Some(mgr) = slot.as_ref() else {
        return Vec::new();
    };
    let bindings = vec![
        (HOTKEY_ID_LAUNCHER, settings.launcher_hotkey),
        (HOTKEY_ID_RECORD, settings.record_hotkey),
    ];
    let results = mgr.set_bindings(bindings);
    let _ = app.emit("pts-hotkeys-updated", &results);
    results
}
