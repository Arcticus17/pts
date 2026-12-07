<script lang="ts">
  import Icons from "./Icons.svelte";
  import type { ReplayEventPayload, SkillPackage } from "../types";

  let {
    skill,
    varValues = $bindable(),
    enableHeal = $bindable(),
    replaying,
    compiling,
    replayLogs,
    workflowOutputs,
    copiedLogs,
    onRun,
    onAbort,
    onCopyLogs,
    onClearLogs,
    onSelectNode,
    onCollapse,
  }: {
    skill: SkillPackage;
    varValues: Record<string, string>;
    enableHeal: boolean;
    replaying: boolean;
    compiling: boolean;
    replayLogs: ReplayEventPayload[];
    workflowOutputs: Record<string, unknown> | null;
    copiedLogs: boolean;
    onRun: (dryRun: boolean) => void;
    onAbort: () => void;
    onCopyLogs: () => void;
    onClearLogs: () => void;
    onSelectNode: (nodeId: string) => void;
    onCollapse: () => void;
  } = $props();

  let consoleExpanded = $state(false);

  const totalLatencyMs = $derived(replayLogs.reduce((acc, r) => acc + (r.latency_ms || 0), 0));
  const missCount = $derived(
    replayLogs.filter((r) => r.tier === "Miss" || r.tier === "NeedsTier3" || r.tier === "已跳过")
      .length,
  );

  function resetVarDefault(key: string) {
    const def = skill.inputs.find((i) => i.key === key);
    if (!def) return;
    varValues = { ...varValues, [key]: def.default_value ?? def.example ?? "" };
  }
</script>

