<script lang="ts">
  import Icons from "./Icons.svelte";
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

<section class="settings-shell">
  <header class="settings-head">
    <div>
      <h1>模型、语音与目录配置</h1>
      <p>仅在点击「1 次 LLM 编译」或开启 Tier 3 视觉自愈时消耗 Token，日常回放全程 0 Token。</p>
    </div>
    <button class="icon-btn" type="button" onclick={onClose} aria-label="关闭配置">
      <Icons name="x" size={16} />
    </button>
  </header>

  <div class="tab-bar" role="tablist" aria-label="配置分区">
    <button
      type="button"
      role="tab"
      class="tab-btn"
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
      class="tab-btn"
      class:active={activeTab === "voice"}
      aria-selected={activeTab === "voice"}
      onclick={() => (activeTab = "voice")}
    >
      <Icons name="mic" size={14} />
      <span>离线语音与麦克风</span>
      {#if asrStatus}
        <span class="tab-dot" class:ready={asrStatus.ready}></span>
      {/if}
    </button>
    <button
      type="button"
      role="tab"
      class="tab-btn"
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
      class="tab-btn"
      class:active={activeTab === "automation"}
      aria-selected={activeTab === "automation"}
      onclick={() => (activeTab = "automation")}
    >
      <Icons name="plug" size={14} />
      <span>快捷与 MCP</span>
      {#if mcpInfo}
        <span class="tab-dot" class:ready={mcpInfo.binary_exists}></span>
      {/if}
    </button>
  </div>

  <div class="tab-body">
    {#if activeTab === "model"}
      <div class="group">
        <div class="group-label">快捷服务商预设（OpenAI 兼容直连）</div>
        <div class="preset-row">
          {#each Object.entries(PROVIDER_PRESETS) as [key, p]}
            <button
              type="button"
              class="preset-pill"
              class:selected={settings.provider === key}
              onclick={() => applyPreset(key)}
            >
              {p.label}
            </button>
          {/each}
        </div>
      </div>

      <div class="form-stack">
        <label class="field">
          <span>API Base URL</span>
          <input type="text" bind:value={settings.base_url} placeholder="https://api.deepseek.com/v1" />
        </label>
        <label class="field">
          <span>API Key（留空读取系统环境变量）</span>
          <input type="password" bind:value={settings.api_key} placeholder="sk-..." />
        </label>
        <label class="field">
          <span>编译模型（文本 LLM）</span>
          <input type="text" bind:value={settings.model} placeholder="deepseek-chat" />
        </label>
        <label class="field">
          <span>自愈视觉模型（可选 VLM，如 qwen-vl-max / gpt-4o）</span>
          <input type="text" bind:value={settings.vision_model} placeholder="留空则沿用编译模型" />
        </label>
      </div>
    {:else if activeTab === "voice"}
      {#if asrStatus && !asrStatus.ready}
        <div class="asr-status unready">
          <span class="status-dot"></span>
          <span>{asrStatus.hint}</span>
        </div>
      {/if}

      <div class="group">
        <div class="group-head">
          <span class="group-label">本地 SenseVoice-Small INT8 离线组件</span>
          <div class="comp-chips">
            <span class="comp-chip" class:ok={asrStatus?.local_model_installed}>
              模型：{asrStatus?.local_model_installed ? "已就绪" : "未安装 (~238 MB)"}
            </span>
            <span class="comp-chip" class:ok={asrStatus?.sherpa_runner_installed}>
              引擎：{asrStatus?.sherpa_runner_installed ? "已就绪" : "未安装 (~17 MB)"}
            </span>
          </div>
        </div>

        <div class="install-bar">
          <div class="preset-row">
            <button
              type="button"
              class="preset-pill"
              class:selected={asrMirror === "cn_mirror"}
              disabled={installingAsr}
              onclick={() => (asrMirror = "cn_mirror")}
            >
              国内镜像加速 (hf-mirror)
            </button>
            <button
              type="button"
              class="preset-pill"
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
                : "btn-primary"}
              onclick={onInstallSenseVoice}
            >
              <Icons name="download" size={14} />
              <span>
                {asrStatus?.local_model_installed && asrStatus?.sherpa_runner_installed
                  ? "校验离线组件"
                  : "一键安装 SenseVoice 离线语音"}
              </span>
            </button>
          {/if}
        </div>

        {#if asrInstallProgress && (installingAsr || asrInstallProgress.stage !== "completed")}
          <div class="install-progress">
            <div class="progress-track">
              <div
                class="progress-fill"
                class:err={asrInstallProgress.stage === "error"}
                style={`width: ${asrInstallProgress.overall_percent}%`}
              ></div>
            </div>
            <div class="progress-meta">
              <span class="progress-msg">{asrInstallProgress.message}</span>
              <span class="mono">{asrInstallProgress.overall_percent}%</span>
            </div>
          </div>
        {/if}
      </div>

      <div class="divider"></div>

      <div class="group">
        <div class="group-label">录音麦克风选择与实时测试</div>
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
              <option
                value={String(dev.index)}
                selected={settings.mic_device_index === dev.index}
              >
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
          <div class="mic-test-res" class:warn={Boolean(micTestResult.warning)}>
            <div class="mic-test-stats mono">
              峰值音量 {(micTestResult.peak_rms * 100).toFixed(1)}% · 音频段 {micTestResult.segments_detected} · 引擎 {micTestResult.backend}
            </div>
            {#if micTestResult.transcript}
              <div class="mic-test-text">识别结果：「{micTestResult.transcript}」</div>
            {:else if micTestResult.warning}
              <div class="mic-test-text">{micTestResult.warning}</div>
            {:else}
              <div class="mic-test-text">收到麦克风声音，但 2.5 秒内未识别到清晰语句，可靠近麦克风再试一次。</div>
            {/if}
          </div>
        {/if}
      </div>

      <div class="divider"></div>

      <div class="group">
        <div class="group-label">高级路径与备用云端 ASR 接口（可选）</div>
        <div class="form-stack">
          <label class="field">
            <div class="label-inline">
              <span>本地 SenseVoice 模型目录</span>
              {#if settings.asr_local_model_dir}
                <button
                  class="inline-reset"
                  type="button"
                  onclick={() => (settings = { ...settings, asr_local_model_dir: "" })}
                >
                  恢复默认
                </button>
              {/if}
            </div>
            <div class="dir-row">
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
          </label>
          <label class="field">
            <span>备用 OpenAI 兼容 ASR 接口</span>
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
            <span>ASR 模型名</span>
            <input
              type="text"
              bind:value={settings.asr_api_model}
              placeholder="FunAudioLLM/SenseVoiceSmall"
            />
          </label>
        </div>
      </div>
    {:else if activeTab === "storage"}
      <div class="group">
        <div class="label-inline">
          <span class="group-label">新录制技能的默认保存位置</span>
          {#if settings.skills_dir}
            <button
              class="inline-reset"
              type="button"
              onclick={() => (settings = { ...settings, skills_dir: "" })}
            >
              恢复默认
            </button>
          {/if}
        </div>
        <div class="dir-row">
          <input
            type="text"
            bind:value={settings.skills_dir}
            placeholder={activeSkillsDir || "留空自动选择可写目录"}
          />
          <button class="btn-secondary" type="button" onclick={onPickSkillsDir}>
            <Icons name="folder" size={14} />
            <span>选择目录…</span>
          </button>
        </div>
        <p class="storage-hint">
          当前实际生效目录：<span class="mono">{activeSkillsDir || "自动探测"}</span>。每个技能以独立文件夹存放（含 <code>skill.json</code>、<code>SKILL.md</code> 与关键帧截图）。
        </p>
      </div>
    {:else}
      <div class="group">
        <div class="group-head">
          <span class="group-label">系统托盘与全局快捷键</span>
          <button type="button" class="btn-secondary" onclick={onOpenLauncher}>
            <Icons name="command" size={13} />
            <span>立即打开快速启动器</span>
          </button>
        </div>

        <label class="tray-toggle">
          <input type="checkbox" bind:checked={settings.minimize_to_tray} />
          <div>
            <strong>关闭主窗口时最小化到系统托盘</strong>
            <p>后台常驻响应全局快捷键，右键托盘图标可随时打开工作台或彻底退出。</p>
          </div>
        </label>

        <label class="tray-toggle">
          <input type="checkbox" bind:checked={settings.prefer_admin_launch} />
          <div>
            <strong>打开时自动以管理员身份运行（一次授权，后续免弹窗）</strong>
            <p>同意一次系统 UAC 后注册按需计划任务，以后双击桌面图标直接静默以管理员权限启动。</p>
          </div>
        </label>

        <div class="hotkey-stack">
          <div class="field">
            <div class="label-inline">
              <span>快速启动器快捷键 (Quick Launcher)</span>
              {#if launcherHkStatus}
                <span class="hk-badge" class:ok={launcherHkStatus.registered} class:warn={Boolean(launcherHkStatus.error)}>
                  {launcherHkStatus.registered
                    ? `已生效 · ${launcherHkStatus.canonical}`
                    : launcherHkStatus.error
                      ? "注册冲突"
                      : "已关闭"}
                </span>
              {/if}
            </div>
            <div class="hk-select-row">
              <select
                class="hk-select"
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
                  class="hk-custom-input"
                  type="text"
                  bind:value={settings.launcher_hotkey}
                  placeholder="例如 Ctrl+Alt+Space"
                />
              {/if}
            </div>
            {#if launcherHkStatus?.error}
              <div class="hk-err">{launcherHkStatus.error}</div>
            {/if}
          </div>

          <div class="field">
            <div class="label-inline">
              <span>一键开始 / 停止录制快捷键</span>
              {#if recordHkStatus}
                <span class="hk-badge" class:ok={recordHkStatus.registered} class:warn={Boolean(recordHkStatus.error)}>
                  {recordHkStatus.registered
                    ? `已生效 · ${recordHkStatus.canonical}`
                    : recordHkStatus.error
                      ? "注册冲突"
                      : "已关闭"}
                </span>
              {/if}
            </div>
            <div class="hk-select-row">
              <select
                class="hk-select"
                value={recordSelectVal}
                onchange={(e) => handleRecordSelect(e.currentTarget.value)}
                aria-label="一键开始或停止录制快捷键"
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
                  class="hk-custom-input"
                  type="text"
                  bind:value={settings.record_hotkey}
                  placeholder="例如 Ctrl+Alt+R"
                />
              {/if}
            </div>
            {#if recordHkStatus?.error}
              <div class="hk-err">{recordHkStatus.error}</div>
            {/if}
          </div>
        </div>
      </div>

      <div class="divider"></div>

      <div class="group">
        <div class="group-head">
          <span class="group-label">外部 AI Agent 接入（标准 MCP Server · stdio）</span>
          <div class="comp-chips">
            <span class="comp-chip" class:ok={mcpInfo?.binary_exists}>
              {mcpInfo?.binary_exists ? "pts-mcp.exe 已就绪" : "未检测到 pts-mcp.exe"}
            </span>
            <span class="comp-chip ok">
              已暴露 {(mcpInfo?.exposed_skill_count ?? 0) + 3} 个 MCP 工具
            </span>
          </div>
        </div>

        <p class="storage-hint">
          将本地技能库直接暴露为标准 Model Context Protocol (MCP) 工具，供 Claude Desktop、Cursor、Antigravity 等外部 Agent 调用；含红灯确认点的技能默认要求 Agent 明确授权后才点击。
        </p>

        <div class="install-bar">
          <div class="mcp-path mono">{mcpInfo?.binary_path || "pts-mcp.exe"}</div>
          <div class="mcp-actions">
            <button
              type="button"
              class="btn-secondary"
              disabled={testingMcp}
              onclick={onTestMcp}
            >
              <Icons name="refresh" size={13} />
              <span>{testingMcp ? "握手中…" : "一键自检 MCP"}</span>
            </button>
            <button type="button" class="btn-primary" onclick={onCopyMcpConfig}>
              <Icons name={copiedMcpConfig ? "check" : "copy"} size={13} />
              <span>{copiedMcpConfig ? "已复制配置" : "复制客户端 JSON"}</span>
            </button>
          </div>
        </div>

        {#if mcpProbe}
          <div class="mic-test-res">
            <div class="mic-test-stats mono">
              握手成功 · {mcpProbe.server_name} v{mcpProbe.server_version} · 协议 {mcpProbe.protocol_version} · 耗时 {mcpProbe.latency_ms} ms
            </div>
            <div class="mic-test-text">
              共返回 {mcpProbe.tool_count} 个工具：{mcpProbe.tool_names.slice(0, 8).join("、")}{mcpProbe.tool_names.length > 8 ? " …" : ""}
            </div>
          </div>
        {/if}

        {#if mcpInfo?.mcp_config_json}
          <pre class="mcp-code mono">{mcpInfo.mcp_config_json}</pre>
        {/if}
      </div>
    {/if}
  </div>

  <footer class="settings-foot">
    <button class="btn-ghost" type="button" onclick={onClose}>返回</button>
    <button class="btn-primary" type="button" onclick={onSave}>
      <Icons name="save" size={14} />
      <span>保存配置</span>
    </button>
  </footer>
</section>

<style>
  .settings-shell {
    max-width: 760px;
    width: 100%;
    margin: 4px auto 0;
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
  }

  .settings-head {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 16px;
    padding: 20px 24px 16px;
  }

  .settings-head h1 {
    margin: 0 0 4px;
    font-size: 19px;
    font-weight: 700;
    letter-spacing: -0.02em;
    color: var(--ink);
  }

  .settings-head p {
    margin: 0;
    font-size: 13px;
    color: var(--ink-secondary);
  }

  .tab-bar {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 4px;
    padding: 0 24px 14px;
    border-bottom: 1px solid var(--border);
  }

  .tab-btn {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    padding: 7px 13px;
    border-radius: var(--radius-sm);
    font-size: 13px;
    font-weight: 500;
    color: var(--ink-secondary);
    transition: background 140ms var(--ease-out), color 140ms var(--ease-out);
  }

  .tab-btn:hover {
    background: var(--bg-subtle);
    color: var(--ink);
  }

  .tab-btn.active {
    background: var(--ink);
    color: #ffffff;
    font-weight: 600;
  }

  .tab-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--warn);
  }

  .tab-dot.ready {
    background: #22c55e;
  }

  .tab-body {
    padding: 22px 24px;
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .group-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .group-label {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink);
  }

  .divider {
    height: 1px;
    background: var(--border);
  }

  .preset-row {
    display: flex;
    flex-wrap: wrap;
    gap: 7px;
  }

  .preset-pill {
    padding: 6px 12px;
    border-radius: 99px;
    border: 1px solid var(--border-strong);
    background: var(--bg-canvas);
    color: var(--ink-secondary);
    font-size: 12.5px;
    font-weight: 500;
    transition: background 140ms var(--ease-out), border-color 140ms var(--ease-out),
      color 140ms var(--ease-out);
  }

  .preset-pill:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .preset-pill.selected {
    background: var(--ink);
    border-color: var(--ink);
    color: #ffffff;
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

  .label-inline {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .inline-reset {
    font-size: 12px;
    font-weight: 500;
    color: var(--var-blue);
    padding: 1px 6px;
    border-radius: 5px;
  }

  .inline-reset:hover {
    background: var(--var-soft);
  }

  .dir-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .dir-row input {
    flex: 1;
    min-width: 0;
  }

  .asr-status {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 10px 13px;
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    border: 1px solid var(--border);
    font-size: 12.5px;
    color: var(--ink-secondary);
  }

  .asr-status.unready {
    background: var(--warn-soft);
    border-color: var(--warn-border);
    color: var(--warn-ink);
  }

  .status-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: currentColor;
    flex-shrink: 0;
  }

  .comp-chips {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .comp-chip {
    font-size: 11.5px;
    font-weight: 600;
    padding: 2px 9px;
    border-radius: 99px;
    background: var(--bg-subtle);
    color: var(--ink-secondary);
  }

  .comp-chip.ok {
    background: var(--safe-soft);
    color: var(--safe-ink);
  }

  .install-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .install-progress {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
  }

  .progress-track {
    height: 6px;
    border-radius: 99px;
    background: var(--border);
    overflow: hidden;
  }

  .progress-fill {
    height: 100%;
    border-radius: 99px;
    background: var(--var-blue);
    transition: width 160ms var(--ease-out);
  }

  .progress-fill.err {
    background: var(--danger);
  }

  .progress-meta {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
    font-size: 12px;
    color: var(--ink-secondary);
  }

  .progress-msg {
    word-break: break-word;
    user-select: text;
    -webkit-user-select: text;
  }

  .mic-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .mic-select {
    flex: 1;
    min-width: 240px;
  }

  .mic-test-res {
    padding: 10px 13px;
    border-radius: var(--radius-sm);
    background: var(--safe-soft);
    border: 1px solid var(--safe-border);
    color: var(--safe-ink);
    font-size: 12.5px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    word-break: break-word;
    user-select: text;
  }

  .mic-test-res.warn {
    background: var(--warn-soft);
    border-color: var(--warn-border);
    color: var(--warn-ink);
  }

  .mic-test-stats {
    font-size: 11.5px;
    opacity: 0.88;
  }

  .mic-test-text {
    font-weight: 600;
  }

  .storage-hint {
    margin: 2px 0 0;
    font-size: 12.5px;
    color: var(--ink-muted);
    line-height: 1.6;
    word-break: break-word;
  }

  .storage-hint code {
    font-family: var(--font-mono);
    font-size: 11.5px;
    background: var(--bg-subtle);
    padding: 1px 5px;
    border-radius: 4px;
    color: var(--ink-secondary);
  }

  .settings-foot {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 10px;
    padding: 14px 24px;
    border-top: 1px solid var(--border);
    background: var(--bg-canvas);
    border-radius: 0 0 calc(var(--radius) - 1px) calc(var(--radius) - 1px);
  }

  .tray-toggle {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 11px 13px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border);
    background: var(--bg-canvas);
    cursor: pointer;
  }

  .tray-toggle input[type="checkbox"] {
    margin-top: 3px;
    width: 15px;
    height: 15px;
    accent-color: var(--ink);
    flex-shrink: 0;
  }

  .tray-toggle strong {
    display: block;
    font-size: 13px;
    color: var(--ink);
    margin-bottom: 2px;
  }

  .tray-toggle p {
    margin: 0;
    font-size: 12px;
    color: var(--ink-muted);
  }

  .form-stack,
  .hotkey-stack {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .hk-select-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .hk-select {
    flex: 1;
    min-width: 220px;
  }

  .hk-custom-input {
    flex: 1;
    min-width: 180px;
  }

  .hk-badge {
    font-size: 11px;
    font-weight: 600;
    padding: 1px 7px;
    border-radius: 99px;
    background: var(--bg-subtle);
    color: var(--ink-secondary);
  }

  .hk-badge.ok {
    background: var(--safe-soft);
    color: var(--safe-ink);
  }

  .hk-badge.warn {
    background: var(--warn-soft);
    color: var(--warn-ink);
  }

  .hk-err {
    font-size: 11.5px;
    font-weight: 500;
    color: var(--danger-ink);
    word-break: break-word;
    user-select: text;
  }

  .mcp-path {
    flex: 1;
    min-width: 200px;
    font-size: 11.5px;
    color: var(--ink-secondary);
    word-break: break-all;
    user-select: text;
  }

  .mcp-actions {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .mcp-code {
    margin: 0;
    padding: 12px 14px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border);
    background: var(--bg-canvas);
    color: var(--ink);
    font-size: 12px;
    line-height: 1.55;
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
    -webkit-user-select: text;
  }
</style>
