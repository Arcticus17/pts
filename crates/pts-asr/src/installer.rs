use std::fs::{self, File};
use std::io::BufWriter;
#[cfg(windows)]
use std::io::Write;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pts_core::PtsError;
use serde::{Deserialize, Serialize};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const SENSEVOICE_HF_REPO: &str = "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17";
const SHERPA_LATEST_API: &str = "https://api.github.com/repos/k2-fsa/sherpa-onnx/releases/latest";

/// Download mirror strategy for the on-demand SenseVoice + Sherpa-ONNX installer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallMirror {
    CnMirror,
    Official,
}

impl InstallMirror {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "official" | "github" | "hf" | "direct" => Self::Official,
            _ => Self::CnMirror,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CnMirror => "国内镜像加速 (hf-mirror / gh-proxy)",
            Self::Official => "官方直连 (HuggingFace / GitHub)",
        }
    }
}

/// Real-time progress snapshot emitted during one-click SenseVoice installation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallProgress {
    pub stage: String,
    pub message: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub overall_percent: u8,
    pub done: bool,
}

/// Final installation summary returned once SenseVoice model & runner are verified on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallOutcome {
    pub model_dir: String,
    pub sherpa_binary: String,
    pub downloaded_model: bool,
    pub downloaded_runner: bool,
    pub mirror_used: String,
}

/// Builds prioritized download URLs for an individual file in the SenseVoice HuggingFace repo.
pub fn model_file_candidate_urls(filename: &str, mirror: InstallMirror) -> Vec<String> {
    let mut urls = Vec::new();
    if let Ok(custom_base) = std::env::var("PTS_ASR_MODEL_BASE_URL") {
        let base = custom_base.trim().trim_end_matches('/');
        if !base.is_empty() {
            urls.push(format!("{base}/{filename}"));
        }
    }
    let hf_mirror = format!("https://hf-mirror.com/{SENSEVOICE_HF_REPO}/resolve/main/{filename}");
    let hf_official = format!("https://huggingface.co/{SENSEVOICE_HF_REPO}/resolve/main/{filename}");
    match mirror {
        InstallMirror::CnMirror => {
            urls.push(hf_mirror);
            urls.push(hf_official);
        }
        InstallMirror::Official => {
            urls.push(hf_official);
            urls.push(hf_mirror);
        }
    }
    urls
}

/// Builds prioritized download URLs for a GitHub release asset URL using the chosen mirror mode.
pub fn github_download_candidate_urls(official_url: &str, mirror: InstallMirror) -> Vec<String> {
    let mut urls = Vec::new();
    if let Ok(custom) = std::env::var("PTS_ASR_RUNNER_URL") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            urls.push(trimmed.to_string());
        }
    }
    let gh_proxy = format!("https://gh-proxy.com/{official_url}");
    let gh_fast = format!("https://ghfast.top/{official_url}");
    match mirror {
        InstallMirror::CnMirror => {
            urls.push(gh_proxy);
            urls.push(gh_fast);
            urls.push(official_url.to_string());
        }
        InstallMirror::Official => {
            urls.push(official_url.to_string());
            urls.push(gh_proxy);
        }
    }
    urls
}

/// Resolved GitHub release archive metadata for the Windows x64 `sherpa-onnx` CLI runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SherpaReleaseAsset {
    pub name: String,
    pub url: String,
    pub expected_size: u64,
}

