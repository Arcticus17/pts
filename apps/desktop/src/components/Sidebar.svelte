<script lang="ts">
  import Icons from "./Icons.svelte";
  import type { SkillSummary } from "../types";

  let {
    skills,
    selectedDir,
    settingsOpen,
    elevated,
    recording,
    replaying,
    importing,
    voiceEnabled,
    activeSkillsDir,
    launcherHotkey,
    onStartRecord,
    onToggleVoice,
    onSelectSkill,
    onImportSkill,
    onRefreshSkills,
    onOpenLauncher,
    onPickSkillsDir,
    onToggleSettings,
  }: {
    skills: SkillSummary[];
    selectedDir: string | null;
    settingsOpen: boolean;
    elevated: boolean;
    recording: boolean;
    replaying: boolean;
    importing: boolean;
    voiceEnabled: boolean;
    activeSkillsDir: string;
    launcherHotkey: string;
    onStartRecord: () => void;
    onToggleVoice: () => void;
    onSelectSkill: (dir: string) => void;
    onImportSkill: () => void;
    onRefreshSkills: () => void;
    onOpenLauncher: () => void;
    onPickSkillsDir: () => void;
    onToggleSettings: () => void;
  } = $props();

  let searchQuery = $state("");

  const filteredSkills = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return skills;
    return skills.filter(
      (s) =>
        s.name.toLowerCase().includes(q) ||
        s.description.toLowerCase().includes(q) ||
        s.id.toLowerCase().includes(q),
    );
  });

  function shortDirLabel(path: string): string {
    if (!path) return "默认目录";
    const cleaned = path.replace(/[\\/]+$/, "");
    const parts = cleaned.split(/[\\/]/).filter(Boolean);
    return parts.slice(-2).join("\\") || cleaned;
  }
</script>

