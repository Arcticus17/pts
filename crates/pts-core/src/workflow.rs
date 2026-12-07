use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PtsError;
use crate::skill::{AppMatch, LocatorBundle, SkillInput, SkillStep, UiaLocator};

/// Variable value type declared on `Start` or `HumanGate` nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowVarType {
    #[default]
    String,
    Number,
    Boolean,
    List,
}

/// Variable definition declared at workflow entry or human input gates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowVarDef {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub var_type: WorkflowVarType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default)]
    pub required: bool,
}

impl From<&SkillInput> for WorkflowVarDef {
    fn from(inp: &SkillInput) -> Self {
        let var_type = match inp.input_type.trim().to_ascii_lowercase().as_str() {
            "number" | "int" | "float" => WorkflowVarType::Number,
            "boolean" | "bool" => WorkflowVarType::Boolean,
            "list" | "array" => WorkflowVarType::List,
            _ => WorkflowVarType::String,
        };
        Self {
            key: inp.key.clone(),
            label: inp.label.clone(),
            var_type,
            example: inp.example.clone(),
            default_value: inp.default_value.clone(),
            required: false,
        }
    }
}

impl From<&WorkflowVarDef> for SkillInput {
    fn from(def: &WorkflowVarDef) -> Self {
        let input_type = match def.var_type {
            WorkflowVarType::String => "string",
            WorkflowVarType::Number => "number",
            WorkflowVarType::Boolean => "boolean",
            WorkflowVarType::List => "list",
        };
        Self {
            key: def.key.clone(),
            label: def.label.clone(),
            input_type: input_type.to_string(),
            example: def.example.clone(),
            default_value: def.default_value.clone(),
        }
    }
}

/// Output variable mapping exposed by an `End` node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowOutput {
    pub key: String,
    pub label: String,
    pub value_expr: String,
}

/// 2D canvas coordinate for a workflow node.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct NodePosition {
    pub x: f64,
    pub y: f64,
}

/// Node-level failure handling policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "strategy", rename_all = "snake_case")]
pub enum NodeErrorPolicy {
    /// Default: UI nodes enter Tier 4 Teach-Once (interactive) or fail; logic nodes fail.
    #[default]
    FailOrTeach,
    /// Retry the node up to `max_attempts` before falling back to failure.
    Retry {
        max_attempts: u32,
        backoff_ms: u64,
    },
    /// Route execution along the `on_error` edge handle when this node fails.
    ErrorBranch,
    /// Log error and continue along the default `out` handle.
    Skip,
}

/// Source for screen / system text extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExtractSource {
    #[default]
    UiaValueOrText,
    OcrRegion,
    Clipboard,
    WindowTitle,
}

/// Transformation mode for `Transform` nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TransformMode {
    #[default]
    Template,
    RegexExtract,
    JsonPath,
    SplitList,
}

/// Comparison operator for variable conditions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompareOp {
    #[default]
    Eq,
    Neq,
    Contains,
    NotContains,
    Gt,
    Lt,
    Empty,
    NotEmpty,
    RegexMatch,
}

/// Live UI check type inside `Condition` branches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UiCheckKind {
    #[default]
    WindowExists,
    UiaExists,
    OcrContains,
}

/// Single condition predicate inside a branch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConditionClause {
    VarCompare {
        left_expr: String,
        op: CompareOp,
        #[serde(default)]
        right_expr: String,
    },
    UiStateCheck {
        check: UiCheckKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app: Option<AppMatch>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        uia: Option<UiaLocator>,
        #[serde(default)]
        text: String,
    },
}

/// Logical combinator across clauses in a branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConditionLogic {
    #[default]
    And,
    Or,
}

/// One conditional branch port (e.g. `case_0`, `case_1`) on a `Condition` node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConditionBranch {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub logic: ConditionLogic,
    #[serde(default)]
    pub clauses: Vec<ConditionClause>,
}

/// Loop iteration mode for `Loop` container nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LoopMode {
    ForEach { list_expr: String },
    Repeat { count_expr: String },
}

/// Interaction mode for `HumanGate` nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HumanGateMode {
    #[default]
    Approve,
    InputVars,
}

/// Structured output format for `Llm` nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LlmResponseFormat {
    #[default]
    Text,
    JsonSchema,
}

