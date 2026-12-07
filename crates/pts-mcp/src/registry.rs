use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use pts_compiler::LlmConfig;
use pts_core::{NodeKind, SafetyLevel, SkillPackage};
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// Configuration controlling where the MCP server discovers skills and optional BYOK settings.
#[derive(Debug, Clone, Default)]
pub struct McpRegistryConfig {
    /// Explicit `--skills-dir` override (highest priority when set).
    pub explicit_skills_dir: Option<PathBuf>,
    /// Optional explicit `settings.json` path (primarily used by tests).
    pub explicit_settings_path: Option<PathBuf>,
    /// Whether to also scan default system locations (`~/.pts/skills`, workspace `.pts-data`, etc.).
    pub include_default_roots: bool,
}

impl McpRegistryConfig {
    pub fn from_cli(explicit_skills_dir: Option<PathBuf>) -> Self {
        Self {
            explicit_skills_dir,
            explicit_settings_path: None,
            include_default_roots: true,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct StoredSettings {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    api_key: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    vision_model: String,
    #[serde(default)]
    skills_dir: String,
    #[serde(default)]
    hidden_skills: Vec<String>,
    #[serde(default)]
    archived_skills: Vec<String>,
}

/// Red-light safety checkpoint inside a skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmCheckpoint {
    pub step_id: String,
    pub intent: String,
    pub reason: String,
}

/// A live local skill discovered on disk and mapped to a dynamic MCP tool.
#[derive(Debug, Clone)]
pub struct RegisteredSkill {
    pub tool_name: String,
    pub dir_path: PathBuf,
    pub package: SkillPackage,
    pub checkpoints: Vec<ConfirmCheckpoint>,
}

/// Sanitizes an arbitrary skill ID into a strict MCP-compliant tool name matching
/// `^[a-zA-Z0-9_-]{1,64}$`, prefixed with `run_skill_`.
pub fn sanitize_mcp_tool_name(skill_id: &str) -> String {
    let mut slug = String::new();
    let mut last_sep = false;
    for ch in skill_id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' {
            slug.push(ch.to_ascii_lowercase());
            last_sep = false;
        } else if !last_sep && !slug.is_empty() {
            slug.push('_');
            last_sep = true;
        }
    }
    while slug.ends_with('_') || slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.push_str("unnamed");
    }
    let prefix = "run_skill_";
    let max_slug = 64 - prefix.len();
    if slug.len() > max_slug {
        slug.truncate(max_slug);
        while slug.ends_with('_') || slug.ends_with('-') {
            slug.pop();
        }
    }
    format!("{prefix}{slug}")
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

fn load_stored_settings(cfg: &McpRegistryConfig) -> StoredSettings {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = &cfg.explicit_settings_path {
        candidates.push(p.clone());
    }
    if cfg.include_default_roots {
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            candidates.push(PathBuf::from(home).join(".pts").join("settings.json"));
        }
        if let Some(ws) = find_workspace_root() {
            candidates.push(ws.join(".pts-data").join("settings.json"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                candidates.push(parent.join(".pts-data").join("settings.json"));
            }
        }
    }

    for path in candidates {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<StoredSettings>(&raw) {
                return parsed;
            }
        }
    }
    StoredSettings::default()
}

/// Resolves BYOK LLM/VLM settings for optional Tier 3 self-healing during MCP execution.
pub fn resolve_llm_config(cfg: &McpRegistryConfig) -> Result<LlmConfig, String> {
    let stored = load_stored_settings(cfg);
    let key = stored.api_key.trim();
    let url = stored.base_url.trim();
    let model = stored.model.trim();
    let is_local = stored.provider == "ollama"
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
            vision_model: if stored.vision_model.trim().is_empty() {
                None
            } else {
                Some(stored.vision_model.trim().to_string())
            },
            timeout_ms: 45_000,
        });
    }
    LlmConfig::from_env().map_err(|e| e.to_string())
}