/// Selects the best Windows x64 CLI binary archive from a GitHub `/releases/latest` JSON payload.
///
/// Prefers lightweight `shared-MT-Release-no-tts` builds (~17 MB, dynamic `onnxruntime.dll` shared
/// across binaries with static MSVC CRT) over bulky `static` builds (~250 MB where ONNX Runtime is
/// duplicated into ~20 executables), while excluding SDK-only `-lib` / Debug / JNI / CUDA packs.
pub fn select_sherpa_win_x64_asset(release_json: &str) -> Option<SherpaReleaseAsset> {
    let parsed: serde_json::Value = serde_json::from_str(release_json).ok()?;
    let assets = parsed.get("assets")?.as_array()?;

    let mut best: Option<(i32, SherpaReleaseAsset)> = None;
    for asset in assets {
        let Some(name) = asset.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(url) = asset.get("browser_download_url").and_then(|v| v.as_str()) else {
            continue;
        };
        let expected_size = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
        let lower = name.to_ascii_lowercase();
        if !lower.contains("win-x64") {
            continue;
        }
        if !(lower.ends_with(".tar.bz2") || lower.ends_with(".zip")) {
            continue;
        }
        let excluded = [
            "jni",
            "wasm",
            "cuda",
            "directml",
            "dml",
            "python",
            "dotnet",
            "node",
            "swift",
            "rknn",
            "qnn",
            "debug",
            "relwithdebinfo",
            "-lib.tar.bz2",
            "-lib.zip",
            "-c-api",
        ];
        if excluded.iter().any(|bad| lower.contains(bad)) {
            continue;
        }

        let mut score = 0i32;
        if lower.contains("shared") {
            score += 120;
        } else if lower.contains("static") {
            score += 30;
        }
        if lower.contains("no-tts") {
            score += 45;
        }
        if lower.contains("mt-release") {
            score += 25;
        } else if lower.contains("md-release") {
            score += 15;
        }
        if lower.ends_with(".tar.bz2") {
            score += 5;
        }

        let candidate = SherpaReleaseAsset {
            name: name.to_string(),
            url: url.to_string(),
            expected_size,
        };
        if best.as_ref().is_none_or(|(b, _)| score > *b) {
            best = Some((score, candidate));
        }
    }

    best.map(|(_, asset)| asset)
}

fn collect_dlls_recursive(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_dlls_recursive(&path, out);
        } else if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
        {
            out.push(path);
        }
    }
}

fn find_file_recursive(root: &Path, target_lower: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.eq_ignore_ascii_case(target_lower) {
                    return Some(path);
                }
            }
        } else if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, target_lower) {
                return Some(found);
            }
        }
    }
    None
}

/// Extracts `sherpa-onnx-offline.exe` (and any co-located `*.dll` files) from a `.tar.bz2` or `.zip`
/// archive into `asr_dir` using Windows 10/11 built-in `tar.exe`.
pub fn extract_sherpa_runner(archive_path: &Path, asr_dir: &Path) -> Result<PathBuf, PtsError> {
    fs::create_dir_all(asr_dir)?;
    let staging = asr_dir.join(format!(".extract-staging-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;

    let mut cmd = Command::new("tar.exe");
    cmd.arg("-xf").arg(archive_path).arg("-C").arg(&staging);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd.output().map_err(|e| {
        let _ = fs::remove_dir_all(&staging);
        PtsError::CaptureFailed(format!("无法调用系统 tar.exe 解压推理包: {e}"))
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let _ = fs::remove_dir_all(&staging);
        return Err(PtsError::CaptureFailed(format!(
            "解压 sherpa-onnx 压缩包失败 ({}): {}",
            output.status,
            stderr.trim()
        )));
    }

    let exe_src = find_file_recursive(&staging, "sherpa-onnx-offline.exe").ok_or_else(|| {
        let _ = fs::remove_dir_all(&staging);
        PtsError::CaptureFailed("压缩包中未找到 sherpa-onnx-offline.exe".into())
    })?;

    let dest_exe = asr_dir.join("sherpa-onnx-offline.exe");
    fs::copy(&exe_src, &dest_exe)?;

    // Copy all runtime DLLs (e.g. onnxruntime.dll, sherpa-onnx-c-api.dll) from bin/ or lib/.
    let mut dlls = Vec::new();
    collect_dlls_recursive(&staging, &mut dlls);
    for dll in dlls {
        if let Some(name) = dll.file_name() {
            let _ = fs::copy(&dll, asr_dir.join(name));
        }
    }

    let _ = fs::remove_dir_all(&staging);
    Ok(dest_exe)
}

fn is_valid_file(path: &Path, min_bytes: u64) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= min_bytes)
        .unwrap_or(false)
}

fn is_valid_windows_exe(path: &Path) -> bool {
    if !is_valid_file(path, 16 * 1024) {
        return false;
    }
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    std::io::Read::read_exact(&mut f, &mut magic).is_ok() && magic == *b"MZ"
}

fn download_with_mirrors<F>(
    urls: &[String],
    dest: &Path,
    min_bytes: u64,
    expected_size: Option<u64>,
    cancel_flag: &AtomicBool,
    mut on_chunk: F,
) -> Result<String, PtsError>
where
    F: FnMut(u64, u64),
{
    let mut errors = Vec::new();
    for url in urls {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err(PtsError::AbortedByUser("已取消下载安装".into()));
        }
        match winhttp_download_to_file(
            url,
            dest,
            min_bytes,
            expected_size,
            cancel_flag,
            &mut on_chunk,
        ) {
            Ok(()) => return Ok(url.clone()),
            Err(PtsError::AbortedByUser(msg)) => return Err(PtsError::AbortedByUser(msg)),
            Err(e) => {
                errors.push(format!("{url} -> {e}"));
            }
        }
    }
    Err(PtsError::CaptureFailed(format!(
        "所有镜像下载均失败：\n{}",
        errors.join("\n")
    )))
}

