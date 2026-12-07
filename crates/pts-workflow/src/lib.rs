use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use pts_compiler::{LlmNodeOutput, LocatorPatch, PatchStore};
use pts_core::{
    AppMatch, CompareOp, ConditionBranch, ConditionClause, ConditionLogic, ExtractSource,
    HumanGateMode, LlmResponseFormat, LoopMode, NodeErrorPolicy, NodeKind, PtsError, RectPx,
    SafetyLevel, SkillPackage, SkillStep, StepAction, TransformMode, WorkflowGraph, WorkflowNode,
    WorkflowVarDef, kahn_sort_scope, lookup_var_path, resolve_template_expr, utc_iso_now,
    validate_workflow_dag, value_to_display_string,
};
use pts_win::{
    HookInputEvent, LocateTier, UiaWorker, WindowInfo, capture_rect, capture_virtual_screen,
    check_ui_condition, effective_step_app, execute_click, execute_double_click, execute_hotkey,
    execute_type_text, extract_dominant_ocr_text, find_window_by_app, focus_window,
    foreground_window, is_desktop_app, is_desktop_window, is_terminal_process,
    is_windows_search_app, is_windows_search_process, locate_step_with_wait,
    open_windows_search_window, paste_text_via_clipboard_ctrl_v, read_clipboard_text,
    read_ocr_locator_text, read_uia_locator_text, reveal_desktop_if_needed,
    should_wait_for_launched_app, snapshot_visible_hwnds, step_triggers_uac,
    summon_windows_search, wait_for_launched_app_window,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Runtime options passed into the unified Workflow execution engine.
#[derive(Debug, Clone)]
pub struct WorkflowRunOptions {
    pub skill_dir: PathBuf,
    pub dry_run: bool,
    pub heal: bool,
    pub start_node_id: Option<String>,
    pub single_node_only: bool,
    pub user_vars: HashMap<String, Value>,
}

/// Real-time execution event emitted per lifecycle transition and node step.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowRunEvent {
    pub phase: String,
    pub node_id: String,
    pub node_label: String,
    pub node_kind: String,
    pub step_index: usize,
    pub total_steps: usize,
    pub tier: String,
    pub confidence: f32,
    pub latency_ms: u64,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs_snapshot: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outputs_snapshot: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_reason: Option<String>,
}

/// Outcome returned by a host after Tier 4 Teach-Once interaction.
#[derive(Debug, Clone)]
pub enum WorkflowTeachOutcome {
    Learned {
        detail: String,
        learned_app: AppMatch,
        point: (i32, i32),
        user_already_double_clicked: bool,
    },
    Skipped,
    Aborted(String),
}

/// VLM self-healing coordinate outcome returned by a host.
#[derive(Debug, Clone)]
pub struct VlmHealResult {
    pub screen_point: (i32, i32),
    pub confidence: f32,
    pub reason: String,
}

/// Captured input/output snapshot for a single executed node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeSnapshot {
    pub status: String,
    pub latency_ms: u64,
    pub tier: String,
    pub detail: String,
    pub inputs: Value,
    pub outputs: Value,
}

/// Summary report returned upon completion of a workflow run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowExecutionReport {
    pub status: String,
    pub summary: String,
    pub outputs: HashMap<String, Value>,
    pub node_snapshots: HashMap<String, NodeSnapshot>,
    pub elapsed_ms: u64,
}

/// Host abstraction decoupling the workflow engine from Tauri UI vs headless MCP.
pub trait WorkflowHost {
    fn emit_event(&self, event: WorkflowRunEvent);

    fn hide_main_window(&self) {}

    fn wait_confirmation(
        &self,
        node_id: &str,
        step_index: usize,
        total_steps: usize,
        intent: &str,
        reason: &str,
        abort_flag: &Arc<AtomicBool>,
    ) -> bool;

    fn wait_teach_once(
        &self,
        node_id: &str,
        step_index: usize,
        total_steps: usize,
        step: &SkillStep,
        is_double: bool,
        abort_flag: &Arc<AtomicBool>,
    ) -> Option<WorkflowTeachOutcome>;

    fn vlm_heal(
        &self,
        _step: &SkillStep,
        _win_rect: RectPx,
        _cur_png: &[u8],
        _ref_png: Option<&[u8]>,
    ) -> Option<VlmHealResult> {
        None
    }

    fn run_llm_node(
        &self,
        _system_prompt: &str,
        _user_prompt: &str,
        _response_format: LlmResponseFormat,
        _output_vars: &[String],
        _screenshot_png: Option<&[u8]>,
    ) -> Result<LlmNodeOutput, String> {
        Err("当前未配置大模型 API（请先在设置中配置模型与 API Key）".into())
    }

    fn wait_human_gate(
        &self,
        _node_id: &str,
        _step_index: usize,
        _total_steps: usize,
        _node_label: &str,
        _mode: HumanGateMode,
        _prompt: &str,
        _input_fields: &[WorkflowVarDef],
        _abort_flag: &Arc<AtomicBool>,
    ) -> Result<HashMap<String, Value>, String> {
        Err("当前宿主不支持人工介入交互节点".into())
    }

    fn load_subskill(&self, _skill_id: &str) -> Result<(SkillPackage, PathBuf), String> {
        Err("当前宿主不支持子技能嵌套加载".into())
    }
}

/// Shared execution state carried across nodes in a single workflow run.
struct ExecContext<'a> {
    graph: &'a WorkflowGraph,
    skill_dir: &'a Path,
    dry_run: bool,
    heal: bool,
    uia: Option<&'a UiaWorker>,
    hook_rx: Option<&'a Receiver<HookInputEvent>>,
    abort_flag: &'a Arc<AtomicBool>,
    host: &'a dyn WorkflowHost,
    vars: HashMap<String, Value>,
    node_outputs: HashMap<String, Value>,
    snapshots: HashMap<String, NodeSnapshot>,
    call_stack: Vec<String>,
    last_app: Option<AppMatch>,
    last_search_query: Option<String>,
    extra_wait_next_ms: u64,
    tier1: usize,
    tier2: usize,
    tier3: usize,
    tier4: usize,
    missed: usize,
    skipped_nodes: usize,
}

fn node_kind_tag(kind: &NodeKind) -> &'static str {
    match kind {
        NodeKind::Start { .. } => "start",
        NodeKind::End { .. } => "end",
        NodeKind::UiAction { .. } => "ui_action",
        NodeKind::Extract { .. } => "extract",
        NodeKind::Transform { .. } => "transform",
        NodeKind::Condition { .. } => "condition",
        NodeKind::Loop { .. } => "loop",
        NodeKind::Llm { .. } => "llm",
        NodeKind::HumanGate { .. } => "human_gate",
        NodeKind::SubSkill { .. } => "sub_skill",
        NodeKind::Comment { .. } => "comment",
    }
}

fn app_match_from_window(win: &WindowInfo) -> AppMatch {
    let process = if !win.process_name.is_empty() {
        win.process_name.clone()
    } else if is_desktop_window(win) {
        "explorer.exe".into()
    } else if !win.class_name.is_empty() {
        win.class_name.clone()
    } else {
        "window".into()
    };
    AppMatch {
        process,
        title_pattern: if win.title.is_empty() {
            None
        } else {
            Some(win.title.clone())
        },
        class_name: if win.class_name.is_empty() {
            None
        } else {
            Some(win.class_name.clone())
        },
    }
}

fn is_global_shell_hotkey(keys: &[String]) -> bool {
    keys.iter().any(|k| {
        k.eq_ignore_ascii_case("Win")
            || k.eq_ignore_ascii_case("Alt")
            || k.eq_ignore_ascii_case("Ctrl")
    })
}

fn is_search_confirm_or_nav_hotkey(keys: &[String]) -> bool {
    keys.len() == 1
        && matches!(
            keys[0].trim().to_ascii_lowercase().as_str(),
            "enter" | "return" | "tab" | "up" | "down" | "left" | "right" | "escape" | "esc"
        )
}

fn is_enter_hotkey(keys: &[String]) -> bool {
    keys.len() == 1
        && matches!(
            keys[0].trim().to_ascii_lowercase().as_str(),
            "enter" | "return"
        )
}

fn ensure_non_desktop_focus(
    step_app: Option<&AppMatch>,
    last_app: Option<&AppMatch>,
    allow_desktop: bool,
) -> Result<(), String> {
    if allow_desktop {
        return Ok(());
    }
    let is_safe_fg = |fg: &WindowInfo| {
        !is_desktop_window(fg) && !is_windows_search_process(&fg.process_name)
    };
    if foreground_window().as_ref().is_some_and(is_safe_fg) {
        return Ok(());
    }
    if let Some(target) = step_app
        .filter(|a| !is_desktop_app(a) && !is_windows_search_app(a))
        .or_else(|| last_app.filter(|a| !is_desktop_app(a) && !is_windows_search_app(a)))
    {
        if let Some(w) = find_window_by_app(target) {
            let _ = focus_window(w.hwnd);
            thread::sleep(Duration::from_millis(120));
            if foreground_window().as_ref().is_some_and(is_safe_fg) {
                return Ok(());
            }
        }
    }
    if foreground_window().is_none() {
        return Err(
            "当前无可用前台窗口（可能处于 Windows UAC 确认框或锁屏界面），为防止输入丢失已安全停止"
                .into(),
        );
    }
    Err("目标应用窗口尚未弹出（当前焦点仍在桌面或系统搜索栏），为防止误操作已安全停止".into())
}

fn next_ui_step_after<'a>(
    graph: &'a WorkflowGraph,
    node_id: &str,
    out_handle: &str,
) -> Option<&'a SkillStep> {
    let edge = graph
        .edges
        .iter()
        .find(|e| e.source == node_id && e.source_handle == out_handle)
        .or_else(|| graph.edges.iter().find(|e| e.source == node_id))?;
    let next_node = graph.find_node(&edge.target)?;
    if let NodeKind::UiAction { step } = &next_node.kind {
        Some(step)
    } else {
        None
    }
}

enum SearchTargetCheck {
    TargetsSearch,
    HijackedByPatch { next_label: String, patched_process: String },
    Other,
}

fn check_next_node_windows_search(
    graph: &WorkflowGraph,
    node_id: &str,
    skill_dir: &Path,
) -> SearchTargetCheck {
    for edge in graph.edges.iter().filter(|e| e.source == node_id) {
        let Some(next) = graph.find_node(&edge.target) else {
            continue;
        };
        if let NodeKind::UiAction { step } = &next.kind {
            let eff = effective_step_app(step, skill_dir);
            if eff.as_ref().is_some_and(is_windows_search_app) {
                return SearchTargetCheck::TargetsSearch;
            }
            if step
                .locator
                .as_ref()
                .is_some_and(|b| is_windows_search_app(&b.app))
            {
                if let Some(patched) = eff {
                    return SearchTargetCheck::HijackedByPatch {
                        next_label: next.label.clone(),
                        patched_process: patched.process,
                    };
                }
            }
        }
    }
    SearchTargetCheck::Other
}

fn step_intent_implies_windows_search(node: &WorkflowNode, step: &SkillStep) -> bool {
    let text = format!("{} {}", node.label, step.intent).to_ascii_lowercase();
    text.contains("searchhost") || node.label.contains("搜索框") || step.intent.contains("搜索框")
}

/// Evaluates a single `ConditionClause` against current runtime variables (and live Windows UI).
pub fn evaluate_clause(
    clause: &ConditionClause,
    vars: &HashMap<String, Value>,
    uia: Option<&UiaWorker>,
    dry_run: bool,
) -> bool {
    match clause {
        ConditionClause::VarCompare {
            left_expr,
            op,
            right_expr,
        } => {
            let left = resolve_template_expr(left_expr, vars);
            let right = resolve_template_expr(right_expr, vars);
            compare_strings(&left, *op, &right)
        }
        ConditionClause::UiStateCheck {
            check,
            app,
            uia: uia_loc,
            text,
        } => {
            if dry_run {
                return true;
            }
            let Some(uia_worker) = uia else {
                return false;
            };
            let resolved_text = resolve_template_expr(text, vars);
            check_ui_condition(
                uia_worker,
                *check,
                app.as_ref(),
                uia_loc.as_ref(),
                &resolved_text,
            )
        }
    }
}