/// Scans all active skill roots and returns every valid, non-hidden skill package.
pub fn discover_skills(cfg: &McpRegistryConfig) -> Vec<RegisteredSkill> {
    let stored = load_stored_settings(cfg);
    let mut hidden: HashSet<String> = stored
        .hidden_skills
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    for arch in &stored.archived_skills {
        hidden.insert(arch.trim().to_ascii_lowercase());
    }

    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = &cfg.explicit_skills_dir {
        roots.push(dir.clone());
    }
    if cfg.include_default_roots {
        if !stored.skills_dir.trim().is_empty() {
            roots.push(PathBuf::from(stored.skills_dir.trim()));
        }
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            roots.push(PathBuf::from(home).join(".pts").join("skills"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            roots.push(PathBuf::from(local).join("com.pts.app").join("skills"));
        }
        if let Some(ws) = find_workspace_root() {
            roots.push(ws.join(".pts-data").join("skills"));
        }
    }

    let mut seen_dirs: HashSet<String> = HashSet::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut raw_skills: Vec<(PathBuf, SkillPackage)> = Vec::new();

    for root in roots {
        collect_from_root(&root, &hidden, &mut seen_dirs, &mut seen_ids, &mut raw_skills);
    }

    raw_skills.sort_by(|a, b| b.1.id.cmp(&a.1.id));

    let mut used_tool_names: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(raw_skills.len());
    for (dir_path, package) in raw_skills {
        let base_name = sanitize_mcp_tool_name(&package.id);
        let mut tool_name = base_name.clone();
        let mut suffix = 2usize;
        while !used_tool_names.insert(tool_name.clone()) {
            let tag = format!("_{suffix}");
            let mut trimmed = base_name.clone();
            if trimmed.len() + tag.len() > 64 {
                trimmed.truncate(64 - tag.len());
            }
            tool_name = format!("{trimmed}{tag}");
            suffix += 1;
        }

        let mut checkpoints: Vec<ConfirmCheckpoint> = package
            .steps
            .iter()
            .filter_map(|step| match &step.safety {
                SafetyLevel::ConfirmBefore { reason } => Some(ConfirmCheckpoint {
                    step_id: step.id.clone(),
                    intent: step.intent.clone(),
                    reason: reason.clone(),
                }),
                SafetyLevel::Safe => None,
            })
            .collect();
        if let Some(wf) = &package.workflow {
            for node in &wf.nodes {
                if let NodeKind::UiAction { step } = &node.kind {
                    if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                        if !checkpoints.iter().any(|c| c.step_id == step.id) {
                            checkpoints.push(ConfirmCheckpoint {
                                step_id: step.id.clone(),
                                intent: node.label.clone(),
                                reason: reason.clone(),
                            });
                        }
                    }
                }
            }
        }

        out.push(RegisteredSkill {
            tool_name,
            dir_path,
            package,
            checkpoints,
        });
    }
    out
}

fn collect_from_root(
    root: &Path,
    hidden: &HashSet<String>,
    seen_dirs: &mut HashSet<String>,
    seen_ids: &mut HashSet<String>,
    out: &mut Vec<(PathBuf, SkillPackage)>,
) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let dir_key = dir.to_string_lossy().to_ascii_lowercase();
        if hidden.contains(&dir_key) || !seen_dirs.insert(dir_key) {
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
        if !seen_ids.insert(pkg.id.clone()) {
            continue;
        }
        out.push((dir, pkg));
    }
}

/// Generates the MCP tool descriptor JSON object for a dynamic local skill.
pub fn skill_to_mcp_tool(reg: &RegisteredSkill) -> Value {
    let mut props = Map::new();
    for inp in &reg.package.inputs {
        let mut field = Map::new();
        field.insert("type".into(), json!("string"));
        let mut desc = if inp.label.trim().is_empty() {
            format!("技能变量 {}", inp.key)
        } else {
            inp.label.clone()
        };
        if let Some(ex) = inp.example.as_deref().filter(|s| !s.trim().is_empty()) {
            desc.push_str(&format!("（示例：{ex}）"));
        }
        field.insert("description".into(), json!(desc));
        if let Some(def) = inp.default_value.as_deref() {
            field.insert("default".into(), json!(def));
        }
        props.insert(inp.key.clone(), Value::Object(field));
    }

    props.insert(
        "dry_run".into(),
        json!({
            "type": "boolean",
            "default": false,
            "description": "仅预演窗口与元素定位（不执行真实点击或键盘输入），首次验证推荐设为 true"
        }),
    );
    props.insert(
        "heal".into(),
        json!({
            "type": "boolean",
            "default": false,
            "description": "当 Tier 1/2 定位未命中时按需调用 VLM 视觉自愈并写入 patches/"
        }),
    );
    props.insert(
        "approve_confirmations".into(),
        json!({
            "type": "boolean",
            "default": false,
            "description": "若技能包含红灯确认点（发送/提交/删除/支付等），必须在获得用户明确同意后设为 true 才允许实际执行"
        }),
    );

    let mut desc = format!(
        "运行本地 PTS 桌面技能「{}」（{} 步）。",
        reg.package.name,
        reg.package.steps.len()
    );
    if !reg.package.description.trim().is_empty() {
        desc.push(' ');
        desc.push_str(reg.package.description.trim());
    }
    if !reg.checkpoints.is_empty() {
        desc.push_str(&format!(
            " [安全提示：含 {} 个红灯确认点，实际执行前需向用户确认并传 approve_confirmations=true]",
            reg.checkpoints.len()
        ));
    }

    json!({
        "name": reg.tool_name,
        "description": desc,
        "inputSchema": {
            "type": "object",
            "properties": Value::Object(props),
            "additionalProperties": false
        }
    })
}
