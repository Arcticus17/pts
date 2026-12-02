use std::env;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use pts_core::PtsError;
use serde::{Deserialize, Serialize};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Configuration for resolving the local SenseVoice-Small or OpenAI-compatible ASR engine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AsrConfig {
    /// Directory containing `model.int8.onnx` (or `model.onnx`) and `tokens.txt`.
    /// Defaults to `%LOCALAPPDATA%\PTS\models\sense-voice`.
    #[serde(default)]
    pub local_model_dir: String,
    /// Optional explicit path to `sherpa-onnx-offline.exe`.
    /// Defaults to `%LOCALAPPDATA%\PTS\asr\sherpa-onnx-offline.exe` or `PATH`.
    #[serde(default)]
    pub sherpa_binary: String,
    /// Optional OpenAI-compatible `/audio/transcriptions` endpoint base URL
    /// (e.g., `https://api.siliconflow.cn/v1`, `https://api.openai.com/v1`, or local Faster-Whisper).
    #[serde(default)]
    pub api_base_url: String,
    /// Optional Bearer API key for the OpenAI-compatible ASR endpoint.
    #[serde(default)]
    pub api_key: String,
    /// ASR model identifier for OpenAI-compatible API (e.g., `FunAudioLLM/SenseVoiceSmall` or `whisper-1`).
    #[serde(default)]
    pub api_model: String,
    /// Language hint (`auto`, `zh`, `en`).
    #[serde(default = "default_language")]
    pub language: String,
    /// Optional explicit WinMM microphone device index (`None` uses Windows default `WAVE_MAPPER`).
    #[serde(default)]
    pub mic_device_index: Option<u32>,
}

fn default_language() -> String {
    "auto".into()
}