/// Compares two resolved strings with `CompareOp`.
pub fn compare_strings(left: &str, op: CompareOp, right: &str) -> bool {
    let l = left.trim();
    let r = right.trim();
    match op {
        CompareOp::Eq => l == r,
        CompareOp::Neq => l != r,
        CompareOp::Contains => l.contains(r),
        CompareOp::NotContains => !l.contains(r),
        CompareOp::Gt => match (l.parse::<f64>(), r.parse::<f64>()) {
            (Ok(a), Ok(b)) => a > b,
            _ => l > r,
        },
        CompareOp::Lt => match (l.parse::<f64>(), r.parse::<f64>()) {
            (Ok(a), Ok(b)) => a < b,
            _ => l < r,
        },
        CompareOp::Empty => l.is_empty(),
        CompareOp::NotEmpty => !l.is_empty(),
        CompareOp::RegexMatch => Regex::new(r).is_ok_and(|re| re.is_match(l)),
    }
}

/// Evaluates an ordered list of `ConditionBranch`es and returns `(matched_handle, branch_label)`.
pub fn select_condition_branch(
    branches: &[ConditionBranch],
    vars: &HashMap<String, Value>,
    uia: Option<&UiaWorker>,
    dry_run: bool,
) -> (String, String) {
    for branch in branches {
        if branch.clauses.is_empty() {
            continue;
        }
        let matched = match branch.logic {
            ConditionLogic::And => branch
                .clauses
                .iter()
                .all(|c| evaluate_clause(c, vars, uia, dry_run)),
            ConditionLogic::Or => branch
                .clauses
                .iter()
                .any(|c| evaluate_clause(c, vars, uia, dry_run)),
        };
        if matched {
            return (branch.id.clone(), branch.label.clone());
        }
    }
    ("else".to_string(), "否则 (Else)".to_string())
}

/// Executes a pure `Transform` operation against `vars`.
pub fn execute_transform_pure(
    mode: TransformMode,
    expr: &str,
    pattern: Option<&str>,
    vars: &HashMap<String, Value>,
) -> Result<Value, String> {
    let rendered = resolve_template_expr(expr, vars);
    match mode {
        TransformMode::Template => Ok(Value::String(rendered)),
        TransformMode::RegexExtract => {
            let pat = pattern.unwrap_or("").trim();
            if pat.is_empty() {
                return Err("正则提取模式需要填写正则表达式".into());
            }
            let re = Regex::new(pat).map_err(|e| format!("无效正则表达式: {e}"))?;
            let caps = re.captures(&rendered);
            let extracted = caps
                .and_then(|c| c.get(1).or_else(|| c.get(0)))
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            Ok(Value::String(extracted))
        }
        TransformMode::JsonPath => {
            let path = pattern.unwrap_or("").trim();
            let parsed: Value = serde_json::from_str(&rendered)
                .map_err(|e| format!("输入文本不是合法 JSON: {e}"))?;
            if path.is_empty() {
                return Ok(parsed);
            }
            let mut cur = &parsed;
            for seg in path.trim_start_matches("$.").split('.') {
                if seg.is_empty() {
                    continue;
                }
                cur = match cur {
                    Value::Object(m) => m.get(seg).unwrap_or(&Value::Null),
                    Value::Array(a) => seg
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| a.get(i))
                        .unwrap_or(&Value::Null),
                    _ => &Value::Null,
                };
            }
            Ok(cur.clone())
        }
        TransformMode::SplitList => {
            let delim = pattern.filter(|s| !s.is_empty()).unwrap_or("\n");
            let items: Vec<Value> = rendered
                .split(delim)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| Value::String(s.to_string()))
                .collect();
            Ok(Value::Array(items))
        }
    }
}

struct NodeRunOutcome {
    next_handle: String,
    tier: String,
    confidence: f32,
    detail: String,
    inputs: Value,
    outputs: Value,
}

fn apply_regex_optional(text: &str, pattern: Option<&str>) -> Result<String, String> {
    let Some(pat) = pattern.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(text.to_string());
    };
    let re = Regex::new(pat).map_err(|e| format!("提取正则无效: {e}"))?;
    Ok(re
        .captures(text)
        .and_then(|c| c.get(1).or_else(|| c.get(0)))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default())
}

