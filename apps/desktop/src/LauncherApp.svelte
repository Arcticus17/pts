<script lang="ts">
  import { onMount, tick } from "svelte";
  import { ptsBridge } from "./bridge";
  import Icons from "./components/Icons.svelte";
  import type { SkillPackage, SkillSummary } from "./types";

  type PaletteRow =
    | { kind: "skill"; skill: SkillSummary }
    | { kind: "action"; id: "record" | "studio"; title: string; subtitle: string };

  let skills = $state<SkillSummary[]>([]);
  let query = $state("");
  let activeIndex = $state(0);
  let activeSkill = $state<{ summary: SkillSummary; pkg: SkillPackage } | null>(null);
  let varValues = $state<Record<string, string>>({});
  let busy = $state(false);
  let errText = $state<string | null>(null);
  let searchEl = $state<HTMLInputElement | null>(null);
  let firstVarEl = $state<HTMLInputElement | null>(null);

  const rows = $derived.by<PaletteRow[]>(() => {
    const q = query.trim().toLowerCase();
    const matchedSkills = q
      ? skills.filter(
          (s) =>
            s.name.toLowerCase().includes(q) ||
            s.description.toLowerCase().includes(q) ||
            s.id.toLowerCase().includes(q),
        )
      : skills;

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
        subtitle: "隐藏工作台并进入顶部悬浮 HUD 边操作边说",
      });
    }
    if (matchStudio) {
      out.push({
        kind: "action",
        id: "studio",
        title: "打开 PTS 主工作台",
        subtitle: "编辑步骤、编译变量、查看截图与配置 MCP",
      });
    }
    return out;
  });

  $effect(() => {
    if (activeIndex >= rows.length) {
      activeIndex = Math.max(0, rows.length - 1);
    }
  });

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
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      if (rows.length > 0) {
        activeIndex = (activeIndex - 1 + rows.length) % rows.length;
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
    let unOpen: (() => void) | null = null;
    void (async () => {
      await refreshAndReset();
      unOpen = await ptsBridge.onLauncherOpened(() => {
        void refreshAndReset();
      });
    })();
    return () => {
      unOpen?.();
    };
  });
</script>

<svelte:window onkeydown={handleWindowKeydown} />

