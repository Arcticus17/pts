use std::collections::HashSet;
use std::path::Path;
use std::thread;
use std::time::Duration;

use pts_core::{AppMatch, PtsError, RectPx};
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GA_ROOT, GWL_EXSTYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SMTO_ABORTIFHUNG, SW_MINIMIZE, SW_RESTORE,
    SW_SHOW, SendMessageTimeoutW, SetForegroundWindow, ShowWindow, ShowWindowAsync, WM_COMMAND,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WindowFromPoint,
};
use windows::core::w;

/// Metadata about a top-level Windows window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub process_name: String,
    pub title: String,
    pub class_name: String,
    pub rect: RectPx,
}

fn read_window_title(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

fn read_window_class(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 256];
        let copied = GetClassNameW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied.max(0) as usize])
    }
}

fn read_process_name(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || size == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&full)
            .to_string()
    }
}

fn build_window_info(hwnd: HWND) -> Option<WindowInfo> {
    unsafe {
        let mut rc = RECT::default();
        if GetWindowRect(hwnd, &mut rc).is_err() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        Some(WindowInfo {
            hwnd: hwnd.0 as isize,
            pid,
            process_name: read_process_name(pid),
            title: read_window_title(hwnd),
            class_name: read_window_class(hwnd),
            rect: RectPx {
                x: rc.left,
                y: rc.top,
                width: rc.right - rc.left,
                height: rc.bottom - rc.top,
            },
        })
    }
}

/// Inspects the root window under screen coordinate `(x, y)`.
pub fn window_at_point(x: i32, y: i32) -> Option<WindowInfo> {
    unsafe {
        let child = WindowFromPoint(POINT { x, y });
        if child.0.is_null() {
            return None;
        }
        let root = GetAncestor(child, GA_ROOT);
        let target = if root.0.is_null() { child } else { root };
        build_window_info(target)
    }
}

/// Returns metadata for the currently focused foreground window.
pub fn foreground_window() -> Option<WindowInfo> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        build_window_info(hwnd)
    }
}

fn process_stem(proc_name: &str) -> String {
    let lower = proc_name.trim().to_ascii_lowercase();
    lower.strip_suffix(".exe").unwrap_or(&lower).to_string()
}

/// Windows Explorer desktop shell hierarchy hosting desktop icons (`Progman` or `WorkerW` ->
/// `SHELLDLL_DefView` -> `SysListView32`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopShellWindows {
    pub host_hwnd: isize,
    pub def_view_hwnd: isize,
    pub list_view_hwnd: isize,
}

/// Returns `true` when `class_name` / `title` represents the Windows Desktop shell surface
/// (`Progman`, `WorkerW`, or `Program Manager`), not a normal File Explorer window.
pub fn is_desktop_class_or_title(class_name: &str, title: &str) -> bool {
    class_name.eq_ignore_ascii_case("Progman")
        || class_name.eq_ignore_ascii_case("WorkerW")
        || class_name.eq_ignore_ascii_case("SysListView32")
        || class_name.eq_ignore_ascii_case("SHELLDLL_DefView")
        || title.eq_ignore_ascii_case("Program Manager")
        || title.eq_ignore_ascii_case("FolderView")
}

/// Returns `true` when `app` targets the Windows Desktop icon surface.
pub fn is_desktop_app(app: &AppMatch) -> bool {
    let cls = app.class_name.as_deref().unwrap_or("");
    let title = app.title_pattern.as_deref().unwrap_or("");
    if is_desktop_class_or_title(cls, title) {
        return true;
    }
    app.process.eq_ignore_ascii_case("explorer.exe") && cls.is_empty() && title.is_empty()
}