fn execute_ui_step(
    ctx: &mut ExecContext<'_>,
    node: &WorkflowNode,
    step: &SkillStep,
    step_no: usize,
    total: usize,
) -> Result<NodeRunOutcome, String> {
    let mut step_outputs = serde_json::Map::new();
    let mut step_inputs = serde_json::Map::new();
    let mut tier_label: String;
    let mut confidence = 1.0f32;
    let mut detail: String;

    if ctx.extra_wait_next_ms > 0 {
        let extra = std::mem::take(&mut ctx.extra_wait_next_ms);
        if !ctx.dry_run {
            let mut slept = 0u64;
            while slept < extra {
                if ctx.abort_flag.load(Ordering::SeqCst) {
                    return Err("用户触发急停".into());
                }
                let slice = (extra - slept).min(60);
                thread::sleep(Duration::from_millis(slice));
                slept += slice;
            }
        }
    }

    match &step.action {
        StepAction::TypeText { text } => {
            let resolved = resolve_template_expr(text, &ctx.vars);
            step_inputs.insert("text".into(), Value::String(resolved.clone()));

            let search_check = check_next_node_windows_search(ctx.graph, &node.id, ctx.skill_dir);
            if let SearchTargetCheck::HijackedByPatch {
                next_label,
                patched_process,
            } = &search_check
            {
                if !ctx.dry_run {
                    return Err(format!(
                        "下一步「{next_label}」原目标为系统搜索框 (SearchHost.exe)，但当前存在重定向到 {patched_process} 的本地示教补丁，导致未弹出搜索框；请在节点属性中点击「清除示教补丁」后再运行"
                    ));
                }
            }

            let targets_win_search = step
                .locator
                .as_ref()
                .is_some_and(|b| is_windows_search_app(&b.app))
                || matches!(search_check, SearchTargetCheck::TargetsSearch)
                || (step.locator.is_none()
                    && ctx.last_app.is_none()
                    && step_intent_implies_windows_search(node, step));

            if !ctx.dry_run {
                if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                    if !ctx.host.wait_confirmation(
                        &node.id,
                        step_no,
                        total,
                        &step.intent,
                        reason,
                        ctx.abort_flag,
                    ) {
                        return Err("用户在红灯确认点中止了运行".into());
                    }
                    ctx.host.hide_main_window();
                    if !targets_win_search {
                        if let Some(app_match) =
                            step.locator.as_ref().map(|b| &b.app).or(ctx.last_app.as_ref())
                        {
                            if let Some(w) = find_window_by_app(app_match) {
                                let _ = focus_window(w.hwnd);
                                thread::sleep(Duration::from_millis(100));
                            }
                        }
                    }
                }
                if targets_win_search {
                    let sw = summon_windows_search(ctx.abort_flag).map_err(|e| e.to_string())?;
                    ctx.last_app = Some(app_match_from_window(&sw));
                } else {
                    ensure_non_desktop_focus(
                        step.locator.as_ref().map(|b| &b.app),
                        ctx.last_app.as_ref(),
                        false,
                    )?;
                }
                let pre_edit_val = if !targets_win_search
                    && foreground_window()
                        .is_some_and(|fg| !is_terminal_process(&fg.process_name))
                {
                    ctx.uia.and_then(|u| u.focused_edit_value_exact())
                } else {
                    None
                };
                execute_type_text(&resolved, ctx.abort_flag).map_err(|e| e.to_string())?;
                if let Some(before) = pre_edit_val {
                    if !resolved.is_empty() {
                        thread::sleep(Duration::from_millis(65));
                        if let Some(after) = ctx.uia.and_then(|u| u.focused_edit_value_exact()) {
                            if after == before && after != resolved {
                                paste_text_via_clipboard_ctrl_v(&resolved, ctx.abort_flag)
                                    .map_err(|e| e.to_string())?;
                            }
                        }
                    }
                }
                if targets_win_search {
                    ctx.last_search_query = Some(resolved.clone());
                    thread::sleep(Duration::from_millis(650));
                }
            }
            tier_label = "TypeText".into();
            detail = format!("输入「{resolved}」");
            step_outputs.insert("typed".into(), Value::String(resolved));
        }
        StepAction::Hotkey { keys, allow_desktop } => {
            step_inputs.insert("keys".into(), Value::String(keys.join("+")));
            if *allow_desktop {
                step_inputs.insert("allow_desktop".into(), Value::Bool(true));
            }
            detail = format!("快捷键 {}", keys.join("+"));
            if !ctx.dry_run {
                if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                    if !ctx.host.wait_confirmation(
                        &node.id,
                        step_no,
                        total,
                        &step.intent,
                        reason,
                        ctx.abort_flag,
                    ) {
                        return Err("用户在红灯确认点中止了运行".into());
                    }
                    ctx.host.hide_main_window();
                    if let Some(app_match) =
                        step.locator.as_ref().map(|b| &b.app).or(ctx.last_app.as_ref())
                    {
                        if let Some(w) = find_window_by_app(app_match) {
                            let _ = focus_window(w.hwnd);
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
                let in_windows_search_fg = foreground_window()
                    .as_ref()
                    .is_some_and(|fg| is_windows_search_process(&fg.process_name));
                let search_context_active = in_windows_search_fg
                    && (ctx.last_app.as_ref().is_some_and(is_windows_search_app)
                        || ctx.last_search_query.is_some()
                        || *allow_desktop);
                let locator_is_shell = step
                    .locator
                    .as_ref()
                    .is_some_and(|b| is_desktop_app(&b.app) || is_windows_search_app(&b.app));
                let allow_shell_focus = *allow_desktop
                    || is_global_shell_hotkey(keys)
                    || locator_is_shell
                    || (search_context_active && is_search_confirm_or_nav_hotkey(keys));

                ensure_non_desktop_focus(
                    step.locator.as_ref().map(|b| &b.app),
                    ctx.last_app.as_ref(),
                    allow_shell_focus,
                )?;

                let press_enter_in_search = search_context_active && is_enter_hotkey(keys);
                let pre_hwnds = if press_enter_in_search {
                    snapshot_visible_hwnds()
                } else {
                    HashSet::new()
                };

                execute_hotkey(keys, ctx.abort_flag).map_err(|e| e.to_string())?;

                if press_enter_in_search {
                    ctx.host.emit_event(WorkflowRunEvent {
                        phase: "waiting_launch".into(),
                        node_id: node.id.clone(),
                        node_label: node.label.clone(),
                        node_kind: "ui_action".into(),
                        step_index: step_no,
                        total_steps: total,
                        tier: String::new(),
                        confidence: 1.0,
                        latency_ms: 0,
                        detail: "等待搜索启动的目标应用窗口弹出…".into(),
                        inputs_snapshot: None,
                        outputs_snapshot: None,
                        confirm_reason: None,
                    });
                    if let Some(opened) =
                        wait_for_launched_app_window(&pre_hwnds, 8_500, false, ctx.abort_flag)
                    {
                        let proc_name = opened.process_name.clone();
                        ctx.last_app = Some(app_match_from_window(&opened));
                        ctx.last_search_query = None;
                        if is_terminal_process(&proc_name) {
                            thread::sleep(Duration::from_millis(1200));
                        } else {
                            thread::sleep(Duration::from_millis(350));
                        }
                        detail = format!("快捷键 {}（搜索框确认并启动 {proc_name}）", keys.join("+"));
                    } else if ctx.abort_flag.load(Ordering::SeqCst) {
                        return Err("用户触发急停".into());
                    } else if let Some(fg) = foreground_window().filter(|w| {
                        !is_desktop_window(w) && !is_windows_search_process(&w.process_name)
                    }) {
                        let proc_name = fg.process_name.clone();
                        ctx.last_app = Some(app_match_from_window(&fg));
                        ctx.last_search_query = None;
                        detail = format!("快捷键 {}（搜索框切换至 {proc_name}）", keys.join("+"));
                    } else {
                        let has_non_end_downstream = ctx.graph.edges.iter().any(|e| {
                            e.source == node.id
                                && ctx
                                    .graph
                                    .find_node(&e.target)
                                    .is_some_and(|n| !matches!(n.kind, NodeKind::End { .. }))
                        });
                        if has_non_end_downstream {
                            return Err("搜索框按下 Enter 后目标应用窗口未弹出，已安全停止后续操作".into());
                        }
                    }
                } else {
                    thread::sleep(Duration::from_millis(80));
                    if let Some(fg) = foreground_window().filter(|w| {
                        !is_desktop_window(w) && !is_windows_search_process(&w.process_name)
                    }) {
                        ctx.last_app = Some(app_match_from_window(&fg));
                    }
                }
            }
            tier_label = "Hotkey".into();
        }
        StepAction::Wait { ms } => {
            step_inputs.insert("ms".into(), Value::from(*ms));
            if !ctx.dry_run {
                thread::sleep(Duration::from_millis(*ms));
            }
            tier_label = "Wait".into();
            detail = format!("等待 {ms} ms");
        }
        StepAction::ExtractValue { target, save_as } => {
            step_inputs.insert("target".into(), Value::String(target.clone()));
            let value = if ctx.dry_run {
                format!("<dry_run:{target}>")
            } else if target.eq_ignore_ascii_case("clipboard") {
                read_clipboard_text().unwrap_or_default()
            } else {
                let uia = ctx.uia.ok_or_else(|| "当前无可用 UIA 实例".to_string())?;
                read_uia_locator_text(uia, step.locator.as_ref())
                    .or_else(|_| read_ocr_locator_text(step.locator.as_ref()))
                    .map_err(|e| e.to_string())?
            };
            ctx.vars
                .insert(save_as.clone(), Value::String(value.clone()));
            tier_label = "Extract".into();
            detail = format!("提取 {{{{{save_as}}}}} = 「{value}」");
            step_outputs.insert(save_as.clone(), Value::String(value));
        }
        StepAction::Click { button } | StepAction::DoubleClick { button } => {
            let is_double = matches!(step.action, StepAction::DoubleClick { .. });
            let Some(bundle) = &step.locator else {
                return Ok(NodeRunOutcome {
                    next_handle: "out".into(),
                    tier: "Skip".into(),
                    confidence: 0.0,
                    detail: "无定位信息的点击步骤已跳过".into(),
                    inputs: Value::Object(step_inputs),
                    outputs: Value::Object(step_outputs),
                });
            };
            let mut effective_app =
                effective_step_app(step, ctx.skill_dir).unwrap_or_else(|| bundle.app.clone());
            ctx.last_app = Some(effective_app.clone());
            step_inputs.insert("app".into(), Value::String(effective_app.process.clone()));

            let mut confirm_already_approved = false;
            if !ctx.dry_run && is_windows_search_app(&effective_app) {
                if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                    if !ctx.host.wait_confirmation(
                        &node.id,
                        step_no,
                        total,
                        &step.intent,
                        reason,
                        ctx.abort_flag,
                    ) {
                        return Err("用户在红灯确认点中止了运行".into());
                    }
                    confirm_already_approved = true;
                    ctx.host.hide_main_window();
                    thread::sleep(Duration::from_millis(80));
                }
            }

            if !ctx.dry_run && is_desktop_app(&effective_app) {
                reveal_desktop_if_needed();
            } else if !ctx.dry_run && is_windows_search_app(&effective_app) {
                if open_windows_search_window().is_none()
                    || foreground_window()
                        .is_none_or(|fg| !is_windows_search_process(&fg.process_name))
                {
                    let sw = summon_windows_search(ctx.abort_flag).map_err(|e| e.to_string())?;
                    ctx.last_app = Some(app_match_from_window(&sw));
                    if let Some(q) = &ctx.last_search_query {
                        let _ = execute_type_text(q, ctx.abort_flag);
                        thread::sleep(Duration::from_millis(650));
                    }
                }
            } else if let Some(win) = find_window_by_app(&effective_app) {
                let _ = focus_window(win.hwnd);
                thread::sleep(Duration::from_millis(120));
            }

            let pre_hwnds = if !ctx.dry_run {
                snapshot_visible_hwnds()
            } else {
                HashSet::new()
            };
            let uia = ctx.uia.ok_or_else(|| "当前无可用 UIA 实例".to_string())?;
            let wait_ms = if ctx.dry_run { 0 } else { 3500 };
            let mut step_clicked = false;
            match locate_step_with_wait(
                uia,
                step,
                ctx.skill_dir,
                wait_ms,
                160,
                ctx.abort_flag,
            ) {
                Ok((win, mut outcome)) => {
                    tier_label = match outcome.tier {
                        LocateTier::Tier1Uia => {
                            ctx.tier1 += 1;
                            "Tier1 · UIA".into()
                        }
                        LocateTier::Tier2Template => {
                            ctx.tier2 += 1;
                            "Tier2 · 视觉".into()
                        }
                        LocateTier::Tier2Ocr => {
                            ctx.tier2 += 1;
                            "Tier2.5 · OCR".into()
                        }
                        LocateTier::NeedsTier3Vlm => "NeedsTier3".into(),
                    };
                    confidence = outcome.confidence;
                    detail = outcome.detail.clone();

                    if outcome.tier == LocateTier::NeedsTier3Vlm && ctx.heal {
                        if let Ok(win_frame) = capture_rect(win.rect) {
                            if let Ok(cur_png) = win_frame.encode_png_bytes() {
                                let ref_png = bundle
                                    .visual
                                    .context_path
                                    .as_deref()
                                    .and_then(|rel| fs::read(ctx.skill_dir.join(rel)).ok());
                                if let Some(healed) = ctx.host.vlm_heal(
                                    step,
                                    win.rect,
                                    &cur_png,
                                    ref_png.as_deref(),
                                ) {
                                    if healed.confidence >= 0.65 {
                                        let (hx, hy) = healed.screen_point;
                                        let new_uia = uia
                                            .inspect_point(hx, hy, Some(win.hwnd), win.rect)
                                            .ok();
                                        let crop_rect = RectPx {
                                            x: hx - 48,
                                            y: hy - 28,
                                            width: 96,
                                            height: 56,
                                        };
                                        let patch_crop_rel =
                                            format!("patches/{}-crop.png", step.id);
                                        let crop_img = win_frame.crop_screen_rect(crop_rect);
                                        let new_ocr_text = crop_img
                                            .as_ref()
                                            .and_then(extract_dominant_ocr_text);
                                        let saved_crop = crop_img.and_then(|c| {
                                            c.save_png(&ctx.skill_dir.join(&patch_crop_rel))
                                                .ok()
                                                .map(|()| patch_crop_rel.clone())
                                        });
                                        let patch = LocatorPatch {
                                            step_id: step.id.clone(),
                                            healed_at_iso: utc_iso_now(),
                                            reason: healed.reason.clone(),
                                            new_app: Some(app_match_from_window(&win)),
                                            new_uia: new_uia.map(|u| u.locator),
                                            new_rel_rect: crop_rect.normalize_in(&win.rect),
                                            new_crop_path: saved_crop,
                                            new_ocr_text,
                                        };
                                        let _ = PatchStore::save(ctx.skill_dir, &patch);
                                        outcome.point = Some((hx, hy));
                                        confidence = healed.confidence;
                                        detail = format!("VLM 自愈并写入补丁：{}", healed.reason);
                                        tier_label = "Tier3 · VLM自愈".into();
                                        ctx.tier3 += 1;
                                    }
                                }
                            }
                        }
                    }

                    let mut skip_synthetic_click = false;
                    if outcome.point.is_none() {
                        if !ctx.dry_run
                            && matches!(node.error_policy, NodeErrorPolicy::FailOrTeach)
                        {
                            if let Some(teach_res) = ctx.host.wait_teach_once(
                                &node.id,
                                step_no,
                                total,
                                step,
                                is_double,
                                ctx.abort_flag,
                            ) {
                                match teach_res {
                                    WorkflowTeachOutcome::Learned {
                                        detail: d,
                                        learned_app,
                                        point,
                                        user_already_double_clicked,
                                    } => {
                                        ctx.tier4 += 1;
                                        effective_app = learned_app.clone();
                                        ctx.last_app = Some(learned_app);
                                        tier_label = "Tier4 · 示教学习".into();
                                        confidence = 1.0;
                                        detail = d;
                                        if is_double && !user_already_double_clicked {
                                            outcome.point = Some(point);
                                            skip_synthetic_click = false;
                                        } else {
                                            skip_synthetic_click = true;
                                            step_clicked = true;
                                        }
                                    }
                                    WorkflowTeachOutcome::Skipped => {
                                        ctx.missed += 1;
                                        skip_synthetic_click = true;
                                        tier_label = "已跳过".into();
                                        detail = "用户在 Tier 4 示教时选择跳过此步".into();
                                    }
                                    WorkflowTeachOutcome::Aborted(reason) => return Err(reason),
                                }
                            } else {
                                return Err(format!("未能定位目标控件: {}", outcome.detail));
                            }
                        } else if !ctx.dry_run {
                            return Err(format!("未能定位目标控件: {}", outcome.detail));
                        } else {
                            ctx.missed += 1;
                        }
                    }

                    if !skip_synthetic_click {
                        if let Some((mut px, mut py)) = outcome.point {
                            step_outputs.insert(
                                "point".into(),
                                serde_json::json!({ "x": px, "y": py }),
                            );
                            if !ctx.dry_run {
                                if !confirm_already_approved {
                                    if let SafetyLevel::ConfirmBefore { reason } = &step.safety {
                                        if !ctx.host.wait_confirmation(
                                            &node.id,
                                            step_no,
                                            total,
                                            &step.intent,
                                            reason,
                                            ctx.abort_flag,
                                        ) {
                                            return Err("用户在红灯确认点中止了运行".into());
                                        }
                                        ctx.host.hide_main_window();
                                        if is_desktop_app(&effective_app) {
                                            reveal_desktop_if_needed();
                                        } else if is_windows_search_app(&effective_app) {
                                            if open_windows_search_window().is_none() {
                                                let _ = summon_windows_search(ctx.abort_flag)
                                                    .map_err(|e| e.to_string())?;
                                                if let Some(q) = &ctx.last_search_query {
                                                    let _ = execute_type_text(q, ctx.abort_flag);
                                                    thread::sleep(Duration::from_millis(650));
                                                }
                                                if let Ok((_, refreshed)) = locate_step_with_wait(
                                                    uia,
                                                    step,
                                                    ctx.skill_dir,
                                                    3500,
                                                    140,
                                                    ctx.abort_flag,
                                                ) {
                                                    if let Some(pt) = refreshed.point {
                                                        px = pt.0;
                                                        py = pt.1;
                                                    }
                                                }
                                            }
                                        } else if let Some(w) = find_window_by_app(&effective_app) {
                                            let _ = focus_window(w.hwnd);
                                            thread::sleep(Duration::from_millis(100));
                                        }
                                    }
                                }
                                if is_double {
                                    execute_double_click(px, py, *button, ctx.abort_flag)
                                        .map_err(|e| e.to_string())?;
                                } else {
                                    execute_click(px, py, *button, ctx.abort_flag)
                                        .map_err(|e| e.to_string())?;
                                }
                                step_clicked = true;
                                if step_triggers_uac(step) {
                                    ctx.extra_wait_next_ms = 8500;
                                }
                            }
                        }
                    }
                }
                Err(PtsError::AbortedByUser(reason)) => return Err(reason),
                Err(e) => {
                    if !ctx.dry_run && matches!(node.error_policy, NodeErrorPolicy::FailOrTeach) {
                        if let Some(teach_res) = ctx.host.wait_teach_once(
                            &node.id,
                            step_no,
                            total,
                            step,
                            is_double,
                            ctx.abort_flag,
                        ) {
                            match teach_res {
                                WorkflowTeachOutcome::Learned {
                                    detail: d,
                                    learned_app,
                                    point: (px, py),
                                    user_already_double_clicked,
                                } => {
                                    ctx.tier4 += 1;
                                    ctx.last_app = Some(learned_app);
                                    tier_label = "Tier4 · 示教学习".into();
                                    confidence = 1.0;
                                    detail = d;
                                    if is_double && !user_already_double_clicked {
                                        execute_double_click(px, py, *button, ctx.abort_flag)
                                            .map_err(|err| err.to_string())?;
                                    }
                                    step_clicked = true;
                                    if step_triggers_uac(step) {
                                        ctx.extra_wait_next_ms = 8500;
                                    }
                                }
                                WorkflowTeachOutcome::Skipped => {
                                    ctx.missed += 1;
                                    tier_label = "已跳过".into();
                                    detail = format!("窗口未命中，用户跳过 ({e})");
                                }
                                WorkflowTeachOutcome::Aborted(reason) => return Err(reason),
                            }
                        } else {
                            return Err(e.to_string());
                        }
                    } else if !ctx.dry_run {
                        return Err(e.to_string());
                    } else {
                        ctx.missed += 1;
                        tier_label = "Miss".into();
                        confidence = 0.0;
                        detail = e.to_string();
                    }
                }
            }

            let next_step = next_ui_step_after(ctx.graph, &node.id, "out");
            if step_clicked
                && !ctx.dry_run
                && should_wait_for_launched_app(&effective_app, is_double, next_step, ctx.skill_dir)
            {
                let requires_uac = step_triggers_uac(step);
                ctx.host.emit_event(WorkflowRunEvent {
                    phase: "waiting_launch".into(),
                    node_id: node.id.clone(),
                    node_label: node.label.clone(),
                    node_kind: "ui_action".into(),
                    step_index: step_no,
                    total_steps: total,
                    tier: String::new(),
                    confidence: 1.0,
                    latency_ms: 0,
                    detail: if requires_uac {
                        "等待管理员窗口启动（请在 UAC 弹窗点击「是」）".into()
                    } else {
                        "等待目标应用窗口启动…".into()
                    },
                    inputs_snapshot: None,
                    outputs_snapshot: None,
                    confirm_reason: None,
                });
                let launch_timeout = if requires_uac { 25_000 } else { 8_500 };
                match wait_for_launched_app_window(
                    &pre_hwnds,
                    launch_timeout,
                    requires_uac,
                    ctx.abort_flag,
                ) {
                    Some(opened) => {
                        ctx.last_app = Some(app_match_from_window(&opened));
                    }
                    None => {
                        if ctx.abort_flag.load(Ordering::SeqCst) {
                            return Err("用户触发急停".into());
                        }
                        if next_step.is_some_and(|n| n.locator.is_none()) {
                            return Err(if requires_uac {
                                "等待管理员应用窗口启动超时（若弹出了 Windows UAC 确认框请点击「是」；已安全停止后续键盘输入）".into()
                            } else {
                                "等待新应用窗口启动超时，已安全停止后续键盘输入".into()
                            });
                        }
                    }
                }
            }
        }
        StepAction::Scroll { delta_y } => {
            tier_label = "Scroll".into();
            detail = format!("垂直滚动 {delta_y}");
        }
    }

    Ok(NodeRunOutcome {
        next_handle: "out".into(),
        tier: tier_label,
        confidence,
        detail,
        inputs: Value::Object(step_inputs),
        outputs: Value::Object(step_outputs),
    })
}

