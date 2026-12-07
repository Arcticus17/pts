export interface SkillSummary {
  id: string;
  name: string;
  description: string;
  dir_path: string;
  step_count: number;
  input_count: number;
  has_session: boolean;
  audio_segment_count?: number;
  source: string;
  archived?: boolean;
}

export interface RelRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface UiaLocator {
  control_type: string;
  name?: string | null;
  automation_id?: string | null;
  class_name?: string | null;
  aria_role?: string | null;
  ancestors?: string[];
  is_blackbox_pane?: boolean;
}

export interface LocatorBundle {
  app: {
    process: string;
    title_pattern?: string | null;
    class_name?: string | null;
  };
  uia?: UiaLocator | null;
  visual: {
    ocr_text?: string | null;
    crop_path?: string | null;
    context_path?: string | null;
    rel_rect: RelRect;
  };
}

export type StepAction =
  | { type: "click"; button: "left" | "right" | "middle" }
  | { type: "double_click"; button: "left" | "right" | "middle" }
  | { type: "type_text"; text: string }
  | { type: "hotkey"; keys: string[]; allow_desktop?: boolean }
  | { type: "scroll"; delta_y: number }
  | { type: "extract_value"; target: string; save_as: string }
  | { type: "wait"; ms: number };

export type SafetyLevel =
  | { level: "safe" }
  | { level: "confirm_before"; reason: string };

export interface SkillInput {
  key: string;
  label: string;
  type: string;
  example?: string | null;
  default_value?: string | null;
}

export interface SkillStep {
  id: string;
  intent: string;
  spoken_note?: string | null;
  action: StepAction;
  locator?: LocatorBundle | null;
  safety: SafetyLevel;
}

export type WorkflowVarType = "string" | "number" | "boolean" | "list";

export interface WorkflowVarDef {
  key: string;
  label: string;
  var_type: WorkflowVarType;
  example?: string | null;
  default_value?: string | null;
  required?: boolean;
}

export interface WorkflowOutput {
  key: string;
  label: string;
  value_expr: string;
}

export interface NodePosition {
  x: number;
  y: number;
}

export type NodeErrorPolicy =
  | { strategy: "fail_or_teach" }
  | { strategy: "retry"; max_attempts: number; backoff_ms: number }
  | { strategy: "error_branch" }
  | { strategy: "skip" };

export type ExtractSource = "uia_value_or_text" | "ocr_region" | "clipboard" | "window_title";

export type TransformMode = "template" | "regex_extract" | "json_path" | "split_list";

export type CompareOp =
  | "eq"
  | "neq"
  | "contains"
  | "not_contains"
  | "gt"
  | "lt"
  | "empty"
  | "not_empty"
  | "regex_match";

export type UiCheckKind = "window_exists" | "uia_exists" | "ocr_contains";

export type ConditionClause =
  | {
      kind: "var_compare";
      left_expr: string;
      op: CompareOp;
      right_expr: string;
    }
  | {
      kind: "ui_state_check";
      check: UiCheckKind;
      app?: {
        process: string;
        title_pattern?: string | null;
        class_name?: string | null;
      } | null;
      uia?: UiaLocator | null;
      text: string;
    };

export type ConditionLogic = "and" | "or";

export interface ConditionBranch {
  id: string;
  label: string;
  logic: ConditionLogic;
  clauses: ConditionClause[];
}

export type LoopMode =
  | { mode: "for_each"; list_expr: string }
  | { mode: "repeat"; count_expr: string };

export type NodeKind =
  | { type: "start"; inputs: WorkflowVarDef[] }
  | { type: "end"; outputs: WorkflowOutput[] }
  | { type: "ui_action"; step: SkillStep }
  | {
      type: "extract";
      source: ExtractSource;
      locator?: LocatorBundle | null;
      pattern?: string | null;
      save_as: string;
    }
  | {
      type: "transform";
      mode: TransformMode;
      expr: string;
      pattern?: string | null;
      save_as: string;
    }
  | { type: "condition"; branches: ConditionBranch[] }
  | {
      type: "loop";
      loop_mode: LoopMode;
      max_iterations: number;
      item_var: string;
      index_var: string;
      collect_expr?: string | null;
      save_as?: string | null;
    }
  | {
      type: "llm";
      system_prompt: string;
      user_prompt: string;
      response_format: "text" | "json_schema";
      output_vars: string[];
      use_vision_screenshot: boolean;
    }
  | {
      type: "human_gate";
      mode: "approve" | "input_vars";
      prompt: string;
      input_fields: WorkflowVarDef[];
    }
  | {
      type: "sub_skill";
      skill_id: string;
      input_bindings: Record<string, string>;
      output_prefix: string;
    }
  | {
      type: "comment";
      note: string;
    };

export interface WorkflowNode {
  id: string;
  label: string;
  position: NodePosition;
  group_id?: string | null;
  parent_loop_id?: string | null;
  compiled?: boolean;
  error_policy: NodeErrorPolicy;
  kind: NodeKind;
}

export interface WorkflowEdge {
  id: string;
  source: string;
  source_handle: string;
  target: string;
  target_handle: string;
}

export interface StageGroup {
  id: string;
  title: string;
  color: string;
  collapsed: boolean;
}

export interface WorkflowGraph {
  nodes: WorkflowNode[];
  edges: WorkflowEdge[];
  groups: StageGroup[];
}