<div class="palette-wrap">
  <div class="palette-card">
    {#if activeSkill}
      <header class="var-head" data-tauri-drag-region>
        <button
          type="button"
          class="back-btn"
          onclick={() => {
            activeSkill = null;
            errText = null;
            void tick().then(() => searchEl?.focus());
          }}
        >
          <Icons name="arrow-left" size={14} />
          <span>返回</span>
        </button>
        <div class="var-title-group" data-tauri-drag-region>
          <span class="var-title">{activeSkill.pkg.name}</span>
          <span class="var-meta tabular">{activeSkill.pkg.steps.length} 步</span>
        </div>
        <button
          type="button"
          class="icon-btn"
          title="在主工作台打开"
          onclick={() => activeSkill && ptsBridge.openMainWindow(activeSkill.summary.dir_path)}
        >
          <Icons name="external" size={14} />
        </button>
      </header>

      {#if errText}
        <div class="err-strip">{errText}</div>
      {/if}

      <form
        class="var-form"
        onsubmit={(e) => {
          e.preventDefault();
          void runActiveSkill(false);
        }}
      >
        <div class="var-fields">
          {#each activeSkill.pkg.inputs as inp, idx (inp.key)}
            <label class="var-field">
              <div class="var-label-row">
                <span class="var-label">{inp.label || inp.key}</span>
                <span class="var-key mono">{inp.key}</span>
              </div>
              {#if idx === 0}
                <input
                  bind:this={firstVarEl}
                  type="text"
                  bind:value={varValues[inp.key]}
                  placeholder={inp.example || `输入 ${inp.label || inp.key}`}
                />
              {:else}
                <input
                  type="text"
                  bind:value={varValues[inp.key]}
                  placeholder={inp.example || `输入 ${inp.label || inp.key}`}
                />
              {/if}
            </label>
          {/each}
        </div>

        <footer class="var-foot">
          <button
            type="button"
            class="btn-ghost"
            onclick={() => activeSkill && ptsBridge.openMainWindow(activeSkill.summary.dir_path)}
          >
            打开工作台
          </button>
          <div class="var-foot-right">
            <button
              type="button"
              class="btn-secondary"
              disabled={busy}
              onclick={() => runActiveSkill(true)}
            >
              <Icons name="eye" size={13} />
              <span>预演定位</span>
            </button>
            <button type="submit" class="btn-primary" disabled={busy}>
              <Icons name="play" size={12} />
              <span>立即运行</span>
            </button>
          </div>
        </footer>
      </form>
    {:else}
      <div class="search-head" data-tauri-drag-region>
        <span class="search-ico" aria-hidden="true">
          <Icons name="search" size={17} />
        </span>
        <input
          bind:this={searchEl}
          class="palette-input"
          type="text"
          bind:value={query}
          placeholder="搜索技能并按 Enter 直接运行…"
          aria-label="快速启动技能"
        />
        <span class="esc-pill"><kbd>Esc</kbd></span>
      </div>

      {#if errText}
        <div class="err-strip">{errText}</div>
      {/if}

      <div class="row-list" role="listbox" aria-label="可执行技能与命令">
        {#if rows.length === 0}
          <div class="empty-note">未找到匹配的技能。按 Esc 关闭，或清空关键字查看快捷操作。</div>
        {:else}
          {#each rows as row, idx (row.kind === "skill" ? row.skill.dir_path : row.id)}
            <div
              role="option"
              tabindex="-1"
              aria-selected={idx === activeIndex}
              class="row-item"
              class:selected={idx === activeIndex}
              onmouseenter={() => (activeIndex = idx)}
              onclick={() => triggerRow(row, false)}
              onkeydown={(e) => {
                if (e.key === "Enter") void triggerRow(row, false);
              }}
            >
              {#if row.kind === "skill"}
                <div class="row-icon skill-ico">
                  <Icons name="play" size={11} />
                </div>
                <div class="row-main">
                  <div class="row-top">
                    <span class="row-name">{row.skill.name}</span>
                    <span class="row-steps tabular">{row.skill.step_count} 步</span>
                    {#if row.skill.input_count > 0}
                      <span class="row-var">{row.skill.input_count} 变量</span>
                    {/if}
                  </div>
                  <div class="row-desc">{row.skill.description || row.skill.id}</div>
                </div>
                <button
                  type="button"
                  class="row-edit-btn"
                  title="在主工作台打开编辑 (Ctrl+Enter)"
                  onclick={(e) => {
                    e.stopPropagation();
                    void ptsBridge.openMainWindow(row.skill.dir_path);
                  }}
                >
                  工作台
                </button>
              {:else}
                <div class="row-icon" class:rec-ico={row.id === "record"}>
                  <Icons name={row.id === "record" ? "record" : "external"} size={12} />
                </div>
                <div class="row-main">
                  <div class="row-top">
                    <span class="row-name">{row.title}</span>
                  </div>
                  <div class="row-desc">{row.subtitle}</div>
                </div>
              {/if}
            </div>
          {/each}
        {/if}
      </div>

      <footer class="palette-foot">
        <div class="hints">
          <span><kbd>↑</kbd><kbd>↓</kbd> 选择</span>
          <span><kbd>↵</kbd> 运行</span>
          <span><kbd>Ctrl+↵</kbd> 编辑</span>
        </div>
        <span class="brand-tag">PTS Quick Launcher</span>
      </footer>
    {/if}
  </div>
</div>

<style>
  .palette-wrap {
    height: 100vh;
    padding: 10px 12px 14px;
    display: flex;
    flex-direction: column;
  }

  .palette-card {
    flex: 1;
    min-height: 0;
    background: var(--bg-canvas);
    border: 1px solid var(--border-strong);
    border-radius: 14px;
    box-shadow: 0 18px 42px -10px rgba(25, 24, 21, 0.28), 0 4px 12px rgba(25, 24, 21, 0.1);
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .search-head {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 14px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border);
  }

  .search-ico {
    display: inline-flex;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .palette-input {
    flex: 1;
    border: none;
    background: transparent;
    padding: 4px 0;
    font-size: 15px;
    font-weight: 500;
    color: var(--ink);
    box-shadow: none;
  }

  .palette-input:focus {
    outline: none;
    box-shadow: none;
  }

  .esc-pill {
    flex-shrink: 0;
  }

  .err-strip {
    padding: 8px 14px;
    background: var(--danger-soft);
    border-bottom: 1px solid var(--danger-border);
    color: var(--danger-ink);
    font-size: 12px;
    word-break: break-word;
    user-select: text;
  }

  .row-list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 8px;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .empty-note {
    padding: 28px 16px;
    text-align: center;
    font-size: 13px;
    color: var(--ink-muted);
  }

  .row-item {
    display: flex;
    align-items: center;
    gap: 11px;
    padding: 9px 11px;
    border-radius: 9px;
    border: 1px solid transparent;
    cursor: pointer;
    transition: background 110ms var(--ease-out), border-color 110ms var(--ease-out);
  }

  .row-item.selected {
    background: var(--bg-surface);
    border-color: var(--border-strong);
  }

  .row-icon {
    width: 28px;
    height: 28px;
    border-radius: 7px;
    background: var(--bg-subtle);
    color: var(--ink-secondary);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .row-item.selected .row-icon.skill-ico {
    background: var(--ink);
    color: #ffffff;
  }

  .row-icon.rec-ico {
    background: var(--rec-soft);
    color: var(--rec);
  }

  .row-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .row-top {
    display: flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .row-name {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .row-steps {
    font-size: 11px;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .row-var {
    font-size: 11px;
    font-weight: 600;
    padding: 0 6px;
    border-radius: 4px;
    background: var(--var-soft);
    color: var(--var-ink);
    flex-shrink: 0;
  }

  .row-desc {
    font-size: 12px;
    color: var(--ink-muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .row-edit-btn {
    padding: 4px 8px;
    border-radius: 6px;
    font-size: 11.5px;
    font-weight: 500;
    color: var(--ink-secondary);
    background: var(--bg-subtle);
    flex-shrink: 0;
    opacity: 0;
    transition: opacity 110ms var(--ease-out), background 110ms var(--ease-out);
  }

  .row-item.selected .row-edit-btn,
  .row-item:hover .row-edit-btn {
    opacity: 1;
  }

  .row-edit-btn:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .palette-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 14px;
    border-top: 1px solid var(--border);
    background: var(--bg-rail);
    font-size: 11.5px;
    color: var(--ink-muted);
  }

  .hints {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .hints span {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .brand-tag {
    font-weight: 600;
    color: var(--ink-secondary);
    letter-spacing: -0.01em;
  }

  .var-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 11px 14px;
    background: var(--bg-surface);
    border-bottom: 1px solid var(--border);
  }

  .back-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 5px 9px;
    border-radius: var(--radius-xs);
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-secondary);
    background: var(--bg-subtle);
  }

  .back-btn:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .var-title-group {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: baseline;
    gap: 8px;
  }

  .var-title {
    font-size: 14px;
    font-weight: 700;
    color: var(--ink);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .var-meta {
    font-size: 11.5px;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .var-form {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .var-fields {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .var-field {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .var-label-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .var-label {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink);
  }

  .var-key {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .var-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    padding: 10px 14px;
    border-top: 1px solid var(--border);
    background: var(--bg-rail);
  }

  .var-foot-right {
    display: flex;
    align-items: center;
    gap: 8px;
  }
</style>