fn execute_single_node(
    ctx: &mut ExecContext<'_>,
    node: &WorkflowNode,
    step_no: usize,
    total: usize,
) -> Result<NodeRunOutcome, String> {
    match &node.kind {
        NodeKind::Start { inputs } => {
            let mut snapshot = serde_json::Map::new();
            for def in inputs {
                if !ctx.vars.contains_key(&def.key) {
                    if let Some(default_val) = def.default_value.as_ref().or(def.example.as_ref()) {
                        ctx.vars
                            .insert(def.key.clone(), Value::String(default_val.clone()));
                    }
                }
                if let Some(v) = ctx.vars.get(&def.key) {
                    snapshot.insert(def.key.clone(), v.clone());
                }
            }
            Ok(NodeRunOutcome {
                next_handle: "out".into(),
                tier: "Start".into(),
                confidence: 1.0,
                detail: format!("初始化 {} 个工作流输入变量", snapshot.len()),
                inputs: Value::Object(snapshot.clone()),
                outputs: Value::Object(snapshot),
            })
        }
        NodeKind::End { outputs } => {
            let mut out_obj = serde_json::Map::new();
            for mapping in outputs {
                let rendered = resolve_template_expr(&mapping.value_expr, &ctx.vars);
                out_obj.insert(mapping.key.clone(), Value::String(rendered));
            }
            Ok(NodeRunOutcome {
                next_handle: "out".into(),
                tier: "End".into(),
                confidence: 1.0,
                detail: if out_obj.is_empty() {
                    "工作流到达结束节点".into()
                } else {
                    format!("生成 {} 个结构化输出字段", out_obj.len())
                },
                inputs: Value::Object(out_obj.clone()),
                outputs: Value::Object(out_obj),
            })
        }
        NodeKind::UiAction { step } => execute_ui_step(ctx, node, step, step_no, total),
        NodeKind::Extract {
            source,
            locator,
            pattern,
            save_as,
        } => {
            let raw_text = if ctx.dry_run {
                format!("<dry_run:{save_as}>")
            } else {
                match source {
                    ExtractSource::Clipboard => read_clipboard_text().unwrap_or_default(),
                    ExtractSource::WindowTitle => foreground_window()
                        .map(|w| w.title)
                        .unwrap_or_default(),
                    ExtractSource::UiaValueOrText => {
                        let uia = ctx.uia.ok_or_else(|| "当前无可用 UIA 实例".to_string())?;
                        read_uia_locator_text(uia, locator.as_ref())
                            .map_err(|e| e.to_string())?
                    }
                    ExtractSource::OcrRegion => {
                        read_ocr_locator_text(locator.as_ref()).map_err(|e| e.to_string())?
                    }
                }
            };
            let final_text = if ctx.dry_run {
                raw_text.clone()
            } else {
                apply_regex_optional(&raw_text, pattern.as_deref())?
            };
            let var_key = save_as.trim();
            if var_key.is_empty() {
                return Err("Extract 节点缺少目标变量名 (save_as)".into());
            }
            ctx.vars
                .insert(var_key.to_string(), Value::String(final_text.clone()));
            let out_val = serde_json::json!({
                "text": final_text,
                "raw": raw_text,
                "var": var_key,
            });
            ctx.vars.insert(node.id.clone(), out_val.clone());
            Ok(NodeRunOutcome {
                next_handle: "out".into(),
                tier: "Extract".into(),
                confidence: 1.0,
                detail: format!(
                    "读取为 {{{{{var_key}}}}}: 「{}」",
                    value_to_display_string(out_val.get("text").unwrap_or(&Value::Null))
                ),
                inputs: serde_json::json!({
                    "source": format!("{source:?}"),
                    "pattern": pattern,
                }),
                outputs: out_val,
            })
        }
        NodeKind::Transform {
            mode,
            expr,
            pattern,
            save_as,
        } => {
            let var_key = save_as.trim();
            if var_key.is_empty() {
                return Err("Transform 节点缺少目标变量名 (save_as)".into());
            }
            let rendered_in = resolve_template_expr(expr, &ctx.vars);
            let result_val = execute_transform_pure(*mode, expr, pattern.as_deref(), &ctx.vars)?;
            ctx.vars.insert(var_key.to_string(), result_val.clone());
            let out_val = serde_json::json!({
                "value": result_val,
                "var": var_key,
            });
            ctx.vars.insert(node.id.clone(), out_val.clone());
            Ok(NodeRunOutcome {
                next_handle: "out".into(),
                tier: "Transform".into(),
                confidence: 1.0,
                detail: format!(
                    "变换 {{{{{var_key}}}}} = {}",
                    value_to_display_string(out_val.get("value").unwrap_or(&Value::Null))
                ),
                inputs: serde_json::json!({ "expr": rendered_in, "pattern": pattern }),
                outputs: out_val,
            })
        }
        NodeKind::Condition { branches } => {
            let (handle, branch_label) =
                select_condition_branch(branches, &ctx.vars, ctx.uia, ctx.dry_run);
            let out_val = serde_json::json!({
                "branch_id": handle,
                "branch_label": branch_label,
            });
            ctx.vars.insert(node.id.clone(), out_val.clone());
            Ok(NodeRunOutcome {
                next_handle: handle,
                tier: "Condition".into(),
                confidence: 1.0,
                detail: format!("条件命中分支：{branch_label}"),
                inputs: Value::Object(
                    ctx.vars
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                ),
                outputs: out_val,
            })
        }
        NodeKind::Loop {
            loop_mode,
            max_iterations,
            item_var,
            index_var,
            collect_expr,
            save_as,
        } => {
            let cap = (*max_iterations).max(1) as usize;
            let items: Vec<Value> = match loop_mode {
                LoopMode::ForEach { list_expr } => resolve_loop_list(list_expr, &ctx.vars)?,
                LoopMode::Repeat { count_expr } => {
                    let rendered = resolve_template_expr(count_expr, &ctx.vars);
                    let count: usize = rendered
                        .trim()
                        .parse()
                        .map_err(|_| format!("Repeat 次数必须是正整数（当前为「{rendered}」）"))?;
                    (0..count).map(|i| Value::from(i as u64)).collect()
                }
            };
            let actual_items: Vec<Value> = items.into_iter().take(cap).collect();
            let inner_topo = kahn_sort_scope(ctx.graph, Some(&node.id))
                .map_err(|e| e.to_string())?;
            let inner_set: HashSet<&str> = inner_topo.iter().map(String::as_str).collect();
            let mut inner_has_in_edge = HashSet::new();
            for e in &ctx.graph.edges {
                if inner_set.contains(e.source.as_str()) && inner_set.contains(e.target.as_str()) {
                    inner_has_in_edge.insert(e.target.as_str());
                }
            }
            let inner_entries: Vec<String> = inner_topo
                .iter()
                .filter(|id| {
                    !inner_has_in_edge.contains(id.as_str())
                        && ctx
                            .graph
                            .find_node(id)
                            .is_none_or(|n| !matches!(n.kind, NodeKind::Comment { .. }))
                })
                .cloned()
                .collect();

            let item_key = if item_var.trim().is_empty() {
                "item"
            } else {
                item_var.trim()
            };
            let index_key = if index_var.trim().is_empty() {
                "index"
            } else {
                index_var.trim()
            };

            let mut collected: Vec<Value> = Vec::with_capacity(actual_items.len());
            for (iter_idx, item_val) in actual_items.iter().enumerate() {
                if ctx.abort_flag.load(Ordering::SeqCst) {
                    return Err("用户触发急停".into());
                }
                ctx.vars.insert(item_key.to_string(), item_val.clone());
                ctx.vars
                    .insert(index_key.to_string(), Value::from(iter_idx as u64));
                ctx.vars.insert(
                    "loop".to_string(),
                    serde_json::json!({
                        "item": item_val,
                        "index": iter_idx,
                    }),
                );

                if !inner_topo.is_empty() {
                    run_dag_scope(ctx, &inner_topo, &inner_entries, false)?;
                }

                if let Some(expr) = collect_expr.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    collected.push(resolve_value_or_template(expr, &ctx.vars));
                } else {
                    collected.push(item_val.clone());
                }
            }

            let out_val = serde_json::json!({
                "count": actual_items.len(),
                "results": collected,
            });
            if let Some(target_var) = save_as.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                ctx.vars
                    .insert(target_var.to_string(), out_val["results"].clone());
            }
            ctx.vars.insert(node.id.clone(), out_val.clone());
            Ok(NodeRunOutcome {
                next_handle: "out".into(),
                tier: "Loop".into(),
                confidence: 1.0,
                detail: format!(
                    "循环完成 {} 轮（容器内 {} 个节点）",
                    actual_items.len(),
                    inner_topo.len()
                ),
                inputs: serde_json::json!({ "iterations": actual_items.len(), "max_iterations": cap }),
                outputs: out_val,
            })
        }
        NodeKind::Llm {
            system_prompt,
            user_prompt,
            response_format,
            output_vars,
            use_vision_screenshot,
        } => {
            let sys = resolve_template_expr(system_prompt, &ctx.vars);
            let usr = resolve_template_expr(user_prompt, &ctx.vars);
            let inputs_snap = serde_json::json!({
                "system_prompt": sys,
                "user_prompt": usr,
                "use_vision_screenshot": use_vision_screenshot,
            });

            if ctx.dry_run {
                let mut out_map = serde_json::Map::new();
                for k in output_vars {
                    let v = Value::String(format!("<dry_run:{k}>"));
                    ctx.vars.insert(k.clone(), v.clone());
                    out_map.insert(k.clone(), v);
                }
                if out_map.is_empty() {
                    out_map.insert("text".into(), Value::String("<dry_run:llm>".into()));
                }
                let out_val = Value::Object(out_map);
                ctx.vars.insert(node.id.clone(), out_val.clone());
                return Ok(NodeRunOutcome {
                    next_handle: "out".into(),
                    tier: "LLM (预演)".into(),
                    confidence: 1.0,
                    detail: "预演模式跳过大模型网络请求".into(),
                    inputs: inputs_snap,
                    outputs: out_val,
                });
            }

            let screenshot_png = if *use_vision_screenshot {
                let rect_opt = foreground_window().map(|w| w.rect);
                let frame = match rect_opt {
                    Some(r) => capture_rect(r),
                    None => capture_virtual_screen(),
                }
                .map_err(|e| format!("截屏失败: {e}"))?;
                Some(frame.encode_png_bytes().map_err(|e| format!("PNG 编码失败: {e}"))?)
            } else {
                None
            };

            let llm_out = ctx.host.run_llm_node(
                &sys,
                &usr,
                *response_format,
                output_vars,
                screenshot_png.as_deref(),
            )?;

            let mut out_map = serde_json::Map::new();
            out_map.insert("text".into(), Value::String(llm_out.raw_text.clone()));
            out_map.insert("model".into(), Value::String(llm_out.model_used.clone()));
            if let Some(Value::Object(obj)) = llm_out.parsed_json {
                for (k, v) in obj {
                    ctx.vars.insert(k.clone(), v.clone());
                    out_map.insert(k, v);
                }
            } else if let Some(first_var) = output_vars.first().filter(|s| !s.trim().is_empty()) {
                ctx.vars
                    .insert(first_var.trim().to_string(), Value::String(llm_out.raw_text.clone()));
            }
            let out_val = Value::Object(out_map);
            ctx.vars.insert(node.id.clone(), out_val.clone());
            Ok(NodeRunOutcome {
                next_handle: "out".into(),
                tier: if *use_vision_screenshot {
                    format!("VLM · {}", llm_out.model_used)
                } else {
                    format!("LLM · {}", llm_out.model_used)
                },
                confidence: 1.0,
                detail: llm_out.raw_text,
                inputs: inputs_snap,
                outputs: out_val,
            })
        }
        NodeKind::HumanGate {
            mode,
            prompt,
            input_fields,
        } => {
            let resolved_prompt = resolve_template_expr(prompt, &ctx.vars);
            let inputs_snap = serde_json::json!({
                "mode": format!("{mode:?}"),
                "prompt": resolved_prompt,
                "field_count": input_fields.len(),
            });
            if ctx.dry_run {
                let mut out_map = serde_json::Map::new();
                for f in input_fields {
                    let val = f
                        .default_value
                        .clone()
                        .or_else(|| f.example.clone())
                        .unwrap_or_default();
                    ctx.vars.insert(f.key.clone(), Value::String(val.clone()));
                    out_map.insert(f.key.clone(), Value::String(val));
                }
                let out_val = Value::Object(out_map);
                ctx.vars.insert(node.id.clone(), out_val.clone());
                return Ok(NodeRunOutcome {
                    next_handle: "out".into(),
                    tier: "HumanGate (预演)".into(),
                    confidence: 1.0,
                    detail: "预演模式自动通过人工介入节点".into(),
                    inputs: inputs_snap,
                    outputs: out_val,
                });
            }

            let submitted = ctx.host.wait_human_gate(
                &node.id,
                step_no,
                total,
                &node.label,
                *mode,
                &resolved_prompt,
                input_fields,
                ctx.abort_flag,
            )?;
            let mut out_map = serde_json::Map::new();
            out_map.insert("approved".into(), Value::Bool(true));
            for (k, v) in submitted {
                ctx.vars.insert(k.clone(), v.clone());
                out_map.insert(k, v);
            }
            let out_val = Value::Object(out_map);
            ctx.vars.insert(node.id.clone(), out_val.clone());
            Ok(NodeRunOutcome {
                next_handle: "out".into(),
                tier: "HumanGate".into(),
                confidence: 1.0,
                detail: if *mode == HumanGateMode::InputVars {
                    "人工确认并提交参数".into()
                } else {
                    "人工批准继续执行".into()
                },
                inputs: inputs_snap,
                outputs: out_val,
            })
        }
        NodeKind::SubSkill {
            skill_id,
            input_bindings,
            output_prefix,
        } => {
            if ctx.call_stack.iter().any(|s| s == skill_id) {
                return Err(format!(
                    "检测到子技能循环调用：{} -> {skill_id}",
                    ctx.call_stack.join(" -> ")
                ));
            }
            if ctx.call_stack.len() >= 5 {
                return Err("子技能嵌套深度超过上限（最多 5 层）".into());
            }

            let mut resolved_inputs: HashMap<String, Value> = HashMap::new();
            for (k, expr) in input_bindings {
                resolved_inputs.insert(k.clone(), resolve_value_or_template(expr, &ctx.vars));
            }
            let inputs_snap = serde_json::to_value(&resolved_inputs).unwrap_or(Value::Null);

            let (child_pkg, child_dir) = ctx.host.load_subskill(skill_id)?;
            let child_opts = WorkflowRunOptions {
                skill_dir: child_dir,
                dry_run: ctx.dry_run,
                heal: ctx.heal,
                start_node_id: None,
                single_node_only: false,
                user_vars: resolved_inputs,
            };
            let mut next_stack = ctx.call_stack.clone();
            next_stack.push(child_pkg.id.clone());

            let child_report = execute_workflow_internal(
                &child_pkg,
                &child_opts,
                ctx.uia,
                ctx.hook_rx,
                ctx.abort_flag,
                ctx.host,
                next_stack,
                false,
            );

            if child_report.status != "finished" {
                return Err(format!(
                    "子技能「{}」执行未完成：{}",
                    child_pkg.name, child_report.summary
                ));
            }

            let prefix = output_prefix.trim();
            let mut out_map = serde_json::Map::new();
            for (k, v) in child_report.outputs {
                if prefix.is_empty() {
                    ctx.vars.insert(k.clone(), v.clone());
                } else {
                    ctx.vars.insert(format!("{prefix}_{k}"), v.clone());
                }
                out_map.insert(k, v);
            }
            let out_val = Value::Object(out_map);
            if !prefix.is_empty() {
                ctx.vars.insert(prefix.to_string(), out_val.clone());
            }
            ctx.vars.insert(node.id.clone(), out_val.clone());
            Ok(NodeRunOutcome {
                next_handle: "out".into(),
                tier: "SubSkill".into(),
                confidence: 1.0,
                detail: format!("子技能「{}」执行完成（{}）", child_pkg.name, child_report.summary),
                inputs: inputs_snap,
                outputs: out_val,
            })
        }
        NodeKind::Comment { note } => Ok(NodeRunOutcome {
            next_handle: "out".into(),
            tier: "Comment".into(),
            confidence: 1.0,
            detail: note.clone(),
            inputs: Value::Null,
            outputs: Value::Null,
        }),
    }
}

