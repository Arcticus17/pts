use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use pts_compiler::{
    LlmConfig, LlmNodeOutput, WinHttpTransport, heal_with_vlm, run_llm_workflow_node,
};
use pts_core::{
    HumanGateMode, LlmResponseFormat, RectPx, SkillPackage, SkillStep, WorkflowVarDef,
};
use pts_win::{InputHookGuard, UiaWorker, enable_per_monitor_v2_dpi};
use pts_workflow::{
    VlmHealResult, WorkflowHost, WorkflowRunEvent, WorkflowRunOptions, WorkflowTeachOutcome,
    execute_workflow,
};
use serde::Serialize;
use serde_json::Value;

use crate::registry::{McpRegistryConfig, RegisteredSkill, resolve_llm_config};

/// Parameters supplied by an MCP client when executing a PTS desktop skill.
#[derive(Debug, Clone, Default)]
pub struct RunSkillRequest {
    pub vars: HashMap<String, String>,
    pub dry_run: bool,
    pub heal: bool,
    pub approve_confirmations: bool,
}

/// Per-step execution trace returned to the MCP client.
#[derive(Debug, Clone, Serialize)]
pub struct StepExecutionLog {
    pub step_id: String,
    pub intent: String,
    pub tier: String,
    pub confidence: f32,
    pub latency_ms: u64,
    pub detail: String,
}

/// Full execution report returned from a skill invocation.
#[derive(Debug, Clone, Serialize)]
pub struct SkillRunReport {
    pub status: String,
    pub skill_id: String,
    pub skill_name: String,
    pub dry_run: bool,
    pub total_steps: usize,
    pub executed_steps: usize,
    pub elapsed_ms: u64,
    pub summary: String,
    pub steps: Vec<StepExecutionLog>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub outputs: HashMap<String, Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pending_confirmations: Vec<PendingConfirmationInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingConfirmationInfo {
    pub step_id: String,
    pub intent: String,
    pub reason: String,
}

/// Abstraction over desktop skill execution so MCP protocol handling can be thoroughly
/// unit-tested without moving the live Windows cursor.
pub trait SkillExecutor: Send + Sync {
    fn execute(
        &self,
        reg: &RegisteredSkill,
        req: &RunSkillRequest,
        cfg: &McpRegistryConfig,
    ) -> Result<SkillRunReport, String>;
}

struct McpWorkflowHost<'a> {
    skill_dir: &'a Path,
    cfg: &'a McpRegistryConfig,
    llm_cfg: Option<&'a LlmConfig>,
    approve_confirmations: bool,
    logs: Mutex<Vec<StepExecutionLog>>,
}

impl<'a> WorkflowHost for McpWorkflowHost<'a> {
    fn emit_event(&self, event: WorkflowRunEvent) {
        if event.phase == "node_finish" && event.node_kind != "start" && event.node_kind != "end" {
            let mut guard = self.logs.lock().unwrap_or_else(|p| p.into_inner());
            guard.push(StepExecutionLog {
                step_id: event.node_id,
                intent: event.node_label,
                tier: event.tier,
                confidence: event.confidence,
                latency_ms: event.latency_ms,
                detail: event.detail,
            });
        }
    }

