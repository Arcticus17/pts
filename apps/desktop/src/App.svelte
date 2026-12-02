<script lang="ts">
  import { onMount } from "svelte";
  import { ptsBridge } from "./bridge";
  import EmptyHero from "./components/EmptyHero.svelte";
  import Icons from "./components/Icons.svelte";
  import Lightbox from "./components/Lightbox.svelte";
  import SettingsPanel from "./components/SettingsPanel.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import SkillInspector from "./components/SkillInspector.svelte";
  import type {
    AsrEngineStatus,
    AsrInstallProgress,
    HotkeyBindResult,
    LlmSettings,
    McpProbeReport,
    McpServerInfo,
    MicDeviceInfo,
    MicTestResult,
    ReplayEventPayload,
    SkillPackage,
    SkillStep,
    SkillSummary,
  } from "./types";

  let skills = $state<SkillSummary[]>([]);
  let selectedDir = $state<string | null>(null);
  let skill = $state<SkillPackage | null>(null);
  let dirty = $state(false);
  let loadingSkill = $state(false);
  let recording = $state(false);
  let compiling = $state(false);
  let replaying = $state(false);
  let enableHeal = $state(false);
  let settingsOpen = $state(false);
  let toast = $state<{ tone: "info" | "ok" | "err"; text: string } | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  let varValues = $state<Record<string, string>>({});
  let thumbnails = $state<Record<string, string>>({});
  let replayLogs = $state<ReplayEventPayload[]>([]);
  let copiedLogs = $state(false);
  let pendingConfirm = $state<ReplayEventPayload | null>(null);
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

  function showToast(tone: "info" | "ok" | "err", text: string) {
    if (toastTimer) {
      clearTimeout(toastTimer);
      toastTimer = null;
    }
    toast = { tone, text };
    // Keep error toasts visible until dismissed so users can always read & copy full diagnostics.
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

  async function refreshSkills(autoSelectDir?: string | null) {
    try {
      skills = await ptsBridge.listSkills();
      const target = autoSelectDir ?? selectedDir ?? skills[0]?.dir_path ?? null;
      if (target && skills.some((s) => s.dir_path === target)) {
        await selectSkill(target);
      } else if (skills.length === 0) {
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
    thumbnails = {};
    replayLogs = [];
    pendingConfirm = null;
    try {
      const loaded = await ptsBridge.loadSkill(dir);
      skill = loaded;
      const nextVars: Record<string, string> = {};
      for (const inp of loaded.inputs) {
        nextVars[inp.key] = inp.default_value ?? inp.example ?? "";
      }
      varValues = nextVars;
      void loadThumbnails(dir, loaded.steps);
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
      await ptsBridge.saveSkill(selectedDir, skill);
      dirty = false;
      await refreshSkills(selectedDir);
      showToast("ok", "已保存 skill.json 并重新渲染 SKILL.md");
    } catch (e) {
      showToast("err", `保存失败：${String(e)}`);
    }
  }

  async function handleDeleteSkill() {
    if (!selectedDir || !skill) return;
    try {
      const msg = await ptsBridge.deleteSkill(selectedDir);
      selectedDir = null;
      skill = null;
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
      showToast(
        "ok",
        `已导入技能「${report.skill_name}」（${report.step_count} 步），可直接运行或编辑`,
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
      showToast(
        "ok",
        `已导出 .skill（${kb} KB，脱敏 ${report.redacted_fields} 处文本、模糊 ${report.blurred_images} 张背景截图）：${report.output_path}`,
      );
    } catch (e) {
      showToast("err", `导出 .skill 失败：${String(e)}`);
    } finally {
      exporting = false;
    }
  }

  async function handleRun(dryRun: boolean) {
    if (!selectedDir || !skill || replaying) return;
    if (dirty) {
      await handleSaveSkill();
    }
    replaying = true;
    replayLogs = [];
    pendingConfirm = null;
    try {
      await ptsBridge.startReplay({
        skillDir: selectedDir,
        dryRun,
        heal: enableHeal,
        vars: { ...varValues },
      });
    } catch (e) {
      replaying = false;
      showToast("err", `启动执行失败：${String(e)}`);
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

  function toggleStepSafety(idx: number) {
    if (!skill) return;
    const step = skill.steps[idx];
    step.safety =
      step.safety.level === "safe"
        ? { level: "confirm_before", reason: "已手动设为红灯确认点，执行前暂停确认" }
        : { level: "safe" };
    dirty = true;
  }

  function removeStep(idx: number) {
    if (!skill) return;
    skill.steps = skill.steps.filter((_, i) => i !== idx);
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
    dirty = true;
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
    varValues = { ...varValues, [key]: initialVal };
    updateTypeText(idx, `{{${key}}}`);
    showToast("ok", `已设为运行变量 {{${key}}}，以后每次运行可在上方直接填写新内容`);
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
    let unRec: (() => void) | null = null;
    let unRep: (() => void) | null = null;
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
        if (evt.phase === "confirm_required") {
          pendingConfirm = evt;
        } else if (evt.phase === "step_progress") {
          replayLogs = [...replayLogs, evt];
        } else if (evt.phase === "finished") {
          replaying = false;
          pendingConfirm = null;
          showToast("ok", evt.detail);
        } else if (evt.phase === "aborted") {
          replaying = false;
          pendingConfirm = null;
          showToast("info", `已中止：${evt.detail}`);
        } else if (evt.phase === "error") {
          replaying = false;
          pendingConfirm = null;
          showToast("err", evt.detail);
        }
      });
    })();

    return () => {
      if (toastTimer) clearTimeout(toastTimer);
      unRec?.();
      unRep?.();
      unAsr?.();
      unOpenSkill?.();
      unHotkeys?.();
    };
  });
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div class="studio">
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
    onStartRecord={handleStartRecord}
    onToggleVoice={toggleVoiceSetting}
    onSelectSkill={selectSkill}
    onImportSkill={handleImportSkill}
    onRefreshSkills={() => refreshSkills()}
    onOpenLauncher={handleOpenLauncher}
    onPickSkillsDir={() => handlePickSkillsDir(true)}
    onToggleSettings={toggleSettingsPanel}
  />

  <main class="canvas">
    {#if !elevated || !homeWritable}
      <div class="elev-banner" role="status">
        <div class="elev-copy">
          <Icons name="shield" size={15} />
          <span>
            {#if !homeWritable}
              检测到当前处于受限/沙箱终端（无法写用户目录且全局录制易被拦截），请点击右侧以管理员身份重启。
            {:else}
              当前为普通权限运行，录制管理员软件或跨窗口键盘输入可能被 Windows 拦截。
            {/if}
          </span>
        </div>
        <button class="elev-btn" onclick={handleRestartAsAdmin}>以管理员身份重启</button>
      </div>
    {/if}

    {#if pendingConfirm}
      <div class="confirm-banner" role="alert">
        <div class="confirm-left">
          <Icons name="shield" size={18} />
          <div>
            <strong>红灯确认 · 第 {pendingConfirm.step_index} 步：{pendingConfirm.intent}</strong>
            <p>{pendingConfirm.confirm_reason}</p>
          </div>
        </div>
        <div class="confirm-actions">
          <button class="btn-danger" onclick={() => handleConfirm(false)}>中止运行</button>
          <button class="btn-primary" onclick={() => handleConfirm(true)}>
            <Icons name="check" size={14} />
            <span>批准继续</span>
          </button>
        </div>
      </div>
    {/if}

    {#if settingsOpen}
      <SettingsPanel
        bind:settings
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
      <div class="loading-state">
        <div class="skel-bar w-40"></div>
        <div class="skel-bar w-65"></div>
        <div class="skel-card"></div>
        <div class="skel-card"></div>
      </div>
    {:else if !skill}
      <EmptyHero
        {recording}
        {importing}
        onStartRecord={handleStartRecord}
        onImportSkill={handleImportSkill}
      />
    {:else}
      <SkillInspector
        bind:skill
        bind:varValues
        bind:enableHeal
        bind:exportBarOpen
        bind:exportRedactText
        bind:exportBlurScreenshots
        {dirty}
        {compiling}
        {replaying}
        {retranscribing}
        {exporting}
        audioSegmentCount={selectedSummary?.audio_segment_count ?? 0}
        {thumbnails}
        {replayLogs}
        {copiedLogs}
        onMarkDirty={() => (dirty = true)}
        onRun={handleRun}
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
        onCopyLogs={handleCopyLogs}
        onPreviewImage={(payload) => (lightbox = payload)}
      />
    {/if}
  </main>
</div>

{#if toast}
  <div
    class="toast-float"
    class:ok={toast.tone === "ok"}
    class:err={toast.tone === "err"}
    role="status"
    aria-live="polite"
  >
    <span class="toast-text">{toast.text}</span>
    <button class="toast-close" onclick={dismissToast} aria-label="关闭提示">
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

<style>
  .studio {
    display: grid;
    grid-template-columns: 264px 1fr;
    height: 100vh;
    overflow: hidden;
  }

  .canvas {
    overflow-y: auto;
    padding: 26px 32px 64px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    min-width: 0;
    min-height: 0;
  }

  .canvas > :global(*) {
    flex-shrink: 0;
  }

  .elev-banner {
    max-width: 980px;
    width: 100%;
    margin: 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 14px;
    border-radius: var(--radius);
    border: 1px solid var(--warn-border);
    background: var(--warn-soft);
    color: var(--warn-ink);
    font-size: 12.5px;
  }

  .elev-copy {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .elev-btn {
    padding: 6px 12px;
    border-radius: var(--radius-xs);
    background: var(--warn);
    color: #ffffff;
    font-size: 12px;
    font-weight: 600;
    flex-shrink: 0;
    transition: background 140ms var(--ease-out);
  }

  .elev-btn:hover {
    background: var(--warn-ink);
  }

  .confirm-banner {
    max-width: 980px;
    width: 100%;
    margin: 0 auto;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 14px 16px;
    border-radius: var(--radius);
    background: var(--danger-soft);
    border: 1px solid var(--danger-border);
    color: var(--danger);
  }

  .confirm-left {
    display: flex;
    align-items: flex-start;
    gap: 10px;
  }

  .confirm-left p {
    margin: 2px 0 0;
    font-size: 12.5px;
    color: var(--danger-ink);
  }

  .confirm-actions {
    display: flex;
    gap: 8px;
    flex-shrink: 0;
  }

  .loading-state {
    max-width: 980px;
    width: 100%;
    margin: 8px auto 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .skel-bar {
    height: 16px;
    border-radius: 6px;
    background: var(--bg-hover);
  }

  .skel-bar.w-40 {
    width: 34%;
    height: 24px;
  }

  .skel-bar.w-65 {
    width: 58%;
  }

  .skel-card {
    height: 82px;
    border-radius: var(--radius);
    background: var(--bg-surface);
    border: 1px solid var(--border);
  }

  /* Elevated floating toast — never causes layout shift on the main canvas */
  .toast-float {
    position: fixed;
    right: 24px;
    bottom: 22px;
    z-index: 60;
    max-width: min(460px, calc(100vw - 48px));
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 11px 14px;
    border-radius: 11px;
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    box-shadow: var(--shadow-float);
    font-size: 13px;
    line-height: 1.5;
    color: var(--ink);
    animation: toastIn 200ms var(--ease-out);
  }

  .toast-float.ok {
    background: var(--safe-soft);
    border-color: var(--safe-border);
    color: var(--safe-ink);
  }

  .toast-float.err {
    background: var(--danger-soft);
    border-color: var(--danger-border);
    color: var(--danger-ink);
  }

  .toast-text {
    word-break: break-word;
    user-select: text;
    -webkit-user-select: text;
  }

  .toast-close {
    opacity: 0.72;
    padding: 2px;
    flex-shrink: 0;
    border-radius: 5px;
    display: inline-flex;
  }

  .toast-close:hover {
    opacity: 1;
    background: rgba(25, 24, 21, 0.08);
  }

  @keyframes toastIn {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }
</style>
