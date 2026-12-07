<script lang="ts">
  import { onMount, tick } from "svelte";
  import { ptsBridge } from "./bridge";
  import Icons from "./components/Icons.svelte";
  import {
    cycleThemePreference,
    getStoredTheme,
    mountThemeSync,
    setThemePreference,
    themeLabel,
    type ThemePreference,
  } from "./theme";
  import type { SkillPackage, SkillSummary } from "./types";

  type PaletteRow =
    | { kind: "skill"; skill: SkillSummary }
    | { kind: "action"; id: "record" | "studio"; title: string; subtitle: string };

  let themePref = $state<ThemePreference>(getStoredTheme());
  let skills = $state<SkillSummary[]>([]);
  let query = $state("");
  let activeIndex = $state(0);
  let activeSkill = $state<{ summary: SkillSummary; pkg: SkillPackage } | null>(null);
  let varValues = $state<Record<string, string>>({});
  let busy = $state(false);
  let errText = $state<string | null>(null);
  let searchEl = $state<HTMLInputElement | null>(null);
  let firstVarEl = $state<HTMLInputElement | null>(null);
  let listContainerEl = $state<HTMLDivElement | null>(null);

  const themeIcon = $derived(
    themePref === "light" ? "sun" : themePref === "dark" ? "moon" : "monitor",
  );

  const rows = $derived.by<PaletteRow[]>(() => {
    const q = query.trim().toLowerCase();
    const activeSkills = skills.filter((s) => !s.archived);
    const matchedSkills = q
      ? activeSkills.filter(
          (s) =>
            s.name.toLowerCase().includes(q) ||
            s.description.toLowerCase().includes(q) ||
            s.id.toLowerCase().includes(q),
        )
      : activeSkills;

    const out: PaletteRow[] = matchedSkills.map((skill) => ({ kind: "skill", skill }));

    const matchRecord =
      !q || "开始演示录制 record 录音 新建".includes(q) || "录制".includes(q);
    const matchStudio =
      !q || "打开主工作台 studio 管理 编辑 设置".includes(q) || "工作台".includes(q);

    if (matchRecord) {
      out.push({
        kind: "action",
        id: "record",
        title: "开始新的演示录制",
        subtitle: "隐藏工作台并进入顶部悬浮胶囊边操作边口述",
      });
    }
    if (matchStudio) {
      out.push({
        kind: "action",
        id: "studio",
        title: "打开 PTS Studio 主工作台",
        subtitle: "编排步骤时间轴、抽离变量、核验截图与配置 MCP",
      });
    }
    return out;
  });

  $effect(() => {
    if (activeIndex >= rows.length) {
      activeIndex = Math.max(0, rows.length - 1);
    }
  });

  function scrollActiveIntoView() {
    if (!listContainerEl) return;
    const el = listContainerEl.querySelector<HTMLElement>(`[data-row-idx="${activeIndex}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }

  async function handleCycleTheme() {
    const next = cycleThemePreference(themePref);
    themePref = next;
    await setThemePreference(next, true);
  }

  async function refreshAndReset() {
    errText = null;
    activeSkill = null;
    query = "";
    activeIndex = 0;
    try {
      skills = await ptsBridge.listSkills();
    } catch (e) {
      errText = `读取技能列表失败：${String(e)}`;
    }
    await tick();
    searchEl?.focus();
    searchEl?.select();
  }

  async function dismiss() {
    errText = null;
    activeSkill = null;
    await ptsBridge.hideLauncher();
  }

  async function triggerRow(row: PaletteRow, openInStudio = false) {
    if (busy) return;
    errText = null;

    if (row.kind === "action") {
      if (row.id === "studio") {
        await ptsBridge.openMainWindow(null);
      } else if (row.id === "record") {
        busy = true;
        try {
          await ptsBridge.hideLauncher();
          await ptsBridge.startRecording();
        } catch (e) {
          errText = `启动录制失败：${String(e)}`;
        } finally {
          busy = false;
        }
      }
      return;
    }

    if (openInStudio) {
      await ptsBridge.openMainWindow(row.skill.dir_path);
      return;
    }

    busy = true;
    try {
      const pkg = await ptsBridge.loadSkill(row.skill.dir_path);
      if (pkg.inputs.length > 0) {
        const defaults: Record<string, string> = {};
        for (const inp of pkg.inputs) {
          defaults[inp.key] = inp.default_value ?? inp.example ?? "";
        }
        varValues = defaults;
        activeSkill = { summary: row.skill, pkg };
        await tick();
        firstVarEl?.focus();
        firstVarEl?.select();
      } else {
        await ptsBridge.startReplay({
          skillDir: row.skill.dir_path,
          dryRun: false,
          heal: false,
          vars: {},
        });
      }
    } catch (e) {
      errText = `加载或运行技能失败：${String(e)}`;
    } finally {
      busy = false;
    }
  }

  async function runActiveSkill(dryRun: boolean) {
    if (!activeSkill || busy) return;
    busy = true;
    errText = null;
    try {
      await ptsBridge.startReplay({
        skillDir: activeSkill.summary.dir_path,
        dryRun,
        heal: false,
        vars: { ...varValues },
      });
      activeSkill = null;
    } catch (e) {
      errText = `启动回放失败：${String(e)}`;
    } finally {
      busy = false;
    }
  }

  function handleWindowKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      if (activeSkill) {
        activeSkill = null;
        errText = null;
        void tick().then(() => searchEl?.focus());
      } else {
        void dismiss();
      }
      return;
    }

    if (activeSkill) {
      return;
    }

    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (rows.length > 0) {
        activeIndex = (activeIndex + 1) % rows.length;
        void tick().then(scrollActiveIntoView);
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (rows.length > 0) {
        activeIndex = (activeIndex - 1 + rows.length) % rows.length;
        void tick().then(scrollActiveIntoView);
      }
    } else if (e.key === "Enter") {
      e.preventDefault();
      const target = rows[activeIndex];
      if (target) {
        void triggerRow(target, e.ctrlKey || e.metaKey);
      }
    }
  }

  onMount(() => {
    const unTheme = mountThemeSync((pref) => {
      themePref = pref;
    });
    let unOpen: (() => void) | null = null;
    void (async () => {
      await refreshAndReset();
      unOpen = await ptsBridge.onLauncherOpened(() => {
        void refreshAndReset();
      });
    })();
    return () => {
      unTheme();
      unOpen?.();
    };
  });
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div class="launcher-frame">
  <div class="palette-shell">
    {#if activeSkill}
      <header class="var-header" data-tauri-drag-region>
        <button
          type="button"
          class="back-pill"
          onclick={() => {
            activeSkill = null;
            errText = null;
            void tick().then(() => searchEl?.focus());
          }}
        >
          <Icons name="arrow-left" size={13} />
          <span>返回</span>
        </button>

        <div class="var-title-wrap" data-tauri-drag-region>
          <span class="var-title">{activeSkill.pkg.name}</span>
          <span class="var-count mono">{activeSkill.pkg.steps.length} 步</span>
        </div>

        <button
          type="button"
          class="icon-btn"
          title="在主工作台中打开编排"
          aria-label="在主工作台中打开编排"
          onclick={() => activeSkill && ptsBridge.openMainWindow(activeSkill.summary.dir_path)}
        >
          <Icons name="external" size={14} />
        </button>
      </header>

      {#if errText}
        <div class="err-bar" role="alert">{errText}</div>
      {/if}

      <form
        class="var-form"
        onsubmit={(e) => {
          e.preventDefault();
          void runActiveSkill(false);
        }}
      >
        <div class="var-scroll">
          {#each activeSkill.pkg.inputs as inp, idx (inp.key)}
            <label class="var-item">
              <div class="var-item-top">
                <span class="var-label">{inp.label || inp.key}</span>
                <span class="var-token mono">{`{{${inp.key}}}`}</span>
              </div>
              {#if idx === 0}
                <input
                  bind:this={firstVarEl}
                  type="text"
                  bind:value={varValues[inp.key]}
                  placeholder={inp.example ? `示例：${inp.example}` : `输入 ${inp.label || inp.key}`}
                />
              {:else}
                <input
                  type="text"
                  bind:value={varValues[inp.key]}
                  placeholder={inp.example ? `示例：${inp.example}` : `输入 ${inp.label || inp.key}`}
                />
              {/if}
            </label>
          {/each}
        </div>

        <footer class="palette-footer">
          <button
            type="button"
            class="btn-ghost"
            onclick={() => activeSkill && ptsBridge.openMainWindow(activeSkill.summary.dir_path)}
          >
            跳回工作台
          </button>
          <div class="footer-btns">
            <button
              type="button"
              class="btn-secondary"
              disabled={busy}
              onclick={() => runActiveSkill(true)}
            >
              <Icons name="eye" size={13} />
              <span>预演定位</span>
            </button>
            <button type="submit" class="btn-accent" disabled={busy}>
              <Icons name="play" size={12} />
              <span>立即运行</span>
            </button>
          </div>
        </footer>
      </form>
    {:else}
      <header class="search-bar" data-tauri-drag-region>
        <span class="search-icon" aria-hidden="true">
          <Icons name="search" size={17} />
        </span>
        <input
          bind:this={searchEl}
          class="command-input"
          type="text"
          bind:value={query}
          placeholder="搜索桌面技能或命令，按 Enter 直接运行…"
          aria-label="快速搜索并启动技能"
        />
        {#if query}
          <button
            type="button"
            class="icon-btn small"
            onclick={() => {
              query = "";
              searchEl?.focus();
            }}
            aria-label="清空输入"
          >
            <Icons name="x" size={13} />
          </button>
        {/if}
        <kbd>Esc</kbd>
      </header>

      {#if errText}
        <div class="err-bar" role="alert">{errText}</div>
      {/if}

      <div
        bind:this={listContainerEl}
        class="results-list"
        role="listbox"
        aria-label="技能与系统动作列表"
      >
        {#if rows.length === 0}
          <div class="empty-results">
            <p>未找到匹配技能</p>
            <span>清空搜索词可查看全部技能或开始新的演示录制。</span>
          </div>
        {:else}
          {#each rows as row, idx (row.kind === "skill" ? row.skill.dir_path : row.id)}
            <div
              data-row-idx={idx}
              role="option"
              tabindex="-1"
              aria-selected={idx === activeIndex}
              class="result-row"
              class:selected={idx === activeIndex}
              onmouseenter={() => (activeIndex = idx)}
              onclick={() => triggerRow(row, false)}
              onkeydown={(e) => {
                if (e.key === "Enter") void triggerRow(row, false);
              }}
            >
              {#if row.kind === "skill"}
                <div class="r-icon skill">
                  <Icons name="play" size={11} />
                </div>
                <div class="r-body">
                  <div class="r-top">
                    <span class="r-title">{row.skill.name}</span>
                    <span class="r-steps mono">{row.skill.step_count} 步</span>
                    {#if row.skill.input_count > 0}
                      <span class="r-var mono">{row.skill.input_count} 变量</span>
                    {/if}
                  </div>
                  <div class="r-sub">{row.skill.description || row.skill.id}</div>
                </div>
                <button
                  type="button"
                  class="r-studio-btn"
                  title="在主工作台中打开编排 (Ctrl+Enter)"
                  onclick={(e) => {
                    e.stopPropagation();
                    void ptsBridge.openMainWindow(row.skill.dir_path);
                  }}
                >
                  编排
                </button>
              {:else}
                <div class="r-icon" class:rec={row.id === "record"}>
                  <Icons name={row.id === "record" ? "record" : "external"} size={12} />
                </div>
                <div class="r-body">
                  <div class="r-top">
                    <span class="r-title">{row.title}</span>
                    <span class="r-sys">命令</span>
                  </div>
                  <div class="r-sub">{row.subtitle}</div>
                </div>
              {/if}
            </div>
          {/each}
        {/if}
      </div>

      <footer class="palette-footer">
        <div class="kbd-hints">
          <span><kbd>↑</kbd><kbd>↓</kbd> 选择</span>
          <span><kbd>↵</kbd> 运行</span>
          <span><kbd>Ctrl+↵</kbd> 编排</span>
        </div>

        <div class="footer-right">
          <button
            type="button"
            class="theme-mini"
            onclick={handleCycleTheme}
            title={`切换主题（当前：${themeLabel(themePref)}）`}
            aria-label={`切换主题（当前：${themeLabel(themePref)}）`}
          >
            <Icons name={themeIcon} size={12} />
          </button>
          <span class="launcher-brand mono">PTS LAUNCHER</span>
        </div>
      </footer>
    {/if}
  </div>
</div>

<style>
  .launcher-frame {
    height: 100vh;
    padding: 10px 12px 14px;
    display: flex;
    flex-direction: column;
  }

  .palette-shell {
    flex: 1;
    min-height: 0;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-float);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .search-bar {
    height: 52px;
    padding: 0 14px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border);
    display: flex;
    align-items: center;
    gap: 10px;
    flex-shrink: 0;
  }

  .search-icon {
    display: inline-flex;
    color: var(--accent);
    flex-shrink: 0;
  }

  .command-input {
    flex: 1;
    border: none;
    background: transparent;
    padding: 4px 0;
    font-size: 14.5px;
    font-weight: 500;
    color: var(--ink);
    box-shadow: none;
  }

  .command-input:focus {
    outline: none;
    box-shadow: none;
  }

  .icon-btn.small {
    width: 24px;
    height: 24px;
  }

  .err-bar {
    padding: 8px 14px;
    background: var(--danger-soft);
    border-bottom: 1px solid var(--danger-border);
    color: var(--danger-ink);
    font-size: 12px;
    word-break: break-word;
    user-select: text;
    flex-shrink: 0;
  }

  .results-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 7px;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .empty-results {
    padding: 36px 16px;
    text-align: center;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .empty-results p {
    margin: 0;
    font-size: 13px;
    font-weight: 600;
    color: var(--ink);
  }

  .empty-results span {
    font-size: 12px;
    color: var(--ink-muted);
  }

  .result-row {
    position: relative;
    display: flex;
    align-items: center;
    gap: 11px;
    padding: 8px 10px 8px 12px;
    border-radius: var(--radius-sm);
    border: 1px solid transparent;
    cursor: pointer;
    transition: background 100ms var(--ease-snappy), border-color 100ms var(--ease-snappy);
  }

  .result-row.selected {
    background: var(--bg-subtle);
    border-color: var(--border-strong);
  }

  .result-row.selected::before {
    content: "";
    position: absolute;
    left: 3px;
    top: 8px;
    bottom: 8px;
    width: 3px;
    border-radius: 99px;
    background: var(--accent);
  }

  .r-icon {
    width: 28px;
    height: 28px;
    border-radius: 7px;
    background: var(--bg-surface);
    border: 1px solid var(--border);
    color: var(--ink-secondary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .result-row.selected .r-icon.skill {
    background: var(--accent);
    border-color: var(--accent);
    color: #ffffff;
  }

  .r-icon.rec {
    background: var(--rec-soft);
    border-color: var(--rec-border);
    color: var(--rec);
  }

  .r-body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .r-top {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }

  .r-title {
    font-size: 13px;
    font-weight: 600;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .r-steps {
    font-size: 11px;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .r-var {
    font-size: 10.5px;
    font-weight: 600;
    padding: 0 5px;
    border-radius: 4px;
    background: var(--var-soft);
    color: var(--var-ink);
    flex-shrink: 0;
  }

  .r-sys {
    font-size: 10px;
    font-weight: 600;
    padding: 0 5px;
    border-radius: 4px;
    background: var(--bg-surface);
    border: 1px solid var(--border);
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .r-sub {
    font-size: 11.5px;
    color: var(--ink-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .r-studio-btn {
    height: 24px;
    padding: 0 8px;
    border-radius: 5px;
    font-size: 11px;
    font-weight: 600;
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    color: var(--ink-secondary);
    opacity: 0;
    flex-shrink: 0;
    transition: opacity 100ms var(--ease-snappy), background 100ms var(--ease-snappy);
  }

  .result-row.selected .r-studio-btn,
  .result-row:hover .r-studio-btn {
    opacity: 1;
  }

  .r-studio-btn:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .palette-footer {
    height: 38px;
    padding: 0 14px;
    border-top: 1px solid var(--border);
    background: var(--bg-rail);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    font-size: 11px;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .kbd-hints {
    display: inline-flex;
    align-items: center;
    gap: 12px;
  }

  .kbd-hints span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .footer-right {
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  .theme-mini {
    width: 24px;
    height: 24px;
    border-radius: 5px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--ink-secondary);
  }

  .theme-mini:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .launcher-brand {
    font-size: 10.5px;
    font-weight: 700;
    letter-spacing: 0.05em;
    color: var(--ink-secondary);
  }

  .var-header {
    height: 48px;
    padding: 0 12px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-shrink: 0;
  }

  .back-pill {
    height: 28px;
    padding: 0 9px;
    border-radius: var(--radius-xs);
    background: var(--bg-subtle);
    color: var(--ink-secondary);
    font-size: 12px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .back-pill:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .var-title-wrap {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .var-title {
    font-size: 13.5px;
    font-weight: 700;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .var-count {
    font-size: 11px;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .var-form {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .var-scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 11px;
  }

  .var-item {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .var-item-top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .var-label {
    font-size: 12px;
    font-weight: 600;
    color: var(--ink);
  }

  .var-token {
    font-size: 10.5px;
    font-weight: 600;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--var-soft);
    border: 1px solid var(--var-border);
    color: var(--var-ink);
  }

  .footer-btns {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }
</style>
