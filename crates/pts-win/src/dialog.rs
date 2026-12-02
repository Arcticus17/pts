use std::path::{Path, PathBuf};
use std::thread;

use pts_core::PtsError;
use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST,
    FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, HRESULT, w};

/// Relaunches the current executable with Administrator privileges via Windows UAC (`runas`),
/// appending `extra_args` so the elevated instance knows elevation was explicitly approved.
pub fn relaunch_as_admin_with_extra_args(extra_args: &[&str]) -> Result<(), PtsError> {
    let exe = std::env::current_exe()
        .map_err(|e| PtsError::CaptureFailed(format!("current_exe failed: {e}")))?;
    let cwd = std::env::current_dir().ok();
    let mut parts: Vec<String> = std::env::args()
        .skip(1)
        .filter(|a| a != "--no-auto-elevate" && a != "--from-scheduled-task")
        .collect();
    for extra in extra_args {
        if !parts.iter().any(|p| p == extra) {
            parts.push((*extra).to_string());
        }
    }
    let args: String = parts
        .into_iter()
        .map(|a| {
            if a.contains(' ') {
                format!("\"{a}\"")
            } else {
                a
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    let exe_h = HSTRING::from(exe.as_os_str());
    let args_h = HSTRING::from(&args);
    let cwd_h = cwd.as_ref().map(|d| HSTRING::from(d.as_os_str()));

    let rc = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            &exe_h,
            if args.is_empty() {
                windows::core::PCWSTR::null()
            } else {
                windows::core::PCWSTR(args_h.as_ptr())
            },
            match &cwd_h {
                Some(h) => windows::core::PCWSTR(h.as_ptr()),
                None => windows::core::PCWSTR::null(),
            },
            SW_SHOWNORMAL,
        )
    };
    if (rc.0 as isize) <= 32 {
        return Err(PtsError::AbortedByUser(format!(
            "管理员提权启动未完成或被取消 (code={})",
            rc.0 as isize
        )));
    }
    Ok(())
}

/// Relaunches the current executable with Administrator privileges via Windows UAC (`runas`).
///
/// Returns `Ok(())` if Windows accepted the elevation launch (the caller should exit the
/// current non-elevated instance cleanly), or `Err(...)` if the user cancelled UAC or launch failed.
pub fn relaunch_as_admin() -> Result<(), PtsError> {
    relaunch_as_admin_with_extra_args(&["--granted-admin"])
}

/// Opens a native Windows Explorer folder picker dialog (`IFileOpenDialog` + `FOS_PICKFOLDERS`).
///
/// Runs on a dedicated STA COM thread so it never conflicts with the caller's COM apartment.
/// Returns `Ok(Some(path))` if the user chose a directory, or `Ok(None)` if cancelled.
pub fn pick_folder_dialog(
    title: &str,
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, PtsError> {
    let title_owned = title.to_string();
    let init_owned = initial_dir.map(Path::to_path_buf);

    let handle = thread::Builder::new()
        .name("pts-folder-dialog".into())
        .spawn(move || unsafe { run_dialog_sta(&title_owned, init_owned.as_deref()) })
        .map_err(|e| PtsError::CaptureFailed(format!("failed to spawn folder dialog: {e}")))?;

    handle
        .join()
        .map_err(|_| PtsError::CaptureFailed("folder dialog thread panicked".into()))?
}

unsafe fn run_dialog_sta(
    title: &str,
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, PtsError> {
    let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    let did_init = hr.is_ok();

    let result = (|| -> Result<Option<PathBuf>, PtsError> {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|e| {
                PtsError::CaptureFailed(format!("CoCreateInstance(FileOpenDialog) failed: {e}"))
            })?;

        let opts = dialog
            .GetOptions()
            .map_err(|e| PtsError::CaptureFailed(format!("GetOptions failed: {e}")))?;
        dialog
            .SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
            .map_err(|e| PtsError::CaptureFailed(format!("SetOptions failed: {e}")))?;

        let title_h = HSTRING::from(title);
        let _ = dialog.SetTitle(&title_h);

        if let Some(dir) = initial_dir.filter(|p| p.is_dir()) {
            let dir_h = HSTRING::from(dir.as_os_str());
            if let Ok(folder_item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&dir_h, None) {
                let _ = dialog.SetFolder(&folder_item);
            }
        }

        match dialog.Show(None) {
            Ok(()) => {}
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => return Ok(None),
            Err(e) => {
                return Err(PtsError::CaptureFailed(format!(
                    "FileOpenDialog::Show failed: {e}"
                )));
            }
        }

        let item = dialog
            .GetResult()
            .map_err(|e| PtsError::CaptureFailed(format!("GetResult failed: {e}")))?;
        let raw_path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| PtsError::CaptureFailed(format!("GetDisplayName failed: {e}")))?;
        let path_str = raw_path
            .to_string()
            .map_err(|e| PtsError::CaptureFailed(format!("UTF-16 path decode failed: {e}")))?;
        CoTaskMemFree(Some(raw_path.0 as *const _));

        Ok(Some(PathBuf::from(path_str)))
    })();

    if did_init {
        CoUninitialize();
    }
    result
}

/// Opens a native Windows Save File dialog filtered to `*.skill` archives.
pub fn pick_save_skill_dialog(
    title: &str,
    default_filename: &str,
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, PtsError> {
    let title_owned = title.to_string();
    let default_owned = default_filename.to_string();
    let init_owned = initial_dir.map(Path::to_path_buf);

    let handle = thread::Builder::new()
        .name("pts-save-skill-dialog".into())
        .spawn(move || unsafe {
            run_save_skill_sta(&title_owned, &default_owned, init_owned.as_deref())
        })
        .map_err(|e| PtsError::CaptureFailed(format!("failed to spawn save dialog: {e}")))?;

    handle
        .join()
        .map_err(|_| PtsError::CaptureFailed("save dialog thread panicked".into()))?
}

unsafe fn run_save_skill_sta(
    title: &str,
    default_filename: &str,
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, PtsError> {
    let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    let did_init = hr.is_ok();

    let result = (|| -> Result<Option<PathBuf>, PtsError> {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).map_err(|e| {
                PtsError::CaptureFailed(format!("CoCreateInstance(FileSaveDialog) failed: {e}"))
            })?;

        let opts = dialog
            .GetOptions()
            .map_err(|e| PtsError::CaptureFailed(format!("GetOptions failed: {e}")))?;
        dialog
            .SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST)
            .map_err(|e| PtsError::CaptureFailed(format!("SetOptions failed: {e}")))?;

        let filter = [COMDLG_FILTERSPEC {
            pszName: w!("PTS 技能包 (*.skill)"),
            pszSpec: w!("*.skill"),
        }];
        let _ = dialog.SetFileTypes(&filter);
        let _ = dialog.SetFileTypeIndex(1);
        let _ = dialog.SetDefaultExtension(w!("skill"));

        let title_h = HSTRING::from(title);
        let _ = dialog.SetTitle(&title_h);
        let file_h = HSTRING::from(default_filename);
        let _ = dialog.SetFileName(&file_h);

        if let Some(dir) = initial_dir.filter(|p| p.is_dir()) {
            let dir_h = HSTRING::from(dir.as_os_str());
            if let Ok(folder_item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&dir_h, None) {
                let _ = dialog.SetFolder(&folder_item);
            }
        }

        match dialog.Show(None) {
            Ok(()) => {}
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => return Ok(None),
            Err(e) => {
                return Err(PtsError::CaptureFailed(format!(
                    "FileSaveDialog::Show failed: {e}"
                )));
            }
        }

        let item = dialog
            .GetResult()
            .map_err(|e| PtsError::CaptureFailed(format!("GetResult failed: {e}")))?;
        let raw_path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| PtsError::CaptureFailed(format!("GetDisplayName failed: {e}")))?;
        let path_str = raw_path
            .to_string()
            .map_err(|e| PtsError::CaptureFailed(format!("UTF-16 path decode failed: {e}")))?;
        CoTaskMemFree(Some(raw_path.0 as *const _));

        let mut out = PathBuf::from(path_str);
        if out.extension().is_none() {
            out.set_extension("skill");
        }
        Ok(Some(out))
    })();

    if did_init {
        CoUninitialize();
    }
    result
}