fn resolve_value_or_template(expr: &str, vars: &HashMap<String, Value>) -> Value {
    let trimmed = expr.trim();
    if trimmed.starts_with("{{") && trimmed.ends_with("}}") && trimmed.len() > 4 {
        let inner = trimmed[2..trimmed.len() - 2].trim();
        if !inner.contains("{{") && !inner.contains("}}") {
            if let Some(found) = lookup_var_path(inner, vars) {
                return found.clone();
            }
        }
    }
    Value::String(resolve_template_expr(expr, vars))
}

fn resolve_loop_list(list_expr: &str, vars: &HashMap<String, Value>) -> Result<Vec<Value>, String> {
    let val = resolve_value_or_template(list_expr, vars);
    match val {
        Value::Array(arr) => Ok(arr),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(Vec::new());
            }
            if trimmed.starts_with('[') {
                if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed) {
                    return Ok(arr);
                }
            }
            let items: Vec<Value> = if trimmed.contains('\n') {
                trimmed
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| Value::String(l.to_string()))
                    .collect()
            } else {
                trimmed
                    .split(',')
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| Value::String(l.to_string()))
                    .collect()
            };
            Ok(items)
        }
        other => Ok(vec![other]),
    }
}

fn run_dag_scope(
    ctx: &mut ExecContext<'_>,
    topo: &[String],
    entry_ids: &[String],
    single_node_only: bool,
) -> Result<(), String> {
    let total_steps = topo.len();
    let mut reachable: HashSet<String> = entry_ids.iter().cloned().collect();

    for (idx, node_id) in topo.iter().enumerate() {
        if let Some(rx) = ctx.hook_rx {
            while let Ok(evt) = rx.try_recv() {
                if let HookInputEvent::EmergencyAbort { reason } = evt {
                    return Err(reason);
                }
            }
        }
        if ctx.abort_flag.load(Ordering::SeqCst) {
            return Err("用户触发急停".into());
        }

        let Some(node) = ctx.graph.find_node(node_id) else {
            continue;
        };
        if matches!(node.kind, NodeKind::Comment { .. }) {
            continue;
        }
        let step_no = idx + 1;
        let kind_tag = node_kind_tag(&node.kind).to_string();

        if !reachable.contains(node_id) {
            ctx.skipped_nodes += 1;
            ctx.snapshots.insert(
                node_id.clone(),
                NodeSnapshot {
                    status: "skipped".into(),
                    latency_ms: 0,
                    tier: "Skipped".into(),
                    detail: "未命中当前条件分支，已跳过".into(),
                    inputs: Value::Null,
                    outputs: Value::Null,
                },
            );
            ctx.host.emit_event(WorkflowRunEvent {
                phase: "node_finish".into(),
                node_id: node.id.clone(),
                node_label: node.label.clone(),
                node_kind: kind_tag,
                step_index: step_no,
                total_steps,
                tier: "Skipped".into(),
                confidence: 0.0,
                latency_ms: 0,
                detail: "未命中当前条件分支，已跳过".into(),
                inputs_snapshot: None,
                outputs_snapshot: None,
                confirm_reason: None,
            });
            continue;
        }

        ctx.host.emit_event(WorkflowRunEvent {
            phase: "node_start".into(),
            node_id: node.id.clone(),
            node_label: node.label.clone(),
            node_kind: kind_tag.clone(),
            step_index: step_no,
            total_steps,
            tier: String::new(),
            confidence: 0.0,
            latency_ms: 0,
            detail: format!("正在执行：{}", node.label),
            inputs_snapshot: None,
            outputs_snapshot: None,
            confirm_reason: None,
        });

        let t_node = Instant::now();
        let max_attempts = match &node.error_policy {
            NodeErrorPolicy::Retry { max_attempts, .. } => (*max_attempts).max(1),
            _ => 1,
        };
        let backoff_ms = match &node.error_policy {
            NodeErrorPolicy::Retry { backoff_ms, .. } => *backoff_ms,
            _ => 0,
        };

        let mut last_err: Option<String> = None;
        let mut outcome_opt: Option<NodeRunOutcome> = None;
        for attempt in 1..=max_attempts {
            match execute_single_node(ctx, node, step_no, total_steps) {
                Ok(out) => {
                    outcome_opt = Some(out);
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt < max_attempts {
                        if ctx.abort_flag.load(Ordering::SeqCst) {
                            break;
                        }
                        if backoff_ms > 0 {
                            thread::sleep(Duration::from_millis(backoff_ms));
                        }
                    }
                }
            }
        }

        let elapsed_node = t_node.elapsed().as_millis() as u64;
        match outcome_opt {
            Some(outcome) => {
                ctx.node_outputs
                    .insert(node.id.clone(), outcome.outputs.clone());
                ctx.snapshots.insert(
                    node.id.clone(),
                    NodeSnapshot {
                        status: "success".into(),
                        latency_ms: elapsed_node,
                        tier: outcome.tier.clone(),
                        detail: outcome.detail.clone(),
                        inputs: outcome.inputs.clone(),
                        outputs: outcome.outputs.clone(),
                    },
                );
                if !single_node_only {
                    for edge in ctx.graph.edges.iter().filter(|e| {
                        e.source == node.id && e.source_handle == outcome.next_handle
                    }) {
                        reachable.insert(edge.target.clone());
                    }
                }
                ctx.host.emit_event(WorkflowRunEvent {
                    phase: "node_finish".into(),
                    node_id: node.id.clone(),
                    node_label: node.label.clone(),
                    node_kind: kind_tag,
                    step_index: step_no,
                    total_steps,
                    tier: outcome.tier,
                    confidence: outcome.confidence,
                    latency_ms: elapsed_node,
                    detail: outcome.detail,
                    inputs_snapshot: Some(outcome.inputs),
                    outputs_snapshot: Some(outcome.outputs),
                    confirm_reason: None,
                });
            }
            None => {
                let err_msg = last_err.unwrap_or_else(|| "节点执行失败".into());
                match &node.error_policy {
                    NodeErrorPolicy::ErrorBranch if !single_node_only => {
                        let err_val = serde_json::json!({ "error": err_msg });
                        ctx.vars.insert(
                            format!("{}.error", node.id),
                            Value::String(err_msg.clone()),
                        );
                        ctx.snapshots.insert(
                            node.id.clone(),
                            NodeSnapshot {
                                status: "failed".into(),
                                latency_ms: elapsed_node,
                                tier: "ErrorBranch".into(),
                                detail: format!("走异常分支：{err_msg}"),
                                inputs: Value::Null,
                                outputs: err_val.clone(),
                            },
                        );
                        for edge in ctx
                            .graph
                            .edges
                            .iter()
                            .filter(|e| e.source == node.id && e.source_handle == "on_error")
                        {
                            reachable.insert(edge.target.clone());
                        }
                        ctx.host.emit_event(WorkflowRunEvent {
                            phase: "node_finish".into(),
                            node_id: node.id.clone(),
                            node_label: node.label.clone(),
                            node_kind: kind_tag,
                            step_index: step_no,
                            total_steps,
                            tier: "ErrorBranch".into(),
                            confidence: 0.0,
                            latency_ms: elapsed_node,
                            detail: format!("节点失败，已切入异常分支：{err_msg}"),
                            inputs_snapshot: None,
                            outputs_snapshot: Some(err_val),
                            confirm_reason: None,
                        });
                    }
                    NodeErrorPolicy::Skip if !single_node_only => {
                        ctx.missed += 1;
                        ctx.snapshots.insert(
                            node.id.clone(),
                            NodeSnapshot {
                                status: "skipped".into(),
                                latency_ms: elapsed_node,
                                tier: "SkipOnError".into(),
                                detail: format!("失败已忽略：{err_msg}"),
                                inputs: Value::Null,
                                outputs: Value::Null,
                            },
                        );
                        for edge in ctx
                            .graph
                            .edges
                            .iter()
                            .filter(|e| e.source == node.id && e.source_handle == "out")
                        {
                            reachable.insert(edge.target.clone());
                        }
                        ctx.host.emit_event(WorkflowRunEvent {
                            phase: "node_finish".into(),
                            node_id: node.id.clone(),
                            node_label: node.label.clone(),
                            node_kind: kind_tag,
                            step_index: step_no,
                            total_steps,
                            tier: "SkipOnError".into(),
                            confidence: 0.0,
                            latency_ms: elapsed_node,
                            detail: format!("失败已忽略：{err_msg}"),
                            inputs_snapshot: None,
                            outputs_snapshot: None,
                            confirm_reason: None,
                        });
                    }
                    _ => {
                        ctx.snapshots.insert(
                            node.id.clone(),
                            NodeSnapshot {
                                status: "failed".into(),
                                latency_ms: elapsed_node,
                                tier: "Failed".into(),
                                detail: err_msg.clone(),
                                inputs: Value::Null,
                                outputs: Value::Null,
                            },
                        );
                        ctx.host.emit_event(WorkflowRunEvent {
                            phase: "node_finish".into(),
                            node_id: node.id.clone(),
                            node_label: node.label.clone(),
                            node_kind: kind_tag,
                            step_index: step_no,
                            total_steps,
                            tier: "Failed".into(),
                            confidence: 0.0,
                            latency_ms: elapsed_node,
                            detail: err_msg.clone(),
                            inputs_snapshot: None,
                            outputs_snapshot: None,
                            confirm_reason: None,
                        });
                        return Err(err_msg);
                    }
                }
            }
        }

        if single_node_only {
            break;
        }
        if matches!(node.kind, NodeKind::UiAction { .. }) && !ctx.dry_run {
            thread::sleep(Duration::from_millis(320));
        }
    }

    Ok(())
}

