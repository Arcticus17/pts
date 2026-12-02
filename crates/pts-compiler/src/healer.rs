use std::fs;
use std::path::{Path, PathBuf};

use pts_core::{AppMatch, PtsError, RectPx, RelRect, SkillStep, UiaLocator};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::LlmConfig;
use crate::http::{HttpTransport, base64_encode};
use crate::ir::strip_json_fences;

/// Persisted self-healing patch written to `<skill_dir>/patches/<step_id>.json`.
///
/// Keeping patches separate from base `skill.json` preserves shareability and lets
/// subsequent runs return immediately to 0-Token Tier 1/2 execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocatorPatch {
    pub step_id: String,
    pub healed_at_iso: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_app: Option<AppMatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_uia: Option<UiaLocator>,
    pub new_rel_rect: RelRect,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_crop_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_ocr_text: Option<String>,
}

/// Manages `<skill_dir>/patches/<step_id>.json` files atomically.
pub struct PatchStore;

impl PatchStore {
    pub fn patch_path(skill_dir: &Path, step_id: &str) -> PathBuf {
        skill_dir.join("patches").join(format!("{step_id}.json"))
    }

    pub fn load(skill_dir: &Path, step_id: &str) -> Option<LocatorPatch> {
        let path = Self::patch_path(skill_dir, step_id);
        let raw = fs::read_to_string(path).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn save(skill_dir: &Path, patch: &LocatorPatch) -> Result<PathBuf, PtsError> {
        let path = Self::patch_path(skill_dir, &patch.step_id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(patch)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, body)?;
        fs::rename(&tmp, &path)?;
        Ok(path)
    }
}

/// Result returned by Tier 3 Vision LLM self-healing.
#[derive(Debug, Clone, PartialEq)]
pub struct VlmHealResult {
    pub found: bool,
    pub screen_point: Option<(i32, i32)>,
    pub rel_point: Option<(f64, f64)>,
    pub confidence: f32,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
struct RawVlmHealResponse {
    found: bool,
    #[serde(default)]
    x_norm: f64,
    #[serde(default)]
    y_norm: f64,
    #[serde(default)]
    confidence: f32,
    #[serde(default)]
    reason: String,
}

const HEALER_SYSTEM_PROMPT: &str = r#"You are a precise Windows UI visual locator for Tier 3 self-healing.
You receive the CURRENT window screenshot (and optionally the RECORDED reference screenshot with a red box around the original target) plus the step's intent.
Locate the center of the target UI element in the CURRENT window screenshot as normalized coordinates (x_norm in 0.0..1.0 from left to right, y_norm in 0.0..1.0 from top to bottom).
Output ONLY valid JSON:
{ "found": true, "x_norm": 0.42, "y_norm": 0.71, "confidence": 0.91, "reason": "short explanation" }
If the target is genuinely missing or obscured, output { "found": false, "x_norm": 0.0, "y_norm": 0.0, "confidence": 0.0, "reason": "..." }."#;

/// Invokes a Vision LLM on-demand to locate a drifted UI target inside `window_rect`.
pub fn heal_with_vlm(
    transport: &dyn HttpTransport,
    cfg: &LlmConfig,
    step: &SkillStep,
    current_window_png: &[u8],
    reference_context_png: Option<&[u8]>,
    window_rect: RectPx,
) -> Result<VlmHealResult, PtsError> {
    let mut user_parts = vec![json!({
        "type": "text",
        "text": format!(
            "Target step intent: {}\nSpoken note: {}\nLocate this element in the CURRENT window screenshot.",
            step.intent,
            step.spoken_note.as_deref().unwrap_or("none")
        )
    })];

    let cur_b64 = base64_encode(current_window_png);
    user_parts.push(json!({
        "type": "image_url",
        "image_url": { "url": format!("data:image/png;base64,{cur_b64}") }
    }));

    if let Some(ref_png) = reference_context_png {
        let ref_b64 = base64_encode(ref_png);
        user_parts.push(json!({
            "type": "text",
            "text": "Reference screenshot from original recording (red box marks original target):"
        }));
        user_parts.push(json!({
            "type": "image_url",
            "image_url": { "url": format!("data:image/png;base64,{ref_b64}") }
        }));
    }

    let req_body = json!({
        "model": cfg.effective_vision_model(),
        "temperature": 0.0,
        "response_format": { "type": "json_object" },
        "messages": [
            { "role": "system", "content": HEALER_SYSTEM_PROMPT },
            { "role": "user", "content": user_parts }
        ]
    })
    .to_string();

    let resp_raw = transport.post_json(
        &cfg.chat_completions_url(),
        cfg.api_key.as_deref(),
        &req_body,
        cfg.timeout_ms,
    )?;
    let val: Value = serde_json::from_str(&resp_raw)?;
    let content = val
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            PtsError::CaptureFailed("VLM response missing choices[0].message.content".into())
        })?;

    let parsed: RawVlmHealResponse = serde_json::from_str(strip_json_fences(content))?;
    if !parsed.found {
        return Ok(VlmHealResult {
            found: false,
            screen_point: None,
            rel_point: None,
            confidence: parsed.confidence.clamp(0.0, 1.0),
            reason: parsed.reason,
        });
    }

    let xn = parsed.x_norm.clamp(0.0, 1.0);
    let yn = parsed.y_norm.clamp(0.0, 1.0);
    let sx = window_rect.x + (xn * f64::from(window_rect.width.max(1))).round() as i32;
    let sy = window_rect.y + (yn * f64::from(window_rect.height.max(1))).round() as i32;

    Ok(VlmHealResult {
        found: true,
        screen_point: Some((sx, sy)),
        rel_point: Some((xn, yn)),
        confidence: parsed.confidence.clamp(0.0, 1.0),
        reason: parsed.reason,
    })
}
