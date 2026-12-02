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
  | { type: "hotkey"; keys: string[] }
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

export interface SkillPackage {
  schema_version: number;
  id: string;
  name: string;
  description: string;
  inputs: SkillInput[];
  steps: SkillStep[];
  privacy: {
    redact_on_share: string[];
  };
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
  total_bytes: number;
}

export interface ImportReport {
  skill_dir: string;
  skill_id: string;
  skill_name: string;
  step_count: number;
}