/// Runs a `SkillPackage` (v1 or v2) via the unified DAG workflow engine.
pub fn execute_workflow(
    pkg: &SkillPackage,
    opts: &WorkflowRunOptions,
    uia: &UiaWorker,
    hook_rx: Option<&Receiver<HookInputEvent>>,
    abort_flag: &Arc<AtomicBool>,
    host: &dyn WorkflowHost,
) -> WorkflowExecutionReport {
    execute_workflow_internal(
        pkg,
        opts,
        Some(uia),
        hook_rx,
        abort_flag,
        host,
        vec![pkg.id.clone()],
        true,
    )
}

/// Headless workflow runner (without Windows COM UIA) for pure logic / Loop / LLM / SubSkill tests.
pub fn execute_workflow_headless(
    pkg: &SkillPackage,
    opts: &WorkflowRunOptions,
    abort_flag: &Arc<AtomicBool>,
    host: &dyn WorkflowHost,
) -> WorkflowExecutionReport {
    execute_workflow_internal(
        pkg,
        opts,
        None,
        None,
        abort_flag,
        host,
        vec![pkg.id.clone()],
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn execute_workflow_internal(
    pkg: &SkillPackage,
    opts: &WorkflowRunOptions,
    uia: Option<&UiaWorker>,
    hook_rx: Option<&Receiver<HookInputEvent>>,
    abort_flag: &Arc<AtomicBool>,
    host: &dyn WorkflowHost,
    call_stack: Vec<String>,
    emit_root_lifecycle: bool,
) -> WorkflowExecutionReport {
    let t_total = Instant::now();
    let graph = pkg.effective_workflow();
    let topo = match validate_workflow_dag(&graph) {
        Ok(order) => order,
        Err(e) => {
            let msg = e.to_string();
            if emit_root_lifecycle {
                host.emit_event(WorkflowRunEvent {
                    phase: "error".into(),
                    node_id: String::new(),
                    node_label: pkg.name.clone(),
                    node_kind: "workflow".into(),
                    step_index: 0,
                    total_steps: 0,
                    tier: "Validate".into(),
                    confidence: 0.0,
                    latency_ms: t_total.elapsed().as_millis() as u64,
                    detail: msg.clone(),
                    inputs_snapshot: None,
                    outputs_snapshot: None,
                    confirm_reason: None,
                });
            }
            return WorkflowExecutionReport {
                status: "error".into(),
                summary: msg,
                outputs: HashMap::new(),
                node_snapshots: HashMap::new(),
                elapsed_ms: t_total.elapsed().as_millis() as u64,
            };
        }
    };

    let total_steps = topo.len();
    if emit_root_lifecycle {
        host.emit_event(WorkflowRunEvent {
            phase: "started".into(),
            node_id: String::new(),
            node_label: pkg.name.clone(),
            node_kind: "workflow".into(),
            step_index: 0,
            total_steps,
            tier: String::new(),
            confidence: 0.0,
            latency_ms: 0,
            detail: if opts.dry_run {
                "Workflow 预演模式（只校验路径与定位，不触发真实点击）".into()
            } else {
                "Workflow 开始前台执行，双击 Esc 随时急停".into()
            },
            inputs_snapshot: None,
            outputs_snapshot: None,
            confirm_reason: None,
        });
    }

    let mut initial_vars: HashMap<String, Value> = HashMap::new();
    for inp in &pkg.inputs {
        if let Some(val) = inp.default_value.as_ref().or(inp.example.as_ref()) {
            initial_vars.insert(inp.key.clone(), Value::String(val.clone()));
        }
    }
    for (k, v) in &opts.user_vars {
        initial_vars.insert(k.clone(), v.clone());
    }

    let entry_id = opts
        .start_node_id
        .clone()
        .or_else(|| graph.start_node_id().map(ToString::to_string))
        .unwrap_or_else(|| topo.first().cloned().unwrap_or_default());
    let entry_ids = if entry_id.is_empty() {
        Vec::new()
    } else {
        vec![entry_id]
    };

    let mut ctx = ExecContext {
        graph: &graph,
        skill_dir: &opts.skill_dir,
        dry_run: opts.dry_run,
        heal: opts.heal,
        uia,
        hook_rx,
        abort_flag,
        host,
        vars: initial_vars,
        node_outputs: HashMap::new(),
        snapshots: HashMap::new(),
        call_stack,
        last_app: None,
        last_search_query: None,
        extra_wait_next_ms: 0,
        tier1: 0,
        tier2: 0,
        tier3: 0,
        tier4: 0,
        missed: 0,
        skipped_nodes: 0,
    };

    let aborted_reason = run_dag_scope(&mut ctx, &topo, &entry_ids, opts.single_node_only).err();

    let mut final_outputs: HashMap<String, Value> = HashMap::new();
    for node in &graph.nodes {
        if let NodeKind::End { outputs } = &node.kind {
            if let Some(Value::Object(map)) = ctx.node_outputs.get(&node.id) {
                for (k, v) in map {
                    final_outputs.insert(k.clone(), v.clone());
                }
            } else {
                for mapping in outputs {
                    let rendered = resolve_template_expr(&mapping.value_expr, &ctx.vars);
                    final_outputs.insert(mapping.key.clone(), Value::String(rendered));
                }
            }
        }
    }

    let total_elapsed = t_total.elapsed().as_millis() as u64;
    if let Some(reason) = aborted_reason {
        let phase = if reason.contains("急停") || reason.contains("中止") {
            "aborted"
        } else {
            "error"
        };
        if emit_root_lifecycle {
            host.emit_event(WorkflowRunEvent {
                phase: phase.into(),
                node_id: String::new(),
                node_label: pkg.name.clone(),
                node_kind: "workflow".into(),
                step_index: total_steps,
                total_steps,
                tier: String::new(),
                confidence: 0.0,
                latency_ms: total_elapsed,
                detail: reason.clone(),
                inputs_snapshot: None,
                outputs_snapshot: Some(serde_json::to_value(&final_outputs).unwrap_or(Value::Null)),
                confirm_reason: None,
            });
        }
        return WorkflowExecutionReport {
            status: phase.into(),
            summary: reason,
            outputs: final_outputs,
            node_snapshots: ctx.snapshots,
            elapsed_ms: total_elapsed,
        };
    }

    let summary = format!(
        "完成：Tier1(UIA)={} · Tier2(视觉/OCR)={} · Tier3(VLM)={} · Tier4(示教)={} · 分支跳过={}",
        ctx.tier1, ctx.tier2, ctx.tier3, ctx.tier4, ctx.skipped_nodes
    );
    if emit_root_lifecycle {
        host.emit_event(WorkflowRunEvent {
            phase: "finished".into(),
            node_id: String::new(),
            node_label: pkg.name.clone(),
            node_kind: "workflow".into(),
            step_index: total_steps,
            total_steps,
            tier: String::new(),
            confidence: 1.0,
            latency_ms: total_elapsed,
            detail: summary.clone(),
            inputs_snapshot: None,
            outputs_snapshot: Some(serde_json::to_value(&final_outputs).unwrap_or(Value::Null)),
            confirm_reason: None,
        });
    }

    WorkflowExecutionReport {
        status: "finished".into(),
        summary,
        outputs: final_outputs,
        node_snapshots: ctx.snapshots,
        elapsed_ms: total_elapsed,
    }
}

/// Evaluates whether `pkg` contains any unimplemented Phase 2+ nodes (for quick preflight checks).
pub fn validate_phase1_runnable(graph: &WorkflowGraph) -> Result<(), PtsError> {
    let _ = validate_workflow_dag(graph)?;
    Ok(())
}

/// Helper to test pure DAG routing & transform/condition logic without spawning Windows COM UIA.
pub fn simulate_pure_workflow_for_test(
    graph: &WorkflowGraph,
    user_vars: HashMap<String, Value>,
) -> Result<WorkflowExecutionReport, PtsError> {
    let topo = validate_workflow_dag(graph)?;
    let mut vars = user_vars;
    let mut snapshots = HashMap::new();
    let mut node_outputs: HashMap<String, Value> = HashMap::new();
    let mut reachable = HashSet::new();
    if let Some(start_id) = graph.start_node_id() {
        reachable.insert(start_id.to_string());
    }

    for node_id in &topo {
        let Some(node) = graph.find_node(node_id) else {
            continue;
        };
        if matches!(node.kind, NodeKind::Comment { .. }) {
            continue;
        }
        if !reachable.contains(node_id) {
            snapshots.insert(
                node_id.clone(),
                NodeSnapshot {
                    status: "skipped".into(),
                    latency_ms: 0,
                    tier: "Skipped".into(),
                    detail: "skipped".into(),
                    inputs: Value::Null,
                    outputs: Value::Null,
                },
            );
            continue;
        }
        let next_handle = match &node.kind {
            NodeKind::Start { inputs } => {
                for d in inputs {
                    if !vars.contains_key(&d.key) {
                        if let Some(v) = d.default_value.as_ref().or(d.example.as_ref()) {
                            vars.insert(d.key.clone(), Value::String(v.clone()));
                        }
                    }
                }
                "out".to_string()
            }
            NodeKind::Transform {
                mode,
                expr,
                pattern,
                save_as,
            } => {
                let val = execute_transform_pure(*mode, expr, pattern.as_deref(), &vars)
                    .map_err(PtsError::InvalidArgument)?;
                vars.insert(save_as.clone(), val.clone());
                node_outputs.insert(node.id.clone(), val);
                "out".to_string()
            }
            NodeKind::Condition { branches } => {
                let (h, _) = select_condition_branch(branches, &vars, None, true);
                h
            }
            NodeKind::End { outputs } => {
                let mut map = serde_json::Map::new();
                for o in outputs {
                    map.insert(
                        o.key.clone(),
                        Value::String(resolve_template_expr(&o.value_expr, &vars)),
                    );
                }
                node_outputs.insert(node.id.clone(), Value::Object(map));
                "out".to_string()
            }
            _ => "out".to_string(),
        };
        snapshots.insert(
            node_id.clone(),
            NodeSnapshot {
                status: "success".into(),
                latency_ms: 1,
                tier: "Pure".into(),
                detail: "ok".into(),
                inputs: Value::Null,
                outputs: node_outputs.get(node_id).cloned().unwrap_or(Value::Null),
            },
        );
        for edge in graph
            .edges
            .iter()
            .filter(|e| e.source == node.id && e.source_handle == next_handle)
        {
            reachable.insert(edge.target.clone());
        }
    }

    let mut final_outputs = HashMap::new();
    for node in &graph.nodes {
        if let NodeKind::End { .. } = &node.kind {
            if let Some(Value::Object(map)) = node_outputs.get(&node.id) {
                for (k, v) in map {
                    final_outputs.insert(k.clone(), v.clone());
                }
            }
        }
    }

    Ok(WorkflowExecutionReport {
        status: "finished".into(),
        summary: "ok".into(),
        outputs: final_outputs,
        node_snapshots: snapshots,
        elapsed_ms: 1,
    })
}

/// Ensures unused import warning never happens for `kahn_sort_scope` if needed externally.
pub fn topological_node_order(graph: &WorkflowGraph) -> Result<Vec<String>, PtsError> {
    kahn_sort_scope(graph, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pts_core::{NodePosition, WorkflowEdge, WorkflowGraph, WorkflowOutput, WorkflowVarDef};

    #[test]
    fn condition_branch_skips_inactive_path_and_executes_merge_and_end_outputs() {
        let graph = WorkflowGraph {
            nodes: vec![
                WorkflowNode {
                    id: "start".into(),
                    label: "开始".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Start {
                        inputs: vec![WorkflowVarDef {
                            key: "raw_msg".into(),
                            label: "原始消息".into(),
                            var_type: pts_core::WorkflowVarType::String,
                            example: None,
                            default_value: Some("订单号:ORD-9001 状态:VIP".into()),
                            required: true,
                        }],
                    },
                },
                WorkflowNode {
                    id: "tx_order".into(),
                    label: "提取订单号".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Transform {
                        mode: TransformMode::RegexExtract,
                        expr: "{{raw_msg}}".into(),
                        pattern: Some(r"订单号:([A-Z0-9-]+)".into()),
                        save_as: "order_id".into(),
                    },
                },
                WorkflowNode {
                    id: "cond_vip".into(),
                    label: "是否 VIP".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Condition {
                        branches: vec![ConditionBranch {
                            id: "case_vip".into(),
                            label: "VIP 通道".into(),
                            logic: ConditionLogic::And,
                            clauses: vec![ConditionClause::VarCompare {
                                left_expr: "{{raw_msg}}".into(),
                                op: CompareOp::Contains,
                                right_expr: "VIP".into(),
                            }],
                        }],
                    },
                },
                WorkflowNode {
                    id: "vip_tag".into(),
                    label: "VIP 标记".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Transform {
                        mode: TransformMode::Template,
                        expr: "加急处理-{{order_id}}".into(),
                        pattern: None,
                        save_as: "route_result".into(),
                    },
                },
                WorkflowNode {
                    id: "normal_tag".into(),
                    label: "普通标记".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Transform {
                        mode: TransformMode::Template,
                        expr: "常规队列-{{order_id}}".into(),
                        pattern: None,
                        save_as: "route_result".into(),
                    },
                },
                WorkflowNode {
                    id: "end".into(),
                    label: "结束".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::End {
                        outputs: vec![WorkflowOutput {
                            key: "decision".into(),
                            label: "路由结果".into(),
                            value_expr: "{{route_result}}".into(),
                        }],
                    },
                },
            ],
            edges: vec![
                WorkflowEdge {
                    id: "e1".into(),
                    source: "start".into(),
                    source_handle: "out".into(),
                    target: "tx_order".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e2".into(),
                    source: "tx_order".into(),
                    source_handle: "out".into(),
                    target: "cond_vip".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e3".into(),
                    source: "cond_vip".into(),
                    source_handle: "case_vip".into(),
                    target: "vip_tag".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e4".into(),
                    source: "cond_vip".into(),
                    source_handle: "else".into(),
                    target: "normal_tag".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e5".into(),
                    source: "vip_tag".into(),
                    source_handle: "out".into(),
                    target: "end".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e6".into(),
                    source: "normal_tag".into(),
                    source_handle: "out".into(),
                    target: "end".into(),
                    target_handle: "in".into(),
                },
            ],
            groups: Vec::new(),
        };

        let report = simulate_pure_workflow_for_test(&graph, HashMap::new()).unwrap();
        assert_eq!(report.status, "finished");
        assert_eq!(
            report.outputs.get("decision"),
            Some(&Value::String("加急处理-ORD-9001".into()))
        );
        assert_eq!(report.node_snapshots["vip_tag"].status, "success");
        assert_eq!(report.node_snapshots["normal_tag"].status, "skipped");
        assert_eq!(report.node_snapshots["end"].status, "success");

        // Now override raw_msg without VIP and confirm Else branch runs instead.
        let mut vars2 = HashMap::new();
        vars2.insert("raw_msg".into(), Value::String("订单号:ORD-42 普通".into()));
        let report2 = simulate_pure_workflow_for_test(&graph, vars2).unwrap();
        assert_eq!(
            report2.outputs.get("decision"),
            Some(&Value::String("常规队列-ORD-42".into()))
        );
        assert_eq!(report2.node_snapshots["vip_tag"].status, "skipped");
        assert_eq!(report2.node_snapshots["normal_tag"].status, "success");
    }

    struct MockPhase2Host {
        subskills: HashMap<String, SkillPackage>,
        gate_values: HashMap<String, Value>,
        gate_approve: bool,
    }

    impl MockPhase2Host {
        fn new() -> Self {
            Self {
                subskills: HashMap::new(),
                gate_values: HashMap::new(),
                gate_approve: true,
            }
        }
    }

    impl WorkflowHost for MockPhase2Host {
        fn emit_event(&self, _event: WorkflowRunEvent) {}

        fn wait_confirmation(
            &self,
            _node_id: &str,
            _step_index: usize,
            _total_steps: usize,
            _intent: &str,
            _reason: &str,
            _abort_flag: &Arc<AtomicBool>,
        ) -> bool {
            true
        }

        fn wait_teach_once(
            &self,
            _node_id: &str,
            _step_index: usize,
            _total_steps: usize,
            _step: &SkillStep,
            _is_double: bool,
            _abort_flag: &Arc<AtomicBool>,
        ) -> Option<WorkflowTeachOutcome> {
            None
        }

        fn run_llm_node(
            &self,
            _system_prompt: &str,
            user_prompt: &str,
            _response_format: LlmResponseFormat,
            _output_vars: &[String],
            _screenshot_png: Option<&[u8]>,
        ) -> Result<LlmNodeOutput, String> {
            assert!(
                user_prompt.contains("Alice") && user_prompt.contains("95"),
                "expected upstream vars inside LLM user_prompt, got: {user_prompt}"
            );
            let parsed = serde_json::json!({
                "verdict": "PASS",
                "score": 98
            });
            Ok(LlmNodeOutput {
                raw_text: parsed.to_string(),
                parsed_json: Some(parsed),
                model_used: "mock-llm".into(),
            })
        }

        fn wait_human_gate(
            &self,
            _node_id: &str,
            _step_index: usize,
            _total_steps: usize,
            _node_label: &str,
            _mode: HumanGateMode,
            _prompt: &str,
            _input_fields: &[WorkflowVarDef],
            _abort_flag: &Arc<AtomicBool>,
        ) -> Result<HashMap<String, Value>, String> {
            if !self.gate_approve {
                return Err("用户拒绝人工介入确认".into());
            }
            Ok(self.gate_values.clone())
        }

        fn load_subskill(&self, skill_id: &str) -> Result<(SkillPackage, PathBuf), String> {
            self.subskills
                .get(skill_id)
                .cloned()
                .map(|pkg| (pkg, PathBuf::from(".")))
                .ok_or_else(|| format!("missing subskill {skill_id}"))
        }
    }

    fn make_pkg(id: &str, graph: WorkflowGraph) -> SkillPackage {
        SkillPackage {
            schema_version: 2,
            id: id.into(),
            name: id.into(),
            description: String::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            steps: Vec::new(),
            workflow: Some(graph),
            privacy: Default::default(),
        }
    }

    #[test]
    fn loop_foreach_and_repeat_collect_outputs_and_clamp_max_iterations() {
        let graph = WorkflowGraph {
            nodes: vec![
                WorkflowNode {
                    id: "start".into(),
                    label: "开始".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Start { inputs: Vec::new() },
                },
                WorkflowNode {
                    id: "loop_items".into(),
                    label: "遍历列表".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Loop {
                        loop_mode: pts_core::LoopMode::ForEach {
                            list_expr: "[\"alpha\", \"beta\", \"gamma\", \"delta\"]".into(),
                        },
                        max_iterations: 2,
                        item_var: "cur_item".into(),
                        index_var: "cur_idx".into(),
                        collect_expr: Some("{{formatted}}".into()),
                        save_as: Some("items_collected".into()),
                    },
                },
                WorkflowNode {
                    id: "inner_fmt".into(),
                    label: "格式化当前项".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: Some("loop_items".into()),
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Transform {
                        mode: TransformMode::Template,
                        expr: "{{cur_idx}}:{{cur_item}}".into(),
                        pattern: None,
                        save_as: "formatted".into(),
                    },
                },
                WorkflowNode {
                    id: "loop_repeat".into(),
                    label: "重复三次".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Loop {
                        loop_mode: pts_core::LoopMode::Repeat {
                            count_expr: "3".into(),
                        },
                        max_iterations: 10,
                        item_var: "item".into(),
                        index_var: "index".into(),
                        collect_expr: Some("{{rep_step}}".into()),
                        save_as: Some("repeat_collected".into()),
                    },
                },
                WorkflowNode {
                    id: "inner_rep".into(),
                    label: "生成序号".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: Some("loop_repeat".into()),
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Transform {
                        mode: TransformMode::Template,
                        expr: "run-{{index}}".into(),
                        pattern: None,
                        save_as: "rep_step".into(),
                    },
                },
                WorkflowNode {
                    id: "end".into(),
                    label: "结束".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::End {
                        outputs: vec![
                            WorkflowOutput {
                                key: "foreach_res".into(),
                                label: "ForEach 结果".into(),
                                value_expr: "{{items_collected}}".into(),
                            },
                            WorkflowOutput {
                                key: "repeat_res".into(),
                                label: "Repeat 结果".into(),
                                value_expr: "{{repeat_collected}}".into(),
                            },
                        ],
                    },
                },
            ],
            edges: vec![
                WorkflowEdge {
                    id: "e1".into(),
                    source: "start".into(),
                    source_handle: "out".into(),
                    target: "loop_items".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e2".into(),
                    source: "loop_items".into(),
                    source_handle: "out".into(),
                    target: "loop_repeat".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e3".into(),
                    source: "loop_repeat".into(),
                    source_handle: "out".into(),
                    target: "end".into(),
                    target_handle: "in".into(),
                },
            ],
            groups: Vec::new(),
        };

        let pkg = make_pkg("loop-test", graph);
        let opts = WorkflowRunOptions {
            skill_dir: PathBuf::from("."),
            dry_run: true,
            heal: false,
            start_node_id: None,
            single_node_only: false,
            user_vars: HashMap::new(),
        };
        let abort = Arc::new(AtomicBool::new(false));
        let host = MockPhase2Host::new();
        let report = execute_workflow_headless(&pkg, &opts, &abort, &host);

        assert_eq!(report.status, "finished", "summary={}", report.summary);
        assert_eq!(
            report.outputs.get("foreach_res"),
            Some(&Value::String("[\"0:alpha\",\"1:beta\"]".into()))
        );
        assert_eq!(
            report.outputs.get("repeat_res"),
            Some(&Value::String("[\"run-0\",\"run-1\",\"run-2\"]".into()))
        );
    }

    #[test]
    fn llm_json_schema_and_human_gate_input_vars_feed_downstream() {
        let graph = WorkflowGraph {
            nodes: vec![
                WorkflowNode {
                    id: "start".into(),
                    label: "开始".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Start { inputs: Vec::new() },
                },
                WorkflowNode {
                    id: "gate1".into(),
                    label: "补充审核人".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::HumanGate {
                        mode: HumanGateMode::InputVars,
                        prompt: "请输入审核人与阈值".into(),
                        input_fields: vec![
                            WorkflowVarDef {
                                key: "reviewer".into(),
                                label: "审核人".into(),
                                var_type: pts_core::WorkflowVarType::String,
                                example: None,
                                default_value: None,
                                required: true,
                            },
                            WorkflowVarDef {
                                key: "threshold".into(),
                                label: "阈值".into(),
                                var_type: pts_core::WorkflowVarType::Number,
                                example: None,
                                default_value: None,
                                required: true,
                            },
                        ],
                    },
                },
                WorkflowNode {
                    id: "llm1".into(),
                    label: "AI 审核".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Llm {
                        system_prompt: "输出 JSON".into(),
                        user_prompt: "审核人={{reviewer}}, 阈值={{threshold}}".into(),
                        response_format: LlmResponseFormat::JsonSchema,
                        output_vars: vec!["verdict".into(), "score".into()],
                        use_vision_screenshot: false,
                    },
                },
                WorkflowNode {
                    id: "tx".into(),
                    label: "汇总摘要".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Transform {
                        mode: TransformMode::Template,
                        expr: "{{reviewer}}:{{verdict}}({{score}})".into(),
                        pattern: None,
                        save_as: "summary".into(),
                    },
                },
                WorkflowNode {
                    id: "end".into(),
                    label: "结束".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::End {
                        outputs: vec![WorkflowOutput {
                            key: "final_summary".into(),
                            label: "结果".into(),
                            value_expr: "{{summary}}".into(),
                        }],
                    },
                },
            ],
            edges: vec![
                WorkflowEdge {
                    id: "e1".into(),
                    source: "start".into(),
                    source_handle: "out".into(),
                    target: "gate1".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e2".into(),
                    source: "gate1".into(),
                    source_handle: "out".into(),
                    target: "llm1".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e3".into(),
                    source: "llm1".into(),
                    source_handle: "out".into(),
                    target: "tx".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e4".into(),
                    source: "tx".into(),
                    source_handle: "out".into(),
                    target: "end".into(),
                    target_handle: "in".into(),
                },
            ],
            groups: Vec::new(),
        };

        let mut host = MockPhase2Host::new();
        host.gate_values
            .insert("reviewer".into(), Value::String("Alice".into()));
        host.gate_values.insert("threshold".into(), Value::from(95));

        let pkg = make_pkg("llm-gate-test", graph);
        let opts = WorkflowRunOptions {
            skill_dir: PathBuf::from("."),
            dry_run: false,
            heal: false,
            start_node_id: None,
            single_node_only: false,
            user_vars: HashMap::new(),
        };
        let abort = Arc::new(AtomicBool::new(false));
        let report = execute_workflow_headless(&pkg, &opts, &abort, &host);

        assert_eq!(report.status, "finished", "summary={}", report.summary);
        assert_eq!(
            report.outputs.get("final_summary"),
            Some(&Value::String("Alice:PASS(98)".into()))
        );
    }

    #[test]
    fn subskill_executes_nested_workflow_and_rejects_cycles() {
        let child_graph = WorkflowGraph {
            nodes: vec![
                WorkflowNode {
                    id: "start".into(),
                    label: "开始".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Start {
                        inputs: vec![WorkflowVarDef {
                            key: "x".into(),
                            label: "X".into(),
                            var_type: pts_core::WorkflowVarType::String,
                            example: None,
                            default_value: None,
                            required: true,
                        }],
                    },
                },
                WorkflowNode {
                    id: "c_tx".into(),
                    label: "拼接".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Transform {
                        mode: TransformMode::Template,
                        expr: "sub:{{x}}".into(),
                        pattern: None,
                        save_as: "res".into(),
                    },
                },
                WorkflowNode {
                    id: "end".into(),
                    label: "结束".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::End {
                        outputs: vec![WorkflowOutput {
                            key: "res".into(),
                            label: "结果".into(),
                            value_expr: "{{res}}".into(),
                        }],
                    },
                },
            ],
            edges: vec![
                WorkflowEdge {
                    id: "ce1".into(),
                    source: "start".into(),
                    source_handle: "out".into(),
                    target: "c_tx".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "ce2".into(),
                    source: "c_tx".into(),
                    source_handle: "out".into(),
                    target: "end".into(),
                    target_handle: "in".into(),
                },
            ],
            groups: Vec::new(),
        };

        let parent_graph = WorkflowGraph {
            nodes: vec![
                WorkflowNode {
                    id: "start".into(),
                    label: "开始".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Start { inputs: Vec::new() },
                },
                WorkflowNode {
                    id: "sub1".into(),
                    label: "调用子技能".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::SubSkill {
                        skill_id: "child-skill".into(),
                        input_bindings: HashMap::from([("x".into(), "{{in_val}}".into())]),
                        output_prefix: "child".into(),
                    },
                },
                WorkflowNode {
                    id: "end".into(),
                    label: "结束".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::End {
                        outputs: vec![WorkflowOutput {
                            key: "out_res".into(),
                            label: "输出".into(),
                            value_expr: "{{child.res}}".into(),
                        }],
                    },
                },
            ],
            edges: vec![
                WorkflowEdge {
                    id: "pe1".into(),
                    source: "start".into(),
                    source_handle: "out".into(),
                    target: "sub1".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "pe2".into(),
                    source: "sub1".into(),
                    source_handle: "out".into(),
                    target: "end".into(),
                    target_handle: "in".into(),
                },
            ],
            groups: Vec::new(),
        };

        let mut host = MockPhase2Host::new();
        host.subskills
            .insert("child-skill".into(), make_pkg("child-skill", child_graph));

        let parent_pkg = make_pkg("parent-skill", parent_graph.clone());
        let mut vars = HashMap::new();
        vars.insert("in_val".into(), Value::String("hello".into()));
        let opts = WorkflowRunOptions {
            skill_dir: PathBuf::from("."),
            dry_run: true,
            heal: false,
            start_node_id: None,
            single_node_only: false,
            user_vars: vars,
        };
        let abort = Arc::new(AtomicBool::new(false));
        let report = execute_workflow_headless(&parent_pkg, &opts, &abort, &host);

        assert_eq!(report.status, "finished", "summary={}", report.summary);
        assert_eq!(
            report.outputs.get("out_res"),
            Some(&Value::String("sub:hello".into()))
        );

        // Now verify cycle detection: child-skill calls parent-skill -> must error cleanly.
        let cycle_child = WorkflowGraph {
            nodes: vec![
                WorkflowNode {
                    id: "start".into(),
                    label: "开始".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Start { inputs: Vec::new() },
                },
                WorkflowNode {
                    id: "sub_back".into(),
                    label: "回环".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::SubSkill {
                        skill_id: "parent-skill".into(),
                        input_bindings: HashMap::new(),
                        output_prefix: "back".into(),
                    },
                },
                WorkflowNode {
                    id: "end".into(),
                    label: "结束".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::End { outputs: Vec::new() },
                },
            ],
            edges: vec![
                WorkflowEdge {
                    id: "cy1".into(),
                    source: "start".into(),
                    source_handle: "out".into(),
                    target: "sub_back".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "cy2".into(),
                    source: "sub_back".into(),
                    source_handle: "out".into(),
                    target: "end".into(),
                    target_handle: "in".into(),
                },
            ],
            groups: Vec::new(),
        };
        host.subskills
            .insert("child-skill".into(), make_pkg("child-skill", cycle_child));
        let cycle_report = execute_workflow_headless(&parent_pkg, &opts, &abort, &host);
        assert_eq!(cycle_report.status, "error");
        assert!(
            cycle_report.summary.contains("循环调用") || cycle_report.summary.contains("parent-skill"),
            "unexpected cycle summary: {}",
            cycle_report.summary
        );
    }

    #[test]
    fn hotkey_search_helpers_and_allow_desktop_serde_roundtrip() {
        assert!(is_enter_hotkey(&["Enter".into()]));
        assert!(is_enter_hotkey(&["return".into()]));
        assert!(!is_enter_hotkey(&["Ctrl".into(), "Enter".into()]));

        assert!(is_search_confirm_or_nav_hotkey(&["Enter".into()]));
        assert!(is_search_confirm_or_nav_hotkey(&["Down".into()]));
        assert!(is_search_confirm_or_nav_hotkey(&["Tab".into()]));
        assert!(!is_search_confirm_or_nav_hotkey(&["A".into()]));

        // Legacy skill.json without `allow_desktop` must deserialize cleanly with false.
        let legacy_json = r#"{"type":"hotkey","keys":["Enter"]}"#;
        let legacy: StepAction = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(
            legacy,
            StepAction::Hotkey {
                keys: vec!["Enter".into()],
                allow_desktop: false,
            }
        );

        let desktop_action = StepAction::Hotkey {
            keys: vec!["F5".into()],
            allow_desktop: true,
        };
        let ser = serde_json::to_string(&desktop_action).unwrap();
        assert!(ser.contains(r#""allow_desktop":true"#));
    }

    #[test]
    fn comment_nodes_are_ignored_at_runtime_and_preserve_outputs() {
        let graph = WorkflowGraph {
            nodes: vec![
                WorkflowNode {
                    id: "start".into(),
                    label: "开始".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Start { inputs: Vec::new() },
                },
                WorkflowNode {
                    id: "note_top".into(),
                    label: "顶部注释".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::Skip,
                    kind: NodeKind::Comment {
                        note: "仅供人工阅读".into(),
                    },
                },
                WorkflowNode {
                    id: "tx".into(),
                    label: "赋值".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Transform {
                        mode: TransformMode::Template,
                        expr: "ok".into(),
                        pattern: None,
                        save_as: "res".into(),
                    },
                },
                WorkflowNode {
                    id: "end".into(),
                    label: "结束".into(),
                    position: NodePosition::default(),
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::End {
                        outputs: vec![WorkflowOutput {
                            key: "res".into(),
                            label: "结果".into(),
                            value_expr: "{{res}}".into(),
                        }],
                    },
                },
            ],
            edges: vec![
                WorkflowEdge {
                    id: "e1".into(),
                    source: "start".into(),
                    source_handle: "out".into(),
                    target: "tx".into(),
                    target_handle: "in".into(),
                },
                WorkflowEdge {
                    id: "e2".into(),
                    source: "tx".into(),
                    source_handle: "out".into(),
                    target: "end".into(),
                    target_handle: "in".into(),
                },
            ],
            groups: Vec::new(),
        };

        let pkg = make_pkg("comment-test", graph);
        let opts = WorkflowRunOptions {
            skill_dir: PathBuf::from("."),
            dry_run: true,
            heal: false,
            start_node_id: None,
            single_node_only: false,
            user_vars: HashMap::new(),
        };
        let abort = Arc::new(AtomicBool::new(false));
        let host = MockPhase2Host::new();
        let report = execute_workflow_headless(&pkg, &opts, &abort, &host);

        assert_eq!(report.status, "finished");
        assert_eq!(report.outputs.get("res"), Some(&Value::String("ok".into())));
        assert!(!report.node_snapshots.contains_key("note_top"));
    }
}
