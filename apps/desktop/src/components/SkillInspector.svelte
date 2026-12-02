<script lang="ts">
  import Icons from "./Icons.svelte";
  import type { ReplayEventPayload, SkillPackage, SkillStep } from "../types";

  let {
    skill = $bindable(),
    varValues = $bindable(),
    enableHeal = $bindable(),
    exportBarOpen = $bindable(),
    exportRedactText = $bindable(),
    exportBlurScreenshots = $bindable(),
    dirty,
    compiling,
    replaying,
    retranscribing,
    exporting,
    audioSegmentCount,
    thumbnails,
    replayLogs,
    copiedLogs,
    onMarkDirty,
    onRun,
    onCompile,
    onRetranscribe,
    onSave,
    onOpenDir,
    onDelete,
    onExportSkill,
    onToggleSafety,
    onRemoveStep,
    onUpdateTypeText,
    onPromoteVar,
    onCopyLogs,
    onPreviewImage,
  }: {
    skill: SkillPackage;
    varValues: Record<string, string>;
    enableHeal: boolean;
    exportBarOpen: boolean;
    exportRedactText: boolean;
    exportBlurScreenshots: boolean;
    dirty: boolean;
    compiling: boolean;
    replaying: boolean;
    retranscribing: boolean;
    exporting: boolean;
    audioSegmentCount: number;
    thumbnails: Record<string, string>;
    replayLogs: ReplayEventPayload[];
    copiedLogs: boolean;
    onMarkDirty: () => void;
    onRun: (dryRun: boolean) => void;
    onCompile: () => void;
    onRetranscribe: () => void;
    onSave: () => void;
    onOpenDir: () => void;
    onDelete: () => void;
    onExportSkill: () => void;
    onToggleSafety: (idx: number) => void;
    onRemoveStep: (idx: number) => void;
    onUpdateTypeText: (idx: number, nextText: string) => void;
    onPromoteVar: (idx: number) => void;
    onCopyLogs: () => void;
    onPreviewImage: (payload: { src: string; stepNumber: string; caption: string }) => void;
  } = $props();

  function actionBadge(step: SkillStep): { label: string; kind: string } {
    switch (step.action.type) {
      case "click":
        return { label: "点击", kind: "click" };
      case "double_click":
        return { label: "双击", kind: "click" };
      case "type_text":
        return { label: "输入", kind: "type" };
      case "hotkey":
        return { label: step.action.keys.join("+"), kind: "hotkey" };
      case "extract_value":
        return { label: "读屏", kind: "var" };
      default:
        return { label: step.action.type, kind: "click" };
    }
  }
</script>