/// Returns `true` when DWM marks `hwnd` as cloaked (suspended UWP/WinUI flyout such as closed
/// `SearchHost.exe` / `StartMenuExperienceHost.exe`, or a window on another virtual desktop).
pub fn is_window_cloaked(hwnd_raw: isize) -> bool {
    unsafe {
        let mut cloaked: u32 = 0;
        let hr = DwmGetWindowAttribute(
            HWND(hwnd_raw as *mut _),
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        hr.is_ok() && cloaked != 0
    }
}

/// Returns `true` when `process_name` is the Windows 10/11 Search or Start Menu shell flyout.
pub fn is_windows_search_process(process_name: &str) -> bool {
    matches!(
        process_name.trim().to_ascii_lowercase().as_str(),
        "searchhost.exe" | "searchapp.exe" | "startmenuexperiencehost.exe"
    )
}

/// Returns `true` when `app` targets the Windows 10/11 Search or Start Menu flyout.
pub fn is_windows_search_app(app: &AppMatch) -> bool {
    is_windows_search_process(&app.process)
}

/// Returns the open, uncloaked Windows Search / Start flyout if it is currently open on screen.
pub fn open_windows_search_window() -> Option<WindowInfo> {
    if let Some(fg) = foreground_window() {
        let hwnd = HWND(fg.hwnd as *mut _);
        let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
        if visible
            && !is_window_cloaked(fg.hwnd)
            && is_windows_search_process(&fg.process_name)
            && fg.rect.width >= 200
            && fg.rect.height >= 150
        {
            return Some(fg);
        }
    }

    // If our own non-activating HUD or transient focus slightly shifted foreground while
    // `SearchHost.exe` (`Windows.UI.Core.CoreWindow`) is still visibly open & uncloaked, detect it
    // via `FindWindowExW` across immersive window bands.
    unsafe {
        let mut cur = HWND::default();
        while let Ok(next) = FindWindowExW(HWND::default(), cur, w!("Windows.UI.Core.CoreWindow"), None)
        {
            if next.0.is_null() {
                break;
            }
            cur = next;
            if !IsWindowVisible(cur).as_bool() || is_window_cloaked(cur.0 as isize) {
                continue;
            }
            if let Some(info) = build_window_info(cur) {
                if is_windows_search_process(&info.process_name)
                    && info.rect.width >= 200
                    && info.rect.height >= 150
                {
                    return Some(info);
                }
            }
        }
    }
    None
}

/// Collects top-level candidate `HWND`s across both standard desktop bands (`EnumWindows`) and
/// immersive UWP bands (`GetForegroundWindow` + `FindWindowExW` for `Windows.UI.Core.CoreWindow`),
/// deduplicating handles so shells like `SearchHost.exe` and `StartMenuExperienceHost.exe` are
/// reliably discoverable.
fn collect_candidate_top_windows() -> Vec<HWND> {
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam.0 as *mut Vec<HWND>);
        list.push(hwnd);
        BOOL(1)
    }

    let mut out: Vec<HWND> = Vec::new();
    let mut seen: HashSet<isize> = HashSet::new();
    let mut push_unique = |h: HWND| {
        if !h.0.is_null() && seen.insert(h.0 as isize) {
            out.push(h);
        }
    };

    unsafe {
        push_unique(GetForegroundWindow());

        let mut enum_list: Vec<HWND> = Vec::new();
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM(&mut enum_list as *mut Vec<HWND> as isize),
        );
        for h in enum_list {
            push_unique(h);
            // Windowed UWP apps wrap their `Windows.UI.Core.CoreWindow` inside `ApplicationFrameWindow`.
            if read_window_class(h).eq_ignore_ascii_case("ApplicationFrameWindow") {
                if let Ok(core) = FindWindowExW(h, None, w!("Windows.UI.Core.CoreWindow"), None) {
                    push_unique(core);
                }
            }
        }

        // Immersive shell flyouts (`SearchHost.exe`, `StartMenuExperienceHost.exe`) live in
        // `ZBID_IMMERSIVE_*` bands skipped by `EnumWindows`, so enumerate them explicitly.
        let mut cur = HWND::default();
        while let Ok(next) =
            FindWindowExW(HWND::default(), cur, w!("Windows.UI.Core.CoreWindow"), None)
        {
            if next.0.is_null() {
                break;
            }
            cur = next;
            push_unique(cur);
        }
    }

    out
}

/// Captures the set of currently visible, uncloaked top-level window handles before a launch
/// click so post-launch polling can distinguish newly spawned windows from pre-existing background windows.
pub fn snapshot_visible_hwnds() -> HashSet<isize> {
    let mut set = HashSet::new();
    for hwnd in collect_candidate_top_windows() {
        let raw = hwnd.0 as isize;
        let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
        if visible && !is_window_cloaked(raw) {
            set.insert(raw);
        }
    }
    set
}

/// Returns `true` when `win` is the Windows Desktop host or taskbar shell surface.
pub fn is_desktop_window(win: &WindowInfo) -> bool {
    is_desktop_class_or_title(&win.class_name, &win.title)
        || win.class_name.eq_ignore_ascii_case("Shell_TrayWnd")
        || win.class_name.eq_ignore_ascii_case("Shell_SecondaryTrayWnd")
}

