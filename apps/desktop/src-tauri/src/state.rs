use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use pts_asr::{AsrConfig, count_recorded_audio_segments};
use pts_compiler::LlmConfig;
use pts_core::SkillPackage;
use pts_win::GlobalHotkeyManager;
use serde::{Deserialize, Serialize};
use serde_json::Value;

fn default_voice_enabled() -> bool {
    true
}

fn default_minimize_to_tray() -> bool {
    true
}

fn default_launcher_hotkey() -> String {
    "Ctrl+Alt+Space".into()
}

fn default_record_hotkey() -> String {
    "Ctrl+Alt+R".into()
}

/// Persisted BYOK model, storage directory, offline voice ASR & tray/hotkey settings (`settings.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmSettings {
    pub provider: String,
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    #[serde(default)]
    pub vision_model: String,
    #[serde(default = "default_voice_enabled")]
    pub voice_enabled: bool,
    /// Optional user-selected directory for saving newly recorded skills.
    /// Empty string means use the auto-detected writable default directory.
    #[serde(default)]
    pub skills_dir: String,
    #[serde(default)]
    pub asr_local_model_dir: String,
    #[serde(default)]
    pub asr_api_base_url: String,
    #[serde(default)]
    pub asr_api_key: String,
    #[serde(default)]
    pub asr_api_model: String,
    #[serde(default)]
    pub mic_device_index: Option<u32>,
    /// Legacy/protected skill directories dismissed from the Skill Library when OS permissions
    /// prevent `remove_dir_all`.
    #[serde(default)]
    pub hidden_skills: Vec<String>,
    /// Skill directories archived by the user (hidden from the active library list, yet preserved on
    /// disk and still callable as SubSkills).
    #[serde(default)]
    pub archived_skills: Vec<String>,
    /// Hide the main studio window into the Windows system tray when clicking the close button.
    #[serde(default = "default_minimize_to_tray")]
    pub minimize_to_tray: bool,
    /// Global shortcut to toggle the Quick Launcher palette (e.g. `Ctrl+Alt+Space`).
    #[serde(default = "default_launcher_hotkey")]
    pub launcher_hotkey: String,
    /// Global shortcut to start/stop demonstration recording from anywhere (e.g. `Ctrl+Alt+R`).
    #[serde(default = "default_record_hotkey")]
    pub record_hotkey: String,
    /// Remember user's one-time approval to automatically launch PTS with Administrator rights
    /// via an on-demand `HighestAvailable` Windows Scheduled Task (zero repeat UAC popups).
    #[serde(default)]
    pub prefer_admin_launch: bool,
    /// Tracks whether PTS has already performed its one-time initial UAC elevation prompt so a
    /// user who chose "No" is never nagged again on subsequent launches.
    #[serde(default)]
    pub initial_admin_prompted: bool,
    /// Executable path currently registered in `PTS_LaunchElevated` Scheduled Task.
    #[serde(default)]
    pub elevated_task_exe: String,
}

impl Default for LlmSettings {
    fn default() -> Self {
        Self {
            provider: "deepseek".into(),
            base_url: "https://api.deepseek.com/v1".into(),
            api_key: String::new(),
            model: "deepseek-chat".into(),
            vision_model: String::new(),
            voice_enabled: true,
            skills_dir: String::new(),
            asr_local_model_dir: String::new(),
            asr_api_base_url: String::new(),
            asr_api_key: String::new(),
            asr_api_model: "FunAudioLLM/SenseVoiceSmall".into(),
            mic_device_index: None,
            hidden_skills: Vec::new(),
            archived_skills: Vec::new(),
            minimize_to_tray: true,
            launcher_hotkey: default_launcher_hotkey(),
            record_hotkey: default_record_hotkey(),
            prefer_admin_launch: false,
            initial_admin_prompted: false,
            elevated_task_exe: String::new(),
        }
    }
}

impl LlmSettings {
    /// Builds runtime `AsrConfig`, layering saved UI settings over `PTS_ASR_*` env defaults.
    pub fn to_asr_config(&self) -> AsrConfig {
        let mut cfg = AsrConfig::from_env();
        if !self.asr_local_model_dir.trim().is_empty() {
            cfg.local_model_dir = self.asr_local_model_dir.trim().to_string();
        }
        if !self.asr_api_base_url.trim().is_empty() {
            cfg.api_base_url = self.asr_api_base_url.trim().to_string();
        }
        if !self.asr_api_key.trim().is_empty() {
            cfg.api_key = self.asr_api_key.trim().to_string();
        }
        if !self.asr_api_model.trim().is_empty() {
            cfg.api_model = self.asr_api_model.trim().to_string();
        }
        if self.mic_device_index.is_some() {
            cfg.mic_device_index = self.mic_device_index;
        }
        cfg
    }

