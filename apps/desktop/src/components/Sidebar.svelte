<script lang="ts">
  import Icons from "./Icons.svelte";
  import type { ThemePreference } from "../theme";
  import { themeLabel } from "../theme";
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
    themePref,
    onCycleTheme,
    onStartRecord,
    onToggleVoice,
    onSelectSkill,
    onCreateBlankWorkflow,
    onImportSkill,
    onRefreshSkills,
    onArchiveSkill,
    onDeleteSkill,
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
    themePref: ThemePreference;
    onCycleTheme: () => void;
    onStartRecord: () => void;
    onToggleVoice: () => void;
    onSelectSkill: (dir: string) => void;
    onCreateBlankWorkflow: () => void;
    onImportSkill: () => void;
    onRefreshSkills: () => void;
    onArchiveSkill: (dir: string, archived: boolean) => void;
    onDeleteSkill: (dir: string) => void;
    onOpenLauncher: () => void;
    onPickSkillsDir: () => void;
    onToggleSettings: () => void;
  } = $props();

  let searchQuery = $state("");
  let showArchived = $state(false);
  let confirmDeleteDir = $state<string | null>(null);
  let confirmTimer: ReturnType<typeof setTimeout> | null = null;

  const activeSkills = $derived(skills.filter((s) => !s.archived));
  const archivedSkills = $derived(skills.filter((s) => Boolean(s.archived)));
  const currentBucket = $derived(showArchived ? archivedSkills : activeSkills);

  $effect(() => {
    if (showArchived && archivedSkills.length === 0) {
      showArchived = false;
    }
  });

  function requestDelete(dirPath: string) {
    if (confirmDeleteDir === dirPath) {
      if (confirmTimer) clearTimeout(confirmTimer);
      confirmDeleteDir = null;
      onDeleteSkill(dirPath);
      return;
    }
    if (confirmTimer) clearTimeout(confirmTimer);
    confirmDeleteDir = dirPath;
    confirmTimer = setTimeout(() => {
      if (confirmDeleteDir === dirPath) confirmDeleteDir = null;
    }, 3200);
  }

  const filteredSkills = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return currentBucket;
    return currentBucket.filter(
      (s) =>
        s.name.toLowerCase().includes(q) ||
        s.description.toLowerCase().includes(q) ||
        s.id.toLowerCase().includes(q),
    );
  });

  const themeIcon = $derived(
    themePref === "light" ? "sun" : themePref === "dark" ? "moon" : "monitor",
  );

  function shortDirLabel(path: string): string {
    if (!path) return "默认技能目录";
    const cleaned = path.replace(/[\\/]+$/, "");
    const parts = cleaned.split(/[\\/]/).filter(Boolean);
    return parts.slice(-2).join("\\") || cleaned;
  }
</script>