export interface SkillPackage {
  schema_version: number;
  id: string;
  name: string;
  description: string;
  inputs: SkillInput[];
  outputs?: WorkflowOutput[];
  steps: SkillStep[];
  workflow?: WorkflowGraph | null;
  privacy: {
    redact_on_share: string[];
  };
}

export interface WorkflowRunEvent {
  phase:
    | "started"
    | "node_start"
    | "node_progress"
    | "node_finish"
    | "confirm_required"
    | "waiting_launch"
    | "teach_required"
    | "finished"
    | "aborted"
    | "error";
  node_id: string;
  node_label: string;
  node_kind: string;
  step_index: number;
  total_steps: number;
  tier: string;
  confidence: number;
  latency_ms: number;
  detail: string;
  inputs_snapshot?: unknown;
  outputs_snapshot?: unknown;
  confirm_reason?: string | null;
}

export interface NodeRunState {
  status: "idle" | "running" | "success" | "failed" | "skipped";
  latency_ms: number;
  tier: string;
  detail: string;
  inputs_snapshot?: unknown;
  outputs_snapshot?: unknown;
}

export interface PatchSummary {
  step_id: string;
  healed_at_iso: string;
  reason: string;
  new_process?: string | null;
  new_title?: string | null;
}

export interface LlmSettings {
  provider: string;
  base_url: string;
  api_key: string;
  model: string;
  vision_model: string;
  voice_enabled: boolean;
  skills_dir: string;
  asr_local_model_dir: string;
  asr_api_base_url: string;
  asr_api_key: string;
  asr_api_model: string;
  mic_device_index?: number | null;
  minimize_to_tray: boolean;
  launcher_hotkey: string;
  record_hotkey: string;
  prefer_admin_launch: boolean;
}

export interface HotkeyBindResult {
  id: number;
  spec: string;
  canonical: string;
  registered: boolean;
  error: string | null;
}

export interface McpServerInfo {
  binary_path: string;
  binary_exists: boolean;
  skills_dir: string;
  exposed_skill_count: number;
  mcp_config_json: string;
}

export interface McpProbeReport {
  ok: boolean;
  server_name: string;
  server_version: string;
  protocol_version: string;
  tool_count: number;
  tool_names: string[];
  latency_ms: number;
}

export interface MicDeviceInfo {
  index: number;
  name: string;
  channels: number;
}

export interface MicTestResult {
  backend: string;
  peak_rms: number;
  chunks_received: number;
  segments_detected: number;
  transcript: string;
  warning: string | null;
}

export interface RuntimeStatus {
  recording: boolean;
  replaying: boolean;
  elevated: boolean;
  home_writable: boolean;
}

export interface AsrEngineStatus {
  active_backend: string;
  ready: boolean;
  local_model_dir: string;
  local_model_installed: boolean;
  sherpa_runner_installed: boolean;
  sherpa_binary_path?: string;
  api_configured: boolean;
  hint: string;
}

export interface AsrInstallProgress {
  stage: string;
  message: string;
  downloaded_bytes: number;
  total_bytes: number;
  percent: number;
  overall_percent: number;
  done: boolean;
}

export interface AsrInstallOutcome {
  model_dir: string;
  sherpa_binary: string;
  downloaded_model: boolean;
  downloaded_runner: boolean;
  mirror_used: string;
}

export interface RetranscribeReport {
  backend: string;
  total_segments: number;
  transcribed_count: number;
  speech: Array<{ start_ms: number; end_ms: number; text: string }>;
}

export interface RecordEventPayload {
  phase: "started" | "tick" | "step" | "stopped" | "error";
  step_count: number;
  elapsed_ms: number;
  last_label: string;
  skill_dir: string | null;
  message: string | null;
  voice_active: boolean;
  voice_rms: number;
  voice_speaking: boolean;
  speech_segments: number;
}

export interface ReplayEventPayload {
  phase:
    | "started"
    | "step_progress"
    | "confirm_required"
    | "waiting_launch"
    | "teach_required"
    | "finished"
    | "aborted"
    | "error";
  step_index: number;
  total_steps: number;
  step_id: string;
  intent: string;
  tier: string;
  confidence: number;
  latency_ms: number;
  detail: string;
  confirm_reason: string | null;
}

export interface ExportReport {
  output_path: string;
  skill_id: string;
  step_count: number;
  redacted_fields: number;
  blurred_images: number;
  subskills_bundled?: number;
  total_bytes: number;
}

export interface ImportReport {
  skill_dir: string;
  skill_id: string;
  skill_name: string;
  step_count: number;
  subskills_imported?: number;
}

export interface HumanGatePromptPayload {
  node_id: string;
  node_label: string;
  step_index: number;
  total_steps: number;
  mode: "approve" | "input_vars";
  prompt: string;
  input_fields: WorkflowVarDef[];
}

export interface ExtractSubskillResult {
  child_dir: string;
  child_id: string;
  child_name: string;
  inputs: WorkflowVarDef[];
  outputs: WorkflowOutput[];
}

export interface BranchRecordTarget {
  parent_skill_dir: string;
  edge_id?: string | null;
  source_node_id: string;
  source_handle: string;
  target_node_id?: string | null;
  target_handle?: string | null;
  parent_loop_id?: string | null;
}
