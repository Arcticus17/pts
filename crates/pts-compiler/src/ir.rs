use std::collections::{HashMap, HashSet};

use pts_core::{
    CleanedStep, NodeKind, PrepassResult, PrivacyPolicy, PtsError, SCHEMA_VERSION, SafetyLevel,
    SkillInput, SkillPackage, SkillStep, SpeechSegment, StageGroup, StepAction,
    WORKFLOW_SCHEMA_VERSION, WorkflowGraph, WorkflowNode, WorkflowVarDef,
    render_interleaved_timeline,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::LlmConfig;
use crate::http::HttpTransport;

/// Single step produced by the Stage 2 LLM compiler.
///
/// The LLM references recorded steps strictly by `source_event_id` and NEVER outputs
/// raw UIA properties, pixel coordinates, or asset file paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IrStep {
    #[serde(default)]
    pub source_event_id: Option<String>,
    pub intent: String,
    #[serde(default)]
    pub spoken_note: Option<String>,
    #[serde(default)]
    pub action: Option<StepAction>,
    #[serde(default)]
    pub safety: Option<SafetyLevel>,
}

/// Stage grouping suggestion produced by the workflow-aware LLM compiler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IrStageGroup {
    pub title: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub step_ids: Vec<String>,
}

/// Structured Skill IR emitted by the 1-shot LLM compiler.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompiledSkillIr {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub inputs: Vec<SkillInput>,
    pub steps: Vec<IrStep>,
    #[serde(default)]
    pub groups: Vec<IrStageGroup>,
}

fn extract_placeholders(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            break;
        };
        let key = after[..end].trim();
        if !key.is_empty() {
            out.push(key.to_string());
        }
        rest = &after[end + 2..];
    }
    out
}

/// Stage 3 Deterministic Binder & Static Validator (0 Token, pure Rust).
///
/// Enforces:
/// 1. Every `source_event_id` MUST exist in the recorded pre-pass `EvidenceTable`.
/// 2. Original `LocatorBundle` and `assets/*.png` are hydrated exclusively from Rust evidence.
/// 3. Safety red-lights (`ConfirmBefore`) from Stage 1 can NEVER be downgraded by the LLM.
/// 4. Every `{{var}}` placeholder used in `TypeText` must be declared in `inputs` or a prior `ExtractValue`.
pub fn bind_ir_to_skill(
    skill_id: &str,
    ir: &CompiledSkillIr,
    prepass: &PrepassResult,
    _created_at_iso: &str,
) -> Result<SkillPackage, PtsError> {
    if ir.steps.is_empty() {
        return Err(PtsError::InvalidArgument(
            "compiled IR has 0 steps".into(),
        ));
    }

    let mut evidence: HashMap<&str, &CleanedStep> = HashMap::new();
    for step in &prepass.steps {
        evidence.insert(step.id.as_str(), step);
        if let Some(eid) = step.evidence_id.as_deref() {
            evidence.insert(eid, step);
        }
    }

    let mut declared_vars: HashSet<String> =
        ir.inputs.iter().map(|i| i.key.clone()).collect();
    let mut redact_on_share: Vec<String> = Vec::new();
    let mut bound_steps: Vec<SkillStep> = Vec::with_capacity(ir.steps.len());

    for (idx, ir_step) in ir.steps.iter().enumerate() {
        let step_id = format!("step-{:02}", idx + 1);
        let source = match ir_step.source_event_id.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(eid) => {
                let found = evidence.get(eid).copied().ok_or_else(|| {
                    PtsError::InvalidArgument(format!(
                        "step {step_id} references unknown source_event_id '{eid}'"
                    ))
                })?;
                Some(found)
            }
            None => None,
        };

        let action = match (&ir_step.action, source) {
            (Some(override_action), Some(src)) => {
                // Keep click/double-click locator semantics intact; allow parameterizing TypeText.
                match override_action {
                    StepAction::TypeText { .. }
                    | StepAction::Hotkey { .. }
                    | StepAction::ExtractValue { .. }
                    | StepAction::Wait { .. } => override_action.clone(),
                    _ => src.action.clone(),
                }
            }
            (Some(action), None) => action.clone(),
            (None, Some(src)) => src.action.clone(),
            (None, None) => {
                return Err(PtsError::InvalidArgument(format!(
                    "step {step_id} has neither source_event_id nor action"
                )));
            }
        };

        // Never allow LLM to leak or alter redacted passwords.
        let (final_action, is_password) = if source.is_some_and(|s| s.redacted_password) {
            redact_on_share.push(format!("{step_id}.typed_value"));
            (
                StepAction::TypeText {
                    text: "<REDACTED_PASSWORD>".into(),
                },
                true,
            )
        } else {
            (action, false)
        };

        // Validate {{var}} placeholders before registering new ExtractValue variables.
        if let StepAction::TypeText { text } = &final_action {
            for var in extract_placeholders(text) {
                if !declared_vars.contains(&var) {
                    return Err(PtsError::InvalidArgument(format!(
                        "step {step_id} references undeclared variable '{{{{{var}}}}}'"
                    )));
                }
            }
        }
        if let StepAction::ExtractValue { save_as, .. } = &final_action {
            declared_vars.insert(save_as.clone());
        }

        // Preserve Stage 1 safety red-lights; LLM can only add more confirmations, never weaken them.
        let safety = if is_password {
            SafetyLevel::ConfirmBefore {
                reason: "涉及密码输入，回放时需人工确认".into(),
            }
        } else if let Some(SafetyLevel::ConfirmBefore { reason }) = source.map(|s| &s.safety) {
            SafetyLevel::ConfirmBefore {
                reason: reason.clone(),
            }
        } else {
            ir_step.safety.clone().unwrap_or(SafetyLevel::Safe)
        };

        bound_steps.push(SkillStep {
            id: step_id,
            intent: ir_step.intent.trim().to_string(),
            spoken_note: ir_step.spoken_note.clone(),
            action: final_action,
            locator: source.and_then(|s| s.locator.clone()),
            safety,
        });
    }

    Ok(SkillPackage {
        schema_version: SCHEMA_VERSION,
        id: skill_id.to_string(),
        name: ir.name.trim().to_string(),
        description: ir.description.trim().to_string(),
        inputs: ir.inputs.clone(),
        outputs: Vec::new(),
        steps: bound_steps,
        workflow: None,
        privacy: PrivacyPolicy { redact_on_share },
    })
}