<aside class="run-inspector" aria-label="运行参数与实时控制台">
  <header class="ins-top">
    <div class="ins-title">
      <Icons name="sliders" size={14} />
      <span>运行检查器</span>
    </div>
    <button
      type="button"
      class="icon-btn small"
      onclick={onCollapse}
      aria-label="收起右侧检查器 (Ctrl+B)"
      title="收起右侧检查器 (Ctrl+B)"
    >
      <Icons name="panel-right" size={14} />
    </button>
  </header>

  {#if !consoleExpanded}
    <section class="params-pane" aria-label="运行变量与回放策略">
      <div class="pane-head">
        <div class="pane-label">
          <Icons name="variable" size={13} />
          <span>运行变量</span>
          <span class="count-pill mono">{skill.inputs.length}</span>
        </div>
        {#if skill.inputs.length > 0}
          <span class="pane-hint">填值后点运行即时生效</span>
        {/if}
      </div>

      {#if skill.inputs.length === 0}
        <div class="vars-empty">
          <p>当前技能无动态变量（固定参数回放）</p>
          <span>可在任意「输入」步骤点击<strong>设为变量</strong>，或使用<strong>1 次 LLM 编译</strong>自动提炼。</span>
        </div>
      {:else}
        <div class="vars-list">
          {#each skill.inputs as inp (inp.key)}
            {@const fallback = inp.default_value ?? inp.example ?? ""}
            <div class="var-card">
              <div class="var-card-head">
                <label class="var-name" for={`inspector-var-${inp.key}`}>
                  {inp.label || inp.key}
                </label>
                <div class="var-badges">
                  <span class="var-token mono">{`{{${inp.key}}}`}</span>
                  {#if fallback && varValues[inp.key] !== fallback}
                    <button
                      type="button"
                      class="var-reset"
                      onclick={() => resetVarDefault(inp.key)}
                      title="恢复默认值"
                    >
                      重置
                    </button>
                  {/if}
                </div>
              </div>
              <input
                id={`inspector-var-${inp.key}`}
                type="text"
                bind:value={varValues[inp.key]}
                placeholder={inp.example ? `示例：${inp.example}` : `填写 ${inp.label || inp.key}`}
              />
            </div>
          {/each}
        </div>
      {/if}

      <div class="strategy-box">
        <label class="heal-row">
          <input type="checkbox" bind:checked={enableHeal} />
          <div class="heal-copy">
            <strong>Tier 3 视觉自愈补丁</strong>
            <span>定位未命中时调用视觉模型修复并写入本地 patches</span>
          </div>
        </label>

        <div class="quick-run-row">
          {#if replaying}
            <button type="button" class="btn-danger full-btn" onclick={onAbort}>
              <Icons name="stop" size={12} />
              <span>立即中止执行</span>
            </button>
          {:else}
            <button
              type="button"
              class="btn-accent run-main-btn"
              disabled={compiling}
              onclick={() => onRun(false)}
            >
              <Icons name="play" size={12} />
              <span>运行技能</span>
            </button>
            <button
              type="button"
              class="btn-secondary"
              disabled={compiling}
              onclick={() => onRun(true)}
              title="仅检测每一步控件命中与耗时，不真实执行点击或输入"
            >
              <Icons name="eye" size={13} />
              <span>预演</span>
            </button>
          {/if}
        </div>

        <div class="estop-note">
          <span>物理急停：<kbd>Esc</kbd> 双击 或 鼠标甩至屏幕左上角</span>
        </div>
      </div>
    </section>
  {/if}

  <section class="console-pane" class:expanded={consoleExpanded} aria-label="实时运行控制台">
    <div class="console-head">
      <div class="console-title">
        <span class="status-led" class:live={replaying} class:err={missCount > 0 && !replaying}></span>
        <Icons name="terminal" size={13} />
        <span>运行控制台</span>
        {#if replayLogs.length > 0}
          <span class="count-pill mono">{replayLogs.length}</span>
        {/if}
      </div>

      <div class="console-tools">
        {#if replayLogs.length > 0}
          <button
            type="button"
            class="console-btn"
            onclick={onCopyLogs}
            title="复制完整运行日志"
          >
            <Icons name={copiedLogs ? "check" : "copy"} size={12} />
            <span>{copiedLogs ? "已复制" : "一键复制日志"}</span>
          </button>
          {#if !replaying}
            <button
              type="button"
              class="icon-btn tiny"
              onclick={onClearLogs}
              aria-label="清空日志"
              title="清空当前日志视图"
            >
              <Icons name="trash" size={12} />
            </button>
          {/if}
        {/if}
        <button
          type="button"
          class="icon-btn tiny"
          onclick={() => (consoleExpanded = !consoleExpanded)}
          aria-label={consoleExpanded ? "还原分栏高度" : "最大化运行控制台"}
          title={consoleExpanded ? "还原分栏高度" : "展开全高控制台"}
        >
          <Icons name={consoleExpanded ? "chevron-down" : "external"} size={12} />
        </button>
      </div>
    </div>

    {#if replayLogs.length > 0}
      <div class="console-summary mono">
        <span>状态：{replaying ? "执行中…" : "已结束"}</span>
        <span>·</span>
        <span>累计：{totalLatencyMs} ms</span>
        {#if missCount > 0}
          <span>·</span>
          <span class="miss-stat">未命中/跳过：{missCount}</span>
        {/if}
      </div>
    {/if}

    <div class="console-stream mono" aria-live="polite">
      {#if workflowOutputs && Object.keys(workflowOutputs).length > 0}
        <div class="wf-out-card">
          <div class="wf-out-head">工作流输出 (End Outputs)</div>
          <pre class="wf-out-json">{JSON.stringify(workflowOutputs, null, 2)}</pre>
        </div>
      {/if}
      {#if replayLogs.length === 0}
        <div class="console-empty">
          {#if replaying}
            <span class="running-pulse">正在初始化回放引擎并定位首步窗口…</span>
          {:else}
            <span>暂无运行记录。点击「运行技能」或「预演」后，每一步命中层级（UIA / NCC / OCR）、置信度与真实耗时将实时输出于此。</span>
          {/if}
        </div>
      {:else}
        {#each replayLogs as row, i (i)}
          {@const isMiss =
            row.tier === "Miss" || row.tier === "NeedsTier3" || row.tier === "已跳过" || row.tier === "Failed"}
          <button
            type="button"
            class="log-entry log-btn"
            class:miss={isMiss}
            onclick={() => row.step_id && onSelectNode(row.step_id)}
            title={row.step_id ? `点击查看节点 ${row.step_id} 属性与 I/O 快照` : ""}
          >
            <div class="log-meta">
              <span class="log-step">{row.step_id || `#${row.step_index}`}</span>
              <span class="log-tier" class:miss={isMiss}>{row.tier}</span>
              <span class="log-conf">conf {row.confidence.toFixed(2)}</span>
              <span class="log-ms">{row.latency_ms} ms</span>
            </div>
            <div class="log-detail">{row.detail}</div>
          </button>
        {/each}
      {/if}
    </div>
  </section>
</aside>

<style>
  .run-inspector {
    background: var(--bg-rail);
    border-left: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    height: 100%;
    overflow: hidden;
  }

  .ins-top {
    height: 44px;
    padding: 0 10px 0 14px;
    border-bottom: 1px solid var(--border);
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-shrink: 0;
  }

  .ins-title {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-size: 12.5px;
    font-weight: 700;
    color: var(--ink);
  }

  .icon-btn.small {
    width: 26px;
    height: 26px;
  }

  .icon-btn.tiny {
    width: 24px;
    height: 24px;
  }

  .params-pane {
    padding: 12px 12px 10px;
    border-bottom: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 10px;
    max-height: 56%;
    min-height: 0;
    flex-shrink: 0;
  }

  .pane-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }

  .pane-label {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink);
  }

  .pane-hint {
    font-size: 11px;
    color: var(--ink-muted);
  }

  .count-pill {
    padding: 0 5px;
    border-radius: 99px;
    background: var(--bg-subtle);
    border: 1px solid var(--border);
    color: var(--ink-secondary);
    font-size: 10.5px;
    font-weight: 600;
  }

  .vars-empty {
    padding: 10px 11px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    border: 1px dashed var(--border-strong);
    display: flex;
    flex-direction: column;
    gap: 3px;
  }

  .vars-empty p {
    margin: 0;
    font-size: 12px;
    font-weight: 600;
    color: var(--ink);
  }

  .vars-empty span {
    font-size: 11.5px;
    line-height: 1.48;
    color: var(--ink-muted);
  }

  .vars-list {
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-right: 2px;
    min-height: 0;
  }

  .var-card {
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 8px 9px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .var-card-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex-wrap: wrap;
  }

  .var-name {
    font-size: 12px;
    font-weight: 600;
    color: var(--ink);
  }

  .var-badges {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .var-token {
    font-size: 10.5px;
    font-weight: 600;
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--var-soft);
    border: 1px solid var(--var-border);
    color: var(--var-ink);
  }

  .var-reset {
    font-size: 11px;
    color: var(--accent);
    font-weight: 600;
  }

  .var-reset:hover {
    text-decoration: underline;
  }

  .var-card input {
    padding: 5px 8px;
    font-size: 12.5px;
  }

  .strategy-box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 4px;
  }

  .heal-row {
    display: flex;
    align-items: flex-start;
    gap: 8px;
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    border: 1px solid var(--border);
    cursor: pointer;
  }

  .heal-row input {
    margin: 2px 0 0;
    accent-color: var(--accent);
  }

  .heal-copy {
    display: flex;
    flex-direction: column;
    gap: 1px;
    min-width: 0;
  }

  .heal-copy strong {
    font-size: 12px;
    font-weight: 600;
    color: var(--ink);
  }

  .heal-copy span {
    font-size: 11px;
    line-height: 1.4;
    color: var(--ink-muted);
  }

  .quick-run-row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .run-main-btn {
    flex: 1;
  }

  .full-btn {
    width: 100%;
  }

  .estop-note {
    font-size: 11px;
    color: var(--ink-muted);
    text-align: center;
  }

  .console-pane {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    background: var(--bg-canvas);
  }

  .console-pane.expanded {
    flex: 1;
  }

  .console-head {
    padding: 8px 10px 8px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-rail);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    flex-shrink: 0;
  }

  .console-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-size: 12px;
    font-weight: 700;
    color: var(--ink);
  }

  .status-led {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--border-strong);
  }

  .status-led.live {
    background: var(--safe);
    animation: consolePulse 1.1s ease-in-out infinite;
  }

  .status-led.err {
    background: var(--danger);
  }

  @keyframes consolePulse {
    0%,
    100% {
      opacity: 1;
    }
    50% {
      opacity: 0.35;
    }
  }

  .console-tools {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .console-btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 8px;
    border-radius: 5px;
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    color: var(--ink-secondary);
    font-size: 11px;
    font-weight: 600;
    transition: background 120ms var(--ease-snappy), color 120ms var(--ease-snappy);
  }

  .console-btn:hover {
    background: var(--bg-hover);
    color: var(--ink);
  }

  .console-summary {
    padding: 5px 12px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-surface);
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 11px;
    color: var(--ink-secondary);
    flex-shrink: 0;
  }

  .miss-stat {
    color: var(--danger);
    font-weight: 600;
  }

  .console-stream {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 10px;
    display: flex;
    flex-direction: column;
    gap: 7px;
    user-select: text;
  }

  .console-empty {
    padding: 14px 8px;
    font-family: var(--font-sans);
    font-size: 12px;
    line-height: 1.58;
    color: var(--ink-muted);
  }

  .running-pulse {
    color: var(--safe);
    font-weight: 600;
  }

  .log-entry {
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background: var(--bg-surface);
    border: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 4px;
    user-select: text;
  }

  .log-btn {
    width: 100%;
    text-align: left;
    cursor: pointer;
    font-family: inherit;
  }

  .log-btn:hover {
    border-color: var(--accent);
  }

  .wf-out-card {
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background: var(--safe-soft);
    border: 1px solid var(--safe-border);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .wf-out-head {
    font-size: 11px;
    font-weight: 700;
    color: var(--safe-ink);
  }

  .wf-out-json {
    margin: 0;
    font-size: 11px;
    line-height: 1.45;
    color: var(--ink);
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
  }

  .log-entry.miss {
    border-color: var(--danger-border);
    background: var(--danger-soft);
  }

  .log-meta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 11px;
  }

  .log-step {
    font-weight: 700;
    color: var(--ink);
  }

  .log-tier {
    padding: 0 5px;
    border-radius: 4px;
    background: var(--safe-soft);
    color: var(--safe-ink);
    font-weight: 600;
  }

  .log-tier.miss {
    background: var(--danger);
    color: #ffffff;
  }

  .log-conf {
    color: var(--ink-muted);
  }

  .log-ms {
    margin-left: auto;
    color: var(--ink-secondary);
    font-weight: 600;
  }

  /* Strict Guardrail 1.3: Full wrapping & selectable text, never ellipsis-truncated */
  .log-detail {
    font-size: 11.5px;
    line-height: 1.5;
    color: var(--ink-secondary);
    white-space: pre-wrap;
    word-break: break-word;
    overflow-wrap: anywhere;
    user-select: text;
  }

  .log-entry.miss .log-detail {
    color: var(--danger-ink);
  }
</style>