    /// Converts saved UI settings into a runtime `LlmConfig`, falling back to environment
    /// variables when `api_key` is left empty in settings.
    pub fn to_llm_config(&self) -> Result<LlmConfig, String> {
        let key = self.api_key.trim();
        let url = self.base_url.trim();
        let model = self.model.trim();
        let is_local = self.provider == "ollama"
            || url.starts_with("http://127.0.0.1")
            || url.starts_with("http://localhost");
        if !url.is_empty() && !model.is_empty() && (!key.is_empty() || is_local) {
            return Ok(LlmConfig {
                base_url: url.trim_end_matches('/').to_string(),
                api_key: if key.is_empty() {
                    None
                } else {
                    Some(key.to_string())
                },
                model: model.to_string(),
                vision_model: if self.vision_model.trim().is_empty() {
                    None
                } else {
                    Some(self.vision_model.trim().to_string())
                },
                timeout_ms: 45_000,
            });
        }
        LlmConfig::from_env().map_err(|e| e.to_string())
    }
}

/// Summary card shown in the left Skill Library rail.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub dir_path: String,
    pub step_count: usize,
    pub input_count: usize,
    pub has_session: bool,
    pub audio_segment_count: usize,
    pub source: String,
    #[serde(default)]
    pub archived: bool,
}

/// Response sent from the UI when a `HumanGate` workflow node awaits approval or variable input.
#[derive(Debug, Clone)]
pub struct HumanGateResponse {
    pub approved: bool,
    pub values: HashMap<String, Value>,
}

/// Shared Tauri application state for PTS Desktop.
pub struct DesktopState {
    pub data_root: PathBuf,
    pub skills_dir: PathBuf,
    pub legacy_home_root: Option<PathBuf>,
    pub probe_runs_dir: Option<PathBuf>,
    pub settings_path: PathBuf,
    pub recorder_stop: Mutex<Option<Arc<AtomicBool>>>,
    pub replay_abort: Mutex<Option<Arc<AtomicBool>>>,
    pub asr_install_cancel: Mutex<Option<Arc<AtomicBool>>>,
    pub pending_confirm: Mutex<Option<Sender<bool>>>,
    pub pending_teach: Mutex<Option<Sender<String>>>,
    pub pending_human_gate: Mutex<Option<Sender<HumanGateResponse>>>,
    pub quitting: AtomicBool,
    pub hotkey_manager: Mutex<Option<GlobalHotkeyManager>>,
    pub launcher_shown_at: Mutex<Option<Instant>>,
}

/// Tests whether `dir` can be created and written to by the current process.
pub fn probe_dir_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".pts-probe-{}", std::process::id()));
    if fs::write(&probe, b"ok").is_ok() {
        let _ = fs::remove_file(&probe);
        return true;
    }
    false
}

fn find_workspace_root() -> Option<PathBuf> {
    let mut seeds = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        seeds.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            seeds.push(parent.to_path_buf());
        }
    }
    for mut cur in seeds {
        for _ in 0..6 {
            if cur.join("crates").is_dir() && cur.join("Cargo.toml").is_file() {
                return Some(cur);
            }
            if !cur.pop() {
                break;
            }
        }
    }
    None
}