impl AsrConfig {
    /// Builds an `AsrConfig` from environment variables (`PTS_ASR_*`) and default local paths.
    pub fn from_env() -> Self {
        Self {
            local_model_dir: env::var("PTS_ASR_MODEL_DIR").unwrap_or_default(),
            sherpa_binary: env::var("PTS_ASR_SHERPA_BIN").unwrap_or_default(),
            api_base_url: env::var("PTS_ASR_BASE_URL").unwrap_or_default(),
            api_key: env::var("PTS_ASR_API_KEY").unwrap_or_default(),
            api_model: env::var("PTS_ASR_MODEL")
                .unwrap_or_else(|_| "FunAudioLLM/SenseVoiceSmall".into()),
            language: env::var("PTS_ASR_LANG").unwrap_or_else(|_| "auto".into()),
            mic_device_index: env::var("PTS_ASR_MIC_INDEX")
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok()),
        }
    }

    /// Returns the default on-demand SenseVoice-Small model directory under `%LOCALAPPDATA%\PTS`.
    pub fn default_model_dir() -> PathBuf {
        let base = env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("PTS").join("models").join("sense-voice")
    }

    /// Returns the default `sherpa-onnx-offline.exe` runner path under `%LOCALAPPDATA%\PTS\asr`.
    pub fn default_sherpa_bin() -> PathBuf {
        let base = env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        base.join("PTS").join("asr").join("sherpa-onnx-offline.exe")
    }

    pub fn resolved_model_dir(&self) -> PathBuf {
        let trimmed = self.local_model_dir.trim();
        let default_dir = Self::default_model_dir();
        if trimmed.is_empty() {
            return default_dir;
        }
        let custom = PathBuf::from(trimmed);
        if dir_has_sensevoice_model(&custom) {
            return custom;
        }
        // If the user's custom model dir is empty/stale but the default install dir has
        // a valid SenseVoice model, fall back automatically instead of failing ASR lookup.
        if dir_has_sensevoice_model(&default_dir) {
            return default_dir;
        }
        custom
    }

    pub fn resolved_sherpa_bin(&self) -> Option<PathBuf> {
        if !self.sherpa_binary.trim().is_empty() {
            let p = PathBuf::from(self.sherpa_binary.trim());
            if p.is_file() {
                return Some(p);
            }
        }
        // Check co-located paths relative to the configured model dir (supports custom / `.pts-data` roots).
        let model_dir = self.resolved_model_dir();
        let mut sibling_candidates = vec![model_dir.join("sherpa-onnx-offline.exe")];
        if let Some(p1) = model_dir.parent() {
            sibling_candidates.push(p1.join("asr").join("sherpa-onnx-offline.exe"));
            if let Some(p2) = p1.parent() {
                sibling_candidates.push(p2.join("asr").join("sherpa-onnx-offline.exe"));
            }
        }
        sibling_candidates.push(Self::default_sherpa_bin());
        for candidate in sibling_candidates {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        // Check PATH for `sherpa-onnx-offline.exe`.
        if let Some(paths) = env::var_os("PATH") {
            for dir in env::split_paths(&paths) {
                let candidate = dir.join("sherpa-onnx-offline.exe");
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

/// Diagnostic snapshot shown in Studio Settings & `pts-probe mic-test`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsrEngineStatus {
    pub active_backend: String,
    pub ready: bool,
    pub local_model_dir: String,
    pub local_model_installed: bool,
    pub sherpa_runner_installed: bool,
    #[serde(default)]
    pub sherpa_binary_path: String,
    pub api_configured: bool,
    pub hint: String,
}

/// Inspects which ASR backend is currently available (local offline SenseVoice vs API vs audio-only).
pub fn inspect_asr_status(cfg: &AsrConfig) -> AsrEngineStatus {
    let model_dir = cfg.resolved_model_dir();
    let model_onnx = find_sensevoice_onnx(&model_dir);
    let tokens_ok = model_dir.join("tokens.txt").is_file();
    let local_model_installed = model_onnx.is_some() && tokens_ok;
    let sherpa_bin = cfg.resolved_sherpa_bin();
    let sherpa_runner_installed = sherpa_bin.is_some();
    let sherpa_binary_path = sherpa_bin
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let api_configured = !cfg.api_base_url.trim().is_empty();

    let (active_backend, ready, hint) = if local_model_installed && sherpa_runner_installed {
        (
            "local_sensevoice".into(),
            true,
            "已就绪：本地离线 SenseVoice-Small INT8 批量转写（0 Token，零隐私外传）".into(),
        )
    } else if api_configured {
        (
            "openai_compatible_asr".into(),
            true,
            format!("已就绪：云端/本地兼容 ASR 接口（{}）", cfg.api_model),
        )
    } else if local_model_installed && !sherpa_runner_installed {
        (
            "audio_only".into(),
            false,
            "已检测到 SenseVoice 模型，缺少 sherpa-onnx 推理程序；点击下方一键安装即可自动补齐".into(),
        )
    } else if !local_model_installed && sherpa_runner_installed {
        (
            "audio_only".into(),
            false,
            "已检测到 sherpa-onnx 推理程序，缺少 SenseVoice 模型；点击下方一键安装即可自动下载".into(),
        )
    } else {
        (
            "audio_only".into(),
            false,
            "当前仅录制并保存语音切片；点击下方「一键安装 SenseVoice 离线语音」即可免费离线转写".into(),
        )
    };

    AsrEngineStatus {
        active_backend,
        ready,
        local_model_dir: model_dir.to_string_lossy().into_owned(),
        local_model_installed,
        sherpa_runner_installed,
        sherpa_binary_path,
        api_configured,
        hint,
    }
}

fn dir_has_sensevoice_model(dir: &Path) -> bool {
    find_sensevoice_onnx(dir).is_some() && dir.join("tokens.txt").is_file()
}

fn find_sensevoice_onnx(dir: &Path) -> Option<PathBuf> {
    for name in ["model.int8.onnx", "model.onnx"] {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Trait for speech-to-text transcription engines (enables deterministic unit tests).
pub trait AsrEngine: Send + Sync {
    fn name(&self) -> &'static str;
    fn transcribe_wav(&self, wav_path: &Path) -> Result<String, PtsError>;

    /// Batch-transcribes multiple WAV files, preserving 1-to-1 ordering.
    ///
    /// Local ONNX engines override this to load the model once per batch instead of once per clip.
    fn transcribe_batch(&self, wav_paths: &[PathBuf]) -> Result<Vec<String>, PtsError> {
        let mut out = Vec::with_capacity(wav_paths.len());
        for p in wav_paths {
            out.push(self.transcribe_wav(p)?);
        }
        Ok(out)
    }
}

/// Strips SenseVoice-Small metadata tokens such as `<|zh|>`, `<|NEUTRAL|>`, `<|Speech|>`, `<|woitn|>`.
pub fn clean_sensevoice_output(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '<' && chars.peek() == Some(&'|') {
            // Skip until closing `|>` or `>`.
            for c in chars.by_ref() {
                if c == '>' {
                    break;
                }
            }
            continue;
        }
        out.push(ch);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ").trim().to_string()
}

/// Extracts transcribed text from `sherpa-onnx-offline` stdout (supports both JSON and plain text).
pub fn parse_sherpa_stdout(stdout: &str) -> String {
    let mut best = String::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(json_start) = trimmed.find('{') {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&trimmed[json_start..]) {
                if let Some(text) = val.get("text").and_then(|v| v.as_str()) {
                    let cleaned = clean_sensevoice_output(text);
                    if !cleaned.is_empty() {
                        best = cleaned;
                        continue;
                    }
                }
            }
        }
        if !trimmed.starts_with("----")
            && !trimmed.starts_with("num threads")
            && !trimmed.starts_with("Elapsed")
            && !trimmed.starts_with("RTF")
            && !trimmed.contains(".wav")
        {
            let cleaned = clean_sensevoice_output(trimmed);
            if !cleaned.is_empty() {
                best = cleaned;
            }
        }
    }
    best
}

fn extract_sherpa_json_text(line: &str) -> Option<String> {
    let json_start = line.find('{')?;
    let val = serde_json::from_str::<serde_json::Value>(&line[json_start..]).ok()?;
    let text = val.get("text").and_then(|v| v.as_str())?;
    if let Some(ev) = val.get("event").and_then(|v| v.as_str()) {
        let lower = ev.to_ascii_lowercase();
        if lower.contains("nospeech") || lower.contains("bgm") {
            return Some(String::new());
        }
    }
    let cleaned = clean_sensevoice_output(text);
    // Drop punctuation-only artifacts emitted on near-silent clips.
    if cleaned.chars().all(|c| {
        c.is_whitespace() || matches!(c, '.' | ',' | '?' | '!' | '。' | '，' | '？' | '！' | '、')
    }) {
        return Some(String::new());
    }
    Some(cleaned)
}

/// Parses `sherpa-onnx-offline` stdout + stderr streams into a 1-to-1 transcript vector.
///
/// `sherpa-onnx-offline.exe` v2.x prints one JSON object per WAV to `stdout` in exact argument
/// order while printing filenames and timing diagnostics to `stderr`. Older builds interleave
/// filenames and JSON on the same stream; both layouts are handled accurately.
pub fn parse_sherpa_streams(stdout: &str, stderr: &str, expected_files: &[PathBuf]) -> Vec<String> {
    if expected_files.is_empty() {
        return Vec::new();
    }

    let stdout_jsons: Vec<String> = stdout
        .lines()
        .filter_map(|l| extract_sherpa_json_text(l.trim()))
        .collect();
    if stdout_jsons.len() == expected_files.len() {
        return stdout_jsons;
    }

    let stderr_jsons: Vec<String> = stderr
        .lines()
        .filter_map(|l| extract_sherpa_json_text(l.trim()))
        .collect();
    if stderr_jsons.len() == expected_files.len() {
        return stderr_jsons;
    }

    if !stdout_jsons.is_empty() {
        let mut out = vec![String::new(); expected_files.len()];
        for (dst, src) in out.iter_mut().zip(stdout_jsons.into_iter()) {
            *dst = src;
        }
        return out;
    }

    parse_sherpa_batch_stdout(stderr, expected_files)
}

/// Parses single-stream interleaved `sherpa-onnx-offline` output into a 1-to-1 vector aligned
/// with `expected_files`.
pub fn parse_sherpa_batch_stdout(output: &str, expected_files: &[PathBuf]) -> Vec<String> {
    if expected_files.is_empty() {
        return Vec::new();
    }
    if expected_files.len() == 1 {
        if let Some(first) = output
            .lines()
            .filter_map(|l| extract_sherpa_json_text(l.trim()))
            .next()
        {
            return vec![first];
        }
        return vec![parse_sherpa_stdout(output)];
    }

    let basenames: Vec<String> = expected_files
        .iter()
        .map(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase()
        })
        .collect();

    let mut by_file = vec![String::new(); expected_files.len()];
    let mut text_matched_for_file = vec![false; expected_files.len()];
    let mut positional: Vec<String> = Vec::new();
    let mut current_idx: Option<usize> = None;

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("----") {
            current_idx = None;
            continue;
        }

        // Check if this line announces one of the input `.wav` filenames.
        let lower = line.to_ascii_lowercase();
        if lower.contains(".wav") && !line.contains('{') {
            if let Some(idx) = basenames
                .iter()
                .enumerate()
                .find(|(_, name)| !name.is_empty() && lower.ends_with(name.as_str()))
                .map(|(i, _)| i)
                .or_else(|| {
                    basenames
                        .iter()
                        .enumerate()
                        .find(|(_, name)| !name.is_empty() && lower.contains(name.as_str()))
                        .map(|(i, _)| i)
                })
            {
                current_idx = Some(idx);
                continue;
            }
        }

        if let Some(cleaned) = extract_sherpa_json_text(line) {
            positional.push(cleaned.clone());
            if let Some(idx) = current_idx {
                by_file[idx] = cleaned;
                text_matched_for_file[idx] = true;
            }
            continue;
        }

        if let Some(idx) = current_idx {
            if !line.starts_with("num threads")
                && !line.starts_with("Elapsed")
                && !line.starts_with("RTF")
                && !line.starts_with("Wave duration")
                && !line.starts_with("Real time factor")
                && !line.starts_with("decoding method")
                && !line.starts_with("Done!")
                && by_file[idx].is_empty()
            {
                let cleaned = clean_sensevoice_output(line);
                if !cleaned.is_empty() {
                    by_file[idx] = cleaned;
                    text_matched_for_file[idx] = true;
                }
            }
        }
    }

    let matched_count = text_matched_for_file.iter().filter(|&&m| m).count();
    if matched_count > 0 {
        if matched_count < expected_files.len() && positional.len() == expected_files.len() {
            for i in 0..expected_files.len() {
                if !text_matched_for_file[i] {
                    by_file[i] = positional[i].clone();
                }
            }
        }
        return by_file;
    }

    if positional.len() == expected_files.len() {
        return positional;
    }

    let mut out = vec![String::new(); expected_files.len()];
    for (dst, src) in out.iter_mut().zip(positional.into_iter()) {
        *dst = src;
    }
    out
}

#[cfg(windows)]
fn to_ascii_safe_path(path: &Path) -> PathBuf {
    if path.to_string_lossy().is_ascii() {
        return path.to_path_buf();
    }
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetShortPathNameW(
            lpsz_long_path: *const u16,
            lpsz_short_path: *mut u16,
            cch_buffer: u32,
        ) -> u32;
    }
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let len = unsafe { GetShortPathNameW(wide.as_ptr(), std::ptr::null_mut(), 0) };
    if len == 0 {
        return path.to_path_buf();
    }
    let mut buf = vec![0u16; len as usize];
    let written = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), len) };
    if written > 0 && (written as usize) < buf.len() {
        return PathBuf::from(std::ffi::OsString::from_wide(&buf[..written as usize]));
    }
    path.to_path_buf()
}