fn discover_sherpa_release_asset(
    mirror: InstallMirror,
    cancel_flag: &AtomicBool,
) -> Result<SherpaReleaseAsset, PtsError> {
    if let Ok(custom) = std::env::var("PTS_ASR_RUNNER_URL") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let name = trimmed
                .rsplit('/')
                .next()
                .unwrap_or("sherpa-onnx-win-x64.tar.bz2")
                .to_string();
            return Ok(SherpaReleaseAsset {
                name,
                url: trimmed.to_string(),
                expected_size: 0,
            });
        }
    }

    let api_candidates = match mirror {
        InstallMirror::CnMirror => vec![
            SHERPA_LATEST_API.to_string(),
            format!("https://gh-proxy.com/{SHERPA_LATEST_API}"),
        ],
        InstallMirror::Official => vec![SHERPA_LATEST_API.to_string()],
    };

    let mut last_err = String::new();
    for api_url in api_candidates {
        if cancel_flag.load(Ordering::SeqCst) {
            return Err(PtsError::AbortedByUser("已取消下载安装".into()));
        }
        match winhttp_get_text(&api_url, 20_000) {
            Ok(json) => {
                if let Some(found) = select_sherpa_win_x64_asset(&json) {
                    return Ok(found);
                }
                last_err = "GitHub Release 中未匹配到 Windows x64 可执行压缩包".into();
            }
            Err(e) => {
                last_err = format!("{api_url} -> {e}");
            }
        }
    }
    Err(PtsError::CaptureFailed(format!(
        "获取 sherpa-onnx 最新版本信息失败：{last_err}"
    )))
}