/// Typed payload for every node kind in a PTS Workflow graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    Start {
        #[serde(default)]
        inputs: Vec<WorkflowVarDef>,
    },
    End {
        #[serde(default)]
        outputs: Vec<WorkflowOutput>,
    },
    UiAction {
        step: SkillStep,
    },
    Extract {
        #[serde(default)]
        source: ExtractSource,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        locator: Option<LocatorBundle>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        save_as: String,
    },
    Transform {
        #[serde(default)]
        mode: TransformMode,
        #[serde(default)]
        expr: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        save_as: String,
    },
    Condition {
        #[serde(default)]
        branches: Vec<ConditionBranch>,
    },
    Loop {
        loop_mode: LoopMode,
        #[serde(default = "default_max_iterations")]
        max_iterations: u32,
        #[serde(default = "default_item_var")]
        item_var: String,
        #[serde(default = "default_index_var")]
        index_var: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        collect_expr: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save_as: Option<String>,
    },
    Llm {
        #[serde(default)]
        system_prompt: String,
        #[serde(default)]
        user_prompt: String,
        #[serde(default)]
        response_format: LlmResponseFormat,
        #[serde(default)]
        output_vars: Vec<String>,
        #[serde(default)]
        use_vision_screenshot: bool,
    },
    HumanGate {
        #[serde(default)]
        mode: HumanGateMode,
        #[serde(default)]
        prompt: String,
        #[serde(default)]
        input_fields: Vec<WorkflowVarDef>,
    },
    SubSkill {
        skill_id: String,
        #[serde(default)]
        input_bindings: HashMap<String, String>,
        #[serde(default)]
        output_prefix: String,
    },
    Comment {
        #[serde(default)]
        note: String,
    },
}

fn default_max_iterations() -> u32 {
    20
}

fn default_item_var() -> String {
    "item".to_string()
}

fn default_index_var() -> String {
    "index".to_string()
}

/// A single node inside a `WorkflowGraph`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowNode {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub position: NodePosition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_loop_id: Option<String>,
    #[serde(default)]
    pub compiled: bool,
    #[serde(default)]
    pub error_policy: NodeErrorPolicy,
    pub kind: NodeKind,
}

/// Directed control-flow edge between two workflow nodes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowEdge {
    pub id: String,
    pub source: String,
    #[serde(default = "default_out_handle")]
    pub source_handle: String,
    pub target: String,
    #[serde(default = "default_in_handle")]
    pub target_handle: String,
}

fn default_out_handle() -> String {
    "out".to_string()
}

fn default_in_handle() -> String {
    "in".to_string()
}

/// Collapsible visual stage group box on the workflow canvas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageGroup {
    pub id: String,
    pub title: String,
    #[serde(default = "default_group_color")]
    pub color: String,
    #[serde(default)]
    pub collapsed: bool,
}

fn default_group_color() -> String {
    "indigo".to_string()
}

/// Complete DAG-based workflow graph stored inside `skill.json` (Schema v2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowGraph {
    #[serde(default)]
    pub nodes: Vec<WorkflowNode>,
    #[serde(default)]
    pub edges: Vec<WorkflowEdge>,
    #[serde(default)]
    pub groups: Vec<StageGroup>,
}

impl WorkflowGraph {
    /// Creates a minimal blank `Start -> End` workflow.
    pub fn new_blank() -> Self {
        Self {
            nodes: vec![
                WorkflowNode {
                    id: "start".into(),
                    label: "开始".into(),
                    position: NodePosition { x: 80.0, y: 180.0 },
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::Start { inputs: Vec::new() },
                },
                WorkflowNode {
                    id: "end".into(),
                    label: "结束".into(),
                    position: NodePosition { x: 440.0, y: 180.0 },
                    group_id: None,
                    parent_loop_id: None,
                    compiled: true,
                    error_policy: NodeErrorPolicy::default(),
                    kind: NodeKind::End {
                        outputs: Vec::new(),
                    },
                },
            ],
            edges: vec![WorkflowEdge {
                id: "edge-start-end".into(),
                source: "start".into(),
                source_handle: "out".into(),
                target: "end".into(),
                target_handle: "in".into(),
            }],
            groups: Vec::new(),
        }
    }

    /// Returns the `Start` node ID if present.
    pub fn start_node_id(&self) -> Option<&str> {
        self.nodes
            .iter()
            .find(|n| matches!(n.kind, NodeKind::Start { .. }))
            .map(|n| n.id.as_str())
    }

    /// Finds a node by ID.
    pub fn find_node(&self, id: &str) -> Option<&WorkflowNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Finds a mutable node by ID.
    pub fn find_node_mut(&mut self, id: &str) -> Option<&mut WorkflowNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }
}

