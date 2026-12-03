<script lang="ts">
  import Icons from "./Icons.svelte";
  import type { ThemePreference } from "../theme";
  import type {
    AsrEngineStatus,
    AsrInstallProgress,
    HotkeyBindResult,
    LlmSettings,
    McpProbeReport,
    McpServerInfo,
    MicDeviceInfo,
    MicTestResult,
  } from "../types";

  const LAUNCHER_HOTKEY_OPTIONS = [
    { value: "Ctrl+Alt+Space", label: "Ctrl+Alt+Space（默认推荐）" },
    { value: "Alt+Space", label: "Alt+Space" },
    { value: "Alt+Shift+P", label: "Alt+Shift+P" },
    { value: "Ctrl+Shift+K", label: "Ctrl+Shift+K" },
    { value: "", label: "禁用" },
  ];
  const RECORD_HOTKEY_OPTIONS = [
    { value: "Ctrl+Alt+R", label: "Ctrl+Alt+R（默认推荐）" },
    { value: "Alt+Shift+R", label: "Alt+Shift+R" },
    { value: "Ctrl+Shift+R", label: "Ctrl+Shift+R" },
    { value: "Ctrl+Alt+S", label: "Ctrl+Alt+S" },
    { value: "", label: "禁用" },
  ];

  const PROVIDER_PRESETS: Record<string, { label: string; base_url: string; model: string }> = {
    deepseek: { label: "DeepSeek", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
    dashscope: {
      label: "通义千问 (DashScope)",
      base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
      model: "qwen-plus",
    },
    openai: { label: "OpenAI", base_url: "https://api.openai.com/v1", model: "gpt-4o-mini" },
    ollama: { label: "本地 Ollama", base_url: "http://127.0.0.1:11434/v1", model: "qwen2.5:7b" },
  };

  let {
    settings = $bindable(),
    themePref,
    onSetTheme,
    activeSkillsDir,
    asrStatus,
    asrMirror = $bindable(),
    installingAsr,
    asrInstallProgress,
    micDevices,
    testingMic,
    micTestResult,
    recording,
    hotkeyStatuses,
    mcpInfo,
    testingMcp,
    mcpProbe,
    copiedMcpConfig,
    onPickSkillsDir,
    onPickAsrModelDir,
    onInstallSenseVoice,
    onCancelSenseVoiceInstall,
    onMicChange,
    onTestMicrophone,
    onOpenLauncher,
    onTestMcp,
    onCopyMcpConfig,
    onSave,
    onClose,
  }: {
    settings: LlmSettings;
    themePref: ThemePreference;
    onSetTheme: (pref: ThemePreference) => void;
    activeSkillsDir: string;
    asrStatus: AsrEngineStatus | null;
    asrMirror: "cn_mirror" | "official";
    installingAsr: boolean;
    asrInstallProgress: AsrInstallProgress | null;
    micDevices: MicDeviceInfo[];
    testingMic: boolean;
    micTestResult: MicTestResult | null;
    recording: boolean;
    hotkeyStatuses: HotkeyBindResult[];
    mcpInfo: McpServerInfo | null;
    testingMcp: boolean;
    mcpProbe: McpProbeReport | null;
    copiedMcpConfig: boolean;
    onPickSkillsDir: () => void;
    onPickAsrModelDir: () => void;
    onInstallSenseVoice: () => void;
    onCancelSenseVoiceInstall: () => void;
    onMicChange: (rawVal: string) => void;
    onTestMicrophone: () => void;
    onOpenLauncher: () => void;
    onTestMcp: () => void;
    onCopyMcpConfig: () => void;
    onSave: () => void;
    onClose: () => void;
  } = $props();

  let activeTab = $state<"model" | "voice" | "storage" | "automation">("model");
  let launcherCustomMode = $state(false);
  let recordCustomMode = $state(false);

  const launcherHkStatus = $derived(hotkeyStatuses.find((h) => h.id === 1) ?? null);
  const recordHkStatus = $derived(hotkeyStatuses.find((h) => h.id === 2) ?? null);

  function matchHotkeyOption(raw: string, opts: { value: string; label: string }[]): string | null {
    const norm = raw.trim().toLowerCase();
    const hit = opts.find((o) => o.value.toLowerCase() === norm);
    return hit ? hit.value : null;
  }

  const launcherSelectVal = $derived(
    launcherCustomMode
      ? "__custom__"
      : (matchHotkeyOption(settings.launcher_hotkey, LAUNCHER_HOTKEY_OPTIONS) ?? "__custom__"),
  );
  const recordSelectVal = $derived(
    recordCustomMode
      ? "__custom__"
      : (matchHotkeyOption(settings.record_hotkey, RECORD_HOTKEY_OPTIONS) ?? "__custom__"),
  );

  function handleLauncherSelect(val: string) {
    if (val === "__custom__") {
      launcherCustomMode = true;
    } else {
      launcherCustomMode = false;
      settings = { ...settings, launcher_hotkey: val };
    }
  }

  function handleRecordSelect(val: string) {
    if (val === "__custom__") {
      recordCustomMode = true;
    } else {
      recordCustomMode = false;
      settings = { ...settings, record_hotkey: val };
    }
  }

  function applyPreset(key: string) {
    const p = PROVIDER_PRESETS[key];
    if (!p) return;
    settings = {
      ...settings,
      provider: key,
      base_url: p.base_url,
      model: p.model,
    };
  }
</script>

<div class="settings-page">
  <header class="settings-topbar">
    <div class="topbar-inner">
      <div class="title-col">
        <h1>设置与服务集成</h1>
        <p>日常技能回放全程本地 0 Token；仅在「1 次 LLM 编译」或开启 Tier 3 视觉自愈时按需请求模型。</p>
      </div>

      <div class="topbar-right">
        <div class="theme-seg" role="radiogroup" aria-label="界面外观主题">
          <button
            type="button"
            role="radio"
            aria-checked={themePref === "light"}
            class="seg-btn"
            class:active={themePref === "light"}
            onclick={() => onSetTheme("light")}
          >
            <Icons name="sun" size={13} />
            <span>浅色</span>
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={themePref === "dark"}
            class="seg-btn"
            class:active={themePref === "dark"}
            onclick={() => onSetTheme("dark")}
          >
            <Icons name="moon" size={13} />
            <span>深色</span>
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={themePref === "system"}
            class="seg-btn"
            class:active={themePref === "system"}
            onclick={() => onSetTheme("system")}
          >
            <Icons name="monitor" size={13} />
            <span>系统</span>
          </button>
        </div>

        <button class="icon-btn" type="button" onclick={onClose} aria-label="关闭设置面板">
          <Icons name="x" size={16} />
        </button>
      </div>
    </div>

    <div class="tab-strip" role="tablist" aria-label="配置分区">
      <button
        type="button"
        role="tab"
        class="tab-pill"
        class:active={activeTab === "model"}
        aria-selected={activeTab === "model"}
        onclick={() => (activeTab = "model")}
      >
        <Icons name="cpu" size={14} />
        <span>AI 模型</span>
      </button>
      <button
        type="button"
        role="tab"
        class="tab-pill"
        class:active={activeTab === "voice"}
        aria-selected={activeTab === "voice"}
        onclick={() => (activeTab = "voice")}
      >
        <Icons name="mic" size={14} />
        <span>离线语音与麦克风</span>
        {#if asrStatus}
          <span class="status-dot" class:ready={asrStatus.ready}></span>
        {/if}
      </button>
      <button
        type="button"
        role="tab"
        class="tab-pill"
        class:active={activeTab === "storage"}
        aria-selected={activeTab === "storage"}
        onclick={() => (activeTab = "storage")}
      >
        <Icons name="folder" size={14} />
        <span>技能存放目录</span>
      </button>
      <button
        type="button"
        role="tab"
        class="tab-pill"
        class:active={activeTab === "automation"}
        aria-selected={activeTab === "automation"}
        onclick={() => (activeTab = "automation")}
      >
        <Icons name="plug" size={14} />
        <span>快捷与 MCP</span>
        {#if mcpInfo}
          <span class="status-dot" class:ready={mcpInfo.binary_exists}></span>
        {/if}
      </button>
    </div>
  </header>

  <div class="settings-content">
    {#if activeTab === "model"}
      <section class="card">
        <div class="card-head">
          <div>
            <h2>服务商快捷预设</h2>
            <p>支持任意兼容 OpenAI Chat Completions 协议的云端或本地推理端点。</p>
          </div>
        </div>

        <div class="preset-grid">
          {#each Object.entries(PROVIDER_PRESETS) as [key, p] (key)}
            <button
              type="button"
              class="preset-card"
              class:selected={settings.provider === key}
              onclick={() => applyPreset(key)}
            >
              <strong>{p.label}</strong>
              <span class="mono">{p.model}</span>
            </button>
          {/each}
        </div>
      </section>

      <section class="card">
        <div class="card-head">
          <div>
            <h2>模型连接参数</h2>
            <p>API Key 留空时自动尝试读取系统环境变量（如 <code>OPENAI_API_KEY</code>）。</p>
          </div>
        </div>

        <div class="form-grid">
          <label class="field span-2">
            <span>API Base URL</span>
            <input
              type="text"
              bind:value={settings.base_url}
              placeholder="https://api.deepseek.com/v1"
            />
          </label>
          <label class="field span-2">
            <span>API Key（留空读取环境变量）</span>
            <input type="password" bind:value={settings.api_key} placeholder="sk-..." />
          </label>
          <label class="field">
            <span>编译模型（文本 LLM）</span>
            <input type="text" bind:value={settings.model} placeholder="deepseek-chat" />
          </label>
          <label class="field">
            <span>Tier 3 自愈视觉模型（可选 VLM）</span>
            <input
              type="text"
              bind:value={settings.vision_model}
              placeholder="留空默认沿用编译模型"
            />
          </label>
        </div>
      </section>
    {:else if activeTab === "voice"}
      {#if asrStatus && !asrStatus.ready}
        <div class="inline-notice warn" role="status">
          <Icons name="alert" size={15} />
          <span>{asrStatus.hint}</span>
        </div>
      {/if}

      <section class="card">
        <div class="card-head">
          <div>
            <h2>SenseVoice-Small INT8 本地离线引擎</h2>
            <p>停止录制时本地批量 0-Token 转写口述音频，自动按时间轴对齐到对应步骤。</p>
          </div>
          <div class="chip-row">
            <span class="status-chip" class:ok={asrStatus?.local_model_installed}>
              模型：{asrStatus?.local_model_installed ? "已就绪" : "未安装 (~238 MB)"}
            </span>
            <span class="status-chip" class:ok={asrStatus?.sherpa_runner_installed}>
              推理器：{asrStatus?.sherpa_runner_installed ? "已就绪" : "未安装 (~17 MB)"}
            </span>
          </div>
        </div>

        <div class="install-bar">
          <div class="mirror-pills">
            <button
              type="button"
              class="mirror-btn"
              class:selected={asrMirror === "cn_mirror"}
              disabled={installingAsr}
              onclick={() => (asrMirror = "cn_mirror")}
            >
              国内镜像加速 (hf-mirror)
            </button>
            <button
              type="button"
              class="mirror-btn"
              class:selected={asrMirror === "official"}
              disabled={installingAsr}
              onclick={() => (asrMirror = "official")}
            >
              HuggingFace / GitHub 官方源
            </button>
          </div>

          {#if installingAsr}
            <button type="button" class="btn-danger" onclick={onCancelSenseVoiceInstall}>
              取消下载
            </button>
          {:else}
            <button
              type="button"
              class={asrStatus?.local_model_installed && asrStatus?.sherpa_runner_installed
                ? "btn-secondary"
                : "btn-accent"}
              onclick={onInstallSenseVoice}
            >
              <Icons name="download" size={14} />
              <span>
                {asrStatus?.local_model_installed && asrStatus?.sherpa_runner_installed
                  ? "重新校验离线组件"
                  : "一键安装离线语音引擎"}
              </span>
            </button>
          {/if}
        </div>

        {#if asrInstallProgress && (installingAsr || asrInstallProgress.stage !== "completed")}
          <div class="progress-box">
            <div class="progress-track">
              <div
                class="progress-fill"
                class:err={asrInstallProgress.stage === "error"}
                style={`width: ${asrInstallProgress.overall_percent}%`}
              ></div>
            </div>
            <div class="progress-meta">
              <span>{asrInstallProgress.message}</span>
              <span class="mono">{asrInstallProgress.overall_percent}%</span>
            </div>
          </div>
        {/if}
      </section>

      <section class="card">
        <div class="card-head">
          <div>
            <h2>录音麦克风选择与实时试说</h2>
            <p>如存在虚拟声卡或耳机麦克风，可指定输入源并进行 2.5 秒实时收音转写核验。</p>
          </div>
        </div>

        <div class="mic-row">
          <select
            class="mic-select"
            value={settings.mic_device_index != null &&
            micDevices.some((d) => d.index === settings.mic_device_index)
              ? String(settings.mic_device_index)
              : ""}
            onchange={(e) => onMicChange(e.currentTarget.value)}
            disabled={testingMic}
            aria-label="录音麦克风设备"
          >
            <option
              value=""
              selected={settings.mic_device_index == null ||
                !micDevices.some((d) => d.index === settings.mic_device_index)}
            >
              跟随 Windows 默认麦克风
            </option>
            {#each micDevices as dev (dev.index)}
              <option value={String(dev.index)} selected={settings.mic_device_index === dev.index}>
                [{dev.index}] {dev.name}
              </option>
            {/each}
          </select>

          <button
            type="button"
            class="btn-secondary"
            onclick={onTestMicrophone}
            disabled={testingMic || recording}
          >
            <Icons name="mic" size={14} />
            <span>{testingMic ? "请现在说话（2.5秒）…" : "试说 2.5 秒测试"}</span>
          </button>
        </div>

        {#if micTestResult}
          <div class="probe-result" class:warn={Boolean(micTestResult.warning)}>
            <div class="probe-stats mono">
              峰值音量 {(micTestResult.peak_rms * 100).toFixed(1)}% · 语音段 {micTestResult.segments_detected} · 后端 {micTestResult.backend}
            </div>
            <div class="probe-body">
              {#if micTestResult.transcript}
                识别结果：「{micTestResult.transcript}」
              {:else if micTestResult.warning}
                {micTestResult.warning}
              {:else}
                检测到麦克风信号，但 2.5 秒内未识别出清晰词句，请靠近麦克风再试一次。
              {/if}
            </div>
          </div>
        {/if}
      </section>

      <section class="card">
        <div class="card-head">
          <div>
            <h2>高级模型路径与备用云端 ASR（可选）</h2>
            <p>离线 SenseVoice 未安装时，可配置兼容 OpenAI Audio Transcriptions 的远端接口兜底。</p>
          </div>
        </div>

        <div class="form-grid">
          <div class="field span-2">
            <div class="label-row">
              <span>本地 SenseVoice 模型目录</span>
              {#if settings.asr_local_model_dir}
                <button
                  class="text-link"
                  type="button"
                  onclick={() => (settings = { ...settings, asr_local_model_dir: "" })}
                >
                  恢复默认路径
                </button>
              {/if}
            </div>
            <div class="dir-picker-row">
              <input
                type="text"
                bind:value={settings.asr_local_model_dir}
                placeholder={asrStatus?.local_model_dir ?? "%LOCALAPPDATA%\\PTS\\models\\sense-voice"}
              />
              <button class="btn-secondary" type="button" onclick={onPickAsrModelDir}>
                <Icons name="folder" size={14} />
                <span>浏览…</span>
              </button>
            </div>
          </div>

          <label class="field span-2">
            <span>备用云端 ASR Base URL</span>
            <input
              type="text"
              bind:value={settings.asr_api_base_url}
              placeholder="留空优先使用本地离线 SenseVoice"
            />
          </label>
          <label class="field">
            <span>ASR API Key（留空读取 PTS_ASR_API_KEY）</span>
            <input type="password" bind:value={settings.asr_api_key} placeholder="sk-..." />
          </label>
          <label class="field">
            <span>ASR 模型名称</span>
            <input
              type="text"
              bind:value={settings.asr_api_model}
              placeholder="FunAudioLLM/SenseVoiceSmall"
            />
          </label>
        </div>
      </section>
    {:else if activeTab === "storage"}
      <section class="card">
        <div class="card-head">
          <div>
            <h2>技能库本地存放目录</h2>
            <p>每个技能以独立文件夹保存（含 <code>skill.json</code>、带红框关键帧的 <code>SKILL.md</code> 与本地补丁）。</p>
          </div>
          {#if settings.skills_dir}
            <button
              class="text-link"
              type="button"
              onclick={() => (settings = { ...settings, skills_dir: "" })}
            >
              恢复默认目录
            </button>
          {/if}
        </div>

        <div class="dir-picker-row">
          <input
            type="text"
            bind:value={settings.skills_dir}
            placeholder={activeSkillsDir || "留空自动探测可写目录"}
            aria-label="技能存放目录路径"
          />
          <button class="btn-secondary" type="button" onclick={onPickSkillsDir}>
            <Icons name="folder" size={14} />
            <span>选择文件夹…</span>
          </button>
        </div>

        <div class="active-dir-box">
          <span class="dir-tag">当前生效路径</span>
          <span class="mono dir-val">{activeSkillsDir || "自动探测"}</span>
        </div>
      </section>
    {:else}
      <section class="card">
        <div class="card-head">
          <div>
            <h2>系统托盘、静默提权与全局热键</h2>
            <p>支持后台最小化常驻与任意桌面界面一键唤出快速启动器。</p>
          </div>
          <button type="button" class="btn-secondary" onclick={onOpenLauncher}>
            <Icons name="command" size={13} />
            <span>打开快速启动器</span>
          </button>
        </div>

        <div class="switch-list">
          <label class="switch-card">
            <input type="checkbox" bind:checked={settings.minimize_to_tray} />
            <div>
              <strong>关闭主窗口时最小化至系统托盘</strong>
              <p>保持全局快捷键随时响应；右键右下角托盘图标可恢复主窗口或彻底退出进程。</p>
            </div>
          </label>

          <label class="switch-card">
            <input type="checkbox" bind:checked={settings.prefer_admin_launch} />
            <div>
              <strong>启动时自动静默提权为管理员（一次 UAC 授权后续免弹窗）</strong>
              <p>首次授权后注册当前用户按需计划任务，确保跨高权限软件与系统窗口稳定采集与键入。</p>
            </div>
          </label>
        </div>

        <div class="form-grid">
          <div class="field">
            <div class="label-row">
              <span>快速启动器快捷键 (Quick Launcher)</span>
              {#if launcherHkStatus}
                <span
                  class="hk-pill"
                  class:ok={launcherHkStatus.registered}
                  class:warn={Boolean(launcherHkStatus.error)}
                >
                  {launcherHkStatus.registered
                    ? `已生效 · ${launcherHkStatus.canonical}`
                    : launcherHkStatus.error
                      ? "快捷键冲突"
                      : "已禁用"}
                </span>
              {/if}
            </div>
            <div class="hk-row">
              <select
                value={launcherSelectVal}
                onchange={(e) => handleLauncherSelect(e.currentTarget.value)}
                aria-label="快速启动器快捷键"
              >
                {#each LAUNCHER_HOTKEY_OPTIONS as opt (opt.value)}
                  <option value={opt.value} selected={launcherSelectVal === opt.value}>
                    {opt.label}
                  </option>
                {/each}
                <option value="__custom__" selected={launcherSelectVal === "__custom__"}>
                  自定义组合键…
                </option>
              </select>
              {#if launcherSelectVal === "__custom__"}
                <input
                  type="text"
                  bind:value={settings.launcher_hotkey}
                  placeholder="例如 Ctrl+Alt+Space"
                />
              {/if}
            </div>
            {#if launcherHkStatus?.error}
              <p class="field-err" role="alert">{launcherHkStatus.error}</p>
            {/if}
          </div>

          <div class="field">
            <div class="label-row">
              <span>全局开始 / 停止录制快捷键</span>
              {#if recordHkStatus}
                <span
                  class="hk-pill"
                  class:ok={recordHkStatus.registered}
                  class:warn={Boolean(recordHkStatus.error)}
                >
                  {recordHkStatus.registered
                    ? `已生效 · ${recordHkStatus.canonical}`
                    : recordHkStatus.error
                      ? "快捷键冲突"
                      : "已禁用"}
                </span>
              {/if}
            </div>
            <div class="hk-row">
              <select
                value={recordSelectVal}
                onchange={(e) => handleRecordSelect(e.currentTarget.value)}
                aria-label="全局开始或停止录制快捷键"
              >
                {#each RECORD_HOTKEY_OPTIONS as opt (opt.value)}
                  <option value={opt.value} selected={recordSelectVal === opt.value}>
                    {opt.label}
                  </option>
                {/each}
                <option value="__custom__" selected={recordSelectVal === "__custom__"}>
                  自定义组合键…
                </option>
              </select>
              {#if recordSelectVal === "__custom__"}
                <input
                  type="text"
                  bind:value={settings.record_hotkey}
                  placeholder="例如 Ctrl+Alt+R"
                />
              {/if}
            </div>
            {#if recordHkStatus?.error}
              <p class="field-err" role="alert">{recordHkStatus.error}</p>
            {/if}
          </div>
        </div>
      </section>

      <section class="card">
        <div class="card-head">
          <div>
            <h2>标准 MCP Server 接入（stdio · <code>pts-mcp.exe</code>）</h2>
            <p>将本地技能自动暴露为 Model Context Protocol 工具，供 Claude Desktop、Cursor、Antigravity 等外部 Agent 调用；含红灯确认点的技能默认拦截保护。</p>
          </div>
          <div class="chip-row">
            <span class="status-chip" class:ok={mcpInfo?.binary_exists}>
              {mcpInfo?.binary_exists ? "pts-mcp.exe 已就绪" : "未检测到 pts-mcp.exe"}
            </span>
            <span class="status-chip ok">
              暴露 {(mcpInfo?.exposed_skill_count ?? 0) + 3} 个工具
            </span>
          </div>
        </div>

        <div class="mcp-bar">
          <div class="mcp-bin mono">{mcpInfo?.binary_path || "pts-mcp.exe"}</div>
          <div class="mcp-btns">
            <button
              type="button"
              class="btn-secondary"
              disabled={testingMcp}
              onclick={onTestMcp}
            >
              <Icons name="refresh" size={13} />
              <span>{testingMcp ? "正在握手…" : "一键自检 MCP"}</span>
            </button>
            <button type="button" class="btn-accent" onclick={onCopyMcpConfig}>
              <Icons name={copiedMcpConfig ? "check" : "copy"} size={13} />
              <span>{copiedMcpConfig ? "已复制 JSON" : "复制客户端配置"}</span>
            </button>
          </div>
        </div>

        {#if mcpProbe}
          <div class="probe-result">
            <div class="probe-stats mono">
              握手成功 · {mcpProbe.server_name} v{mcpProbe.server_version} · 协议 {mcpProbe.protocol_version} · 耗时 {mcpProbe.latency_ms} ms
            </div>
            <div class="probe-body">
              共发现 {mcpProbe.tool_count} 个工具：{mcpProbe.tool_names.slice(0, 8).join("、")}{mcpProbe.tool_names.length > 8 ? " …" : ""}
            </div>
          </div>
        {/if}

        {#if mcpInfo?.mcp_config_json}
          <pre class="mcp-json mono">{mcpInfo.mcp_config_json}</pre>
        {/if}
      </section>
    {/if}
  </div>

  <footer class="settings-footer">
    <div class="footer-inner">
      <button class="btn-ghost" type="button" onclick={onClose}>返回工作台</button>
      <button class="btn-accent save-btn" type="button" onclick={onSave}>
        <Icons name="save" size={14} />
        <span>保存全部配置</span>
      </button>
    </div>
  </footer>
</div>

<style>
  .settings-page {
    display: flex;
    flex-direction: column;
    min-height: 100%;
  }

  .settings-topbar {
    position: sticky;
    top: 0;
    z-index: 15;
    background: color-mix(in srgb, var(--bg-canvas) 90%, transparent);
    backdrop-filter: blur(10px);
    border-bottom: 1px solid var(--border);
    padding: 18px 28px 0;
  }

  .topbar-inner {
    max-width: 820px;
    margin: 0 auto 14px;
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
    flex-wrap: wrap;
  }

  .title-col h1 {
    margin: 0 0 4px;
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.025em;
    color: var(--ink);
  }

  .title-col p {
    margin: 0;
    font-size: 12.5px;
    color: var(--ink-secondary);
  }

  .topbar-right {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .theme-seg {
    display: inline-flex;
    align-items: center;
    padding: 2px;
    border-radius: var(--radius-sm);
    background: var(--bg-subtle);
    border: 1px solid var(--border);
  }

  .seg-btn {
    height: 26px;
    padding: 0 9px;
    border-radius: 6px;
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 11.5px;
    font-weight: 500;
    color: var(--ink-secondary);
    transition: background 120ms var(--ease-snappy), color 120ms var(--ease-snappy);
  }

  .seg-btn:hover {
    color: var(--ink);
  }

  .seg-btn.active {
    background: var(--bg-surface);
    color: var(--ink);
    font-weight: 600;
    box-shadow: var(--shadow-xs);
  }

  .tab-strip {
    max-width: 820px;
    margin: 0 auto;
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }

  .tab-pill {
    position: relative;
    height: 36px;
    padding: 0 12px;
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
    font-weight: 500;
    color: var(--ink-secondary);
    border-bottom: 2px solid transparent;
    transition: color 130ms var(--ease-snappy), border-color 130ms var(--ease-snappy);
  }

  .tab-pill:hover {
    color: var(--ink);
  }

  .tab-pill.active {
    color: var(--ink);
    font-weight: 650;
    border-bottom-color: var(--accent);
  }

  .status-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--warn);
  }

  .status-dot.ready {
    background: var(--safe);
  }

  .settings-content {
    max-width: 820px;
    width: 100%;
    margin: 0 auto;
    padding: 20px 28px 32px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    flex: 1;
  }

  .inline-notice {
    padding: 10px 14px;
    border-radius: var(--radius-sm);
    display: flex;
    align-items: center;
    gap: 9px;
    font-size: 12.5px;
  }

  .inline-notice.warn {
    background: var(--warn-soft);
    border: 1px solid var(--warn-border);
    color: var(--warn-ink);
  }

  .card {
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 18px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    box-shadow: var(--shadow-xs);
  }

  .card-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .card-head h2 {
    margin: 0 0 3px;
    font-size: 14px;
    font-weight: 650;
    color: var(--ink);
  }

  .card-head p {
    margin: 0;
    font-size: 12px;
    line-height: 1.5;
    color: var(--ink-secondary);
  }

  .preset-grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px;
  }

  .preset-card {
    text-align: left;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border);
    background: var(--bg-canvas);
    display: flex;
    flex-direction: column;
    gap: 3px;
    transition: border-color 130ms var(--ease-snappy), background 130ms var(--ease-snappy);
  }

  .preset-card:hover {
    border-color: var(--border-strong);
    background: var(--bg-subtle);
  }

  .preset-card.selected {
    border-color: var(--accent);
    background: var(--accent-soft);
  }

  .preset-card strong {
    font-size: 12.5px;
    color: var(--ink);
  }

  .preset-card span {
    font-size: 11px;
    color: var(--ink-muted);
  }

  .form-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-secondary);
    min-width: 0;
  }

  .field.span-2 {
    grid-column: span 2;
  }

  .label-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
  }

  .text-link {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--accent);
  }

  .text-link:hover {
    text-decoration: underline;
  }

  .chip-row {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .status-chip {
    font-size: 11px;
    font-weight: 600;
    padding: 2px 8px;
    border-radius: 99px;
    background: var(--bg-subtle);
    border: 1px solid var(--border);
    color: var(--ink-secondary);
  }

  .status-chip.ok {
    background: var(--safe-soft);
    border-color: var(--safe-border);
    color: var(--safe-ink);
  }

  .install-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    border: 1px solid var(--border);
  }

  .mirror-pills {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .mirror-btn {
    height: 28px;
    padding: 0 11px;
    border-radius: 99px;
    border: 1px solid var(--border-strong);
    background: var(--bg-surface);
    color: var(--ink-secondary);
    font-size: 12px;
    font-weight: 500;
  }

  .mirror-btn.selected {
    background: var(--ink);
    border-color: var(--ink);
    color: var(--bg-canvas);
    font-weight: 600;
  }

  .progress-box {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .progress-track {
    height: 7px;
    border-radius: 99px;
    background: var(--bg-subtle);
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    background: var(--accent);
    border-radius: 99px;
    transition: width 180ms ease-out;
  }

  .progress-fill.err {
    background: var(--danger);
  }

  .progress-meta {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    font-size: 11.5px;
    color: var(--ink-secondary);
  }

  .mic-row,
  .dir-picker-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .mic-select,
  .dir-picker-row input {
    flex: 1;
    min-width: 0;
  }

  .probe-result {
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--safe-soft);
    border: 1px solid var(--safe-border);
    color: var(--safe-ink);
    display: flex;
    flex-direction: column;
    gap: 3px;
    user-select: text;
  }

  .probe-result.warn {
    background: var(--warn-soft);
    border-color: var(--warn-border);
    color: var(--warn-ink);
  }

  .probe-stats {
    font-size: 11px;
    font-weight: 600;
  }

  .probe-body {
    font-size: 12px;
    word-break: break-word;
  }

  .active-dir-box {
    padding: 9px 12px;
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    border: 1px solid var(--border);
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    font-size: 12px;
  }

  .dir-tag {
    font-size: 11px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--bg-subtle);
    color: var(--ink-secondary);
  }

  .dir-val {
    color: var(--ink);
    word-break: break-all;
    user-select: text;
  }

  .switch-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .switch-card {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 11px 13px;
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    border: 1px solid var(--border);
    cursor: pointer;
  }

  .switch-card input {
    margin: 2px 0 0;
    accent-color: var(--accent);
  }

  .switch-card strong {
    display: block;
    font-size: 12.5px;
    color: var(--ink);
  }

  .switch-card p {
    margin: 2px 0 0;
    font-size: 11.5px;
    color: var(--ink-secondary);
  }

  .hk-row {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .hk-pill {
    font-size: 10.5px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 99px;
    background: var(--bg-subtle);
    color: var(--ink-muted);
  }

  .hk-pill.ok {
    background: var(--safe-soft);
    color: var(--safe-ink);
  }

  .hk-pill.warn {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .field-err {
    margin: 0;
    font-size: 11.5px;
    font-weight: 500;
    color: var(--danger);
  }

  .mcp-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
    padding: 9px 12px;
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    border: 1px solid var(--border);
  }

  .mcp-bin {
    font-size: 11.5px;
    color: var(--ink-secondary);
    word-break: break-all;
    user-select: text;
  }

  .mcp-btns {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .mcp-json {
    margin: 0;
    padding: 12px 14px;
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    border: 1px solid var(--border);
    font-size: 11.5px;
    line-height: 1.55;
    color: var(--ink-secondary);
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
    overflow-x: auto;
  }

  .settings-footer {
    position: sticky;
    bottom: 0;
    z-index: 10;
    background: color-mix(in srgb, var(--bg-canvas) 92%, transparent);
    backdrop-filter: blur(8px);
    border-top: 1px solid var(--border);
    padding: 12px 28px;
  }

  .footer-inner {
    max-width: 820px;
    margin: 0 auto;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
  }

  .save-btn {
    padding: 0 16px;
  }

  @media (max-width: 760px) {
    .preset-grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .form-grid {
      grid-template-columns: 1fr;
    }
    .field.span-2 {
      grid-column: span 1;
    }
  }
</style>