#[cfg(not(windows))]
fn to_ascii_safe_path(path: &Path) -> PathBuf {
    path.to_path_buf()
}

/// Local 100% offline SenseVoice-Small INT8 runner powered by `sherpa-onnx-offline.exe`.
pub struct SenseVoiceLocalEngine {
    sherpa_bin: PathBuf,
    model_path: PathBuf,
    tokens_path: PathBuf,
    language: String,
}

impl SenseVoiceLocalEngine {
    pub fn try_from_config(cfg: &AsrConfig) -> Option<Self> {
        let sherpa_bin = cfg.resolved_sherpa_bin()?;
        let dir = cfg.resolved_model_dir();
        let model_path = find_sensevoice_onnx(&dir)?;
        let tokens_path = dir.join("tokens.txt");
        if !tokens_path.is_file() {
            return None;
        }
        Some(Self {
            sherpa_bin,
            model_path,
            tokens_path,
            language: if cfg.language.trim().is_empty() {
                "auto".into()
            } else {
                cfg.language.trim().to_string()
            },
        })
    }

    fn run_sherpa_batch(&self, wav_paths: &[PathBuf]) -> Result<Vec<String>, PtsError> {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 4))
            .unwrap_or(2);
        let model_arg = to_ascii_safe_path(&self.model_path);
        let tokens_arg = to_ascii_safe_path(&self.tokens_path);

        // `sherpa-onnx-offline.exe` uses ANSI `main(argc, argv)` on Windows, which corrupts
        // non-ASCII (e.g. Chinese) folder names. When all WAVs share a directory with ASCII
        // filenames (`seg-01.wav`), set `current_dir` to that folder and pass pure-ASCII basenames;
        // Windows still resolves `onnxruntime.dll` from `sherpa-onnx-offline.exe`'s own folder first.
        let shared_parent = wav_paths.first().and_then(|p| p.parent());
        let can_use_relative = shared_parent.is_some()
            && wav_paths.iter().all(|p| {
                p.parent() == shared_parent
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|s| s.is_ascii())
            });

        let mut cmd = Command::new(&self.sherpa_bin);
        cmd.arg(format!("--sense-voice-model={}", model_arg.display()))
            .arg(format!("--tokens={}", tokens_arg.display()))
            .arg(format!("--sense-voice-language={}", self.language))
            .arg("--sense-voice-use-itn=true")
            .arg(format!("--num-threads={threads}"));

        if can_use_relative {
            if let Some(dir) = shared_parent {
                cmd.current_dir(dir);
            }
            for wav in wav_paths {
                if let Some(name) = wav.file_name() {
                    cmd.arg(name);
                }
            }
        } else {
            if let Some(bin_dir) = self.sherpa_bin.parent() {
                cmd.current_dir(bin_dir);
            }
            for wav in wav_paths {
                cmd.arg(to_ascii_safe_path(wav));
            }
        }
        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let output = cmd.output().map_err(|e| {
            PtsError::CaptureFailed(format!("failed to invoke sherpa-onnx-offline: {e}"))
        })?;

        if !output.status.success() {
            let err = String::from_utf8_lossy(&output.stderr);
            return Err(PtsError::CaptureFailed(format!(
                "sherpa-onnx-offline exited {}: {}",
                output.status,
                err.trim()
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        Ok(parse_sherpa_streams(&stdout, &stderr, wav_paths))
    }
}

impl AsrEngine for SenseVoiceLocalEngine {
    fn name(&self) -> &'static str {
        "local_sensevoice"
    }

    fn transcribe_wav(&self, wav_path: &Path) -> Result<String, PtsError> {
        let mut results = self.run_sherpa_batch(&[wav_path.to_path_buf()])?;
        Ok(results.pop().unwrap_or_default())
    }

    fn transcribe_batch(&self, wav_paths: &[PathBuf]) -> Result<Vec<String>, PtsError> {
        if wav_paths.is_empty() {
            return Ok(Vec::new());
        }
        // Chunk by 32 WAVs per process so command-line length stays well within Windows 32KB limit
        // while still loading the ONNX model only once for almost all recordings.
        let mut all = Vec::with_capacity(wav_paths.len());
        for chunk in wav_paths.chunks(32) {
            let mut batch_res = self.run_sherpa_batch(chunk)?;
            all.append(&mut batch_res);
        }
        Ok(all)
    }
}

/// Builds a `multipart/form-data` payload for OpenAI-compatible `/audio/transcriptions` APIs.
pub fn build_multipart_audio_body(
    boundary: &str,
    model: &str,
    language: Option<&str>,
    filename: &str,
    wav_bytes: &[u8],
) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav_bytes.len() + 512);
    // model field
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"model\"\r\n\r\n");
    body.extend_from_slice(model.as_bytes());
    body.extend_from_slice(b"\r\n");

    if let Some(lang) = language.filter(|l| !l.trim().is_empty() && *l != "auto") {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(b"Content-Disposition: form-data; name=\"language\"\r\n\r\n");
        body.extend_from_slice(lang.as_bytes());
        body.extend_from_slice(b"\r\n");
    }

    // file field
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// OpenAI-compatible `/audio/transcriptions` ASR client (supports SiliconFlow `SenseVoiceSmall`,
/// OpenAI Whisper, Groq Whisper, or local Faster-Whisper servers) via native Windows WinHTTP.
pub struct OpenAiWhisperEngine {
    endpoint_url: String,
    api_key: Option<String>,
    model: String,
    language: String,
}

