use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Legacy linear `skill.json` schema version.
pub const SCHEMA_VERSION: u32 = 1;
/// Workflow DAG `skill.json` schema version.
pub const WORKFLOW_SCHEMA_VERSION: u32 = 2;

/// Screen-space rectangle in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RectPx {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl RectPx {
    /// Returns the center coordinate `(x, y)` in physical pixels.
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    /// Returns non-negative area in square pixels.
    pub fn area(&self) -> i64 {
        i64::from(self.width.max(0)) * i64::from(self.height.max(0))
    }

    /// Normalizes this rectangle relative to `window`.
    pub fn normalize_in(&self, window: &RectPx) -> RelRect {
        let win_w = f64::from(window.width.max(1));
        let win_h = f64::from(window.height.max(1));
        RelRect {
            x: (f64::from(self.x - window.x) / win_w).clamp(0.0, 1.0),
            y: (f64::from(self.y - window.y) / win_h).clamp(0.0, 1.0),
            width: (f64::from(self.width.max(0)) / win_w).clamp(0.0, 1.0),
            height: (f64::from(self.height.max(0)) / win_h).clamp(0.0, 1.0),
        }
    }

    /// Returns `true` when this rectangle covers more than `ratio` of `window`.
    pub fn is_oversized_in(&self, window: &RectPx, ratio: f64) -> bool {
        let win_area = window.area();
        if win_area <= 0 {
            return false;
        }
        (self.area() as f64 / win_area as f64) > ratio
    }
}

/// Window-normalized bounding box (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RelRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RelRect {
    /// Projects normalized coordinates back into `window` pixel coordinates.
    pub fn to_rect_in(&self, window: &RectPx) -> RectPx {
        let win_w = f64::from(window.width.max(1));
        let win_h = f64::from(window.height.max(1));
        RectPx {
            x: window.x + (self.x * win_w).round() as i32,
            y: window.y + (self.y * win_h).round() as i32,
            width: (self.width * win_w).round() as i32,
            height: (self.height * win_h).round() as i32,
        }
    }

    /// Returns the projected center point inside `window`.
    pub fn center_in(&self, window: &RectPx) -> (i32, i32) {
        self.to_rect_in(window).center()
    }
}

/// Target application window matcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppMatch {
    pub process: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
}

/// Windows UI Automation semantic locator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiaLocator {
    pub control_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aria_role: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ancestors: Vec<String>,
    #[serde(default)]
    pub is_blackbox_pane: bool,
}

/// Local visual / OCR fallback locator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VisualLocator {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_path: Option<String>,
    pub rel_rect: RelRect,
}

/// Multi-tier locator bundle attached to an actionable step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocatorBundle {
    pub app: AppMatch,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uia: Option<UiaLocator>,
    pub visual: VisualLocator,
}

/// Mouse button kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Action performed in a skill step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StepAction {
    Click { button: MouseButton },
    DoubleClick { button: MouseButton },
    TypeText { text: String },
    Hotkey {
        keys: Vec<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        allow_desktop: bool,
    },
    Scroll { delta_y: i32 },
    ExtractValue { target: String, save_as: String },
    Wait { ms: u64 },
}

/// Safety gate attached to a skill step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "level", rename_all = "snake_case")]
pub enum SafetyLevel {
    Safe,
    ConfirmBefore { reason: String },
}

impl Default for SafetyLevel {
    fn default() -> Self {
        Self::Safe
    }
}

/// Parameterizable input variable declared in a skill package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillInput {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub input_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
}

/// Single executable step in a skill package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillStep {
    pub id: String,
    pub intent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoken_note: Option<String>,
    pub action: StepAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<LocatorBundle>,
    #[serde(default)]
    pub safety: SafetyLevel,
}

/// Privacy redaction policy applied when exporting/sharing a skill.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyPolicy {
    #[serde(default)]
    pub redact_on_share: Vec<String>,
}

use crate::workflow::{
    NodeKind, WorkflowGraph, WorkflowOutput, WorkflowVarDef, steps_to_workflow_graph,
    workflow_to_linear_steps,
};

