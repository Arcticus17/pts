<script lang="ts">
  import { onMount } from "svelte";
  import { ptsBridge } from "./bridge";
  import EmptyHero from "./components/EmptyHero.svelte";
  import Icons from "./components/Icons.svelte";
  import Lightbox from "./components/Lightbox.svelte";
  import NodeInspector from "./components/NodeInspector.svelte";
  import RunInspector from "./components/RunInspector.svelte";
  import SettingsPanel from "./components/SettingsPanel.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import SkillInspector from "./components/SkillInspector.svelte";
  import {
    cycleThemePreference,
    getStoredTheme,
    mountThemeSync,
    setThemePreference,
    type ThemePreference,
  } from "./theme";
  import {
    ensureSkillWorkflow,
    replaceSelectionWithSubskill,
    syncPackageFromWorkflow,
  } from "./workflowUtils";
  import type {
    AsrEngineStatus,
    AsrInstallProgress,
    HotkeyBindResult,
    HumanGatePromptPayload,
    LlmSettings,
    McpProbeReport,
    McpServerInfo,
    MicDeviceInfo,
    MicTestResult,
    NodeRunState,
    PatchSummary,
    ReplayEventPayload,
    SkillPackage,
    SkillStep,
    SkillSummary,
    WorkflowGraph,
  } from "./types";

  let themePref = $state<ThemePreference>(getStoredTheme());
  let inspectorOpen = $state(true);
  let viewMode = $state<"canvas" | "list">("canvas");
  let selectedNodeId = $state<string | null>(null);
  let nodeRunStates = $state<Record<string, NodeRunState>>({});
  let skillPatches = $state<Record<string, PatchSummary>>({});
  let workflowOutputs = $state<Record<string, unknown> | null>(null);

  let skills = $state<SkillSummary[]>([]);
  let selectedDir = $state<string | null>(null);
  let skill = $state<SkillPackage | null>(null);
  let dirty = $state(false);
  let loadingSkill = $state(false);
  let recording = $state(false);
  let compiling = $state(false);
  let replaying = $state(false);
  let activeReplayStepIndex = $state<number | null>(null);
  let enableHeal = $state(false);
  let settingsOpen = $state(false);
  let toast = $state<{ tone: "info" | "ok" | "err"; text: string } | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  let varValues = $state<Record<string, string>>({});
  let thumbnails = $state<Record<string, string>>({});
  let replayLogs = $state<ReplayEventPayload[]>([]);
  let copiedLogs = $state(false);
  let pendingConfirm = $state<ReplayEventPayload | null>(null);
  let pendingHumanGate = $state<HumanGatePromptPayload | null>(null);
  let humanGateValues = $state<Record<string, string>>({});
  let extractModal = $state<{ nodeIds: string[]; name: string; busy: boolean } | null>(null);
  let settings = $state<LlmSettings>({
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
  });
  let hotkeyStatuses = $state<HotkeyBindResult[]>([]);
  let mcpInfo = $state<McpServerInfo | null>(null);
  let testingMcp = $state(false);
  let mcpProbe = $state<McpProbeReport | null>(null);
  let copiedMcpConfig = $state(false);
  let activeSkillsDir = $state("");
  let asrStatus = $state<AsrEngineStatus | null>(null);
  let elevated = $state(true);
  let homeWritable = $state(true);
  let exportBarOpen = $state(false);
  let exportRedactText = $state(true);
  let exportBlurScreenshots = $state(true);
  let exporting = $state(false);
  let importing = $state(false);
  let asrMirror = $state<"cn_mirror" | "official">("cn_mirror");
  let installingAsr = $state(false);
  let asrInstallProgress = $state<AsrInstallProgress | null>(null);
  let retranscribing = $state(false);
  let micDevices = $state<MicDeviceInfo[]>([]);
  let testingMic = $state(false);
  let micTestResult = $state<MicTestResult | null>(null);
  let lightbox = $state<{ src: string; stepNumber: string; caption: string } | null>(null);

  const selectedSummary = $derived(skills.find((s) => s.dir_path === selectedDir) ?? null);
  const showRightInspector = $derived(Boolean(skill) && !settingsOpen && inspectorOpen);

  function showToast(tone: "info" | "ok" | "err", text: string) {
    if (toastTimer) {
      clearTimeout(toastTimer);
      toastTimer = null;
    }
    toast = { tone, text };
    if (tone !== "err") {
      toastTimer = setTimeout(() => {
        toast = null;
        toastTimer = null;
      }, 6500);
    }
  }

  function dismissToast() {
    if (toastTimer) {
      clearTimeout(toastTimer);
      toastTimer = null;
    }
    toast = null;
  }

  async function handleSetTheme(next: ThemePreference) {
    themePref = next;
    await setThemePreference(next, true);
  }

  async function handleCycleTheme() {
    const next = cycleThemePreference(themePref);
    await handleSetTheme(next);
  }

  async function refreshSkills(autoSelectDir?: string | null) {
    try {
      skills = await ptsBridge.listSkills();
      const target =
        autoSelectDir ??
        selectedDir ??
        skills.find((s) => !s.archived)?.dir_path ??
        skills[0]?.dir_path ??
        null;
      if (target && skills.some((s) => s.dir_path === target)) {
        await selectSkill(target);
      } else {
        selectedDir = null;
        skill = null;
      }
    } catch (e) {
      showToast("err", `加载技能库失败：${String(e)}`);
    }
  }

  async function selectSkill(dir: string) {
    selectedDir = dir;
    settingsOpen = false;
    exportBarOpen = false;
    loadingSkill = true;
    dirty = false;
    selectedNodeId = null;
    nodeRunStates = {};
    skillPatches = {};
    workflowOutputs = null;
    thumbnails = {};
    replayLogs = [];
    activeReplayStepIndex = null;
    pendingConfirm = null;
    try {
      const loaded = await ptsBridge.loadSkill(dir);
      loaded.workflow = ensureSkillWorkflow(loaded);
      skill = loaded;
      const nextVars: Record<string, string> = {};
      for (const inp of loaded.inputs) {
        nextVars[inp.key] = inp.default_value ?? inp.example ?? "";
      }
      varValues = nextVars;
      void loadThumbnails(dir, loaded.steps);
      void ptsBridge.getSkillPatches(dir).then((patches) => {
        if (selectedDir === dir) {
          skillPatches = patches;
        }
      });
    } catch (e) {
      showToast("err", `读取 Skill 失败：${String(e)}`);
    } finally {
      loadingSkill = false;
    }
  }

  async function loadThumbnails(dir: string, steps: SkillStep[]) {
    for (const st of steps) {
      const rel = st.locator?.visual.context_path;
      if (!rel) continue;
      try {
        const dataUrl = await ptsBridge.readSkillAsset(dir, rel);
        if (selectedDir === dir) {
          thumbnails = { ...thumbnails, [st.id]: dataUrl };
        }
      } catch {
        // Asset may not exist on keyboard-only steps.
      }
    }
  }

  async function handleStartRecord() {
    dismissToast();
    if (recording) {
      await ptsBridge.stopRecording();
      showToast("info", "正在保存当前录制…");
      return;
    }
    try {
      recording = true;
      await ptsBridge.startRecording(undefined, settings.voice_enabled);
    } catch (e) {
      const msg = String(e);
      if (msg.includes("已有录制")) {
        recording = true;
        showToast("info", "检测到后台正在录制，再点一次按钮或双击 Esc 即可结束并保存。");
      } else {
        recording = false;
        showToast("err", `启动录制失败：${msg}`);
      }
    }
  }

  async function handleRecordBranch(target: {
    edgeId?: string;
    sourceNodeId: string;
    sourceHandle: string;
    targetNodeId?: string;
    targetHandle?: string;
    parentLoopId?: string | null;
  }) {
    if (!selectedDir || !skill || recording || replaying) return;
    dismissToast();
    if (dirty) {
      await handleSaveSkill();
    }
    try {
      recording = true;
      await ptsBridge.startRecording(undefined, settings.voice_enabled, {
        parent_skill_dir: selectedDir,
        edge_id: target.edgeId ?? null,
        source_node_id: target.sourceNodeId,
        source_handle: target.sourceHandle,
        target_node_id: target.targetNodeId ?? null,
        target_handle: target.targetHandle ?? null,
        parent_loop_id: target.parentLoopId ?? null,
      });
    } catch (e) {
      recording = false;
      showToast("err", `启动局部插录失败：${String(e)}`);
    }
  }

  async function toggleVoiceSetting() {
    settings = { ...settings, voice_enabled: !settings.voice_enabled };
    try {
      await ptsBridge.saveLlmSettings(settings);
    } catch {
      // Non-fatal in browser preview mode.
    }
  }

  async function handleCompile() {
    if (!selectedDir || compiling) return;
    compiling = true;
    showToast("info", "正在调用模型单次编译，抽离变量与步骤语义…");
    try {
      const compiled = await ptsBridge.compileSkill(selectedDir);
      skill = compiled;
      dirty = false;
      const nextVars: Record<string, string> = {};
      for (const inp of compiled.inputs) {
        nextVars[inp.key] = inp.default_value ?? inp.example ?? "";
      }
      varValues = nextVars;
      if (compiled.inputs.length > 0) {
        inspectorOpen = true;
      }
      await refreshSkills(selectedDir);
      showToast(
        "ok",
        `编译完成：生成 ${compiled.steps.length} 步、${compiled.inputs.length} 个变量，SKILL.md 已更新`,
      );
    } catch (e) {
      showToast("err", `编译失败：${String(e)}`);
    } finally {
      compiling = false;
    }
  }

  async function handleSaveSkill() {
    if (!selectedDir || !skill) return;
    try {
      const synced = syncPackageFromWorkflow(skill);
      skill = synced;
      const nextVars = { ...varValues };
      for (const inp of synced.inputs) {
        if (!(inp.key in nextVars)) {
          nextVars[inp.key] = inp.default_value ?? inp.example ?? "";
        }
      }
      varValues = nextVars;
      await ptsBridge.saveSkill(selectedDir, synced);
      dirty = false;
      await refreshSkills(selectedDir);
      showToast("ok", "已保存 skill.json (v2 Workflow) 并重新渲染 SKILL.md");
    } catch (e) {
      showToast("err", `保存失败：${String(e)}`);
    }
  }

  async function handleCreateBlankWorkflow() {
    if (recording || replaying) return;
    try {
      const dir = await ptsBridge.createBlankWorkflow("新工作流");
      viewMode = "canvas";
      await refreshSkills(dir);
      showToast("ok", "已创建空白 Workflow，可直接在画布上添加节点与连线");
    } catch (e) {
      showToast("err", `创建空白工作流失败：${String(e)}`);
    }
  }

  async function handleArchiveSkill(dirPath: string, archived: boolean) {
    try {
      await ptsBridge.setSkillArchived(dirPath, archived);
      const itemName = skills.find((s) => s.dir_path === dirPath)?.name || "该技能";
      if (archived && selectedDir === dirPath) {
        selectedDir = null;
        skill = null;
      }
      await refreshSkills(archived ? null : dirPath);
      showToast(
        "ok",
        archived
          ? `已归档「${itemName}」（磁盘文件与 SubSkill 引用已保留，可在顶部「归档」切回查看恢复）`
          : `已取消归档「${itemName}」，已恢复至活跃技能库`,
      );
    } catch (e) {
      showToast("err", `操作失败：${String(e)}`);
    }
  }

  async function handleDeleteSkill(targetDir?: string) {
    const dir = targetDir ?? selectedDir;
    if (!dir) return;
    try {
      const msg = await ptsBridge.deleteSkill(dir);
      if (selectedDir === dir) {
        selectedDir = null;
        skill = null;
      }
      await refreshSkills(null);
      showToast("ok", msg || "已删除该 Skill");
    } catch (e) {
      showToast("err", `删除失败：${String(e)}`);
    }
  }

  async function handleImportSkill() {
    if (importing) return;
    importing = true;
    try {
      const report = await ptsBridge.importSkillPackage();
      if (!report) return;
      settingsOpen = false;
      await refreshSkills(report.skill_dir);
      const subTxt =
        (report.subskills_imported ?? 0) > 0
          ? `（含 ${report.subskills_imported} 个依赖子技能）`
          : "";
      showToast(
        "ok",
        `已导入技能「${report.skill_name}」（${report.step_count} 步）${subTxt}，可直接运行或编辑`,
      );
    } catch (e) {
      showToast("err", `导入 .skill 失败：${String(e)}`);
    } finally {
      importing = false;
    }
  }

  async function handleExportSkill() {
    if (!selectedDir || !skill || exporting) return;
    if (dirty) {
      await handleSaveSkill();
    }
    exporting = true;
    try {
      const report = await ptsBridge.exportSkillPackage(
        selectedDir,
        exportRedactText,
        exportBlurScreenshots,
      );
      if (!report) return;
      exportBarOpen = false;
      const kb = Math.max(1, Math.round(report.total_bytes / 1024));
      const subTxt =
        (report.subskills_bundled ?? 0) > 0
          ? `、连同打包 ${report.subskills_bundled} 个子技能`
          : "";
      showToast(
        "ok",
        `已导出 .skill（${kb} KB，脱敏 ${report.redacted_fields} 处文本、模糊 ${report.blurred_images} 张背景截图${subTxt}）：${report.output_path}`,
      );
    } catch (e) {
      showToast("err", `导出 .skill 失败：${String(e)}`);
    } finally {
      exporting = false;
    }
  }

  async function handleRun(
    dryRun: boolean,
    opts?: { startNodeId?: string | null; singleNodeOnly?: boolean },
  ) {
    if (!selectedDir || !skill || replaying) return;
    if (dirty) {
      await handleSaveSkill();
    }
    replaying = true;
    activeReplayStepIndex = 1;
    replayLogs = [];
    nodeRunStates = {};
    workflowOutputs = null;
    pendingConfirm = null;
    if (!opts?.singleNodeOnly) {
      selectedNodeId = null;
    }
    inspectorOpen = true;
    try {
      await ptsBridge.startReplay({
        skillDir: selectedDir,
        dryRun,
        heal: enableHeal,
        vars: { ...varValues },
        startNodeId: opts?.startNodeId ?? null,
        singleNodeOnly: opts?.singleNodeOnly ?? false,
      });
    } catch (e) {
      replaying = false;
      activeReplayStepIndex = null;
      showToast("err", `启动执行失败：${String(e)}`);
    }
  }

  async function handleAbortReplay() {
    try {
      await ptsBridge.abortReplay();
    } catch (e) {
      showToast("err", `中止执行失败：${String(e)}`);
    }
  }

  async function handleCopyLogs() {
    if (replayLogs.length === 0) return;
    const header = skill ? `[PTS 运行日志] ${skill.name} (${skill.id})` : "[PTS 运行日志]";
    const lines = replayLogs.map(
      (r) =>
        `${r.step_id || `step-${r.step_index}`} | ${r.tier} | ${r.latency_ms} ms | conf=${r.confidence.toFixed(2)} | ${r.detail}`,
    );
    const fullText = [header, ...lines].join("\n");
    try {
      await navigator.clipboard.writeText(fullText);
      copiedLogs = true;
      showToast("ok", "运行日志已复制到剪贴板");
      setTimeout(() => {
        copiedLogs = false;
      }, 2000);
    } catch {
      const ta = document.createElement("textarea");
      ta.value = fullText;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      document.body.removeChild(ta);
      copiedLogs = true;
      showToast("ok", "运行日志已复制到剪贴板");
      setTimeout(() => {
        copiedLogs = false;
      }, 2000);
    }
  }

  async function handleRestartAsAdmin() {
    try {
      await ptsBridge.restartAsAdmin();
    } catch (e) {
      showToast("err", `提权重启失败：${String(e)}`);
    }
  }

  async function handleConfirm(approved: boolean) {
    pendingConfirm = null;
    await ptsBridge.respondConfirmation(approved);
  }

  async function handleHumanGateRespond(approved: boolean) {
    const gate = pendingHumanGate;
    pendingHumanGate = null;
    if (!gate || !approved) {
      await ptsBridge.respondHumanGate(false, {});
      return;
    }
    const parsed: Record<string, unknown> = {};
    for (const fld of gate.input_fields) {
      const raw = humanGateValues[fld.key] ?? "";
      if (fld.var_type === "number") {
        const num = Number(raw);
        parsed[fld.key] = Number.isFinite(num) && raw.trim() !== "" ? num : raw;
      } else if (fld.var_type === "boolean") {
        const low = raw.trim().toLowerCase();
        parsed[fld.key] = low === "true" || low === "1" || low === "是";
      } else if (fld.var_type === "list") {
        try {
          const j = JSON.parse(raw);
          parsed[fld.key] = Array.isArray(j) ? j : [raw];
        } catch {
          parsed[fld.key] = raw
            .split(/[\n,]/)
            .map((x) => x.trim())
            .filter(Boolean);
        }
      } else {
        parsed[fld.key] = raw;
      }
    }
    await ptsBridge.respondHumanGate(true, parsed);
  }

  function handleOpenExtractSubskill(nodeIds: string[]) {
    if (!skill || !selectedDir || nodeIds.length === 0) return;
    extractModal = {
      nodeIds,
      name: `${skill.name}-子流程`,
      busy: false,
    };
  }

  async function handleSubmitExtractSubskill() {
    if (!skill || !selectedDir || !extractModal || extractModal.busy) return;
    const modal = extractModal;
    extractModal = { ...modal, busy: true };
    try {
      const currentGraph = skill.workflow ?? ensureSkillWorkflow(skill);
      const res = await ptsBridge.extractSubskill({
        parentSkillDir: selectedDir,
        name: modal.name.trim() || "抽离子技能",
        nodeIds: modal.nodeIds,
        graph: currentGraph,
      });
      const nextGraph = replaceSelectionWithSubskill(currentGraph, modal.nodeIds, res);
      skill = syncPackageFromWorkflow({ ...skill, workflow: nextGraph });
      dirty = true;
      selectedNodeId = nextGraph.nodes.find(
        (n) => n.kind.type === "sub_skill" && n.kind.skill_id === res.child_id,
      )?.id ?? null;
      skills = await ptsBridge.listSkills();
      extractModal = null;
      showToast("ok", `已抽离并保存子技能「${res.child_name}」，主画布已替换为 SubSkill 节点（请记得保存主流程）`);
    } catch (e) {
      extractModal = { ...modal, busy: false };
      showToast("err", `抽离子技能失败：${String(e)}`);
    }
  }

  function toggleStepSafety(idx: number) {
    if (!skill) return;
    const step = skill.steps[idx];
    const nextSafety =
      step.safety.level === "safe"
        ? { level: "confirm_before" as const, reason: "已手动设为红灯确认点，执行前暂停确认" }
        : { level: "safe" as const };
    step.safety = nextSafety;
    if (skill.workflow) {
      skill.workflow = {
        ...skill.workflow,
        nodes: skill.workflow.nodes.map((n) =>
          n.kind.type === "ui_action" && n.kind.step.id === step.id
            ? { ...n, kind: { ...n.kind, step: { ...n.kind.step, safety: nextSafety } } }
            : n,
        ),
      };
    }
    dirty = true;
  }

  function removeStep(idx: number) {
    if (!skill) return;
    const removed = skill.steps[idx];
    skill.steps = skill.steps.filter((_, i) => i !== idx);
    if (skill.workflow && removed) {
      skill.workflow = {
        ...skill.workflow,
        nodes: skill.workflow.nodes.filter((n) => n.id !== removed.id),
        edges: skill.workflow.edges.filter(
          (e) => e.source !== removed.id && e.target !== removed.id,
        ),
      };
    }
    dirty = true;
  }

  function updateTypeText(idx: number, nextText: string) {
    if (!skill) return;
    const step = skill.steps[idx];
    if (step.action.type !== "type_text") return;
    step.action.text = nextText;
    if (/输入「[^」]*」/.test(step.intent)) {
      const preview = nextText.length > 32 ? `${nextText.slice(0, 32)}…` : nextText;
      step.intent = step.intent.replace(/输入「[^」]*」/, `输入「${preview}」`);
    }
    if (skill.workflow) {
      skill.workflow = {
        ...skill.workflow,
        nodes: skill.workflow.nodes.map((n) =>
          n.kind.type === "ui_action" && n.kind.step.id === step.id
            ? {
                ...n,
                label: step.intent,
                kind: {
                  ...n.kind,
                  step: {
                    ...n.kind.step,
                    intent: step.intent,
                    action: { type: "type_text", text: nextText },
                  },
                },
              }
            : n,
        ),
      };
    }
    dirty = true;
  }

  function promoteNodeToVariable(nodeId: string) {
    if (!skill) return;
    const synced = syncPackageFromWorkflow(skill);
    skill = synced;
    const idx = synced.steps.findIndex((s) => s.id === nodeId);
    if (idx >= 0) {
      promoteTextToVariable(idx);
    }
  }

  async function handleClearPatch(stepId: string) {
    if (!selectedDir) return;
    try {
      await ptsBridge.clearStepPatch(selectedDir, stepId);
      const next = { ...skillPatches };
      delete next[stepId];
      skillPatches = next;
      showToast("ok", `已清除 ${stepId} 的本地示教补丁，将恢复使用原始录制定位`);
    } catch (e) {
      showToast("err", `清除补丁失败：${String(e)}`);
    }
  }

  function promoteTextToVariable(idx: number) {
    if (!skill) return;
    const step = skill.steps[idx];
    if (step.action.type !== "type_text") return;
    const raw = step.action.text.trim();
    if (/^\{\{[^}]+\}\}$/.test(raw)) return;

    let n = skill.inputs.length + 1;
    let key = `text_${n}`;
    while (skill.inputs.some((i) => i.key === key)) {
      n += 1;
      key = `text_${n}`;
    }
    const intentMatch = step.intent.match(/输入「([^」]+)」/);
    const initialVal =
      intentMatch && /[\u4e00-\u9fa5]/.test(intentMatch[1]) && !/[\u4e00-\u9fa5]/.test(raw)
        ? intentMatch[1]
        : raw;

    skill.inputs = [
      ...skill.inputs,
      {
        key,
        label: `第 ${idx + 1} 步输入文本`,
        type: "string",
        example: initialVal || null,
        default_value: initialVal || null,
      },
    ];
    if (skill.workflow) {
      skill.workflow = {
        ...skill.workflow,
        nodes: skill.workflow.nodes.map((n) =>
          n.kind.type === "start"
            ? {
                ...n,
                kind: {
                  ...n.kind,
                  inputs: [
                    ...n.kind.inputs,
                    {
                      key,
                      label: `第 ${idx + 1} 步输入文本`,
                      var_type: "string",
                      example: initialVal || null,
                      default_value: initialVal || null,
                      required: false,
                    },
                  ],
                },
              }
            : n,
        ),
      };
    }
    varValues = { ...varValues, [key]: initialVal };
    updateTypeText(idx, `{{${key}}}`);
    inspectorOpen = true;
    showToast("ok", `已设为运行变量 {{${key}}}，可在右侧检查器随时修改运行参数`);
  }

  async function handleSaveSettings() {
    try {
      const resolvedDir = await ptsBridge.setSkillsDir(settings.skills_dir);
      activeSkillsDir = resolvedDir;
      const hkResults = await ptsBridge.saveLlmSettings(settings);
      hotkeyStatuses = hkResults;
      asrStatus = await ptsBridge.getAsrStatus();
      mcpInfo = await ptsBridge.getMcpServerInfo();
      await refreshSkills();
      const hkErrors = hkResults.filter((r) => r.error).map((r) => r.error);
      if (hkErrors.length > 0) {
        showToast("err", `配置已保存，但快捷键注册存在冲突：${hkErrors.join("；")}`);
      } else {
        showToast("ok", "模型、语音、目录与全局快捷键配置已保存");
        settingsOpen = false;
      }
    } catch (e) {
      showToast("err", `保存配置失败：${String(e)}`);
    }
  }

  async function handleOpenLauncher() {
    if (recording || replaying) return;
    await ptsBridge.openLauncher();
  }

  async function handleTestMcp() {
    if (testingMcp) return;
    testingMcp = true;
    mcpProbe = null;
    try {
      mcpInfo = await ptsBridge.getMcpServerInfo();
      const rep = await ptsBridge.testMcpServer();
      mcpProbe = rep;
      showToast(
        "ok",
        `MCP 握手成功（${rep.latency_ms} ms）：${rep.server_name} v${rep.server_version} 已暴露 ${rep.tool_count} 个工具`,
      );
    } catch (e) {
      showToast("err", `MCP 自检失败：${String(e)}`);
    } finally {
      testingMcp = false;
    }
  }

  async function handleCopyMcpConfig() {
    const info = mcpInfo ?? (await ptsBridge.getMcpServerInfo());
    mcpInfo = info;
    const text = info.mcp_config_json;
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const ta = document.createElement("textarea");
      ta.value = text;
      ta.style.position = "fixed";
      ta.style.opacity = "0";
      document.body.appendChild(ta);
      ta.select();
      document.execCommand("copy");
      document.body.removeChild(ta);
    }
    copiedMcpConfig = true;
    showToast("ok", "MCP 客户端 JSON 配置已复制到剪贴板");
    setTimeout(() => {
      copiedMcpConfig = false;
    }, 2200);
  }

  async function toggleSettingsPanel() {
    settingsOpen = !settingsOpen;
    if (settingsOpen) {
      try {
        hotkeyStatuses = await ptsBridge.getHotkeyStatuses();
        mcpInfo = await ptsBridge.getMcpServerInfo();
      } catch {
        // Ignore in preview mode.
      }
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
      e.preventDefault();
      void handleOpenLauncher();
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "b") {
      if (skill && !settingsOpen) {
        e.preventDefault();
        inspectorOpen = !inspectorOpen;
      }
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
      if (skill && dirty && !settingsOpen) {
        e.preventDefault();
        void handleSaveSkill();
      }
    }
  }

  async function handlePickSkillsDir(autoSave = true) {
    try {
      const chosen = await ptsBridge.pickFolder(
        "选择 PTS 技能存放目录",
        settings.skills_dir || activeSkillsDir,
      );
      if (!chosen) return;
      if (autoSave) {
        const saved = await ptsBridge.setSkillsDir(chosen);
        settings = { ...settings, skills_dir: saved };
        activeSkillsDir = saved;
        await refreshSkills();
        showToast("ok", `已切换技能存放目录：${saved}`);
      } else {
        settings = { ...settings, skills_dir: chosen };
      }
    } catch (e) {
      showToast("err", `切换目录失败：${String(e)}`);
    }
  }

  async function handlePickAsrModelDir() {
    try {
      const chosen = await ptsBridge.pickFolder(
        "选择本地 SenseVoice-Small 模型目录",
        settings.asr_local_model_dir || asrStatus?.local_model_dir,
      );
      if (chosen) {
        settings = { ...settings, asr_local_model_dir: chosen };
      }
    } catch (e) {
      showToast("err", `选择模型目录失败：${String(e)}`);
    }
  }

  async function handleInstallSenseVoice() {
    if (installingAsr) return;
    installingAsr = true;
    asrInstallProgress = {
      stage: "checking",
      message: "正在初始化下载任务…",
      downloaded_bytes: 0,
      total_bytes: 0,
      percent: 0,
      overall_percent: 2,
      done: false,
    };
    try {
      const out = await ptsBridge.installSenseVoiceAsr(asrMirror);
      settings = await ptsBridge.loadLlmSettings();
      asrStatus = await ptsBridge.getAsrStatus();
      showToast(
        "ok",
        `SenseVoice 离线语音引擎安装完成（模型：${out.model_dir}），后续录制将自动 0-Token 批量转写`,
      );
    } catch (e) {
      const msg = String(e);
      if (msg.includes("已取消")) {
        showToast("info", "已取消 SenseVoice 离线语音下载");
      } else {
        showToast("err", `离线语音安装失败：${msg}`);
      }
    } finally {
      installingAsr = false;
    }
  }

  async function handleCancelSenseVoiceInstall() {
    try {
      await ptsBridge.cancelSenseVoiceInstall();
    } catch {
      // Ignore if already finished.
    }
  }

  async function handleRetranscribeAudio() {
    if (!selectedDir || retranscribing) return;
    retranscribing = true;
    showToast("info", "正在调用离线 SenseVoice 批量转写该技能的语音切片…");
    try {
      const rep = await ptsBridge.retranscribeSkillAudio(selectedDir);
      await selectSkill(selectedDir);
      showToast(
        "ok",
        `批量转写完成（${rep.backend}）：${rep.total_segments} 段音频识别出 ${rep.transcribed_count} 条讲解，已显示在步骤下方`,
      );
    } catch (e) {
      showToast("err", `批量转写失败：${String(e)}`);
    } finally {
      retranscribing = false;
    }
  }

  async function handleTestMicrophone() {
    if (testingMic || recording) return;
    testingMic = true;
    micTestResult = null;
    try {
      const idx = settings.mic_device_index ?? null;
      const res = await ptsBridge.testMicrophone(idx);
      micTestResult = res;
    } catch (e) {
      showToast("err", `麦克风测试失败：${String(e)}`);
    } finally {
      testingMic = false;
    }
  }

  function handleMicChange(rawVal: string) {
    settings = {
      ...settings,
      mic_device_index: rawVal === "" ? null : Number(rawVal),
    };
    micTestResult = null;
  }

  onMount(() => {
    const unTheme = mountThemeSync((pref) => {
      themePref = pref;
    });

    let unRec: (() => void) | null = null;
    let unRep: (() => void) | null = null;
    let unWf: (() => void) | null = null;
    let unGate: (() => void) | null = null;
    let unAsr: (() => void) | null = null;
    let unOpenSkill: (() => void) | null = null;
    let unHotkeys: (() => void) | null = null;

    void (async () => {
      settings = await ptsBridge.loadLlmSettings();
      activeSkillsDir = await ptsBridge.getSkillsDir();
      asrStatus = await ptsBridge.getAsrStatus();
      micDevices = await ptsBridge.listMicDevices();
      hotkeyStatuses = await ptsBridge.getHotkeyStatuses();
      mcpInfo = await ptsBridge.getMcpServerInfo();
      const rt = await ptsBridge.getRuntimeStatus();
      recording = rt.recording;
      replaying = rt.replaying;
      elevated = rt.elevated;
      homeWritable = rt.home_writable;
      await refreshSkills();

      unAsr = await ptsBridge.onAsrInstallEvent((evt) => {
        asrInstallProgress = evt;
        if (evt.done) {
          installingAsr = false;
        }
      });

      unOpenSkill = await ptsBridge.onOpenSkill((dir) => {
        settingsOpen = false;
        void refreshSkills(dir);
      });

      unHotkeys = await ptsBridge.onHotkeysUpdated((results) => {
        hotkeyStatuses = results;
      });

      unRec = await ptsBridge.onRecordEvent((evt) => {
        if (evt.phase === "stopped") {
          recording = false;
          if (evt.message) {
            showToast(evt.step_count > 0 ? "ok" : "err", evt.message);
          }
          if (evt.skill_dir) {
            void refreshSkills(evt.skill_dir);
          }
        } else if (evt.phase === "error") {
          recording = false;
          showToast("err", evt.message ?? "录制发生异常");
        }
      });

      unRep = await ptsBridge.onReplayEvent((evt) => {
        if (evt.step_index > 0) {
          activeReplayStepIndex = evt.step_index;
        }
        if (evt.phase === "confirm_required") {
          pendingConfirm = evt;
        } else if (evt.phase === "step_progress") {
          replayLogs = [...replayLogs, evt];
          if (evt.step_index < evt.total_steps) {
            activeReplayStepIndex = evt.step_index + 1;
          }
        } else if (evt.phase === "finished") {
          replaying = false;
          activeReplayStepIndex = null;
          pendingConfirm = null;
          pendingHumanGate = null;
          showToast("ok", evt.detail);
        } else if (evt.phase === "aborted") {
          replaying = false;
          activeReplayStepIndex = null;
          pendingConfirm = null;
          pendingHumanGate = null;
          showToast("info", `已中止：${evt.detail}`);
        } else if (evt.phase === "error") {
          replaying = false;
          activeReplayStepIndex = null;
          pendingConfirm = null;
          pendingHumanGate = null;
          showToast("err", evt.detail);
        }
      });

      unGate = await ptsBridge.onHumanGateRequired((payload) => {
        const initVals: Record<string, string> = {};
        for (const fld of payload.input_fields) {
          initVals[fld.key] = fld.default_value ?? fld.example ?? "";
        }
        humanGateValues = initVals;
        pendingHumanGate = payload;
      });

      unWf = await ptsBridge.onWorkflowEvent((evt) => {
        if (evt.phase === "started") {
          nodeRunStates = {};
          workflowOutputs = null;
        } else if (evt.phase === "node_start" && evt.node_id) {
          nodeRunStates = {
            ...nodeRunStates,
            [evt.node_id]: {
              status: "running",
              latency_ms: 0,
              tier: "",
              detail: evt.detail,
            },
          };
        } else if (evt.phase === "node_finish" && evt.node_id) {
          const st =
            evt.tier === "Skipped" || evt.tier === "SkipOnError"
              ? "skipped"
              : evt.tier === "Failed"
                ? "failed"
                : "success";
          nodeRunStates = {
            ...nodeRunStates,
            [evt.node_id]: {
              status: st,
              latency_ms: evt.latency_ms,
              tier: evt.tier,
              detail: evt.detail,
              inputs_snapshot: evt.inputs_snapshot,
              outputs_snapshot: evt.outputs_snapshot,
            },
          };
        } else if (evt.phase === "finished" || evt.phase === "error" || evt.phase === "aborted") {
          if (evt.phase === "finished") {
            if (
              evt.outputs_snapshot &&
              typeof evt.outputs_snapshot === "object" &&
              !Array.isArray(evt.outputs_snapshot)
            ) {
              workflowOutputs = evt.outputs_snapshot as Record<string, unknown>;
            }
          } else {
            // Ensure any node still marked running transitions to failed/aborted when run ends.
            const updated: Record<string, NodeRunState> = {};
            for (const [nid, st] of Object.entries(nodeRunStates)) {
              updated[nid] =
                st.status === "running"
                  ? {
                      ...st,
                      status: "failed",
                      tier: evt.phase === "aborted" ? "Aborted" : "Failed",
                      detail: evt.detail,
                    }
                  : st;
            }
            nodeRunStates = updated;
          }
          if (selectedDir) {
            const dir = selectedDir;
            void ptsBridge.getSkillPatches(dir).then((patches) => {
              if (selectedDir === dir) skillPatches = patches;
            });
          }
        }
      });
    })();

    return () => {
      if (toastTimer) clearTimeout(toastTimer);
      unTheme();
      unRec?.();
      unRep?.();
      unWf?.();
      unGate?.();
      unAsr?.();
      unOpenSkill?.();
      unHotkeys?.();
    };
  });
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div class="workbench" class:with-inspector={showRightInspector}>
  <Sidebar
    {skills}
    {selectedDir}
    {settingsOpen}
    {elevated}
    {recording}
    {replaying}
    {importing}
    voiceEnabled={settings.voice_enabled}
    {activeSkillsDir}
    launcherHotkey={settings.launcher_hotkey}
    {themePref}
    onCycleTheme={handleCycleTheme}
    onStartRecord={handleStartRecord}
    onToggleVoice={toggleVoiceSetting}
    onSelectSkill={selectSkill}
    onCreateBlankWorkflow={handleCreateBlankWorkflow}
    onImportSkill={handleImportSkill}
    onRefreshSkills={() => refreshSkills()}
    onArchiveSkill={handleArchiveSkill}
    onDeleteSkill={(dir) => handleDeleteSkill(dir)}
    onOpenLauncher={handleOpenLauncher}
    onPickSkillsDir={() => handlePickSkillsDir(true)}
    onToggleSettings={toggleSettingsPanel}
  />

  <main
    class="stage"
    class:canvas-stage={Boolean(skill) && !settingsOpen && !loadingSkill && viewMode === "canvas"}
    aria-label="主工作区"
  >
    {#if !elevated || !homeWritable}
      <div class="sys-banner warn" role="status">
        <div class="sys-banner-copy">
          <Icons name="alert" size={15} />
          <span>
            {#if !homeWritable}
              检测到当前处于受限/沙箱目录环境（无法直写用户目录且跨窗口录制易被拦截），建议立即提权重启。
            {:else}
              当前以普通权限运行，操作管理员窗口或系统级工具时输入可能被 Windows UIPI 拦截。
            {/if}
          </span>
        </div>
        <button type="button" class="elev-cta" onclick={handleRestartAsAdmin}>
          以管理员身份重启
        </button>
      </div>
    {/if}

    {#if pendingConfirm}
      <div class="sys-banner danger" role="alert">
        <div class="confirm-copy">
          <span class="confirm-icon">
            <Icons name="shield" size={16} />
          </span>
          <div>
            <strong>红灯安全确认 · 第 {pendingConfirm.step_index} 步：{pendingConfirm.intent}</strong>
            <p>{pendingConfirm.confirm_reason}</p>
          </div>
        </div>
        <div class="confirm-btns">
          <button type="button" class="btn-danger" onclick={() => handleConfirm(false)}>
            中止运行
          </button>
          <button type="button" class="btn-primary" onclick={() => handleConfirm(true)}>
            <Icons name="check" size={13} />
            <span>批准并继续</span>
          </button>
        </div>
      </div>
    {/if}

    {#if pendingHumanGate}
      <div class="sys-banner gate" role="dialog" aria-label="人工介入节点">
        <div class="gate-head">
          <div class="confirm-copy">
            <span class="confirm-icon">
              <Icons name="user-check" size={16} />
            </span>
            <div>
              <strong>
                人工介入卡点 · {pendingHumanGate.node_label}（第 {pendingHumanGate.step_index}/{pendingHumanGate.total_steps} 步）
              </strong>
              <p>{pendingHumanGate.prompt || "请核对或补充下方变量后点击继续执行。"}</p>
            </div>
          </div>
          <div class="confirm-btns">
            <button
              type="button"
              class="btn-danger"
              onclick={() => handleHumanGateRespond(false)}
            >
              中止运行
            </button>
            <button
              type="button"
              class="btn-primary"
              onclick={() => handleHumanGateRespond(true)}
            >
              <Icons name="check" size={13} />
              <span>{pendingHumanGate.mode === "input_vars" ? "提交变量并继续" : "批准并继续"}</span>
            </button>
          </div>
        </div>
        {#if pendingHumanGate.mode === "input_vars" && pendingHumanGate.input_fields.length > 0}
          <div class="gate-fields">
            {#each pendingHumanGate.input_fields as fld (fld.key)}
              <label class="gate-field">
                <span>
                  {fld.label || fld.key}
                  <code class="mono">{fld.key}</code>
                </span>
                {#if fld.var_type === "boolean"}
                  <select bind:value={humanGateValues[fld.key]}>
                    <option value="true">true（是）</option>
                    <option value="false">false（否）</option>
                  </select>
                {:else}
                  <input
                    type={fld.var_type === "number" ? "number" : "text"}
                    bind:value={humanGateValues[fld.key]}
                    placeholder={fld.example ?? fld.default_value ?? `请输入 ${fld.label || fld.key}`}
                  />
                {/if}
              </label>
            {/each}
          </div>
        {/if}
      </div>
    {/if}

    {#if settingsOpen}
      <SettingsPanel
        bind:settings
        {themePref}
        onSetTheme={handleSetTheme}
        {activeSkillsDir}
        {asrStatus}
        bind:asrMirror
        {installingAsr}
        {asrInstallProgress}
        {micDevices}
        {testingMic}
        {micTestResult}
        {recording}
        {hotkeyStatuses}
        {mcpInfo}
        {testingMcp}
        {mcpProbe}
        {copiedMcpConfig}
        onPickSkillsDir={() => handlePickSkillsDir(false)}
        onPickAsrModelDir={handlePickAsrModelDir}
        onInstallSenseVoice={handleInstallSenseVoice}
        onCancelSenseVoiceInstall={handleCancelSenseVoiceInstall}
        onMicChange={handleMicChange}
        onTestMicrophone={handleTestMicrophone}
        onOpenLauncher={handleOpenLauncher}
        onTestMcp={handleTestMcp}
        onCopyMcpConfig={handleCopyMcpConfig}
        onSave={handleSaveSettings}
        onClose={() => (settingsOpen = false)}
      />
    {:else if loadingSkill}
      <div class="skeleton-wrap" aria-busy="true" aria-label="正在加载技能">
        <div class="skel-line w-35"></div>
        <div class="skel-line w-55"></div>
        <div class="skel-card"></div>
        <div class="skel-card"></div>
        <div class="skel-card"></div>
      </div>
    {:else if !skill}
      <EmptyHero
        {recording}
        {importing}
        launcherHotkey={settings.launcher_hotkey}
        recordHotkey={settings.record_hotkey}
        onStartRecord={handleStartRecord}
        onImportSkill={handleImportSkill}
        onOpenSettings={toggleSettingsPanel}
      />
    {:else}
      <SkillInspector
        bind:skill
        bind:viewMode
        bind:selectedNodeId={
          () => selectedNodeId,
          (id) => {
            selectedNodeId = id;
            if (id) inspectorOpen = true;
          }
        }
        {varValues}
        bind:exportBarOpen
        bind:exportRedactText
        bind:exportBlurScreenshots
        {inspectorOpen}
        {dirty}
        {compiling}
        {replaying}
        {activeReplayStepIndex}
        {retranscribing}
        {exporting}
        audioSegmentCount={selectedSummary?.audio_segment_count ?? 0}
        {thumbnails}
        {replayLogs}
        {nodeRunStates}
        {skillPatches}
        onMarkDirty={() => (dirty = true)}
        onRun={handleRun}
        onAbort={handleAbortReplay}
        onCompile={handleCompile}
        onRetranscribe={handleRetranscribeAudio}
        onSave={handleSaveSkill}
        onOpenDir={() => selectedDir && ptsBridge.openSkillDir(selectedDir)}
        onDelete={handleDeleteSkill}
        onExportSkill={handleExportSkill}
        onToggleSafety={toggleStepSafety}
        onRemoveStep={removeStep}
        onUpdateTypeText={updateTypeText}
        onPromoteVar={promoteTextToVariable}
        onToggleInspector={() => (inspectorOpen = !inspectorOpen)}
        onPreviewImage={(payload) => (lightbox = payload)}
        onToast={showToast}
        onExtractSubskill={handleOpenExtractSubskill}
        onRecordBranch={handleRecordBranch}
      />
    {/if}
  </main>

  {#if showRightInspector && skill}
    {@const activeSkill = skill}
    {#if selectedNodeId && viewMode === "canvas"}
      <NodeInspector
        bind:skill={
          () => activeSkill,
          (next) => (skill = next)
        }
        bind:graph={
          () => activeSkill.workflow ?? ensureSkillWorkflow(activeSkill),
          (next: WorkflowGraph) => {
            skill = syncPackageFromWorkflow({ ...activeSkill, workflow: next });
          }
        }
        nodeId={selectedNodeId}
        {skills}
        {replaying}
        {thumbnails}
        {skillPatches}
        runState={nodeRunStates[selectedNodeId]}
        onMarkDirty={() => (dirty = true)}
        onBackToRun={() => (selectedNodeId = null)}
        onRunFromNode={(nid) => handleRun(false, { startNodeId: nid })}
        onRunSingleNode={(nid) =>
          handleRun(false, { startNodeId: nid, singleNodeOnly: true })}
        onPromoteNodeVar={promoteNodeToVariable}
        onClearPatch={handleClearPatch}
        onPreviewImage={(payload) => (lightbox = payload)}
        onRecordFromPort={(sourceNodeId, sourceHandle, parentLoopId) =>
          handleRecordBranch({ sourceNodeId, sourceHandle, parentLoopId })}
      />
    {:else}
      <RunInspector
        {skill}
        bind:varValues
        bind:enableHeal
        {replaying}
        {compiling}
        {replayLogs}
        {workflowOutputs}
        {copiedLogs}
        onRun={(dry) => handleRun(dry)}
        onAbort={handleAbortReplay}
        onCopyLogs={handleCopyLogs}
        onClearLogs={() => {
          replayLogs = [];
          nodeRunStates = {};
          workflowOutputs = null;
        }}
        onSelectNode={(nid) => {
          viewMode = "canvas";
          selectedNodeId = nid;
        }}
        onCollapse={() => (inspectorOpen = false)}
      />
    {/if}
  {/if}
</div>

{#if toast}
  <div
    class="toast-card"
    class:ok={toast.tone === "ok"}
    class:err={toast.tone === "err"}
    role={toast.tone === "err" ? "alert" : "status"}
    aria-live="polite"
  >
    <span class="toast-dot" aria-hidden="true"></span>
    <span class="toast-msg">{toast.text}</span>
    <button class="toast-close" type="button" onclick={dismissToast} aria-label="关闭通知">
      <Icons name="x" size={14} />
    </button>
  </div>
{/if}

{#if lightbox}
  <Lightbox
    src={lightbox.src}
    stepNumber={lightbox.stepNumber}
    caption={lightbox.caption}
    onClose={() => (lightbox = null)}
  />
{/if}

{#if extractModal}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={() => {
      if (!extractModal?.busy) extractModal = null;
    }}
  >
    <div
      class="modal-card"
      role="dialog"
      aria-modal="true"
      aria-label="抽离为可复用子技能"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
      onkeydown={(e) => {
        if (e.key === "Escape" && !extractModal?.busy) extractModal = null;
      }}
    >
      <h3>抽离为独立子技能 (SubSkill)</h3>
      <p class="modal-desc">
        将所选 {extractModal.nodeIds.length} 个节点（及内部截图资产、上下游变量接口）保存为一个新技能，并在当前画布中自动替换为单个 SubSkill 调用节点。
      </p>
      <label class="modal-label">
        <span>子技能名称</span>
        <input
          type="text"
          bind:value={extractModal.name}
          placeholder="例如：登录后台 / 搜索并提取结果"
          disabled={extractModal.busy}
        />
      </label>
      <div class="modal-actions">
        <button
          type="button"
          class="btn-secondary"
          disabled={extractModal.busy}
          onclick={() => (extractModal = null)}
        >
          取消
        </button>
        <button
          type="button"
          class="btn-primary"
          disabled={extractModal.busy}
          onclick={handleSubmitExtractSubskill}
        >
          {extractModal.busy ? "正在抽离保存…" : "确认抽离并替换"}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .workbench {
    display: grid;
    grid-template-columns: 244px minmax(0, 1fr);
    height: 100vh;
    overflow: hidden;
    background: var(--bg-canvas);
  }

  .workbench.with-inspector {
    grid-template-columns: 244px minmax(0, 1fr) 316px;
  }

  .stage {
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
  }

  .stage.canvas-stage {
    overflow: hidden;
  }

  .stage > :global(*) {
    flex-shrink: 0;
  }

  .sys-banner {
    margin: 10px 24px 0;
    padding: 9px 14px;
    border-radius: var(--radius-sm);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    font-size: 12px;
  }

  .sys-banner.warn {
    background: var(--warn-soft);
    border: 1px solid var(--warn-border);
    color: var(--warn-ink);
  }

  .sys-banner-copy {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .elev-cta {
    height: 27px;
    padding: 0 11px;
    border-radius: var(--radius-xs);
    background: var(--warn);
    color: #ffffff;
    font-size: 11.5px;
    font-weight: 600;
    flex-shrink: 0;
    transition: background 130ms var(--ease-snappy);
  }

  .elev-cta:hover {
    background: var(--warn-hover);
  }

  .sys-banner.danger {
    padding: 12px 15px;
    background: var(--danger-soft);
    border: 1px solid var(--danger-border);
    color: var(--danger);
  }

  .confirm-copy {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    min-width: 0;
  }

  .confirm-icon {
    margin-top: 1px;
    flex-shrink: 0;
  }

  .confirm-copy strong {
    display: block;
    font-size: 13px;
  }

  .confirm-copy p {
    margin: 2px 0 0;
    font-size: 12px;
    color: var(--danger-ink);
  }

  .confirm-btns {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .skeleton-wrap {
    max-width: 900px;
    width: 100%;
    margin: 24px auto;
    padding: 0 24px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .skel-line,
  .skel-card {
    background: var(--bg-subtle);
    border-radius: var(--radius-sm);
    animation: skelPulse 1.3s ease-in-out infinite;
  }

  .skel-line {
    height: 20px;
  }

  .skel-line.w-35 {
    width: 35%;
  }

  .skel-line.w-55 {
    width: 55%;
  }

  .skel-card {
    height: 82px;
    border-radius: var(--radius);
  }

  @keyframes skelPulse {
    0%,
    100% {
      opacity: 0.9;
    }
    50% {
      opacity: 0.45;
    }
  }

  .toast-card {
    position: fixed;
    right: 18px;
    bottom: 18px;
    z-index: 100;
    max-width: min(460px, calc(100vw - 36px));
    padding: 10px 12px 10px 14px;
    border-radius: var(--radius);
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-float);
    color: var(--ink);
    display: flex;
    align-items: flex-start;
    gap: 10px;
    font-size: 12.5px;
    line-height: 1.5;
    animation: toastSlide 160ms var(--ease-out);
  }

  .toast-dot {
    width: 8px;
    height: 8px;
    margin-top: 5px;
    border-radius: 50%;
    background: var(--accent);
    flex-shrink: 0;
  }

  .toast-card.ok .toast-dot {
    background: var(--safe);
  }

  .toast-card.err {
    border-color: var(--danger-border);
  }

  .toast-card.err .toast-dot {
    background: var(--danger);
  }

  .toast-msg {
    flex: 1;
    min-width: 0;
    word-break: break-word;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .toast-close {
    width: 22px;
    height: 22px;
    border-radius: 5px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .toast-close:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  @keyframes toastSlide {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }

  @media (max-width: 1020px) {
    .workbench.with-inspector {
      grid-template-columns: 224px minmax(0, 1fr) 280px;
    }
  }

  .sys-banner.gate {
    flex-direction: column;
    align-items: stretch;
    padding: 13px 16px;
    background: var(--warn-soft);
    border: 1px solid var(--warn-border);
    color: var(--warn-ink);
  }

  .gate-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
  }

  .gate-fields {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(190px, 1fr));
    gap: 10px;
    padding-top: 8px;
    border-top: 1px dashed var(--warn-border);
  }

  .gate-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 11.5px;
    color: var(--ink);
  }

  .gate-field span {
    display: flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
  }

  .gate-field code {
    font-size: 10px;
    opacity: 0.78;
  }

  .gate-field input,
  .gate-field select {
    height: 30px;
    padding: 0 9px;
    border-radius: var(--radius-xs);
    border: 1px solid var(--border-strong);
    background: var(--bg-surface);
    color: var(--ink);
    font-size: 12px;
  }

  .modal-backdrop {
    position: fixed;
    inset: 0;
    z-index: 60;
    background: rgba(10, 12, 18, 0.5);
    backdrop-filter: blur(4px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 20px;
  }

  .modal-card {
    width: min(440px, 100%);
    padding: 20px;
    border-radius: var(--radius-lg);
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-lg);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .modal-card h3 {
    margin: 0;
    font-size: 15px;
    color: var(--ink);
  }

  .modal-desc {
    margin: 0;
    font-size: 12px;
    line-height: 1.55;
    color: var(--ink-secondary);
  }

  .modal-label {
    display: flex;
    flex-direction: column;
    gap: 5px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink);
  }

  .modal-label input {
    height: 34px;
    padding: 0 10px;
    border-radius: var(--radius-xs);
    border: 1px solid var(--border-strong);
    background: var(--bg-surface);
    color: var(--ink);
    font-size: 13px;
  }

  .modal-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 4px;
  }
</style>