/// Downloads and installs both the SenseVoice-Small INT8 model (`model.int8.onnx` + `tokens.txt`)
/// and the Windows x64 `sherpa-onnx-offline.exe` runner on demand.
///
/// Automatically skips any component already present and valid on disk. Supports instant
/// cancellation via `cancel_flag` and real-time progress reporting via `on_progress`.
pub fn install_sensevoice_bundle<F>(
    model_dir: &Path,
    asr_dir: &Path,
    mirror: InstallMirror,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<InstallOutcome, PtsError>
where
    F: FnMut(InstallProgress),
{
    fs::create_dir_all(model_dir)?;
    fs::create_dir_all(asr_dir)?;

    on_progress(InstallProgress {
        stage: "checking".into(),
        message: format!("正在检查本地文件（源：{}）…", mirror.label()),
        downloaded_bytes: 0,
        total_bytes: 0,
        percent: 0,
        overall_percent: 2,
        done: false,
    });

    let tokens_path = model_dir.join("tokens.txt");
    let model_path = model_dir.join("model.int8.onnx");
    let existing_fp32 = model_dir.join("model.onnx");
    let sherpa_path = asr_dir.join("sherpa-onnx-offline.exe");

    let mut downloaded_model = false;
    let mut downloaded_runner = false;
    let mut mirror_used = mirror.label().to_string();

    // 1. Download `tokens.txt` (~315 KB)
    if !is_valid_file(&tokens_path, 4_096) {
        let urls = model_file_candidate_urls("tokens.txt", mirror);
        on_progress(InstallProgress {
            stage: "downloading_tokens".into(),
            message: "正在下载 SenseVoice 词表（tokens.txt）…".into(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 0,
            overall_percent: 4,
            done: false,
        });
        let used = download_with_mirrors(
            &urls,
            &tokens_path,
            4_096,
            None,
            cancel_flag,
            |dl, total| {
                let pct = if total > 0 {
                    ((dl * 100) / total).min(100) as u8
                } else {
                    0
                };
                on_progress(InstallProgress {
                    stage: "downloading_tokens".into(),
                    message: "正在下载 SenseVoice 词表（tokens.txt）…".into(),
                    downloaded_bytes: dl,
                    total_bytes: total,
                    percent: pct,
                    overall_percent: 4 + (pct / 33),
                    done: false,
                });
            },
        )?;
        mirror_used = used;
        downloaded_model = true;
    }

    // 2. Download `model.int8.onnx` (~238 MB) unless a complete INT8 or FP32 model already exists.
    if !is_valid_file(&model_path, 200 * 1024 * 1024)
        && !is_valid_file(&existing_fp32, 200 * 1024 * 1024)
    {
        let urls = model_file_candidate_urls("model.int8.onnx", mirror);
        on_progress(InstallProgress {
            stage: "downloading_model".into(),
            message: "正在下载 SenseVoice-Small INT8 离线语音模型（约 238 MB）…".into(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 0,
            overall_percent: 8,
            done: false,
        });
        let used = download_with_mirrors(
            &urls,
            &model_path,
            200 * 1024 * 1024,
            None,
            cancel_flag,
            |dl, total| {
                let pct = if total > 0 {
                    ((dl * 100) / total).min(100) as u8
                } else {
                    0
                };
                let overall = 8 + ((pct as u32 * 67) / 100) as u8;
                let mb_dl = dl as f64 / (1024.0 * 1024.0);
                let msg = if total > 0 {
                    let mb_tot = total as f64 / (1024.0 * 1024.0);
                    format!("正在下载 SenseVoice 离线模型：{mb_dl:.1} / {mb_tot:.1} MB（{pct}%）")
                } else {
                    format!("正在下载 SenseVoice 离线模型：{mb_dl:.1} MB")
                };
                on_progress(InstallProgress {
                    stage: "downloading_model".into(),
                    message: msg,
                    downloaded_bytes: dl,
                    total_bytes: total,
                    percent: pct,
                    overall_percent: overall,
                    done: false,
                });
            },
        )?;
        mirror_used = used;
        downloaded_model = true;
    }

    // 3. Download & extract lightweight Windows x64 `sherpa-onnx-offline.exe` (+ DLLs) if missing.
    // Retries across all mirror URLs if either download is truncated or tar extraction fails.
    if !is_valid_windows_exe(&sherpa_path) {
        on_progress(InstallProgress {
            stage: "discovering_runner".into(),
            message: "正在查询最新轻量 Windows x64 sherpa-onnx 离线推理引擎…".into(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 0,
            overall_percent: 76,
            done: false,
        });
        let asset = discover_sherpa_release_asset(mirror, cancel_flag)?;
        let runner_urls = github_download_candidate_urls(&asset.url, mirror);
        let archive_path = asr_dir.join(&asset.name);
        let expected_size = if asset.expected_size > 0 {
            Some(asset.expected_size)
        } else {
            None
        };

        let mut runner_errors = Vec::new();
        let mut extracted_ok = false;

        for (idx, url) in runner_urls.iter().enumerate() {
            if cancel_flag.load(Ordering::SeqCst) {
                let _ = fs::remove_file(&archive_path);
                return Err(PtsError::AbortedByUser("已取消下载安装".into()));
            }
            let mirror_tag = format!("源 {}/{}", idx + 1, runner_urls.len());
            on_progress(InstallProgress {
                stage: "downloading_runner".into(),
                message: format!("正在下载轻量推理引擎（{}，{mirror_tag}）…", asset.name),
                downloaded_bytes: 0,
                total_bytes: asset.expected_size,
                percent: 0,
                overall_percent: 78,
                done: false,
            });

            let dl_res = winhttp_download_to_file(
                url,
                &archive_path,
                1024 * 1024,
                expected_size,
                cancel_flag,
                &mut |dl, total| {
                    let denom = total.max(asset.expected_size);
                    let pct = if denom > 0 {
                        ((dl * 100) / denom).min(100) as u8
                    } else {
                        0
                    };
                    let overall = 78 + ((pct as u32 * 16) / 100) as u8;
                    let mb_dl = dl as f64 / (1024.0 * 1024.0);
                    let msg = if denom > 0 {
                        let mb_tot = denom as f64 / (1024.0 * 1024.0);
                        format!("正在下载推理引擎（{mirror_tag}）：{mb_dl:.1} / {mb_tot:.1} MB（{pct}%）")
                    } else {
                        format!("正在下载推理引擎（{mirror_tag}）：{mb_dl:.1} MB")
                    };
                    on_progress(InstallProgress {
                        stage: "downloading_runner".into(),
                        message: msg,
                        downloaded_bytes: dl,
                        total_bytes: denom,
                        percent: pct,
                        overall_percent: overall,
                        done: false,
                    });
                },
            );

            match dl_res {
                Err(PtsError::AbortedByUser(msg)) => {
                    let _ = fs::remove_file(&archive_path);
                    return Err(PtsError::AbortedByUser(msg));
                }
                Err(e) => {
                    let _ = fs::remove_file(&archive_path);
                    runner_errors.push(format!("{url} -> {e}"));
                    continue;
                }
                Ok(()) => {}
            }

            if cancel_flag.load(Ordering::SeqCst) {
                let _ = fs::remove_file(&archive_path);
                return Err(PtsError::AbortedByUser("已取消下载安装".into()));
            }

            on_progress(InstallProgress {
                stage: "extracting_runner".into(),
                message: "正在校验并解压 sherpa-onnx-offline.exe 与运行库…".into(),
                downloaded_bytes: 0,
                total_bytes: 0,
                percent: 95,
                overall_percent: 96,
                done: false,
            });
            match extract_sherpa_runner(&archive_path, asr_dir) {
                Ok(_) => {
                    let _ = fs::remove_file(&archive_path);
                    extracted_ok = true;
                    break;
                }
                Err(e) => {
                    let _ = fs::remove_file(&archive_path);
                    runner_errors.push(format!("{url} (解压校验失败) -> {e}"));
                }
            }
        }

        if !extracted_ok {
            return Err(PtsError::CaptureFailed(format!(
                "所有镜像下载/解压 sherpa-onnx 均失败（可切换官方源重试）：\n{}",
                runner_errors.join("\n")
            )));
        }
        downloaded_runner = true;
    }

    on_progress(InstallProgress {
        stage: "completed".into(),
        message: "SenseVoice-Small INT8 离线语音引擎安装完成，现已支持 0-Token 批量转写".into(),
        downloaded_bytes: 0,
        total_bytes: 0,
        percent: 100,
        overall_percent: 100,
        done: true,
    });

    Ok(InstallOutcome {
        model_dir: model_dir.to_string_lossy().into_owned(),
        sherpa_binary: sherpa_path.to_string_lossy().into_owned(),
        downloaded_model,
        downloaded_runner,
        mirror_used,
    })
}

fn parse_http_url(url: &str) -> Result<(bool, String, u16, String), PtsError> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(PtsError::InvalidArgument(format!("不支持的下载协议: {url}")));
    };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>()
                .map_err(|_| PtsError::InvalidArgument(format!("非法端口: {url}")))?,
        ),
        None => (authority.to_string(), if https { 443 } else { 80 }),
    };
    Ok((https, host, port, path))
}