/// Converts a legacy v1 linear step list into a horizontal `WorkflowGraph`.
pub fn steps_to_workflow_graph(
    inputs: &[SkillInput],
    outputs: &[WorkflowOutput],
    steps: &[SkillStep],
) -> WorkflowGraph {
    let spacing_x = 320.0;
    let base_y = 180.0;
    let mut nodes = Vec::with_capacity(steps.len() + 2);
    let mut edges = Vec::with_capacity(steps.len() + 1);

    nodes.push(WorkflowNode {
        id: "start".into(),
        label: "开始".into(),
        position: NodePosition { x: 60.0, y: base_y },
        group_id: None,
        parent_loop_id: None,
        compiled: true,
        error_policy: NodeErrorPolicy::default(),
        kind: NodeKind::Start {
            inputs: inputs.iter().map(WorkflowVarDef::from).collect(),
        },
    });

    let mut prev_id = "start".to_string();
    for (idx, step) in steps.iter().enumerate() {
        let node_id = if step.id.trim().is_empty() {
            format!("step-{:02}", idx + 1)
        } else {
            step.id.clone()
        };
        let label = if step.intent.trim().is_empty() {
            format!("步骤 {}", idx + 1)
        } else {
            step.intent.clone()
        };
        nodes.push(WorkflowNode {
            id: node_id.clone(),
            label,
            position: NodePosition {
                x: 60.0 + ((idx + 1) as f64) * spacing_x,
                y: base_y,
            },
            group_id: None,
            parent_loop_id: None,
            compiled: false,
            error_policy: NodeErrorPolicy::FailOrTeach,
            kind: NodeKind::UiAction { step: step.clone() },
        });
        edges.push(WorkflowEdge {
            id: format!("e-{prev_id}-{node_id}"),
            source: prev_id,
            source_handle: "out".into(),
            target: node_id.clone(),
            target_handle: "in".into(),
        });
        prev_id = node_id;
    }

    let end_x = 60.0 + ((steps.len() + 1) as f64) * spacing_x;
    nodes.push(WorkflowNode {
        id: "end".into(),
        label: "结束".into(),
        position: NodePosition {
            x: end_x,
            y: base_y,
        },
        group_id: None,
        parent_loop_id: None,
        compiled: true,
        error_policy: NodeErrorPolicy::default(),
        kind: NodeKind::End {
            outputs: outputs.to_vec(),
        },
    });
    edges.push(WorkflowEdge {
        id: format!("e-{prev_id}-end"),
        source: prev_id,
        source_handle: "out".into(),
        target: "end".into(),
        target_handle: "in".into(),
    });

    WorkflowGraph {
        nodes,
        edges,
        groups: Vec::new(),
    }
}

/// Extracts an ordered list of `SkillStep`s from topologically sorted `UiAction` nodes
/// so legacy counters, linear list view, and MCP compatibility continue working smoothly.
pub fn workflow_to_linear_steps(graph: &WorkflowGraph) -> Vec<SkillStep> {
    let order = topological_order_lossy(graph, None);
    let node_map: HashMap<&str, &WorkflowNode> =
        graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut steps = Vec::new();
    for id in order {
        if let Some(node) = node_map.get(id.as_str()) {
            if let NodeKind::UiAction { step } = &node.kind {
                let mut cloned = step.clone();
                if !node.label.trim().is_empty() {
                    cloned.intent = node.label.clone();
                }
                steps.push(cloned);
            }
        }
    }
    steps
}

/// Validates that `graph` is a well-formed DAG (for top-level and each Loop sub-graph),
/// with unique node IDs, valid edge endpoints, and exactly one `Start` node.
pub fn validate_workflow_dag(graph: &WorkflowGraph) -> Result<Vec<String>, PtsError> {
    if graph.nodes.is_empty() {
        return Err(PtsError::InvalidArgument(
            "Workflow 至少需要包含一个开始节点".into(),
        ));
    }

    let mut ids = HashSet::new();
    let mut start_count = 0usize;
    for node in &graph.nodes {
        if node.id.trim().is_empty() {
            return Err(PtsError::InvalidArgument("存在空的节点 ID".into()));
        }
        if !ids.insert(node.id.as_str()) {
            return Err(PtsError::InvalidArgument(format!(
                "存在重复的节点 ID: {}",
                node.id
            )));
        }
        if matches!(node.kind, NodeKind::Start { .. }) {
            start_count += 1;
        }
    }
    if start_count != 1 {
        return Err(PtsError::InvalidArgument(format!(
            "Workflow 必须有且仅有 1 个开始节点（当前有 {start_count} 个）"
        )));
    }

    for edge in &graph.edges {
        if !ids.contains(edge.source.as_str()) {
            return Err(PtsError::InvalidArgument(format!(
                "连线 {} 引用了不存在的源节点 {}",
                edge.id, edge.source
            )));
        }
        if !ids.contains(edge.target.as_str()) {
            return Err(PtsError::InvalidArgument(format!(
                "连线 {} 引用了不存在的目标节点 {}",
                edge.id, edge.target
            )));
        }
        if edge.source == edge.target {
            return Err(PtsError::InvalidArgument(format!(
                "节点 {} 不允许直接连回自身（循环请使用循环容器节点）",
                edge.source
            )));
        }
    }

    // Kahn's topological sort on top-level nodes (parent_loop_id == None)
    let top_order = kahn_sort_scope(graph, None)?;

    // Also validate every Loop container's inner sub-graph is acyclic.
    for node in &graph.nodes {
        if matches!(node.kind, NodeKind::Loop { .. }) {
            let _ = kahn_sort_scope(graph, Some(node.id.as_str()))?;
        }
    }

    Ok(top_order)
}