    fn wait_confirmation(
        &self,
        _node_id: &str,
        _step_index: usize,
        _total_steps: usize,
        _intent: &str,
        _reason: &str,
        _abort_flag: &Arc<AtomicBool>,
    ) -> bool {
        self.approve_confirmations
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

    fn vlm_heal(
        &self,
        step: &SkillStep,
        win_rect: RectPx,
        cur_png: &[u8],
        ref_png: Option<&[u8]>,
    ) -> Option<VlmHealResult> {
        let cfg = self.llm_cfg?;
        let transport = WinHttpTransport;
        let healed = heal_with_vlm(&transport, cfg, step, cur_png, ref_png, win_rect).ok()?;
        if !healed.found {
            return None;
        }
        let screen_point = healed.screen_point?;
        Some(VlmHealResult {
            screen_point,
            confidence: healed.confidence,
            reason: healed.reason,
        })
    }

    fn run_llm_node(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        response_format: LlmResponseFormat,
        output_vars: &[String],
        screenshot_png: Option<&[u8]>,
    ) -> Result<LlmNodeOutput, String> {
        let cfg = self.llm_cfg.ok_or_else(|| {
            "MCP 调用的技能包含 LLM 节点，但当前未配置 API Key / 模型（请先在桌面端设置或环境变量配置）"
                .to_string()
        })?;
        let transport = WinHttpTransport;
        run_llm_workflow_node(
            &transport,
            cfg,
            system_prompt,
            user_prompt,
            response_format,
            output_vars,
            screenshot_png,
        )
        .map_err(|e| e.to_string())
    }

    fn wait_human_gate(
        &self,
        _node_id: &str,
        _step_index: usize,
        _total_steps: usize,
        node_label: &str,
        _mode: HumanGateMode,
        _prompt: &str,
        _input_fields: &[WorkflowVarDef],
        _abort_flag: &Arc<AtomicBool>,
    ) -> Result<HashMap<String, Value>, String> {
        Err(format!(
            "工作流包含「人工介入」节点（{node_label}），无界面的 MCP 模式无法弹出交互表单，请在 PTS 桌面端执行"
        ))
    }

    fn load_subskill(&self, skill_id: &str) -> Result<(SkillPackage, PathBuf), String> {
        let trimmed = skill_id.trim();
        if trimmed.is_empty() {
            return Err("子技能节点未指定 skill_id".into());
        }
        let mut search_roots = Vec::new();
        if let Some(parent) = self.skill_dir.parent() {
            search_roots.push(parent.to_path_buf());
        }
        if let Some(explicit) = &self.cfg.explicit_skills_dir {
            search_roots.push(explicit.clone());
        }

        // Fast exact folder match first (including archived subskills).
        for root in &search_roots {
            let candidate = root.join(trimmed);
            if candidate.join("skill.json").is_file() {
                let raw = fs::read_to_string(candidate.join("skill.json"))
                    .map_err(|e| format!("读取子技能 {trimmed} 失败: {e}"))?;
                let mut pkg: SkillPackage = serde_json::from_str(&raw)
                    .map_err(|e| format!("解析子技能 {trimmed} 失败: {e}"))?;
                pkg.ensure_workflow();
                return Ok((pkg, candidate));
            }
        }

        // Fallback scan by `pkg.id` across parent directories.
        for root in search_roots {
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry in entries.flatten() {
                let dir = entry.path();
                let sf = dir.join("skill.json");
                if !sf.is_file() {
                    continue;
                }
                if let Ok(raw) = fs::read_to_string(&sf) {
                    if let Ok(mut pkg) = serde_json::from_str::<SkillPackage>(&raw) {
                        if pkg.id == trimmed {
                            pkg.ensure_workflow();
                            return Ok((pkg, dir));
                        }
                    }
                }
            }
        }

        Err(format!("MCP 找不到子技能「{trimmed}」"))
    }
}

/// Production Windows foreground executor backed by `pts-workflow` (v2 DAG) + `pts-win` + `pts-compiler`.
#[derive(Debug, Default, Clone, Copy)]
pub struct WindowsSkillExecutor;

impl SkillExecutor for WindowsSkillExecutor {
    fn execute(
        &self,
        reg: &RegisteredSkill,
        req: &RunSkillRequest,
        cfg: &McpRegistryConfig,
    ) -> Result<SkillRunReport, String> {
        let t_total = Instant::now();
        let mut skill = reg.package.clone();
        skill.ensure_workflow();
        let dir = &reg.dir_path;

        // Enforce red-light confirmation guardrail BEFORE moving mouse or typing anything.
        if !req.dry_run && !req.approve_confirmations && !reg.checkpoints.is_empty() {
            let pending: Vec<PendingConfirmationInfo> = reg
                .checkpoints
                .iter()
                .map(|c| PendingConfirmationInfo {
                    step_id: c.step_id.clone(),
                    intent: c.intent.clone(),
                    reason: c.reason.clone(),
                })
                .collect();
            return Ok(SkillRunReport {
                status: "confirmation_required".into(),
                skill_id: skill.id.clone(),
                skill_name: skill.name.clone(),
                dry_run: false,
                total_steps: skill.steps.len(),
                executed_steps: 0,
                elapsed_ms: t_total.elapsed().as_millis() as u64,
                summary: format!(
                    "技能「{}」包含 {} 个红灯确认点，已阻止自动点击。请向人类用户确认后，再携带 approve_confirmations=true 重新调用（或先使用 dry_run=true 预演定位）。",
                    skill.name,
                    pending.len()
                ),
                steps: Vec::new(),
                outputs: HashMap::new(),
                pending_confirmations: pending,
            });
        }

        let llm_cfg = if req.heal {
            Some(resolve_llm_config(cfg)?)
        } else {
            resolve_llm_config(cfg).ok()
        };

        let mut user_vars: HashMap<String, Value> = HashMap::new();
        for inp in &skill.inputs {
            if let Some(val) = inp.default_value.as_ref().or(inp.example.as_ref()) {
                user_vars.insert(inp.key.clone(), Value::String(val.clone()));
            }
        }
        for (k, v) in &req.vars {
            user_vars.insert(k.clone(), Value::String(v.clone()));
        }

        let _ = enable_per_monitor_v2_dpi();
        let uia = UiaWorker::spawn().map_err(|e| format!("UIA 初始化失败: {e}"))?;
        let start = Instant::now();
        let (mut hook_guard, rx, abort_flag) = InputHookGuard::start(start, false)
            .map_err(|e| format!("急停钩子启动失败: {e}"))?;

        let host = McpWorkflowHost {
            skill_dir: dir,
            cfg,
            llm_cfg: llm_cfg.as_ref(),
            approve_confirmations: req.approve_confirmations,
            logs: Mutex::new(Vec::new()),
        };

        let opts = WorkflowRunOptions {
            skill_dir: dir.clone(),
            dry_run: req.dry_run,
            heal: req.heal,
            start_node_id: None,
            single_node_only: false,
            user_vars,
        };

        let wf_report = execute_workflow(&skill, &opts, &uia, Some(&rx), &abort_flag, &host);
        hook_guard.stop();

        let logs = host.logs.into_inner().unwrap_or_else(|p| p.into_inner());
        let executed_steps = logs.len();
        let total_steps = skill
            .workflow
            .as_ref()
            .map(|w| {
                w.nodes
                    .iter()
                    .filter(|n| {
                        !matches!(
                            n.kind,
                            pts_core::NodeKind::Start { .. }
                                | pts_core::NodeKind::End { .. }
                                | pts_core::NodeKind::Comment { .. }
                        )
                    })
                    .count()
            })
            .unwrap_or(skill.steps.len());

        let status = match wf_report.status.as_str() {
            "finished" => "ok".to_string(),
            "aborted" => "aborted".to_string(),
            _ => "error".to_string(),
        };

        Ok(SkillRunReport {
            status,
            skill_id: skill.id,
            skill_name: skill.name,
            dry_run: req.dry_run,
            total_steps,
            executed_steps,
            elapsed_ms: t_total.elapsed().as_millis() as u64,
            summary: wf_report.summary,
            steps: logs,
            outputs: wf_report.outputs,
            pending_confirmations: Vec::new(),
        })
    }
}