<aside class="rail">
  <div class="brand">
    <div class="brand-mark" aria-hidden="true">
      <span class="mark-dot"></span>
      <span class="mark-tri"></span>
    </div>
    <div class="brand-copy">
      <span class="brand-name">PTS</span>
      <span class="brand-sub" class:warn={!elevated}>
        {elevated ? "Products to Skills" : "普通权限 · 建议管理员"}
      </span>
    </div>
  </div>

  <div class="rec-stack">
    <button
      class="rec-btn"
      class:is-recording={recording}
      onclick={onStartRecord}
      disabled={replaying}
    >
      <Icons name={recording ? "stop" : "record"} size={14} />
      <span>{recording ? "停止当前录制" : "开始演示录制"}</span>
    </button>

    <button
      class="voice-toggle"
      class:on={voiceEnabled}
      onclick={onToggleVoice}
      disabled={recording}
      title="开启后可在演示时边做边说规则，自动与操作时间轴交错对齐"
    >
      <Icons name={voiceEnabled ? "mic" : "mic-off"} size={13} />
      <span>{voiceEnabled ? "边做边说 · 已开启" : "边做边说 · 已静音"}</span>
    </button>
  </div>

  <div class="rail-head">
    <div class="rail-title">
      <span>技能库</span>
      {#if skills.length > 0}
        <span class="rail-count tabular">{skills.length}</span>
      {/if}
    </div>
    <div class="rail-head-actions">
      <button
        class="icon-btn"
        title="导入 .skill 技能包"
        onclick={onImportSkill}
        disabled={importing || recording || replaying}
      >
        <Icons name="upload" size={13} />
      </button>
      <button class="icon-btn" title="刷新列表" onclick={onRefreshSkills}>
        <Icons name="refresh" size={13} />
      </button>
    </div>
  </div>

  {#if skills.length > 0}
    <div class="search-wrap">
      <span class="search-ico" aria-hidden="true">
        <Icons name="search" size={13} />
      </span>
      <input
        class="search-input"
        type="text"
        bind:value={searchQuery}
        placeholder="筛选技能…"
        aria-label="筛选技能库"
      />
      {#if searchQuery}
        <button
          class="search-clear"
          type="button"
          onclick={() => (searchQuery = "")}
          aria-label="清空搜索"
        >
          <Icons name="x" size={12} />
        </button>
      {/if}
    </div>
  {/if}

  <div class="skill-list">
    {#if skills.length === 0}
      <p class="rail-empty">还没有录制任何技能。点上方按钮演示一遍电脑操作，或导入一个 .skill 包。</p>
    {:else if filteredSkills.length === 0}
      <p class="rail-empty">没有匹配「{searchQuery}」的技能。</p>
    {:else}
      {#each filteredSkills as item (item.dir_path)}
        <button
          class="skill-row"
          class:active={selectedDir === item.dir_path && !settingsOpen}
          onclick={() => onSelectSkill(item.dir_path)}
        >
          <div class="skill-row-title">{item.name}</div>
          <div class="skill-row-meta tabular">
            <span>{item.step_count} 步</span>
            {#if item.input_count > 0}
              <span class="meta-var">{item.input_count} 变量</span>
            {/if}
            {#if (item.audio_segment_count ?? 0) > 0}
              <span class="meta-voice" title={`包含 ${item.audio_segment_count} 段语音讲解`}>
                <Icons name="mic" size={10} />
                <span>{item.audio_segment_count}</span>
              </span>
            {/if}
            {#if item.source === "probe-runs"}
              <span class="meta-tag">探针</span>
            {/if}
          </div>
        </button>
      {/each}
    {/if}
  </div>

  <div class="rail-foot">
    <button
      class="foot-btn"
      onclick={onOpenLauncher}
      disabled={recording || replaying}
      title={`唤出悬浮快速启动器（全局快捷键：${launcherHotkey || "未设置"}，窗口内：Ctrl+K）`}
    >
      <Icons name="command" size={14} />
      <span class="dir-text">快速启动器</span>
      {#if launcherHotkey}
        <span class="hk-chip mono">{launcherHotkey}</span>
      {/if}
    </button>
    <button
      class="foot-btn"
      onclick={onPickSkillsDir}
      title={`当前技能存放目录：${activeSkillsDir || "自动检测"}\n点击更换存放目录`}
    >
      <Icons name="folder" size={14} />
      <span class="dir-text">{shortDirLabel(activeSkillsDir)}</span>
    </button>
    <button class="foot-btn" class:active={settingsOpen} onclick={onToggleSettings}>
      <Icons name="settings" size={14} />
      <span>设置与 MCP</span>
    </button>
  </div>
</aside>

<style>
  .rail {
    background: var(--bg-rail);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    padding: 16px 12px 12px;
    gap: 12px;
    min-height: 0;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 2px 6px 4px;
  }

  .brand-mark {
    width: 30px;
    height: 30px;
    border-radius: 8px;
    background: var(--ink);
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 4px;
    flex-shrink: 0;
  }

  .mark-dot {
    width: 7.5px;
    height: 7.5px;
    border-radius: 50%;
    background: var(--rec);
  }

  .mark-tri {
    width: 0;
    height: 0;
    border-left: 6.5px solid var(--bg-canvas);
    border-top: 4px solid transparent;
    border-bottom: 4px solid transparent;
  }

  .brand-copy {
    display: flex;
    flex-direction: column;
    line-height: 1.2;
    min-width: 0;
  }

  .brand-name {
    font-weight: 700;
    font-size: 15px;
    letter-spacing: -0.02em;
    color: var(--ink);
  }

  .brand-sub {
    font-size: 11px;
    color: var(--ink-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .brand-sub.warn {
    color: var(--warn);
    font-weight: 600;
  }

  .rec-stack {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .rec-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    background: var(--rec);
    color: #ffffff;
    font-weight: 600;
    font-size: 13px;
    padding: 10px 14px;
    border-radius: 10px;
    transition: background 150ms var(--ease-out), transform 110ms var(--ease-out);
  }

  .rec-btn:hover:not(:disabled) {
    background: var(--rec-hover);
  }

  .rec-btn:active:not(:disabled) {
    transform: translateY(0.5px);
  }

  .rec-btn.is-recording {
    background: var(--ink);
  }

  .voice-toggle {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    width: 100%;
    padding: 7px 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-strong);
    background: var(--bg-surface);
    color: var(--ink-secondary);
    font-size: 12px;
    font-weight: 500;
    transition: background 140ms var(--ease-out), border-color 140ms var(--ease-out),
      color 140ms var(--ease-out);
  }

  .voice-toggle.on {
    border-color: var(--safe-border);
    background: var(--safe-soft);
    color: var(--safe-ink);
  }

  .voice-toggle:hover:not(:disabled) {
    background: var(--bg-subtle);
  }

  .voice-toggle.on:hover:not(:disabled) {
    background: #dff2e8;
  }

  .rail-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 4px 4px 0 6px;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink-secondary);
  }

  .rail-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .rail-count {
    font-size: 11px;
    font-weight: 600;
    padding: 0 6px;
    border-radius: 99px;
    background: rgba(25, 24, 21, 0.07);
    color: var(--ink-secondary);
  }

  .rail-head-actions {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .search-wrap {
    position: relative;
    display: flex;
    align-items: center;
  }

  .search-ico {
    position: absolute;
    left: 9px;
    color: var(--ink-muted);
    display: inline-flex;
    pointer-events: none;
  }

  .search-input {
    width: 100%;
    padding: 6px 26px 6px 28px;
    font-size: 12.5px;
    background: rgba(255, 255, 255, 0.72);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
  }

  .search-input:focus {
    background: var(--bg-surface);
  }

  .search-clear {
    position: absolute;
    right: 6px;
    width: 20px;
    height: 20px;
    border-radius: 5px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--ink-muted);
  }

  .search-clear:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .skill-list {
    flex: 1;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding-right: 2px;
  }

  .rail-empty {
    font-size: 12.5px;
    color: var(--ink-muted);
    padding: 14px 8px;
    margin: 0;
    line-height: 1.55;
  }

  .skill-row {
    text-align: left;
    padding: 9px 11px;
    border-radius: 9px;
    display: flex;
    flex-direction: column;
    gap: 4px;
    border: 1px solid transparent;
    transition: background 130ms var(--ease-out), border-color 130ms var(--ease-out);
  }

  .skill-row:hover {
    background: rgba(25, 24, 21, 0.05);
  }

  .skill-row.active {
    background: var(--bg-surface);
    border-color: var(--border-strong);
  }

  .skill-row-title {
    font-weight: 600;
    font-size: 13px;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .skill-row-meta {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    color: var(--ink-muted);
  }

  .meta-var {
    color: var(--var-ink);
    background: var(--var-soft);
    padding: 0 5px;
    border-radius: 4px;
    font-weight: 600;
  }

  .meta-voice {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    color: var(--safe-ink);
    background: var(--safe-soft);
    padding: 0 5px;
    border-radius: 4px;
    font-weight: 600;
  }

  .meta-tag {
    background: var(--bg-subtle);
    color: var(--ink-secondary);
    padding: 0 5px;
    border-radius: 4px;
  }

  .rail-foot {
    border-top: 1px solid var(--border);
    padding-top: 10px;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .foot-btn {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    color: var(--ink-secondary);
    font-weight: 500;
    font-size: 12.5px;
    transition: background 130ms var(--ease-out), color 130ms var(--ease-out);
  }

  .foot-btn:hover,
  .foot-btn.active {
    background: var(--bg-surface);
    color: var(--ink);
  }

  .dir-text {
    flex: 1;
    min-width: 0;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .hk-chip {
    font-size: 10px;
    padding: 1px 5px;
    border-radius: 4px;
    background: rgba(25, 24, 21, 0.07);
    color: var(--ink-muted);
    flex-shrink: 0;
  }
</style>