impl OpenAiWhisperEngine {
    pub fn try_from_config(cfg: &AsrConfig) -> Option<Self> {
        let base = cfg.api_base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return None;
        }
        let endpoint_url = if base.ends_with("/audio/transcriptions") {
            base.to_string()
        } else {
            format!("{base}/audio/transcriptions")
        };
        let model = if cfg.api_model.trim().is_empty() {
            "FunAudioLLM/SenseVoiceSmall".to_string()
        } else {
            cfg.api_model.trim().to_string()
        };
        Some(Self {
            endpoint_url,
            api_key: if cfg.api_key.trim().is_empty() {
                None
            } else {
                Some(cfg.api_key.trim().to_string())
            },
            model,
            language: cfg.language.clone(),
        })
    }
}

impl AsrEngine for OpenAiWhisperEngine {
    fn name(&self) -> &'static str {
        "openai_compatible_asr"
    }

    fn transcribe_wav(&self, wav_path: &Path) -> Result<String, PtsError> {
        let wav_bytes = std::fs::read(wav_path)?;
        let boundary = "----PtsAsrBoundary7f9c2a";
        let filename = wav_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("segment.wav");
        let body = build_multipart_audio_body(
            boundary,
            &self.model,
            Some(self.language.as_str()),
            filename,
            &wav_bytes,
        );
        let content_type = format!("multipart/form-data; boundary={boundary}");
        let raw_resp = winhttp_post_bytes(
            &self.endpoint_url,
            self.api_key.as_deref(),
            &content_type,
            &body,
            30_000,
        )?;
        let parsed: serde_json::Value = serde_json::from_str(&raw_resp).map_err(|e| {
            PtsError::InvalidArgument(format!("invalid ASR JSON response: {e}; raw={raw_resp}"))
        })?;
        let text = parsed
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        Ok(clean_sensevoice_output(text))
    }
}