#[cfg(windows)]
fn winhttp_get_text(url: &str, timeout_ms: u32) -> Result<String, PtsError> {
    use std::ffi::c_void;

    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::{HSTRING, PCWSTR};

    let (https, host, port, path) = parse_http_url(url)?;

    unsafe {
        let ua = HSTRING::from("PTS-Installer/0.1");
        let h_session = WinHttpOpen(
            &ua,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err(PtsError::CaptureFailed("WinHttpOpen 失败".into()));
        }
        let t = timeout_ms.min(i32::MAX as u32) as i32;
        let _ = WinHttpSetTimeouts(h_session, t, t, t, t);

        let host_h = HSTRING::from(&host);
        let h_connect = WinHttpConnect(h_session, &host_h, port, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed(format!("无法连接 {host}:{port}")));
        }

        let verb = HSTRING::from("GET");
        let path_h = HSTRING::from(&path);
        let flags = if https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let h_request = WinHttpOpenRequest(
            h_connect,
            &verb,
            &path_h,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if h_request.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed("WinHttpOpenRequest 失败".into()));
        }

        let headers_w: Vec<u16> = "Accept: application/vnd.github+json\r\n"
            .encode_utf16()
            .collect();
        if let Err(e) = WinHttpSendRequest(h_request, Some(&headers_w), None, 0, 0, 0) {
            let _ = WinHttpCloseHandle(h_request);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed(format!("请求发送失败: {e}")));
        }
        if let Err(e) = WinHttpReceiveResponse(h_request, std::ptr::null_mut()) {
            let _ = WinHttpCloseHandle(h_request);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed(format!("响应接收失败: {e}")));
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            h_request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32) as *mut c_void),
            &mut status_len,
            std::ptr::null_mut(),
        );

        let mut resp = Vec::new();
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(h_request, &mut avail).is_err() || avail == 0 {
                break;
            }
            let mut buf = vec![0u8; avail as usize];
            let mut read = 0u32;
            if WinHttpReadData(h_request, buf.as_mut_ptr() as *mut c_void, avail, &mut read)
                .is_err()
                || read == 0
            {
                break;
            }
            resp.extend_from_slice(&buf[..read as usize]);
        }

        let _ = WinHttpCloseHandle(h_request);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);

        let text = String::from_utf8_lossy(&resp).into_owned();
        if !(200..300).contains(&status_code) {
            return Err(PtsError::CaptureFailed(format!("HTTP {status_code}")));
        }
        Ok(text)
    }
}