/// Opens a native Windows Open File dialog filtered to `*.skill` archives.
pub fn pick_open_skill_dialog(
    title: &str,
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, PtsError> {
    let title_owned = title.to_string();
    let init_owned = initial_dir.map(Path::to_path_buf);

    let handle = thread::Builder::new()
        .name("pts-open-skill-dialog".into())
        .spawn(move || unsafe { run_open_skill_sta(&title_owned, init_owned.as_deref()) })
        .map_err(|e| PtsError::CaptureFailed(format!("failed to spawn open dialog: {e}")))?;

    handle
        .join()
        .map_err(|_| PtsError::CaptureFailed("open dialog thread panicked".into()))?
}

unsafe fn run_open_skill_sta(
    title: &str,
    initial_dir: Option<&Path>,
) -> Result<Option<PathBuf>, PtsError> {
    let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    let did_init = hr.is_ok();

    let result = (|| -> Result<Option<PathBuf>, PtsError> {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).map_err(|e| {
                PtsError::CaptureFailed(format!("CoCreateInstance(FileOpenDialog) failed: {e}"))
            })?;

        let opts = dialog
            .GetOptions()
            .map_err(|e| PtsError::CaptureFailed(format!("GetOptions failed: {e}")))?;
        dialog
            .SetOptions(opts | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST)
            .map_err(|e| PtsError::CaptureFailed(format!("SetOptions failed: {e}")))?;

        let filter = [COMDLG_FILTERSPEC {
            pszName: w!("PTS 技能包 (*.skill)"),
            pszSpec: w!("*.skill"),
        }];
        let _ = dialog.SetFileTypes(&filter);
        let _ = dialog.SetFileTypeIndex(1);

        let title_h = HSTRING::from(title);
        let _ = dialog.SetTitle(&title_h);

        if let Some(dir) = initial_dir.filter(|p| p.is_dir()) {
            let dir_h = HSTRING::from(dir.as_os_str());
            if let Ok(folder_item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&dir_h, None) {
                let _ = dialog.SetFolder(&folder_item);
            }
        }

        match dialog.Show(None) {
            Ok(()) => {}
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => return Ok(None),
            Err(e) => {
                return Err(PtsError::CaptureFailed(format!(
                    "FileOpenDialog::Show failed: {e}"
                )));
            }
        }

        let item = dialog
            .GetResult()
            .map_err(|e| PtsError::CaptureFailed(format!("GetResult failed: {e}")))?;
        let raw_path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| PtsError::CaptureFailed(format!("GetDisplayName failed: {e}")))?;
        let path_str = raw_path
            .to_string()
            .map_err(|e| PtsError::CaptureFailed(format!("UTF-16 path decode failed: {e}")))?;
        CoTaskMemFree(Some(raw_path.0 as *const _));

        Ok(Some(PathBuf::from(path_str)))
    })();

    if did_init {
        CoUninitialize();
    }
    result
}