<aside class="rail" aria-label="技能库与主导航">
  <header class="rail-brand">
    <div class="brand-left">
      <div class="brand-mark" aria-hidden="true">
        <span class="mark-dot"></span>
        <span class="mark-tri"></span>
      </div>
      <div class="brand-copy">
        <div class="brand-row">
          <span class="brand-name">PTS</span>
          <span class="brand-tag mono">STUDIO</span>
        </div>
        <span class="brand-sub" class:warn={!elevated}>
          {elevated ? "管理员就绪 · 0-Token" : "普通权限 · 建议提权"}
        </span>
      </div>
    </div>

    <button
      type="button"
      class="icon-btn theme-btn"
      onclick={onCycleTheme}
      aria-label={`切换主题（当前：${themeLabel(themePref)}）`}
      title={`外观主题：${themeLabel(themePref)}（点击切换浅色 / 深色 / 跟随系统）`}
    >
      <Icons name={themeIcon} size={15} />
    </button>
  </header>

  <section class="capture-pod" aria-label="演示采集控制">
    <button
      type="button"
      class="rec-btn"
      class:is-recording={recording}
      onclick={onStartRecord}
      disabled={replaying}
    >
      <span class="rec-led" class:pulse={recording} aria-hidden="true"></span>
      <span>{recording ? "停止并保存录制" : "开始演示录制"}</span>
    </button>

    <button
      type="button"
      class="voice-toggle"
      class:on={voiceEnabled}
      aria-pressed={voiceEnabled}
      onclick={onToggleVoice}
      disabled={recording}
      title="开启后可在操作同时口述业务规则，停止录制时离线对齐到对应步骤"
    >
      <div class="voice-left">
        <Icons name={voiceEnabled ? "mic" : "mic-off"} size={13} />
        <span>边做边说</span>
      </div>
      <span class="voice-pill">{voiceEnabled ? "已开启" : "静音"}</span>
    </button>
  </section>

  <div class="lib-head">
    <div class="lib-title">
      <span>{showArchived ? "已归档" : "技能库"}</span>
      <span class="lib-count mono">{showArchived ? archivedSkills.length : activeSkills.length}</span>
      {#if archivedSkills.length > 0 || showArchived}
        <button
          type="button"
          class="archive-tab-btn"
          class:active={showArchived}
          onclick={() => (showArchived = !showArchived)}
          title={showArchived ? "返回活跃技能库" : "查看已归档技能并可随时恢复"}
        >
          <Icons name={showArchived ? "arrow-left" : "archive"} size={11} />
          <span>{showArchived ? "返回" : `归档 (${archivedSkills.length})`}</span>
        </button>
      {/if}
    </div>
    <div class="lib-actions">
      <button
        type="button"
        class="icon-btn small"
        title="新建空白工作流 (Start → End)"
        aria-label="新建空白工作流"
        onclick={onCreateBlankWorkflow}
        disabled={recording || replaying}
      >
        <Icons name="plus" size={13} />
      </button>
      <button
        type="button"
        class="icon-btn small"
        title="导入 .skill 技能包"
        aria-label="导入 .skill 技能包"
        onclick={onImportSkill}
        disabled={importing || recording || replaying}
      >
        <Icons name="upload" size={13} />
      </button>
      <button
        type="button"
        class="icon-btn small"
        title="刷新技能列表"
        aria-label="刷新技能列表"
        onclick={onRefreshSkills}
      >
        <Icons name="refresh" size={13} />
      </button>
    </div>
  </div>

  {#if currentBucket.length > 0}
    <div class="search-box">
      <span class="search-ico" aria-hidden="true">
        <Icons name="search" size={13} />
      </span>
      <input
        class="search-input"
        type="text"
        bind:value={searchQuery}
        placeholder="搜索名称或描述…"
        aria-label="搜索技能库"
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

  <nav class="skill-list" aria-label="已录制技能列表">
    {#if currentBucket.length === 0}
      <div class="rail-empty">
        <p>{showArchived ? "暂无已归档技能" : "尚无本地技能"}</p>
        <span>
          {#if showArchived}
            归档后的技能会保存在此处，不影响文件与子技能调用。
          {:else}
            点击上方「开始演示录制」操作一遍软件，或导入他人分享的 <code>.skill</code> 包。
          {/if}
        </span>
      </div>
    {:else if filteredSkills.length === 0}
      <div class="rail-empty">
        <p>无匹配结果</p>
        <span>没有匹配「{searchQuery}」的技能。</span>
      </div>
    {:else}
      {#each filteredSkills as item (item.dir_path)}
        {@const isActive = selectedDir === item.dir_path && !settingsOpen}
        {@const isArchived = Boolean(item.archived)}
        {@const isDelConfirm = confirmDeleteDir === item.dir_path}
        <div class="skill-item" class:active={isActive} class:archived-card={isArchived}>
          <button
            type="button"
            class="skill-select-btn"
            aria-current={isActive ? "page" : undefined}
            onclick={() => onSelectSkill(item.dir_path)}
          >
            <div class="skill-item-top">
              <span class="skill-name">{item.name}</span>
            </div>
            <div class="skill-meta tabular">
              <span class="meta-steps">{item.step_count} 步</span>
              {#if item.input_count > 0}
                <span class="meta-chip var">{item.input_count} 变量</span>
              {/if}
              {#if (item.audio_segment_count ?? 0) > 0}
                <span class="meta-chip voice" title={`包含 ${item.audio_segment_count} 段语音讲解`}>
                  <Icons name="mic" size={10} />
                  <span>{item.audio_segment_count}</span>
                </span>
              {/if}
              {#if item.source === "probe-runs"}
                <span class="meta-chip probe">探针</span>
              {/if}
            </div>
          </button>

          <div class="skill-item-actions" role="group" aria-label={`${item.name} 操作`}>
            <button
              type="button"
              class="skill-act-btn"
              disabled={recording || replaying}
              title={isArchived
                ? "取消归档并恢复到活跃技能库"
                : "归档（从活跃列表收起，保留磁盘文件与 SubSkill 引用）"}
              aria-label={isArchived ? "取消归档" : "归档该技能"}
              onclick={() => onArchiveSkill(item.dir_path, !isArchived)}
            >
              <Icons name={isArchived ? "archive-restore" : "archive"} size={12} />
            </button>
            <button
              type="button"
              class="skill-act-btn del"
              class:confirming={isDelConfirm}
              disabled={recording || replaying}
              title={isDelConfirm ? "再次点击彻底删除该技能" : "删除该技能"}
              aria-label={isDelConfirm ? "确认删除该技能" : "删除该技能"}
              onclick={() => requestDelete(item.dir_path)}
            >
              {#if isDelConfirm}
                <span class="del-confirm-txt">确认</span>
              {:else}
                <Icons name="trash" size={12} />
              {/if}
            </button>
          </div>
        </div>
      {/each}
    {/if}
  </nav>

  <footer class="rail-dock">
    <button
      type="button"
      class="dock-btn"
      onclick={onOpenLauncher}
      disabled={recording || replaying}
      title={`唤出悬浮快速启动器（全局：${launcherHotkey || "未设置"}，窗口内：Ctrl+K）`}
    >
      <Icons name="command" size={14} />
      <span class="dock-label">快速启动器</span>
      <kbd>Ctrl+K</kbd>
    </button>

    <button
      type="button"
      class="dock-btn"
      onclick={onPickSkillsDir}
      title={`当前存放目录：${activeSkillsDir || "自动探测"}\n点击切换目录`}
    >
      <Icons name="folder" size={14} />
      <span class="dock-label mono">{shortDirLabel(activeSkillsDir)}</span>
    </button>

    <button
      type="button"
      class="dock-btn"
      class:active={settingsOpen}
      onclick={onToggleSettings}
    >
      <Icons name="settings" size={14} />
      <span class="dock-label">设置与 MCP 服务</span>
      <Icons name="chevron-right" size={13} />
    </button>
  </footer>
</aside>

<style>
  .rail {
    background: var(--bg-rail);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    padding: 12px 10px 10px;
    gap: 10px;
    min-height: 0;
    user-select: none;
  }

  .rail-brand {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 2px 4px;
  }

  .brand-left {
    display: flex;
    align-items: center;
    gap: 9px;
    min-width: 0;
  }

  .brand-mark {
    width: 28px;
    height: 28px;
    border-radius: 7px;
    background: var(--ink);
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 3.5px;
    flex-shrink: 0;
    box-shadow: var(--shadow-xs);
  }

  .mark-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--rec);
  }

  .mark-tri {
    width: 0;
    height: 0;
    border-left: 6px solid var(--bg-canvas);
    border-top: 3.8px solid transparent;
    border-bottom: 3.8px solid transparent;
  }

  .brand-copy {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.2;
  }

  .brand-row {
    display: flex;
    align-items: center;
    gap: 5px;
  }

  .brand-name {
    font-weight: 700;
    font-size: 14px;
    letter-spacing: -0.02em;
    color: var(--ink);
  }

  .brand-tag {
    font-size: 9.5px;
    font-weight: 700;
    letter-spacing: 0.06em;
    padding: 1px 4px;
    border-radius: 4px;
    background: var(--bg-subtle);
    border: 1px solid var(--border);
    color: var(--ink-muted);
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

  .theme-btn {
    border: 1px solid transparent;
  }

  .theme-btn:hover:not(:disabled) {
    border-color: var(--border);
    background: var(--bg-surface);
  }

  .capture-pod {
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 7px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    box-shadow: var(--shadow-xs);
  }

  .rec-btn {
    height: 36px;
    border-radius: var(--radius-sm);
    background: var(--rec);
    color: #ffffff;
    font-weight: 600;
    font-size: 12.5px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    transition: background 140ms var(--ease-snappy);
  }

  .rec-btn:hover:not(:disabled) {
    background: var(--rec-hover);
  }

  .rec-btn.is-recording {
    background: var(--ink);
    color: var(--bg-canvas);
  }

  .rec-led {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #ffffff;
    flex-shrink: 0;
  }

  .rec-led.pulse {
    background: var(--rec);
    animation: ledPulse 1.2s ease-in-out infinite;
  }

  @keyframes ledPulse {
    0%,
    100% {
      opacity: 1;
      transform: scale(1);
    }
    50% {
      opacity: 0.4;
      transform: scale(0.82);
    }
  }

  .voice-toggle {
    height: 28px;
    padding: 0 9px;
    border-radius: var(--radius-xs);
    background: var(--bg-subtle);
    border: 1px solid transparent;
    color: var(--ink-secondary);
    font-size: 11.5px;
    font-weight: 500;
    display: flex;
    align-items: center;
    justify-content: space-between;
    transition: background 130ms var(--ease-snappy), border-color 130ms var(--ease-snappy),
      color 130ms var(--ease-snappy);
  }

  .voice-toggle:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .voice-toggle.on {
    background: var(--safe-soft);
    border-color: var(--safe-border);
    color: var(--safe-ink);
  }

  .voice-left {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .voice-pill {
    font-size: 10.5px;
    font-weight: 600;
  }

  .lib-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 2px 4px 0;
  }

  .lib-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
    font-weight: 700;
    letter-spacing: 0.03em;
    color: var(--ink-muted);
  }

  .lib-count {
    padding: 0 5px;
    border-radius: 99px;
    background: var(--bg-subtle);
    border: 1px solid var(--border);
    color: var(--ink-secondary);
    font-size: 10.5px;
  }

  .archive-tab-btn {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    height: 20px;
    padding: 0 6px;
    border-radius: 99px;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--ink-secondary);
    background: var(--bg-surface);
    border: 1px solid var(--border);
    transition: background 120ms, border-color 120ms, color 120ms;
  }

  .archive-tab-btn:hover,
  .archive-tab-btn.active {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--accent);
  }

  .lib-actions {
    display: inline-flex;
    align-items: center;
    gap: 2px;
  }

  .icon-btn.small {
    width: 26px;
    height: 26px;
  }

  .search-box {
    position: relative;
    display: flex;
    align-items: center;
  }

  .search-ico {
    position: absolute;
    left: 9px;
    display: inline-flex;
    color: var(--ink-muted);
    pointer-events: none;
  }

  .search-input {
    width: 100%;
    height: 30px;
    padding: 0 26px 0 28px;
    font-size: 12px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    border: 1px solid var(--border);
  }

  .search-clear {
    position: absolute;
    right: 5px;
    width: 20px;
    height: 20px;
    border-radius: 4px;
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
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-right: 2px;
  }

  .rail-empty {
    margin: 6px 2px;
    padding: 14px 12px;
    border-radius: var(--radius-sm);
    border: 1px dashed var(--border-strong);
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .rail-empty p {
    margin: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink);
  }

  .rail-empty span {
    font-size: 11.5px;
    line-height: 1.5;
    color: var(--ink-muted);
  }

  .skill-item {
    position: relative;
    padding: 7px 6px 7px 11px;
    border-radius: var(--radius-sm);
    border: 1px solid transparent;
    display: flex;
    align-items: center;
    gap: 4px;
    transition: background 120ms var(--ease-snappy), border-color 120ms var(--ease-snappy);
  }

  .skill-item:hover {
    background: var(--bg-hover);
  }

  .skill-item.active {
    background: var(--bg-surface);
    border-color: var(--border-strong);
    box-shadow: var(--shadow-xs);
  }

  .skill-item.archived-card {
    opacity: 0.88;
  }

  .skill-item.active::before {
    content: "";
    position: absolute;
    left: 3px;
    top: 8px;
    bottom: 8px;
    width: 3px;
    border-radius: 99px;
    background: var(--accent);
  }

  .skill-select-btn {
    flex: 1;
    min-width: 0;
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .skill-item-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    min-width: 0;
  }

  .skill-item-actions {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    flex-shrink: 0;
    opacity: 0.56;
    transition: opacity 120ms var(--ease-snappy);
  }

  .skill-item:hover .skill-item-actions,
  .skill-item.active .skill-item-actions,
  .skill-item-actions:focus-within {
    opacity: 1;
  }

  .skill-act-btn {
    min-width: 22px;
    height: 22px;
    padding: 0 3px;
    border-radius: 5px;
    color: var(--ink-muted);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition: background 120ms, color 120ms;
  }

  .skill-act-btn:hover:not(:disabled) {
    background: var(--bg-subtle);
    color: var(--ink);
  }

  .skill-act-btn.del:hover:not(:disabled),
  .skill-act-btn.del.confirming {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .del-confirm-txt {
    font-size: 10px;
    font-weight: 700;
    line-height: 1;
  }

  .skill-name {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .skill-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 5px;
    font-size: 11px;
    color: var(--ink-muted);
  }

  .meta-chip {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 0 5px;
    border-radius: 4px;
    font-size: 10.5px;
    font-weight: 600;
  }

  .meta-chip.var {
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .meta-chip.voice {
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .meta-chip.probe {
    background: var(--warn-soft);
    color: var(--warn-ink);
  }

  .rail-dock {
    padding-top: 8px;
    border-top: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .dock-btn {
    height: 32px;
    padding: 0 9px;
    border-radius: var(--radius-sm);
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 12px;
    font-weight: 500;
    color: var(--ink-secondary);
    transition: background 120ms var(--ease-snappy), color 120ms var(--ease-snappy);
  }

  .dock-btn:hover:not(:disabled) {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .dock-btn.active {
    background: var(--accent-soft);
    color: var(--accent-ink);
    font-weight: 600;
  }

  .dock-label {
    flex: 1;
    min-width: 0;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