pub(crate) fn strip_json_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```json") {
        rest.trim().strip_suffix("```").unwrap_or(rest).trim()
    } else if let Some(rest) = trimmed.strip_prefix("```") {
        rest.trim().strip_suffix("```").unwrap_or(rest).trim()
    } else {
        trimmed
    }
}

fn extract_assistant_content(response_json: &str) -> Result<String, PtsError> {
    let val: Value = serde_json::from_str(response_json)?;
    let content = val
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            PtsError::CaptureFailed("LLM response missing choices[0].message.content".into())
        })?;
    Ok(content.to_string())
}

const COMPILER_SYSTEM_PROMPT: &str = r#"You are the PTS (Products to Skills) Stage 2 semantic compiler.
Convert the recorded desktop timeline (actions + optional speech) into a clean, reusable JSON Skill IR.

STRICT RULES:
1. Output ONLY valid JSON matching this schema:
{
  "name": "简短中文技能名",
  "description": "一句话说明用途",
  "inputs": [
    { "key": "query", "label": "搜索关键词", "type": "string", "example": "go语言教程" }
  ],
  "steps": [
    {
      "source_event_id": "ev_01",
      "intent": "清晰的中文步骤意图",
      "spoken_note": null,
      "action": null,
      "safety": { "level": "safe" }
    }
  ]
}
2. Every recorded click/type/hotkey MUST cite its exact `source_event_id` from the bracketed `[ev_...]` tag in the timeline. NEVER invent event IDs, pixel coordinates, or UIA properties.
3. For unchanged clicks, double-clicks, or hotkeys, keep `"action": null` (the runtime binds the exact recorded action). Only override `"action"` when parameterizing text (`{ "type": "type_text", "text": "{{query}}" }`), emitting a hotkey (`{ "type": "hotkey", "keys": ["Enter"] }` — `keys` MUST be a JSON array of strings), or inserting a wait (`{ "type": "wait", "ms": 500 }`).
4. Parameterize concrete user-specific values (like search terms, commands, filenames, amounts) into `inputs` (`example` and `default_value` MUST be strings or null). Every `{{var}}` MUST be declared in `inputs` or an earlier `extract_value` step.
5. For irreversible actions (发送/发布/提交/删除/支付/Send/Submit/Delete), set `"safety": { "level": "confirm_before", "reason": "..." }`.
6. ALWAYS drop meaningless stray clicks on blank areas (such as `uia=(Pane "")` with no subsequent typing) or redundant accidental clicks, keeping only the clean repeatable workflow steps.
7. Optionally include `"groups": [{ "title": "简短阶段名", "color": "indigo", "step_ids": ["ev_01", "ev_text_02"] }]` (referencing exact `source_event_id`s) to logically group longer workflows into collapsible stages."#;