/// Runs Kahn's algorithm on nodes belonging to `scope_loop_id` (`None` = top-level DAG).
pub fn kahn_sort_scope(
    graph: &WorkflowGraph,
    scope_loop_id: Option<&str>,
) -> Result<Vec<String>, PtsError> {
    let scoped_ids: HashSet<&str> = graph
        .nodes
        .iter()
        .filter(|n| n.parent_loop_id.as_deref() == scope_loop_id)
        .map(|n| n.id.as_str())
        .collect();

    let mut in_deg: HashMap<&str, usize> = scoped_ids.iter().map(|&id| (id, 0)).collect();
    let mut adj: HashMap<&str, Vec<&str>> = scoped_ids.iter().map(|&id| (id, Vec::new())).collect();

    for edge in &graph.edges {
        if scoped_ids.contains(edge.source.as_str()) && scoped_ids.contains(edge.target.as_str()) {
            adj.entry(edge.source.as_str())
                .or_default()
                .push(edge.target.as_str());
            *in_deg.entry(edge.target.as_str()).or_insert(0) += 1;
        }
    }

    // Prefer deterministic order matching `graph.nodes` order when in-degree hits 0.
    let mut queue: VecDeque<&str> = VecDeque::new();
    for node in &graph.nodes {
        if scoped_ids.contains(node.id.as_str()) && in_deg[node.id.as_str()] == 0 {
            queue.push_back(node.id.as_str());
        }
    }

    let mut ordered = Vec::with_capacity(scoped_ids.len());
    while let Some(u) = queue.pop_front() {
        ordered.push(u.to_string());
        if let Some(neighbors) = adj.get(u) {
            for &v in neighbors {
                let d = in_deg.get_mut(v).unwrap();
                *d -= 1;
                if *d == 0 {
                    queue.push_back(v);
                }
            }
        }
    }

    if ordered.len() != scoped_ids.len() {
        return Err(PtsError::InvalidArgument(
            "Workflow 存在循环连线，请移除闭环边（重复执行请使用循环容器）".into(),
        ));
    }

    Ok(ordered)
}

fn topological_order_lossy(graph: &WorkflowGraph, scope_loop_id: Option<&str>) -> Vec<String> {
    kahn_sort_scope(graph, scope_loop_id).unwrap_or_else(|_| {
        graph
            .nodes
            .iter()
            .filter(|n| n.parent_loop_id.as_deref() == scope_loop_id)
            .map(|n| n.id.clone())
            .collect()
    })
}

/// Renders a template string containing `{{key}}` or `{{node.field}}` expressions against `vars`.
///
/// Mirrors `substitute_vars` tolerance for accidental non-ASCII/space braces.
pub fn resolve_template_expr(template: &str, vars: &HashMap<String, Value>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let raw_key = after[..end].trim();
        if let Some(val) = lookup_var_path(raw_key, vars) {
            out.push_str(&value_to_display_string(val));
        } else {
            let looks_like_var_key = !raw_key.is_empty()
                && raw_key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
            if looks_like_var_key {
                // Keep unresolved variable placeholder visible so users notice missing inputs.
                out.push_str("{{");
                out.push_str(raw_key);
                out.push_str("}}");
            } else {
                // Auto-unwrap accidental natural-language braces.
                out.push_str(raw_key);
            }
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Resolves either a direct variable key (`foo`) or dotted path (`extract_01.text`).
pub fn lookup_var_path<'a>(path: &str, vars: &'a HashMap<String, Value>) -> Option<&'a Value> {
    if let Some(v) = vars.get(path) {
        return Some(v);
    }
    let mut parts = path.split('.');
    let root = parts.next()?;
    let mut cur = vars.get(root)?;
    for seg in parts {
        match cur {
            Value::Object(map) => {
                cur = map.get(seg)?;
            }
            Value::Array(arr) => {
                let idx: usize = seg.parse().ok()?;
                cur = arr.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(cur)
}

/// Converts a JSON `Value` into a clean human/UI-typable string.
pub fn value_to_display_string(val: &Value) -> String {
    match val {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => serde_json::to_string(val).unwrap_or_default(),
    }
}