#[cfg(not(windows))]
fn winhttp_get_text(_url: &str, _timeout_ms: u32) -> Result<String, PtsError> {
    Err(PtsError::CaptureFailed(
        "WinHTTP installer is only supported on Windows".into(),
    ))
}

#[cfg(windows)]
fn winhttp_download_to_file<F>(
    url: &str,
    dest: &Path,
    min_bytes: u64,
    expected_size: Option<u64>,
    cancel_flag: &AtomicBool,
    on_chunk: &mut F,
) -> Result<(), PtsError>
where
    F: FnMut(u64, u64),
{
    use std::ffi::c_void;

    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::{HSTRING, PCWSTR};

    let (https, host, port, path) = parse_http_url(url)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let part_path = dest.with_extension("part");
    let _ = fs::remove_file(&part_path);

    unsafe {
        let ua = HSTRING::from("PTS-Installer/0.1");
        let h_session = WinHttpOpen(
            &ua,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err(PtsError::CaptureFailed("WinHttpOpen 失败".into()));
        }
        // Generous receive timeout (60s per chunk) so large model downloads stay resilient.
        let _ = WinHttpSetTimeouts(h_session, 20_000, 20_000, 30_000, 60_000);

        let host_h = HSTRING::from(&host);
        let h_connect = WinHttpConnect(h_session, &host_h, port, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed(format!("无法连接 {host}:{port}")));
        }

        let verb = HSTRING::from("GET");
        let path_h = HSTRING::from(&path);
        let flags = if https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let h_request = WinHttpOpenRequest(
            h_connect,
            &verb,
            &path_h,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if h_request.is_null() {
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed("WinHttpOpenRequest 失败".into()));
        }

        let result = (|| -> Result<(), PtsError> {
            WinHttpSendRequest(h_request, None, None, 0, 0, 0)
                .map_err(|e| PtsError::CaptureFailed(format!("请求发送失败: {e}")))?;
            WinHttpReceiveResponse(h_request, std::ptr::null_mut())
                .map_err(|e| PtsError::CaptureFailed(format!("响应接收失败: {e}")))?;

            let mut status_code: u32 = 0;
            let mut status_len = std::mem::size_of::<u32>() as u32;
            let _ = WinHttpQueryHeaders(
                h_request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut status_code as *mut u32) as *mut c_void),
                &mut status_len,
                std::ptr::null_mut(),
            );
            if !(200..300).contains(&status_code) {
                return Err(PtsError::CaptureFailed(format!("HTTP {status_code}")));
            }

            let mut content_len_u32: u32 = 0;
            let mut cl_size = std::mem::size_of::<u32>() as u32;
            let total_bytes = if WinHttpQueryHeaders(
                h_request,
                WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&mut content_len_u32 as *mut u32) as *mut c_void),
                &mut cl_size,
                std::ptr::null_mut(),
            )
            .is_ok()
            {
                u64::from(content_len_u32)
            } else {
                0
            };

            let file = File::create(&part_path)?;
            let mut writer = BufWriter::with_capacity(256 * 1024, file);
            let mut buf = vec![0u8; 64 * 1024];
            let mut downloaded: u64 = 0;
            let mut last_emit = Instant::now() - Duration::from_secs(1);

            loop {
                if cancel_flag.load(Ordering::SeqCst) {
                    drop(writer);
                    let _ = fs::remove_file(&part_path);
                    return Err(PtsError::AbortedByUser("已取消下载安装".into()));
                }
                let mut read = 0u32;
                WinHttpReadData(
                    h_request,
                    buf.as_mut_ptr() as *mut c_void,
                    buf.len() as u32,
                    &mut read,
                )
                .map_err(|e| PtsError::CaptureFailed(format!("读取数据中断: {e}")))?;
                if read == 0 {
                    break;
                }
                writer.write_all(&buf[..read as usize])?;
                downloaded += u64::from(read);
                if last_emit.elapsed() >= Duration::from_millis(160) {
                    on_chunk(downloaded, total_bytes);
                    last_emit = Instant::now();
                }
            }
            writer.flush()?;
            drop(writer);
            let required_total = expected_size.unwrap_or(0).max(total_bytes);
            on_chunk(downloaded, required_total.max(downloaded));

            if required_total > 0 && downloaded != required_total {
                let _ = fs::remove_file(&part_path);
                return Err(PtsError::CaptureFailed(format!(
                    "下载流被中断不完整（实际收到 {downloaded} / 预期 {required_total} bytes）"
                )));
            }

            if downloaded < min_bytes {
                let _ = fs::remove_file(&part_path);
                return Err(PtsError::CaptureFailed(format!(
                    "下载文件过小（{downloaded} bytes < 预期 {min_bytes} bytes），可能遇到镜像限流"
                )));
            }

            if fs::rename(&part_path, dest).is_err() {
                fs::copy(&part_path, dest)?;
                let _ = fs::remove_file(&part_path);
            }
            Ok(())
        })();

        let _ = WinHttpCloseHandle(h_request);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);
        if result.is_err() {
            let _ = fs::remove_file(&part_path);
        }
        result
    }
}

#[cfg(not(windows))]
fn winhttp_download_to_file<F>(
    _url: &str,
    _dest: &Path,
    _min_bytes: u64,
    _expected_size: Option<u64>,
    _cancel_flag: &AtomicBool,
    _on_chunk: &mut F,
) -> Result<(), PtsError>
where
    F: FnMut(u64, u64),
{
    Err(PtsError::CaptureFailed(
        "WinHTTP installer is only supported on Windows".into(),
    ))
}