impl DesktopState {
    pub fn new() -> Self {
        let legacy_home_root = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(|h| PathBuf::from(h).join(".pts"));
        let workspace_root = find_workspace_root();
        let probe_runs_dir = workspace_root
            .as_ref()
            .map(|w| w.join("probe-runs"))
            .filter(|p| p.is_dir())
            .or_else(find_workspace_probe_runs);

        // Pick the first actually-writable root so Windows Controlled Folder Access or
        // elevation mismatches on C:\Users\<user> never block recording or settings writes.
        // Workspace `.pts-data` sits outside `src-tauri/` so writes never trigger `tauri dev` rebuilds.
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(home) = &legacy_home_root {
            candidates.push(home.clone());
        }
        if let Some(ws) = &workspace_root {
            candidates.push(ws.join(".pts-data"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                candidates.push(parent.join(".pts-data"));
            }
        }
        candidates.push(std::env::temp_dir().join("pts-data"));

        let data_root = candidates
            .into_iter()
            .find(|root| probe_dir_writable(&root.join("skills")))
            .unwrap_or_else(|| PathBuf::from(".pts-data"));

        let skills_dir = data_root.join("skills");
        let _ = fs::create_dir_all(&skills_dir);

        Self {
            settings_path: data_root.join("settings.json"),
            data_root,
            skills_dir,
            legacy_home_root,
            probe_runs_dir,
            recorder_stop: Mutex::new(None),
            replay_abort: Mutex::new(None),
            asr_install_cancel: Mutex::new(None),
            pending_confirm: Mutex::new(None),
            pending_teach: Mutex::new(None),
            pending_human_gate: Mutex::new(None),
            quitting: AtomicBool::new(false),
            hotkey_manager: Mutex::new(None),
            launcher_shown_at: Mutex::new(None),
        }
    }

    /// Picks guaranteed-writable `(model_dir, asr_dir)` targets for SenseVoice installation & lookup,
    /// always preferring a directory that already contains a valid SenseVoice model over an empty
    /// or stale custom path, and falling back from `%LOCALAPPDATA%\PTS` to `self.data_root` when
    /// user profile dirs are restricted.
    pub fn resolved_asr_paths(&self) -> (PathBuf, PathBuf) {
        let settings = self.load_settings();
        let custom_model = settings.asr_local_model_dir.trim();
        let default_dir = AsrConfig::default_model_dir();
        let fallback_dir = self.data_root.join("models").join("sense-voice");
        let has_model = |d: &Path| {
            d.join("tokens.txt").is_file()
                && (d.join("model.int8.onnx").is_file() || d.join("model.onnx").is_file())
        };

        let model_dir = if !custom_model.is_empty() && has_model(Path::new(custom_model)) {
            PathBuf::from(custom_model)
        } else if has_model(&default_dir) {
            default_dir
        } else if has_model(&fallback_dir) {
            fallback_dir
        } else if !custom_model.is_empty() && probe_dir_writable(Path::new(custom_model)) {
            PathBuf::from(custom_model)
        } else if probe_dir_writable(&default_dir) {
            default_dir
        } else {
            fallback_dir
        };

        let default_asr_dir = AsrConfig::default_sherpa_bin()
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.data_root.join("asr"));
        let fallback_asr_dir = self.data_root.join("asr");
        let asr_dir = if default_asr_dir.join("sherpa-onnx-offline.exe").is_file() {
            default_asr_dir
        } else if fallback_asr_dir.join("sherpa-onnx-offline.exe").is_file() {
            fallback_asr_dir
        } else if probe_dir_writable(&default_asr_dir) {
            default_asr_dir
        } else {
            fallback_asr_dir
        };

        (model_dir, asr_dir)
    }

    /// Builds runtime `AsrConfig` incorporating probed writable fallback model/runner directories.
    pub fn resolved_asr_config(&self) -> AsrConfig {
        let mut cfg = self.load_settings().to_asr_config();
        let (model_dir, asr_dir) = self.resolved_asr_paths();
        cfg.local_model_dir = model_dir.to_string_lossy().into_owned();
        if cfg.resolved_sherpa_bin().is_none() {
            let candidate = asr_dir.join("sherpa-onnx-offline.exe");
            if candidate.is_file() {
                cfg.sherpa_binary = candidate.to_string_lossy().into_owned();
            }
        }
        cfg
    }

    pub fn load_settings(&self) -> LlmSettings {
        if let Ok(raw) = fs::read_to_string(&self.settings_path) {
            if let Ok(parsed) = serde_json::from_str::<LlmSettings>(&raw) {
                return parsed;
            }
        }
        // Seed read-only from legacy `~/.pts/settings.json` if primary data_root fell back.
        if let Some(home_root) = &self.legacy_home_root {
            let legacy = home_root.join("settings.json");
            if legacy != self.settings_path {
                if let Ok(raw) = fs::read_to_string(&legacy) {
                    if let Ok(parsed) = serde_json::from_str::<LlmSettings>(&raw) {
                        return parsed;
                    }
                }
            }
        }
        LlmSettings::default()
    }

