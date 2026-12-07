import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  AsrEngineStatus,
  AsrInstallOutcome,
  AsrInstallProgress,
  BranchRecordTarget,
  ExportReport,
  ExtractSubskillResult,
  HotkeyBindResult,
  HumanGatePromptPayload,
  ImportReport,
  LlmSettings,
  McpProbeReport,
  McpServerInfo,
  MicDeviceInfo,
  MicTestResult,
  PatchSummary,
  RecordEventPayload,
  ReplayEventPayload,
  RetranscribeReport,
  RuntimeStatus,
  SkillPackage,
  SkillSummary,
  WorkflowGraph,
  WorkflowRunEvent,
} from "./types";

function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export const ptsBridge = {
  async listSkills(): Promise<SkillSummary[]> {
    if (!isTauriRuntime()) return [];
    return invoke<SkillSummary[]>("list_skills");
  },

  async loadSkill(skillDir: string): Promise<SkillPackage> {
    return invoke<SkillPackage>("load_skill", { skillDir });
  },

  async saveSkill(skillDir: string, pkg: SkillPackage): Promise<string> {
    return invoke<string>("save_skill", { skillDir, pkg });
  },

  async createBlankWorkflow(name?: string): Promise<string> {
    return invoke<string>("create_blank_workflow", { name: name ?? null });
  },

  async validateWorkflowGraph(graph: WorkflowGraph): Promise<string[]> {
    if (!isTauriRuntime()) return [];
    return invoke<string[]>("validate_workflow_graph", { graph });
  },

  async getSkillPatches(skillDir: string): Promise<Record<string, PatchSummary>> {
    if (!isTauriRuntime()) return {};
    return invoke<Record<string, PatchSummary>>("get_skill_patches", { skillDir });
  },

  async clearStepPatch(skillDir: string, stepId: string): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("clear_step_patch", { skillDir, stepId });
  },

  async deleteSkill(skillDir: string): Promise<string> {
    return invoke<string>("delete_skill", { skillDir });
  },

  async setSkillArchived(skillDir: string, archived: boolean): Promise<void> {
    return invoke<void>("set_skill_archived", { skillDir, archived });
  },

  async readSkillAsset(skillDir: string, relPath: string): Promise<string> {
    return invoke<string>("read_skill_asset", { skillDir, relPath });
  },

  async startRecording(
    skillName?: string,
    enableVoice?: boolean,
    branchTarget?: BranchRecordTarget | null,
  ): Promise<string> {
    return invoke<string>("start_recording", {
      skillName: skillName ?? null,
      enableVoice: enableVoice ?? null,
      branchTarget: branchTarget ?? null,
    });
  },

  async stopRecording(): Promise<void> {
    return invoke<void>("stop_recording");
  },

  async getRuntimeStatus(): Promise<RuntimeStatus> {
    if (!isTauriRuntime()) {
      return { recording: false, replaying: false, elevated: true, home_writable: true };
    }
    return invoke<RuntimeStatus>("get_runtime_status");
  },

  async restartAsAdmin(): Promise<void> {
    return invoke<void>("restart_as_admin");
  },

  async getSkillsDir(): Promise<string> {
    if (!isTauriRuntime()) return ".pts-data/skills";
    return invoke<string>("get_skills_dir");
  },

  async setSkillsDir(dir: string): Promise<string> {
    return invoke<string>("set_skills_dir", { dir });
  },

  async pickFolder(title?: string, initialDir?: string): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    return invoke<string | null>("pick_folder", {
      title: title ?? null,
      initialDir: initialDir ?? null,
    });
  },

  async getAsrStatus(): Promise<AsrEngineStatus> {
    if (!isTauriRuntime()) {
      return {
        active_backend: "audio_only",
        ready: false,
        local_model_dir: "%LOCALAPPDATA%\\PTS\\models\\sense-voice",
        local_model_installed: false,
        sherpa_runner_installed: false,
        api_configured: false,
        hint: "预览模式：需在桌面端检测麦克风与本地 SenseVoice 模型",
      };
    }
    return invoke<AsrEngineStatus>("get_asr_status");
  },

  async compileSkill(skillDir: string): Promise<SkillPackage> {
    return invoke<SkillPackage>("compile_skill", { skillDir });
  },

  async startReplay(params: {
    skillDir: string;
    dryRun: boolean;
    heal: boolean;
    vars: Record<string, string>;
    startNodeId?: string | null;
    singleNodeOnly?: boolean;
  }): Promise<void> {
    return invoke<void>("start_replay", {
      skillDir: params.skillDir,
      dryRun: params.dryRun,
      heal: params.heal,
      vars: params.vars,
      startNodeId: params.startNodeId ?? null,
      singleNodeOnly: params.singleNodeOnly ?? false,
    });
  },

  async respondConfirmation(approved: boolean): Promise<void> {
    return invoke<void>("respond_confirmation", { approved });
  },

  async respondTeach(action: "skip" | "abort"): Promise<void> {
    return invoke<void>("respond_teach", { action });
  },

  async respondHumanGate(
    approved: boolean,
    values: Record<string, unknown>,
  ): Promise<void> {
    return invoke<void>("respond_human_gate", { approved, values });
  },

  async abortReplay(): Promise<void> {
    return invoke<void>("abort_replay");
  },

  async extractSubskill(params: {
    parentSkillDir: string;
    name: string;
    nodeIds: string[];
    graph: WorkflowGraph;
  }): Promise<ExtractSubskillResult> {
    return invoke<ExtractSubskillResult>("extract_subskill", {
      parentSkillDir: params.parentSkillDir,
      name: params.name,
      nodeIds: params.nodeIds,
      graph: params.graph,
    });
  },

  async loadLlmSettings(): Promise<LlmSettings> {
    if (!isTauriRuntime()) {
      return {
        provider: "deepseek",
        base_url: "https://api.deepseek.com/v1",
        api_key: "",
        model: "deepseek-chat",
        vision_model: "",
        voice_enabled: true,
        skills_dir: "",
        asr_local_model_dir: "",
        asr_api_base_url: "",
        asr_api_key: "",
        asr_api_model: "FunAudioLLM/SenseVoiceSmall",
        mic_device_index: null,
        minimize_to_tray: true,
        launcher_hotkey: "Ctrl+Alt+Space",
        record_hotkey: "Ctrl+Alt+R",
        prefer_admin_launch: false,
      };
    }
    return invoke<LlmSettings>("load_llm_settings");
  },

  async saveLlmSettings(settings: LlmSettings): Promise<HotkeyBindResult[]> {
    if (!isTauriRuntime()) return [];
    return invoke<HotkeyBindResult[]>("save_llm_settings", { settings });
  },

  async openLauncher(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("open_launcher");
  },

  async hideLauncher(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("hide_launcher");
  },

  async openMainWindow(skillDir?: string | null): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("open_main_window", { skillDir: skillDir ?? null });
  },

  async getHotkeyStatuses(): Promise<HotkeyBindResult[]> {
    if (!isTauriRuntime()) return [];
    return invoke<HotkeyBindResult[]>("get_hotkey_statuses");
  },

  async getMcpServerInfo(): Promise<McpServerInfo> {
    if (!isTauriRuntime()) {
      return {
        binary_path: "pts-mcp.exe",
        binary_exists: false,
        skills_dir: ".pts-data/skills",
        exposed_skill_count: 0,
        mcp_config_json: "{}",
      };
    }
    return invoke<McpServerInfo>("get_mcp_server_info");
  },

  async testMcpServer(): Promise<McpProbeReport> {
    return invoke<McpProbeReport>("test_mcp_server");
  },

  async openSkillDir(skillDir: string): Promise<void> {
    return invoke<void>("open_skill_dir", { skillDir });
  },

  async exportSkillPackage(
    skillDir: string,
    redactText: boolean,
    blurScreenshots: boolean,
  ): Promise<ExportReport | null> {
    if (!isTauriRuntime()) return null;
    return invoke<ExportReport | null>("export_skill_package", {
      skillDir,
      redactText,
      blurScreenshots,
    });
  },

  async importSkillPackage(): Promise<ImportReport | null> {
    if (!isTauriRuntime()) return null;
    return invoke<ImportReport | null>("import_skill_package");
  },

  async installSenseVoiceAsr(mirror: "cn_mirror" | "official"): Promise<AsrInstallOutcome> {
    return invoke<AsrInstallOutcome>("install_sensevoice_asr", { mirror });
  },

  async cancelSenseVoiceInstall(): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("cancel_sensevoice_install");
  },

  async retranscribeSkillAudio(skillDir: string): Promise<RetranscribeReport> {
    return invoke<RetranscribeReport>("retranscribe_skill_audio", { skillDir });
  },

  async listMicDevices(): Promise<MicDeviceInfo[]> {
    if (!isTauriRuntime()) return [];
    return invoke<MicDeviceInfo[]>("list_mic_devices");
  },

  async testMicrophone(deviceIndex: number | null): Promise<MicTestResult> {
    return invoke<MicTestResult>("test_microphone", { deviceIndex });
  },

  async onRecordEvent(cb: (payload: RecordEventPayload) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<RecordEventPayload>("pts-record-event", (e) => cb(e.payload));
  },

  async onReplayEvent(cb: (payload: ReplayEventPayload) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<ReplayEventPayload>("pts-replay-event", (e) => cb(e.payload));
  },

  async onWorkflowEvent(cb: (payload: WorkflowRunEvent) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<WorkflowRunEvent>("pts-workflow-event", (e) => cb(e.payload));
  },

  async onHumanGateRequired(
    cb: (payload: HumanGatePromptPayload) => void,
  ): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<HumanGatePromptPayload>("pts-human-gate-required", (e) => cb(e.payload));
  },

  async onAsrInstallEvent(cb: (payload: AsrInstallProgress) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<AsrInstallProgress>("pts-asr-install-event", (e) => cb(e.payload));
  },

  async onLauncherOpened(cb: () => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen("pts-launcher-opened", () => cb());
  },

  async onOpenSkill(cb: (skillDir: string) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<string>("pts-open-skill", (e) => cb(e.payload));
  },

  async onHotkeysUpdated(cb: (results: HotkeyBindResult[]) => void): Promise<UnlistenFn> {
    if (!isTauriRuntime()) return () => {};
    return listen<HotkeyBindResult[]>("pts-hotkeys-updated", (e) => cb(e.payload));
  },
};
