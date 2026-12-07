use serde::{Deserialize, Serialize};

use crate::skill::{
    LocatorBundle, MouseButton, PrivacyPolicy, RectPx, SCHEMA_VERSION, SafetyLevel, SkillPackage,
    SkillStep, StepAction,
};

/// Raw click event captured during a recording session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RawClickEvent {
    pub id: String,
    pub t_ms: u64,
    pub x: i32,
    pub y: i32,
    pub button: MouseButton,
    pub window_rect: RectPx,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_rect: Option<RectPx>,
    pub locator: LocatorBundle,
    pub capture_latency_ms: u64,
    pub blackbox_detected: bool,
    /// Fraction of pixels (`0.0..=1.0`) in the target window that changed shortly after the click.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_change_ratio: Option<f32>,
}

/// Raw keyboard event captured during a recording session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawKeyEvent {
    pub t_ms: u64,
    pub vk: u32,
    /// Printable character or named key (e.g. `"a"`, `"Enter"`, `"Backspace"`, `"Tab"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<String>,
    #[serde(default)]
    pub is_password_field: bool,
    pub app_process: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
}

/// Final committed text read from a focused input control via UIA ValuePattern
/// (captures real Chinese/IME composed text instead of raw Pinyin keystrokes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RawTextCommit {
    pub t_ms: u64,
    pub text: String,
    #[serde(default)]
    pub is_password_field: bool,
    pub app_process: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
}

/// Unified raw input stream item for Stage 1 pre-pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RawEvent {
    Click(RawClickEvent),
    Key(RawKeyEvent),
    TextCommit(RawTextCommit),
}

/// Time-aligned offline speech segment from ASR (M1.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpeechSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// Recorded probe session persisted as `session.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeSession {
    pub created_at_iso: String,
    pub dpi_aware: bool,
    pub events: Vec<RawClickEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub raw_stream: Vec<RawEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub speech: Vec<SpeechSegment>,
}

/// Checks if an element name suggests an irreversible high-risk action.
pub fn is_high_risk_label(label: &str) -> bool {
    let lower = label.to_lowercase();
    const KEYWORDS: &[&str] = &[
        "发送",
        "发布",
        "提交",
        "删除",
        "移除",
        "支付",
        "付款",
        "转账",
        "清空",
        "send",
        "publish",
        "submit",
        "delete",
        "remove",
        "pay",
        "checkout",
    ];
    KEYWORDS.iter().any(|kw| lower.contains(kw))
}

impl ProbeSession {
    /// Compiles raw probe clicks into a draft `SkillPackage` for replay and review.
    pub fn to_draft_skill(&self, id: &str, name: &str) -> SkillPackage {
        let steps = self
            .events
            .iter()
            .enumerate()
            .map(|(idx, event)| {
                let step_id = format!("step-{:02}", idx + 1);
                let label = event
                    .locator
                    .uia
                    .as_ref()
                    .and_then(|u| u.name.as_deref())
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        event
                            .locator
                            .uia
                            .as_ref()
                            .map(|u| format!("<{}>", u.control_type))
                    })
                    .unwrap_or_else(|| "目标位置".to_string());

                let intent = format!("在 {} 中点击「{}」", event.locator.app.process, label);
                let safety = if is_high_risk_label(&label) {
                    SafetyLevel::ConfirmBefore {
                        reason: format!("检测到高风险按钮「{label}」，执行前需确认"),
                    }
                } else {
                    SafetyLevel::Safe
                };

                SkillStep {
                    id: step_id,
                    intent,
                    spoken_note: None,
                    action: StepAction::Click {
                        button: event.button,
                    },
                    locator: Some(event.locator.clone()),
                    safety,
                }
            })
            .collect();

        SkillPackage {
            schema_version: SCHEMA_VERSION,
            id: id.to_string(),
            name: name.to_string(),
            description: format!("由 pts-probe 在 {} 录制的 {} 步桌面操作技能。", self.created_at_iso, self.events.len()),
            inputs: Vec::new(),
            outputs: Vec::new(),
            steps,
            workflow: None,
            privacy: PrivacyPolicy::default(),
        }
    }
}