/// Locates the live Windows Desktop `SHELLDLL_DefView` and `SysListView32` icon listview,
/// working reliably on both standard Windows 10/11 (`Progman`) and Wallpaper Engine / slideshow
/// setups where Explorer reparents `SHELLDLL_DefView` under a sibling `WorkerW` window.
pub fn find_desktop_shell_windows() -> Option<DesktopShellWindows> {
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            if !progman.0.is_null() {
                if let Ok(def_view) =
                    FindWindowExW(progman, None, w!("SHELLDLL_DefView"), None)
                {
                    if !def_view.0.is_null() {
                        if let Ok(lv) = FindWindowExW(def_view, None, w!("SysListView32"), None) {
                            if !lv.0.is_null() {
                                return Some(DesktopShellWindows {
                                    host_hwnd: progman.0 as isize,
                                    def_view_hwnd: def_view.0 as isize,
                                    list_view_hwnd: lv.0 as isize,
                                });
                            }
                        }
                    }
                }
            }
        }

        unsafe extern "system" fn enum_worker(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let slot = &mut *(lparam.0 as *mut Option<DesktopShellWindows>);
            if let Ok(def_view) = FindWindowExW(hwnd, None, w!("SHELLDLL_DefView"), None) {
                if !def_view.0.is_null() {
                    if let Ok(lv) = FindWindowExW(def_view, None, w!("SysListView32"), None) {
                        if !lv.0.is_null() {
                            *slot = Some(DesktopShellWindows {
                                host_hwnd: hwnd.0 as isize,
                                def_view_hwnd: def_view.0 as isize,
                                list_view_hwnd: lv.0 as isize,
                            });
                            return BOOL(0);
                        }
                    }
                }
            }
            BOOL(1)
        }

        let mut found: Option<DesktopShellWindows> = None;
        let _ = EnumWindows(
            Some(enum_worker),
            LPARAM(&mut found as *mut Option<DesktopShellWindows> as isize),
        );
        found
    }
}

/// Idempotently reveals the Windows Desktop by minimizing covering normal windows while leaving
/// the PTS HUD (`self_pid`), taskbar, desktop shell, and click-through overlays untouched.
pub fn reveal_desktop_if_needed() {
    unsafe {
        let self_pid = std::process::id();

        // First invoke Shell's idempotent IDM_MINIMIZEALL (419), which never toggles back up.
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
            if !tray.0.is_null() {
                let _ = SendMessageTimeoutW(
                    tray,
                    WM_COMMAND,
                    WPARAM(419),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    500,
                    None,
                );
            }
        }

        // Also minimize any remaining visible normal top-level windows (e.g. borderless Electron /
        // terminal windows that ignore WM_COMMAND 419).
        unsafe extern "system" fn enum_all(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let list = &mut *(lparam.0 as *mut Vec<HWND>);
            list.push(hwnd);
            BOOL(1)
        }
        let mut hwnds: Vec<HWND> = Vec::new();
        let _ = EnumWindows(Some(enum_all), LPARAM(&mut hwnds as *mut Vec<HWND> as isize));

        let mut minimized_any = false;
        for hwnd in hwnds {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                continue;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == self_pid {
                continue;
            }
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex & (WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0))
                != 0
            {
                continue;
            }
            let cls = read_window_class(hwnd);
            let title = read_window_title(hwnd);
            if title.is_empty()
                || is_desktop_class_or_title(&cls, &title)
                || cls.eq_ignore_ascii_case("Shell_TrayWnd")
                || cls.eq_ignore_ascii_case("Shell_SecondaryTrayWnd")
                || cls.eq_ignore_ascii_case("ApplicationFrameWindow") && title.eq_ignore_ascii_case("Program Manager")
            {
                continue;
            }
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok() {
                let w = rc.right - rc.left;
                let h = rc.bottom - rc.top;
                if w >= 200 && h >= 150 {
                    let _ = ShowWindowAsync(hwnd, SW_MINIMIZE);
                    minimized_any = true;
                }
            }
        }

        if minimized_any {
            thread::sleep(Duration::from_millis(220));
        } else {
            thread::sleep(Duration::from_millis(120));
        }
    }
}