/// Resolves the best available ASR engine from `AsrConfig`:
/// 1. Local 100% offline SenseVoice-Small INT8 (`sherpa-onnx-offline.exe` + ONNX model)
/// 2. OpenAI-compatible `/audio/transcriptions` endpoint
/// 3. `None` (audio-only mode — segments are still saved as `.wav` files)
pub fn resolve_asr_engine(cfg: &AsrConfig) -> Option<Box<dyn AsrEngine>> {
    if let Some(local) = SenseVoiceLocalEngine::try_from_config(cfg) {
        return Some(Box::new(local));
    }
    if let Some(api) = OpenAiWhisperEngine::try_from_config(cfg) {
        return Some(Box::new(api));
    }
    None
}

#[cfg(windows)]
fn winhttp_post_bytes(
    url: &str,
    bearer_token: Option<&str>,
    content_type: &str,
    body: &[u8],
    timeout_ms: u32,
) -> Result<String, PtsError> {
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
        let ua = HSTRING::from("PTS-ASR/0.1");
        let h_session = WinHttpOpen(
            &ua,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err(PtsError::CaptureFailed("WinHttpOpen failed".into()));
        }

        let timeout = timeout_ms.min(i32::MAX as u32) as i32;
        let _ = WinHttpSetTimeouts(h_session, timeout, timeout, timeout, timeout);

        let host_h = HSTRING::from(&host);
        let h_connect = WinHttpConnect(h_session, &host_h, port, 0);
        if h_connect.is_null() {
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed(format!(
                "WinHttpConnect failed: {host}:{port}"
            )));
        }

        let verb = HSTRING::from("POST");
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
            return Err(PtsError::CaptureFailed("WinHttpOpenRequest failed".into()));
        }

        let mut headers = format!("Content-Type: {content_type}\r\n");
        if let Some(tok) = bearer_token {
            headers.push_str(&format!("Authorization: Bearer {tok}\r\n"));
        }
        let headers_w: Vec<u16> = headers.encode_utf16().collect();

        let send_ok = WinHttpSendRequest(
            h_request,
            Some(&headers_w),
            Some(body.as_ptr() as *const c_void),
            body.len() as u32,
            body.len() as u32,
            0,
        );
        if send_ok.is_err() {
            let _ = WinHttpCloseHandle(h_request);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed(format!(
                "WinHttpSendRequest failed: {:?}",
                send_ok.err()
            )));
        }

        if let Err(e) = WinHttpReceiveResponse(h_request, std::ptr::null_mut()) {
            let _ = WinHttpCloseHandle(h_request);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(PtsError::CaptureFailed(format!(
                "WinHttpReceiveResponse failed: {e}"
            )));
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

        let mut resp_bytes = Vec::new();
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(h_request, &mut avail).is_err() || avail == 0 {
                break;
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut read = 0u32;
            if WinHttpReadData(
                h_request,
                chunk.as_mut_ptr() as *mut c_void,
                avail,
                &mut read,
            )
            .is_err()
                || read == 0
            {
                break;
            }
            resp_bytes.extend_from_slice(&chunk[..read as usize]);
        }

        let _ = WinHttpCloseHandle(h_request);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);

        let text = String::from_utf8_lossy(&resp_bytes).into_owned();
        if !(200..300).contains(&status_code) {
            return Err(PtsError::CaptureFailed(format!(
                "ASR HTTP {status_code}: {text}"
            )));
        }
        Ok(text)
    }
}

#[cfg(not(windows))]
fn winhttp_post_bytes(
    _url: &str,
    _bearer_token: Option<&str>,
    _content_type: &str,
    _body: &[u8],
    _timeout_ms: u32,
) -> Result<String, PtsError> {
    Err(PtsError::CaptureFailed(
        "WinHTTP ASR is only supported on Windows".into(),
    ))
}

fn parse_http_url(url: &str) -> Result<(bool, String, u16, String), PtsError> {
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(PtsError::InvalidArgument(format!(
            "unsupported ASR URL: {url}"
        )));
    };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>().map_err(|_| {
                PtsError::InvalidArgument(format!("invalid port in URL: {url}"))
            })?,
        ),
        None => (authority.to_string(), if https { 443 } else { 80 }),
    };
    Ok((https, host, port, path))
}