<div class="inspector">
  <header class="inspector-head">
    <div class="title-block">
      <input
        class="title-input"
        bind:value={skill.name}
        oninput={onMarkDirty}
        aria-label="技能名称"
      />
      <input
        class="desc-input"
        bind:value={skill.description}
        oninput={onMarkDirty}
        aria-label="技能说明"
      />
    </div>

    <div class="action-bar">
      <div class="action-group">
        <button
          class="btn-primary run-cta"
          onclick={() => onRun(false)}
          disabled={replaying || compiling}
        >
          <Icons name="play" size={13} />
          <span>{replaying ? "执行中…" : "运行 Skill"}</span>
        </button>
        <button
          class="btn-secondary"
          onclick={() => onRun(true)}
          disabled={replaying || compiling}
          title="只检测每步定位命中与耗时，不真正点击"
        >
          <Icons name="eye" size={14} />
          <span>预演</span>
        </button>
        {#if dirty}
          <button class="btn-ok" onclick={onSave}>
            <Icons name="save" size={14} />
            <span>保存</span>
          </button>
        {/if}
      </div>

      <span class="bar-sep" aria-hidden="true"></span>

      <div class="action-group">
        <button
          class="btn-secondary"
          onclick={onCompile}
          disabled={compiling || replaying || retranscribing}
          title="用 1 次 LLM 调用抽离变量、提炼步骤并更新 SKILL.md"
        >
          <Icons name="spark" size={14} />
          <span>{compiling ? "编译中…" : "1 次 LLM 编译"}</span>
        </button>
        {#if audioSegmentCount > 0}
          <button
            class="btn-secondary"
            onclick={onRetranscribe}
            disabled={retranscribing || compiling || replaying}
            title={`批量离线转写该技能录制的 ${audioSegmentCount} 段语音并写入时间轴`}
          >
            <Icons name="mic" size={14} />
            <span>{retranscribing ? "转写中…" : "转写录音"}</span>
          </button>
        {/if}
        <button
          class="btn-secondary"
          class:active-toggle={exportBarOpen}
          onclick={() => (exportBarOpen = !exportBarOpen)}
          disabled={exporting || replaying}
          title="打包为隐私脱敏的 .skill 单文件分享包"
        >
          <Icons name="download" size={14} />
          <span>导出 .skill</span>
        </button>
        <button
          class="icon-btn"
          title="打开 Skill 目录（查看 SKILL.md 与截图）"
          onclick={onOpenDir}
        >
          <Icons name="folder" size={15} />
        </button>
        <button class="icon-btn danger" title="删除该 Skill" onclick={onDelete}>
          <Icons name="trash" size={15} />
        </button>
      </div>
    </div>
  </header>

  <div class="run-opts">
    <label class="toggle-opt">
      <input type="checkbox" bind:checked={enableHeal} />
      <span>未命中时启用 Tier 3 视觉模型自愈并写入本地补丁</span>
    </label>
    <span class="hint-text">执行期间双击 <kbd>Esc</kbd> 或鼠标甩左上角可毫秒级物理急停</span>
  </div>

  {#if exportBarOpen}
    <section class="export-strip">
      <div class="export-head">
        <strong>导出隐私脱敏 .skill 分享包</strong>
        <span class="export-note">仅打包 skill.json、SKILL.md 与关键帧截图，自动排除本地 session、语音与 patches</span>
      </div>
      <div class="export-checks">
        <label class="toggle-opt">
          <input type="checkbox" bind:checked={exportRedactText} />
          <span>脱敏敏感文本（路径、API 密钥、手机号、邮箱与自定义脱敏项）</span>
        </label>
        <label class="toggle-opt">
          <input type="checkbox" bind:checked={exportBlurScreenshots} />
          <span>截图焦点隐私马赛克（保留红框周边清晰，模糊其余背景）</span>
        </label>
      </div>
      <div class="export-foot">
        <button
          class="btn-ghost"
          type="button"
          onclick={() => (exportBarOpen = false)}
          disabled={exporting}
        >
          取消
        </button>
        <button
          class="btn-primary"
          type="button"
          onclick={onExportSkill}
          disabled={exporting}
        >
          <Icons name="download" size={14} />
          <span>{exporting ? "正在打包…" : "选择位置并导出 .skill"}</span>
        </button>
      </div>
    </section>
  {/if}

  {#if skill.inputs.length > 0}
    <section class="vars-strip">
      <div class="vars-head">
        <span>运行变量</span>
        <span class="vars-note">改值后直接点击上方「运行 Skill」</span>
      </div>
      <div class="vars-grid">
        {#each skill.inputs as inp (inp.key)}
          <label class="var-item">
            <div class="var-top">
              <span class="var-pill mono">{`{{${inp.key}}}`}</span>
              <span class="var-label">{inp.label}</span>
            </div>
            <input
              type="text"
              bind:value={varValues[inp.key]}
              placeholder={inp.example ?? ""}
            />
          </label>
        {/each}
      </div>
    </section>
  {/if}

  <section class="steps-section">
    <div class="section-label">
      <span>技能步骤（{skill.steps.length}）</span>
      <span class="label-note">点击盾牌切换红灯确认点 · 点击右侧红框截图可放大核验</span>
    </div>

    <div class="timeline-list">
      {#each skill.steps as step, idx (step.id + "-" + idx)}
        {@const badge = actionBadge(step)}
        {@const stepNo = String(idx + 1).padStart(2, "0")}
        {@const isRedlight = step.safety.level === "confirm_before"}
        <div class="timeline-item" class:last={idx === skill.steps.length - 1}>
          <div class="tl-rail" aria-hidden="true">
            <span class="tl-node mono" class:redlight={isRedlight}>{stepNo}</span>
            {#if idx < skill.steps.length - 1}
              <span class="tl-line"></span>
            {/if}
          </div>

          <article class="step-card" class:redlight={isRedlight}>
            <div class="step-main">
              <div class="step-top">
                <span class="act-badge {badge.kind}">{badge.label}</span>
                <input
                  class="intent-input"
                  bind:value={step.intent}
                  oninput={onMarkDirty}
                  aria-label={`第 ${idx + 1} 步意图`}
                />
              </div>

              {#if step.locator}
                <div class="step-sub">
                  <span class="mono proc-name">{step.locator.app.process}</span>
                  {#if step.locator.uia}
                    <span class="sep-dot">·</span>
                    <span>{step.locator.uia.control_type}</span>
                    {#if step.locator.uia.name}
                      <span class="uia-name">「{step.locator.uia.name}」</span>
                    {/if}
                    {#if step.locator.uia.is_blackbox_pane}
                      <span class="sub-tag">视觉定位</span>
                    {/if}
                  {/if}
                  {#if step.locator.visual.ocr_text}
                    <span class="sub-tag ocr">OCR「{step.locator.visual.ocr_text}」</span>
                  {/if}
                </div>
              {/if}

              {#if step.action.type === "type_text"}
                <div class="type-edit-row">
                  <span class="type-edit-label">实际输入</span>
                  <input
                    class="type-edit-input mono"
                    type="text"
                    value={step.action.text}
                    oninput={(e) => onUpdateTypeText(idx, e.currentTarget.value)}
                    placeholder="直接填写要输入的文字（如需每次运行改值，请点右侧「设为变量」）"
                    aria-label="实际输入文本"
                  />
                  {#if !/^\{\{[^}]+\}\}$/.test(step.action.text.trim())}
                    <button
                      class="var-promote-btn"
                      type="button"
                      title="将此文本转为运行变量，每次运行时可填不同内容"
                      onclick={() => onPromoteVar(idx)}
                    >
                      设为变量
                    </button>
                  {/if}
                </div>
              {/if}

              {#if step.spoken_note}
                <div class="spoken-note">
                  <Icons name="mic" size={12} />
                  <span>“{step.spoken_note}”</span>
                </div>
              {/if}

              {#if step.safety.level === "confirm_before"}
                <div class="safety-note">
                  <Icons name="shield" size={12} />
                  <span>红灯确认：{step.safety.reason}</span>
                </div>
              {/if}
            </div>

            {#if thumbnails[step.id]}
              <button
                type="button"
                class="thumb-btn"
                title="点击放大查看红框关键帧"
                onclick={() =>
                  onPreviewImage({
                    src: thumbnails[step.id],
                    stepNumber: stepNo,
                    caption: step.intent,
                  })}
              >
                <img class="step-thumb" src={thumbnails[step.id]} alt={step.intent} />
                <span class="thumb-zoom" aria-hidden="true">
                  <Icons name="zoom" size={13} />
                </span>
              </button>
            {/if}

            <div class="step-tools">
              <button
                class="icon-btn"
                class:shield-on={isRedlight}
                title={isRedlight ? "取消红灯确认" : "设为红灯确认点"}
                onclick={() => onToggleSafety(idx)}
              >
                <Icons name="shield" size={14} />
              </button>
              <button
                class="icon-btn danger"
                title="移除该步骤"
                onclick={() => onRemoveStep(idx)}
              >
                <Icons name="trash" size={14} />
              </button>
            </div>
          </article>
        </div>
      {/each}
    </div>
  </section>

  {#if replayLogs.length > 0}
    <section class="log-section">
      <div class="section-label">
        <span>最近运行记录（{replayLogs.length} 条）</span>
        <button class="copy-log-btn" type="button" onclick={onCopyLogs}>
          <Icons name={copiedLogs ? "check" : "copy"} size={13} />
          <span>{copiedLogs ? "已复制" : "复制日志"}</span>
        </button>
      </div>
      <div class="log-table mono">
        {#each replayLogs as row, i (i)}
          <div class="log-row">
            <span class="log-id">{row.step_id}</span>
            <span
              class="log-tier"
              class:miss={row.tier === "Miss" || row.tier === "NeedsTier3" || row.tier === "已跳过"}
            >
              {row.tier}
            </span>
            <span class="log-ms">{row.latency_ms} ms</span>
            <span class="log-detail">{row.detail}</span>
          </div>
        {/each}
      </div>
    </section>
  {/if}
</div>

<style>
  .inspector {
    max-width: 980px;
    width: 100%;
    margin: 0 auto;
    display: flex;
    flex-direction: column;
    gap: 20px;
  }

  .inspector-head {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .title-block {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .title-input {
    border: 1px solid transparent;
    background: transparent;
    padding: 3px 8px;
    margin-left: -8px;
    font-size: 22px;
    font-weight: 700;
    letter-spacing: -0.025em;
    color: var(--ink);
  }

  .desc-input {
    border: 1px solid transparent;
    background: transparent;
    padding: 3px 8px;
    margin-left: -8px;
    font-size: 13.5px;
    color: var(--ink-secondary);
  }

  .title-input:hover,
  .desc-input:hover {
    border-color: var(--border);
    background: var(--bg-surface);
  }

  .action-bar {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .action-group {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }

  .run-cta {
    padding: 8px 16px;
  }

  .bar-sep {
    width: 1px;
    height: 22px;
    background: var(--border-strong);
  }

  .run-opts {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    padding: 10px 14px;
    border-radius: 10px;
    background: var(--bg-surface);
    border: 1px solid var(--border);
    font-size: 12.5px;
    color: var(--ink-secondary);
  }

  .toggle-opt {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    cursor: pointer;
    color: var(--ink);
  }

  .toggle-opt input {
    margin: 0;
    accent-color: var(--ink);
  }

  .hint-text {
    color: var(--ink-muted);
    font-size: 12px;
  }

  .export-strip {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 15px 18px;
    border-radius: var(--radius);
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
  }

  .export-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    font-size: 13px;
  }

  .export-note {
    font-size: 12px;
    color: var(--ink-muted);
  }

  .export-checks {
    display: flex;
    flex-direction: column;
    gap: 8px;
    font-size: 12.5px;
  }

  .export-foot {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
  }

  .vars-strip {
    background: var(--var-soft);
    border: 1px solid var(--var-border);
    border-radius: var(--radius);
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 11px;
  }

  .vars-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 10px;
    font-size: 12.5px;
    font-weight: 700;
    color: var(--var-ink);
  }

  .vars-note {
    font-weight: 500;
    font-size: 12px;
    color: var(--var-blue);
  }

  .vars-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(230px, 1fr));
    gap: 12px;
  }

  .var-item {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .var-top {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }

  .var-pill {
    font-size: 11px;
    font-weight: 600;
    color: var(--var-ink);
    background: #ffffff;
    padding: 1px 6px;
    border-radius: 5px;
    border: 1px solid var(--var-border);
  }

  .var-label {
    font-size: 12px;
    font-weight: 500;
    color: var(--var-ink);
  }

  .section-label {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
    font-size: 12.5px;
    font-weight: 700;
    color: var(--ink-secondary);
    margin-bottom: 12px;
  }

  .label-note {
    font-weight: 400;
    font-size: 12px;
    color: var(--ink-muted);
  }

  .timeline-list {
    display: flex;
    flex-direction: column;
  }

  .timeline-item {
    display: flex;
    align-items: stretch;
    gap: 14px;
  }

  .tl-rail {
    display: flex;
    flex-direction: column;
    align-items: center;
    width: 28px;
    flex-shrink: 0;
    padding-top: 13px;
  }

  .tl-node {
    width: 26px;
    height: 26px;
    border-radius: 99px;
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    color: var(--ink-secondary);
    font-size: 11px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    transition: background 150ms var(--ease-out), border-color 150ms var(--ease-out),
      color 150ms var(--ease-out);
  }

  .tl-node.redlight {
    background: var(--danger);
    border-color: var(--danger);
    color: #ffffff;
  }

  .tl-line {
    width: 1px;
    flex: 1;
    background: var(--border-strong);
    margin: 5px 0;
  }

  .step-card {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 13px 15px;
    margin-bottom: 10px;
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    transition: border-color 150ms var(--ease-out);
  }

  .timeline-item.last .step-card {
    margin-bottom: 0;
  }

  .step-card:hover {
    border-color: var(--border-strong);
  }

  .step-card.redlight {
    border-color: var(--danger-border);
    background: #fffafa;
  }

  .step-main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .step-top {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .act-badge {
    font-size: 11px;
    font-weight: 700;
    padding: 2px 8px;
    border-radius: 6px;
    background: var(--bg-subtle);
    color: var(--ink);
    flex-shrink: 0;
  }

  .act-badge.type {
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .act-badge.hotkey {
    background: #f3eefe;
    color: #5b21b6;
  }

  .intent-input {
    flex: 1;
    min-width: 0;
    border: 1px solid transparent;
    background: transparent;
    padding: 3px 6px;
    font-weight: 600;
    font-size: 13.5px;
    color: var(--ink);
  }

  .intent-input:hover {
    border-color: var(--border);
    background: var(--bg-canvas);
  }

  .step-sub {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 12px;
    color: var(--ink-muted);
    padding-left: 2px;
  }

  .proc-name {
    color: var(--ink-secondary);
    font-weight: 500;
  }

  .sep-dot {
    opacity: 0.6;
  }

  .uia-name {
    color: var(--ink-secondary);
  }

  .sub-tag {
    background: var(--warn-soft);
    color: var(--warn-ink);
    padding: 1px 6px;
    border-radius: 5px;
    font-size: 11px;
    font-weight: 600;
  }

  .sub-tag.ocr {
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .type-edit-row {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 2px;
  }

  .type-edit-label {
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .type-edit-input {
    flex: 1;
    min-width: 0;
    padding: 5px 9px;
    font-size: 12.5px;
    border-radius: var(--radius-xs);
    border: 1px solid var(--border-strong);
    background: var(--bg-canvas);
    color: var(--ink);
  }

  .type-edit-input:focus {
    background: var(--bg-surface);
  }

  .var-promote-btn {
    padding: 5px 10px;
    border-radius: var(--radius-xs);
    background: var(--var-soft);
    border: 1px solid var(--var-border);
    color: var(--var-ink);
    font-size: 11.5px;
    font-weight: 600;
    flex-shrink: 0;
    transition: background 140ms var(--ease-out);
  }

  .var-promote-btn:hover {
    background: #dce8ff;
  }

  .spoken-note {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    align-self: flex-start;
    padding: 4px 9px;
    border-radius: var(--radius-xs);
    background: var(--var-soft);
    color: var(--var-ink);
    font-size: 12px;
    font-weight: 500;
  }

  .safety-note {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 12px;
    color: var(--danger);
    font-weight: 600;
  }

  .thumb-btn {
    position: relative;
    padding: 0;
    border-radius: 8px;
    overflow: hidden;
    flex-shrink: 0;
    border: 1px solid var(--border);
    display: block;
  }

  .step-thumb {
    width: 124px;
    height: 70px;
    object-fit: cover;
    display: block;
    transition: transform 180ms var(--ease-out);
  }

  .thumb-zoom {
    position: absolute;
    inset: 0;
    background: rgba(25, 24, 21, 0.36);
    color: #ffffff;
    display: flex;
    align-items: center;
    justify-content: center;
    opacity: 0;
    transition: opacity 150ms var(--ease-out);
  }

  .thumb-btn:hover .thumb-zoom,
  .thumb-btn:focus-visible .thumb-zoom {
    opacity: 1;
  }

  .thumb-btn:hover .step-thumb {
    transform: scale(1.03);
  }

  .step-tools {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-shrink: 0;
  }

  .log-section {
    margin-top: 4px;
  }

  .log-table {
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 10px 14px;
    display: flex;
    flex-direction: column;
    gap: 7px;
    font-size: 12px;
  }

  .log-row {
    display: grid;
    grid-template-columns: 68px 118px 66px 1fr;
    gap: 10px;
    align-items: start;
    padding: 2px 0;
  }

  .log-row + .log-row {
    border-top: 1px solid var(--bg-subtle);
    padding-top: 6px;
  }

  .log-id {
    color: var(--ink-muted);
  }

  .log-tier {
    font-weight: 600;
    color: var(--safe);
  }

  .log-tier.miss {
    color: var(--danger);
  }

  .log-ms {
    color: var(--ink-secondary);
    text-align: right;
  }

  .log-detail {
    color: var(--ink);
    white-space: pre-wrap;
    word-break: break-word;
    user-select: text;
    -webkit-user-select: text;
  }

  .copy-log-btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 4px 10px;
    border-radius: var(--radius-xs);
    border: 1px solid var(--border-strong);
    background: var(--bg-surface);
    color: var(--ink-secondary);
    font-size: 12px;
    font-weight: 500;
    transition: background 140ms var(--ease-out), color 140ms var(--ease-out);
  }

  .copy-log-btn:hover {
    color: var(--ink);
    background: var(--bg-subtle);
  }
</style>