fn split_hotkey_string(raw: &str) -> Vec<Value> {
    let trimmed = raw.trim();
    if trimmed == "+" {
        return vec![Value::String("+".into())];
    }
    trimmed
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| Value::String(s.to_string()))
        .collect()
}

fn coerce_opt_string(v: &mut Value) {
    match v {
        Value::Null | Value::String(_) => {}
        Value::Number(n) => *v = Value::String(n.to_string()),
        Value::Bool(b) => *v = Value::String(b.to_string()),
        _ => {}
    }
}

/// Normalizes minor LLM JSON formatting quirks before strict `CompiledSkillIr` deserialization
/// (for example `"keys": "Enter"` -> `["Enter"]`, `"keys": "Ctrl+C"` -> `["Ctrl", "C"]`,
/// numeric `example` -> string, or shorthand `"safety": "safe"` -> `{ "level": "safe" }`).
fn normalize_ir_json(root: &mut Value) {
    let Some(obj) = root.as_object_mut() else {
        return;
    };

    if let Some(inputs) = obj.get_mut("inputs").and_then(Value::as_array_mut) {
        for inp in inputs {
            let Some(io) = inp.as_object_mut() else {
                continue;
            };
            if !io.contains_key("type") {
                io.insert("type".into(), Value::String("string".into()));
            }
            if !io.contains_key("label") {
                let fallback = io
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("参数")
                    .to_string();
                io.insert("label".into(), Value::String(fallback));
            }
            if let Some(ex) = io.get_mut("example") {
                coerce_opt_string(ex);
            }
            if let Some(def) = io.get_mut("default_value") {
                coerce_opt_string(def);
            }
        }
    }

    if let Some(steps) = obj.get_mut("steps").and_then(Value::as_array_mut) {
        for step in steps {
            let Some(so) = step.as_object_mut() else {
                continue;
            };

            if let Some(safety) = so.get_mut("safety") {
                match safety {
                    Value::String(s) => {
                        let lvl = s.trim().to_ascii_lowercase();
                        *safety = if lvl == "confirm_before" {
                            json!({ "level": "confirm_before", "reason": "高风险操作，执行前需确认" })
                        } else {
                            json!({ "level": "safe" })
                        };
                    }
                    Value::Object(map) => {
                        if let Some(Value::String(lvl)) = map.get_mut("level") {
                            *lvl = lvl.trim().to_ascii_lowercase();
                        }
                        if map.get("level").and_then(Value::as_str) == Some("confirm_before")
                            && !map.contains_key("reason")
                        {
                            map.insert(
                                "reason".into(),
                                Value::String("高风险操作，执行前需确认".into()),
                            );
                        }
                    }
                    _ => {}
                }
            }

            if let Some(Value::Object(act)) = so.get_mut("action") {
                if let Some(Value::String(ty)) = act.get_mut("type") {
                    let lower = ty.trim().to_ascii_lowercase();
                    let norm = match lower.as_str() {
                        "typetext" | "type_text" | "type" => "type_text",
                        "doubleclick" | "double_click" | "dblclick" => "double_click",
                        "extractvalue" | "extract_value" => "extract_value",
                        "hotkey" | "key" | "keypress" => "hotkey",
                        "click" => "click",
                        "scroll" => "scroll",
                        "wait" | "sleep" => "wait",
                        other => other,
                    };
                    *ty = norm.to_string();
                }

                let action_type = act
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                match action_type.as_str() {
                    "hotkey" => {
                        if !act.contains_key("keys") {
                            if let Some(single_key) = act.remove("key") {
                                act.insert("keys".into(), single_key);
                            }
                        }
                        if let Some(keys_val) = act.get_mut("keys") {
                            if let Value::String(s) = keys_val {
                                *keys_val = Value::Array(split_hotkey_string(s));
                            }
                        }
                    }
                    "click" | "double_click" => {
                        match act.get_mut("button") {
                            Some(Value::String(b)) => *b = b.trim().to_ascii_lowercase(),
                            None => {
                                act.insert("button".into(), Value::String("left".into()));
                            }
                            _ => {}
                        }
                    }
                    "wait" => {
                        if let Some(ms_val) = act.get_mut("ms") {
                            if let Value::String(s) = ms_val {
                                if let Ok(n) = s.trim().parse::<u64>() {
                                    *ms_val = Value::from(n);
                                }
                            } else if let Some(f) = ms_val.as_f64() {
                                if f >= 0.0 {
                                    *ms_val = Value::from(f.round() as u64);
                                }
                            }
                        }
                    }
                    "type_text" => {
                        if let Some(text_val) = act.get_mut("text") {
                            coerce_opt_string(text_val);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn parse_compiled_ir(clean_json: &str) -> Result<CompiledSkillIr, String> {
    let mut val: Value =
        serde_json::from_str(clean_json).map_err(|e| format!("JSON parse error: {e}"))?;
    normalize_ir_json(&mut val);
    serde_json::from_value(val).map_err(|e| format!("JSON parse error: {e}"))
}

/// Runs the Stage 2 1-shot LLM compiler + Stage 3 deterministic binder (max 1 auto-repair retry).
fn compile_ir_and_bind(
    transport: &dyn HttpTransport,
    cfg: &LlmConfig,
    skill_id: &str,
    prepass: &PrepassResult,
    speech: &[SpeechSegment],
    created_at_iso: &str,
) -> Result<(SkillPackage, CompiledSkillIr), PtsError> {
    let timeline = render_interleaved_timeline(&prepass.steps, speech);
    if timeline.trim().is_empty() {
        return Err(PtsError::InvalidArgument(
            "timeline is empty; nothing to compile".into(),
        ));
    }

    let url = cfg.chat_completions_url();
    let mut messages = vec![
        json!({ "role": "system", "content": COMPILER_SYSTEM_PROMPT }),
        json!({
            "role": "user",
            "content": format!("Here is the recorded timeline:\n\n{timeline}")
        }),
    ];

    for attempt in 0..2 {
        let req_body = json!({
            "model": cfg.model,
            "temperature": 0.1,
            "response_format": { "type": "json_object" },
            "messages": messages,
        })
        .to_string();

        let resp_raw = transport.post_json(&url, cfg.api_key.as_deref(), &req_body, cfg.timeout_ms)?;
        let content = extract_assistant_content(&resp_raw)?;
        let clean_json = strip_json_fences(&content);

        let parsed: Result<CompiledSkillIr, String> = parse_compiled_ir(clean_json);
        let bound = parsed.and_then(|ir| {
            bind_ir_to_skill(skill_id, &ir, prepass, created_at_iso)
                .map(|pkg| (pkg, ir))
                .map_err(|e| e.to_string())
        });

        match bound {
            Ok(tuple) => return Ok(tuple),
            Err(err_msg) if attempt == 0 => {
                messages.push(json!({ "role": "assistant", "content": content }));
                messages.push(json!({
                    "role": "user",
                    "content": format!(
                        "Validation failed: {err_msg}. Fix ONLY this issue and output valid JSON again."
                    )
                }));
            }
            Err(err_msg) => {
                return Err(PtsError::InvalidArgument(format!(
                    "LLM compiler failed validation after retry: {err_msg}"
                )));
            }
        }
    }

    unreachable!()
}

/// Runs the Stage 2 1-shot LLM compiler + Stage 3 deterministic binder (max 1 auto-repair retry).
pub fn compile_with_llm(
    transport: &dyn HttpTransport,
    cfg: &LlmConfig,
    skill_id: &str,
    prepass: &PrepassResult,
    speech: &[SpeechSegment],
    created_at_iso: &str,
) -> Result<SkillPackage, PtsError> {
    let (pkg, _) = compile_ir_and_bind(transport, cfg, skill_id, prepass, speech, created_at_iso)?;
    Ok(pkg)
}

fn has_manual_orchestration(wf: &WorkflowGraph) -> bool {
    if !wf.groups.is_empty() {
        return true;
    }
    if wf.edges.iter().any(|e| e.source_handle != "out") {
        return true;
    }
    for node in &wf.nodes {
        match &node.kind {
            NodeKind::Start { .. } => {}
            NodeKind::End { outputs } => {
                if !outputs.is_empty() {
                    return true;
                }
            }
            NodeKind::UiAction { .. } => {
                if node.parent_loop_id.is_some() {
                    return true;
                }
            }
            _ => return true,
        }
    }
    false
}

fn prepass_from_nodes(nodes: &[&WorkflowNode]) -> PrepassResult {
    let mut steps = Vec::with_capacity(nodes.len());
    for (idx, node) in nodes.iter().enumerate() {
        let NodeKind::UiAction { step } = &node.kind else {
            continue;
        };
        let app = step
            .locator
            .as_ref()
            .map(|l| l.app.process.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "window".into());
        steps.push(CleanedStep {
            id: node.id.clone(),
            t_ms: (idx as u64 + 1) * 1000,
            app,
            window_title: step
                .locator
                .as_ref()
                .and_then(|l| l.app.title_pattern.clone()),
            intent: if node.label.trim().is_empty() {
                step.intent.clone()
            } else {
                node.label.clone()
            },
            action: step.action.clone(),
            locator: step.locator.clone(),
            safety: step.safety.clone(),
            evidence_id: Some(node.id.clone()),
            redacted_password: false,
        });
    }
    PrepassResult {
        steps,
        dropped_noop_clicks: 0,
        merged_double_clicks: 0,
        merged_keystrokes: 0,
        redacted_passwords: 0,
    }
}

fn apply_ir_groups_to_workflow(
    wf: &mut WorkflowGraph,
    ir: &CompiledSkillIr,
    prepass: &PrepassResult,
) {
    if ir.groups.is_empty() {
        return;
    }
    // Map source_event_id and prepass step id -> compiled step_id ("step-01", ...)
    let mut ev_to_step_id: HashMap<String, String> = HashMap::new();
    for (idx, ir_step) in ir.steps.iter().enumerate() {
        let compiled_id = format!("step-{:02}", idx + 1);
        ev_to_step_id.insert(compiled_id.clone(), compiled_id.clone());
        if let Some(eid) = ir_step.source_event_id.as_deref() {
            ev_to_step_id.insert(eid.to_string(), compiled_id.clone());
        }
    }
    for (idx, cs) in prepass.steps.iter().enumerate() {
        let fallback_id = format!("step-{:02}", idx + 1);
        ev_to_step_id.entry(cs.id.clone()).or_insert(fallback_id);
    }

    let mut groups = Vec::new();
    for (g_idx, grp) in ir.groups.iter().enumerate() {
        let gid = format!("grp-{}", g_idx + 1);
        let mut matched_any = false;
        for raw_ref in &grp.step_ids {
            let target_id = ev_to_step_id
                .get(raw_ref)
                .map(String::as_str)
                .unwrap_or(raw_ref.as_str());
            if let Some(node) = wf
                .nodes
                .iter_mut()
                .find(|n| n.id == target_id && matches!(n.kind, NodeKind::UiAction { .. }))
            {
                if node.group_id.is_none() {
                    node.group_id = Some(gid.clone());
                    matched_any = true;
                }
            }
        }
        if matched_any {
            groups.push(StageGroup {
                id: gid,
                title: if grp.title.trim().is_empty() {
                    format!("阶段 {}", g_idx + 1)
                } else {
                    grp.title.trim().to_string()
                },
                color: grp.color.clone().unwrap_or_else(|| "indigo".into()),
                collapsed: false,
            });
        }
    }
    if !groups.is_empty() {
        wf.groups = groups;
    }
}

/// Workflow-aware incremental AI compiler:
/// - On fresh/linear recordings, compiles into a v2 Workflow DAG, marks nodes `compiled = true`,
///   and applies optional `StageGroup` groupings suggested by the LLM.
/// - On manually orchestrated workflows (custom Condition/Loop/LLM/HumanGate/SubSkill/Comment or
///   StageGroups), preserves all manual nodes, edges, and groups intact and ONLY compiles
///   remaining `compiled == false` UI nodes + appends newly discovered `Start.inputs`.
pub fn compile_workflow_incremental(
    transport: &dyn HttpTransport,
    cfg: &LlmConfig,
    skill_id: &str,
    existing_pkg: Option<&SkillPackage>,
    prepass: Option<&PrepassResult>,
    speech: &[SpeechSegment],
    created_at_iso: &str,
) -> Result<SkillPackage, PtsError> {
    if let Some(existing) = existing_pkg {
        let mut base = existing.clone();
        base.ensure_workflow();
        if let Some(wf) = base.workflow.as_mut() {
            if has_manual_orchestration(wf) {
                let uncompiled: Vec<&WorkflowNode> = wf
                    .nodes
                    .iter()
                    .filter(|n| !n.compiled && matches!(n.kind, NodeKind::UiAction { .. }))
                    .collect();
                if uncompiled.is_empty() {
                    base.schema_version = WORKFLOW_SCHEMA_VERSION;
                    base.sync_from_workflow();
                    return Ok(base);
                }

                let uncompiled_prepass = prepass_from_nodes(&uncompiled);
                let (compiled_sub, ir) = compile_ir_and_bind(
                    transport,
                    cfg,
                    skill_id,
                    &uncompiled_prepass,
                    speech,
                    created_at_iso,
                )?;

                // Map each compiled step back to its original uncompiled node ID.
                let mut by_orig_id: HashMap<String, &SkillStep> = HashMap::new();
                for (idx, ir_step) in ir.steps.iter().enumerate() {
                    if let Some(step) = compiled_sub.steps.get(idx) {
                        if let Some(eid) = ir_step.source_event_id.as_deref() {
                            by_orig_id.insert(eid.to_string(), step);
                        }
                    }
                }

                for node in &mut wf.nodes {
                    if !node.compiled {
                        if let NodeKind::UiAction { step } = &mut node.kind {
                            if let Some(compiled_step) = by_orig_id.get(&node.id) {
                                node.label = compiled_step.intent.clone();
                                step.intent = compiled_step.intent.clone();
                                step.spoken_note = compiled_step.spoken_note.clone();
                                step.action = compiled_step.action.clone();
                                if let SafetyLevel::ConfirmBefore { .. } = &compiled_step.safety {
                                    step.safety = compiled_step.safety.clone();
                                }
                            }
                            node.compiled = true;
                        }
                    }
                }

                if let Some(start_node) = wf
                    .nodes
                    .iter_mut()
                    .find(|n| matches!(n.kind, NodeKind::Start { .. }))
                {
                    if let NodeKind::Start { inputs } = &mut start_node.kind {
                        for inp in &compiled_sub.inputs {
                            if !inputs.iter().any(|existing_inp| existing_inp.key == inp.key) {
                                inputs.push(WorkflowVarDef::from(inp));
                            }
                        }
                    }
                }

                base.schema_version = WORKFLOW_SCHEMA_VERSION;
                base.sync_from_workflow();
                return Ok(base);
            }
        }
    }

    let synth_owned: Option<PrepassResult> = if prepass.is_none() {
        existing_pkg.and_then(|p| {
            let mut tmp = p.clone();
            tmp.ensure_workflow();
            tmp.workflow.map(|wf| {
                let ui_nodes: Vec<&WorkflowNode> = wf
                    .nodes
                    .iter()
                    .filter(|n| matches!(n.kind, NodeKind::UiAction { .. }))
                    .collect();
                prepass_from_nodes(&ui_nodes)
            })
        })
    } else {
        None
    };

    let effective_prepass = prepass
        .or(synth_owned.as_ref())
        .ok_or_else(|| PtsError::InvalidArgument("缺少可编译的录制事件流".into()))?;

    let (mut pkg, ir) = compile_ir_and_bind(
        transport,
        cfg,
        skill_id,
        effective_prepass,
        speech,
        created_at_iso,
    )?;
    pkg.schema_version = WORKFLOW_SCHEMA_VERSION;
    pkg.ensure_workflow();
    if let Some(wf) = pkg.workflow.as_mut() {
        for node in &mut wf.nodes {
            node.compiled = true;
        }
        apply_ir_groups_to_workflow(wf, &ir, effective_prepass);
    }
    pkg.sync_from_workflow();
    Ok(pkg)
}