/// Top-level `skill.json` package manifest (supports v1 linear steps and v2 Workflow DAG).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillPackage {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub inputs: Vec<SkillInput>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<WorkflowOutput>,
    #[serde(default)]
    pub steps: Vec<SkillStep>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<WorkflowGraph>,
    #[serde(default)]
    pub privacy: PrivacyPolicy,
}

impl SkillPackage {
    /// Ensures `self.workflow` is populated (migrating v1 linear `steps` into a `WorkflowGraph`
    /// if missing) and updates `schema_version` to `WORKFLOW_SCHEMA_VERSION`.
    pub fn ensure_workflow(&mut self) -> &mut WorkflowGraph {
        if self.workflow.is_none() {
            let graph = steps_to_workflow_graph(&self.inputs, &self.outputs, &self.steps);
            self.workflow = Some(graph);
        }
        if self.schema_version < WORKFLOW_SCHEMA_VERSION {
            self.schema_version = WORKFLOW_SCHEMA_VERSION;
        }
        self.workflow.as_mut().expect("workflow populated")
    }

    /// Returns the effective `WorkflowGraph` without mutating `self`.
    pub fn effective_workflow(&self) -> WorkflowGraph {
        self.workflow
            .clone()
            .unwrap_or_else(|| steps_to_workflow_graph(&self.inputs, &self.outputs, &self.steps))
    }

    /// Synchronizes top-level `inputs`, `outputs`, and linear `steps` from `self.workflow`
    /// so `SkillSummary`, `SKILL.md`, and linear view stay consistent with the DAG.
    pub fn sync_from_workflow(&mut self) {
        let Some(graph) = &self.workflow else {
            return;
        };
        if let Some(start) = graph
            .nodes
            .iter()
            .find(|n| matches!(n.kind, NodeKind::Start { .. }))
        {
            if let NodeKind::Start { inputs } = &start.kind {
                self.inputs = inputs.iter().map(SkillInput::from).collect();
            }
        }
        if let Some(end) = graph
            .nodes
            .iter()
            .find(|n| matches!(n.kind, NodeKind::End { .. }))
        {
            if let NodeKind::End { outputs } = &end.kind {
                self.outputs = outputs.clone();
            }
        }
        self.steps = workflow_to_linear_steps(graph);
        if self.schema_version < WORKFLOW_SCHEMA_VERSION {
            self.schema_version = WORKFLOW_SCHEMA_VERSION;
        }
    }

    /// Synchronizes `Start` / `End` nodes inside `self.workflow` from top-level `inputs`/`outputs`.
    pub fn sync_workflow_io_from_top(&mut self) {
        let inputs_defs: Vec<WorkflowVarDef> = self.inputs.iter().map(WorkflowVarDef::from).collect();
        let outputs_defs = self.outputs.clone();
        let wf = self.ensure_workflow();
        for node in &mut wf.nodes {
            match &mut node.kind {
                NodeKind::Start { inputs } => *inputs = inputs_defs.clone(),
                NodeKind::End { outputs } => *outputs = outputs_defs.clone(),
                _ => {}
            }
        }
    }
}

/// Substitutes `{{key}}` placeholders in `text` using `vars`.
///
/// If a user accidentally wrapped a natural-language phrase (containing non-ASCII or spaces)
/// in `{{...}}` instead of using a declared ASCII variable key, unwraps the braces cleanly so
/// literal braces are never typed into target apps.
pub fn substitute_vars(text: &str, vars: &HashMap<String, String>) -> String {
    let mut out = text.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    let trimmed = out.trim();
    if trimmed.starts_with("{{") && trimmed.ends_with("}}") && trimmed.len() > 4 {
        let inner = &trimmed[2..trimmed.len() - 2];
        let looks_like_var_key =
            !inner.is_empty() && inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !looks_like_var_key && !inner.contains("{{") && !inner.contains("}}") {
            return inner.to_string();
        }
    }
    out
}

/// Returns the current UTC timestamp in ISO-8601 format (`YYYY-MM-DDTHH:MM:SSZ`) without
/// pulling in heavy date/time crates.
pub fn utc_iso_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}