/// Enumerates top-level windows and finds the best match for `app`.
///
/// Supports visible windows, minimized (`IsIconic`) windows, Windows Desktop (`Progman`/`WorkerW`
/// with `SHELLDLL_DefView`), elevated windows whose process name could not be queried (matched
/// via class + title), and hidden-to-tray Electron main windows.
pub fn find_window_by_app(app: &AppMatch) -> Option<WindowInfo> {
    if is_desktop_app(app) {
        if let Some(shell) = find_desktop_shell_windows() {
            if let Some(mut info) = build_window_info(HWND(shell.host_hwnd as *mut _)) {
                if info.process_name.is_empty() {
                    info.process_name = "explorer.exe".into();
                }
                return Some(info);
            }
        }
    }
    let hwnds = collect_candidate_top_windows();

    let self_pid = std::process::id();
    let app_stem = process_stem(&app.process);
    let mut best: Option<(u32, WindowInfo)> = None;

    for hwnd in hwnds {
        let iconic = unsafe { IsIconic(hwnd).as_bool() };
        let visible = unsafe { IsWindowVisible(hwnd).as_bool() };
        let cloaked = is_window_cloaked(hwnd.0 as isize);
        if cloaked {
            continue;
        }
        let Some(info) = build_window_info(hwnd) else {
            continue;
        };
        if info.pid == self_pid {
            continue;
        }

        let proc_matched = !info.process_name.is_empty()
            && info.process_name.eq_ignore_ascii_case(&app.process);
        let class_matched = app
            .class_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .is_some_and(|c| info.class_name.eq_ignore_ascii_case(c));
        let title_lower = info.title.to_lowercase();
        let pattern_lower = app
            .title_pattern
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let title_exact = pattern_lower
            .as_deref()
            .is_some_and(|p| !p.is_empty() && title_lower == p);
        let title_contains = pattern_lower
            .as_deref()
            .is_some_and(|p| !p.is_empty() && title_lower.contains(p));
        let title_has_stem = !app_stem.is_empty()
            && app_stem.len() >= 3
            && title_lower.contains(&app_stem);

        if !proc_matched {
            // Non-elevated PTS cannot open elevated process image names (`info.process_name == ""`):
            // allow matching by title/class so elevated Electron/IDE windows can still be found.
            let elevated_fallback = info.process_name.is_empty()
                && !info.title.is_empty()
                && (title_exact || title_contains || (class_matched && title_has_stem));
            if !elevated_fallback {
                continue;
            }
        }

        // Hidden-to-tray Electron/WeChat windows have `!visible && !iconic`: only accept genuine
        // main windows (matching class, non-empty title, real window dimensions), never UWP CoreWindows
        // like closed `SearchHost.exe` which can only be opened via `Win+S`.
        let is_uwp_core_window = info.class_name.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
            || is_windows_search_process(&info.process_name);
        let is_hidden_tray_main = !visible
            && !iconic
            && !is_uwp_core_window
            && proc_matched
            && class_matched
            && !info.title.is_empty()
            && info.rect.width >= 200
            && info.rect.height >= 150;

        if !visible && !iconic && !is_hidden_tray_main {
            continue;
        }
        if visible && !iconic && (info.rect.width <= 0 || info.rect.height <= 0) {
            continue;
        }

        let mut score = if proc_matched { 20u32 } else { 10u32 };
        if class_matched {
            score += 50;
        }
        if title_exact {
            score += 40;
        } else if title_contains {
            score += 25;
        } else if title_has_stem {
            score += 15;
        } else if !info.title.is_empty() {
            score += 5;
        }

        if visible && !iconic {
            score += 15;
        } else if iconic {
            score += 10;
        }
        // Prefer real-sized windows over tiny helper/hidden Chromium windows.
        if info.rect.width >= 300 && info.rect.height >= 200 {
            score += 5;
        }

        if best.as_ref().is_none_or(|(best_score, _)| score > *best_score) {
            best = Some((score, info));
        }
    }

    best.map(|(_, info)| info)
}

/// Restores (if minimized or hidden to tray) and brings `hwnd` to the foreground.
pub fn focus_window(hwnd_raw: isize) -> Result<(), PtsError> {
    let hwnd = HWND(hwnd_raw as *mut _);
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            std::thread::sleep(std::time::Duration::from_millis(80));
        } else if !IsWindowVisible(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
        if !SetForegroundWindow(hwnd).as_bool() {
            return Err(PtsError::CaptureFailed(format!(
                "SetForegroundWindow failed for hwnd={hwnd_raw}"
            )));
        }
    }
    Ok(())
}