    pub fn save_settings(&self, settings: &LlmSettings) -> Result<(), String> {
        if let Some(parent) = self.settings_path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("无法创建配置目录: {e}"))?;
        }
        let body = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
        let tmp = self.settings_path.with_extension("json.tmp");
        fs::write(&tmp, &body).map_err(|e| format!("写入配置失败 ({}): {e}", self.settings_path.display()))?;
        if fs::rename(&tmp, &self.settings_path).is_err() {
            fs::write(&self.settings_path, &body)
                .map_err(|e| format!("保存配置失败 ({}): {e}", self.settings_path.display()))?;
            let _ = fs::remove_file(&tmp);
        }
        Ok(())
    }

    /// Returns the active skills output directory (user-configured custom path, or auto-detected default).
    pub fn active_skills_dir(&self) -> PathBuf {
        let custom = self.load_settings().skills_dir;
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
        self.skills_dir.clone()
    }

    /// Updates and persists the user-selected skills directory after verifying write permission.
    pub fn set_custom_skills_dir(&self, raw_dir: &str) -> Result<String, String> {
        let trimmed = raw_dir.trim();
        let mut settings = self.load_settings();
        if trimmed.is_empty() {
            settings.skills_dir.clear();
            self.save_settings(&settings)?;
            return Ok(self.skills_dir.to_string_lossy().into_owned());
        }
        let target = PathBuf::from(trimmed);
        if !probe_dir_writable(&target) {
            return Err(format!(
                "所选目录不可写入：{}（请更换其他盘或文件夹，例如 D:\\PTS-Skills）",
                target.display()
            ));
        }
        let normalized = target.to_string_lossy().into_owned();
        settings.skills_dir = normalized.clone();
        self.save_settings(&settings)?;
        Ok(normalized)
    }

    /// Hides a protected/read-only skill directory from the Skill Library list.
    pub fn hide_skill(&self, dir_path: &str) -> Result<(), String> {
        let key = dir_path.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Ok(());
        }
        let mut settings = self.load_settings();
        if !settings
            .hidden_skills
            .iter()
            .any(|p| p.to_ascii_lowercase() == key)
        {
            settings.hidden_skills.push(dir_path.trim().to_string());
            self.save_settings(&settings)?;
        }
        Ok(())
    }

    /// Archives or unarchives a skill directory in `settings.json` without removing its files on disk.
    pub fn set_skill_archived(&self, dir_path: &str, archived: bool) -> Result<(), String> {
        let key = dir_path.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Ok(());
        }
        let mut settings = self.load_settings();
        settings
            .archived_skills
            .retain(|p| p.trim().to_ascii_lowercase() != key);
        if archived {
            settings.archived_skills.push(dir_path.trim().to_string());
        }
        self.save_settings(&settings)
    }

    pub fn scan_skills(&self, extra_skills_dir: Option<&Path>) -> Vec<SkillSummary> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let settings = self.load_settings();
        let hidden: HashSet<String> = settings
            .hidden_skills
            .into_iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .collect();
        let archived: HashSet<String> = settings
            .archived_skills
            .into_iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .collect();

        let active = self.active_skills_dir();
        collect_skills_from(&active, "skills", &mut out, &mut seen, &hidden, &archived);
        collect_skills_from(&self.skills_dir, "skills", &mut out, &mut seen, &hidden, &archived);
        if let Some(home) = &self.legacy_home_root {
            collect_skills_from(&home.join("skills"), "skills", &mut out, &mut seen, &hidden, &archived);
        }
        if let Some(extra) = extra_skills_dir {
            collect_skills_from(extra, "skills", &mut out, &mut seen, &hidden, &archived);
        }
        if let Some(probe_dir) = &self.probe_runs_dir {
            collect_skills_from(probe_dir, "probe-runs", &mut out, &mut seen, &hidden, &archived);
        }
        out.sort_by(|a, b| b.id.cmp(&a.id));
        out
    }
}

fn find_workspace_probe_runs() -> Option<PathBuf> {
    let mut cur = std::env::current_dir().ok()?;
    for _ in 0..4 {
        let candidate = cur.join("probe-runs");
        if candidate.is_dir() {
            return Some(candidate);
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

fn collect_skills_from(
    root: &Path,
    source: &str,
    out: &mut Vec<SkillSummary>,
    seen: &mut HashSet<String>,
    hidden: &HashSet<String>,
    archived: &HashSet<String>,
) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let key = dir.to_string_lossy().to_ascii_lowercase();
        if hidden.contains(&key) || !seen.insert(key.clone()) {
            continue;
        }
        let skill_file = dir.join("skill.json");
        if !skill_file.is_file() {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&skill_file) else {
            continue;
        };
        let Ok(pkg) = serde_json::from_str::<SkillPackage>(&raw) else {
            continue;
        };
        out.push(SkillSummary {
            id: pkg.id,
            name: pkg.name,
            description: pkg.description,
            dir_path: dir.to_string_lossy().into_owned(),
            step_count: pkg.steps.len(),
            input_count: pkg.inputs.len(),
            has_session: dir.join("session.json").is_file(),
            audio_segment_count: count_recorded_audio_segments(&dir.join("assets").join("audio")),
            source: source.to_string(),
            archived: archived.contains(&key),
        });
    }
}

pub fn utc_iso_now() -> String {
    pts_core::utc_iso_now()
}

pub fn timestamp_skill_id() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("skill-{secs}")
}
