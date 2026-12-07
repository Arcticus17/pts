<script lang="ts">
  import Icons from "./Icons.svelte";
  import WorkflowCanvas from "./WorkflowCanvas.svelte";
  import { ensureSkillWorkflow } from "../workflowUtils";
  import type {
    NodeRunState,
    PatchSummary,
    ReplayEventPayload,
    SkillPackage,
    SkillStep,
    WorkflowGraph,
  } from "../types";

  type StepFilter = "all" | "type" | "click" | "hotkey" | "redlight" | "spoken";

  let {
    skill = $bindable(),
    viewMode = $bindable(),
    selectedNodeId = $bindable(),
    varValues,
    exportBarOpen = $bindable(),
    exportRedactText = $bindable(),
    exportBlurScreenshots = $bindable(),
    inspectorOpen,
    dirty,
    compiling,
    replaying,
    activeReplayStepIndex,
    retranscribing,
    exporting,
    audioSegmentCount,
    thumbnails,
    replayLogs,
    nodeRunStates,
    skillPatches,
    onMarkDirty,
    onRun,
    onAbort,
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
    onToggleInspector,
    onPreviewImage,
    onToast,
    onExtractSubskill,
    onRecordBranch,
  }: {
    skill: SkillPackage;
    viewMode: "canvas" | "list";
    selectedNodeId: string | null;
    varValues: Record<string, string>;
    exportBarOpen: boolean;
    exportRedactText: boolean;
    exportBlurScreenshots: boolean;
    inspectorOpen: boolean;
    dirty: boolean;
    compiling: boolean;
    replaying: boolean;
    activeReplayStepIndex: number | null;
    retranscribing: boolean;
    exporting: boolean;
    audioSegmentCount: number;
    thumbnails: Record<string, string>;
    replayLogs: ReplayEventPayload[];
    nodeRunStates: Record<string, NodeRunState>;
    skillPatches: Record<string, PatchSummary>;
    onMarkDirty: () => void;
    onRun: (dryRun: boolean) => void;
    onAbort: () => void;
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
    onToggleInspector: () => void;
    onPreviewImage: (payload: { src: string; stepNumber: string; caption: string }) => void;
    onToast: (tone: "info" | "ok" | "err", text: string) => void;
    onExtractSubskill?: (nodeIds: string[]) => void;
    onRecordBranch?: (target: {
      edgeId?: string;
      sourceNodeId: string;
      sourceHandle: string;
      targetNodeId?: string;
      targetHandle?: string;
      parentLoopId?: string | null;
    }) => void;
  } = $props();

  const activeGraph = $derived(skill.workflow ?? ensureSkillWorkflow(skill));

  function updateGraph(next: WorkflowGraph) {
    skill = { ...skill, workflow: next };
  }

  let stepFilter = $state<StepFilter>("all");
  let stepQuery = $state("");

  const redlightCount = $derived(
    skill.steps.filter((s) => s.safety.level === "confirm_before").length,
  );
  const spokenCount = $derived(skill.steps.filter((s) => Boolean(s.spoken_note)).length);

  const indexedSteps = $derived.by(() => {
    const q = stepQuery.trim().toLowerCase();
    return skill.steps
      .map((step, realIdx) => ({ step, realIdx }))
      .filter(({ step }) => {
        if (stepFilter === "type" && step.action.type !== "type_text") return false;
        if (
          stepFilter === "click" &&
          step.action.type !== "click" &&
          step.action.type !== "double_click"
        ) {
          return false;
        }
        if (stepFilter === "hotkey" && step.action.type !== "hotkey") return false;
        if (stepFilter === "redlight" && step.safety.level !== "confirm_before") return false;
        if (stepFilter === "spoken" && !step.spoken_note) return false;

        if (!q) return true;
        const inIntent = step.intent.toLowerCase().includes(q);
        const inSpoken = (step.spoken_note ?? "").toLowerCase().includes(q);
        const inProc = (step.locator?.app.process ?? "").toLowerCase().includes(q);
        const inText =
          step.action.type === "type_text" && step.action.text.toLowerCase().includes(q);
        return inIntent || inSpoken || inProc || inText;
      });
  });

  const latestLogByStepId = $derived.by(() => {
    const map: Record<string, ReplayEventPayload> = {};
    for (const log of replayLogs) {
      if (log.step_id) {
        map[log.step_id] = log;
      }
    }
    return map;
  });

  function actionBadge(step: SkillStep): { label: string; kind: string } {
    switch (step.action.type) {
      case "click":
        return {
          label: step.action.button === "right" ? "右键" : "点击",
          kind: "click",
        };
      case "double_click":
        return { label: "双击", kind: "click" };
      case "type_text":
        return { label: "输入", kind: "type" };
      case "hotkey":
        return { label: "快捷键", kind: "hotkey" };
      case "extract_value":
        return { label: "读屏", kind: "var" };
      case "scroll":
        return { label: "滚动", kind: "click" };
      case "wait":
        return { label: `等待 ${step.action.ms}ms`, kind: "click" };
    }
  }

  function extractBoundVarKey(raw: string): string | null {
    const m = raw.trim().match(/^\{\{([^}]+)\}\}$/);
    return m ? m[1].trim() : null;
  }
</script>

<div class="orchestrator" class:canvas-mode={viewMode === "canvas"}>
  <header class="cmd-header">
    <div class="cmd-top-row">
      <div class="meta-crumbs">
        <span class="skill-id mono">{skill.id}</span>
        <span class="crumb-sep">·</span>
        <span class="tabular">{activeGraph.nodes.length} 节点 / {skill.steps.length} 步</span>
        {#if skill.inputs.length > 0}
          <span class="crumb-sep">·</span>
          <span class="crumb-var tabular">{skill.inputs.length} 个变量</span>
        {/if}
        {#if redlightCount > 0}
          <span class="crumb-sep">·</span>
          <span class="crumb-danger tabular">{redlightCount} 处红灯确认</span>
        {/if}
        {#if dirty}
          <span class="unsaved-pill">未保存修改</span>
        {/if}
      </div>

      <div class="cmd-right-tools">
        <button
          type="button"
          class="icon-btn"
          title="打开技能本地文件夹（查看 SKILL.md 与关键帧截图）"
          aria-label="打开技能本地文件夹"
          onclick={onOpenDir}
        >
          <Icons name="folder" size={15} />
        </button>
        <button
          type="button"
          class="icon-btn danger"
          title="删除该技能"
          aria-label="删除该技能"
          onclick={onDelete}
        >
          <Icons name="trash" size={15} />
        </button>
        <span class="v-sep" aria-hidden="true"></span>
        <button
          type="button"
          class="btn-secondary inspector-toggle"
          class:active-toggle={inspectorOpen}
          aria-expanded={inspectorOpen}
          onclick={onToggleInspector}
          title="展开或收起右侧「变量填参 & 实时运行控制台」检查器 (Ctrl+B)"
        >
          <Icons name="panel-right" size={14} />
          <span>检查器</span>
          {#if skill.inputs.length > 0 || replayLogs.length > 0}
            <span class="ins-badge mono">
              {replaying ? "LIVE" : skill.inputs.length || replayLogs.length}
            </span>
          {/if}
        </button>
      </div>
    </div>

    <div class="title-editor">
      <input
        class="title-input"
        bind:value={skill.name}
        oninput={onMarkDirty}
        placeholder="未命名技能"
        aria-label="技能名称"
      />
      <input
        class="desc-input"
        bind:value={skill.description}
        oninput={onMarkDirty}
        placeholder="添加技能用途说明（将同步写入 SKILL.md 与 MCP 工具描述）…"
        aria-label="技能说明"
      />
    </div>

    <div class="action-ribbon">
      <div class="action-cluster">
        {#if replaying}
          <button type="button" class="btn-danger" onclick={onAbort}>
            <Icons name="stop" size={12} />
            <span>中止执行</span>
          </button>
        {:else}
          <button
            type="button"
            class="btn-accent run-cta"
            onclick={() => onRun(false)}
            disabled={compiling}
          >
            <Icons name="play" size={12} />
            <span>运行 Skill</span>
          </button>
          <button
            type="button"
            class="btn-secondary"
            onclick={() => onRun(true)}
            disabled={compiling}
            title="只验证每一步定位命中与耗时，不执行真实点击和键入"
          >
            <Icons name="eye" size={14} />
            <span>预演</span>
          </button>
        {/if}

        {#if dirty}
          <button type="button" class="btn-ok" onclick={onSave} title="保存修改 (Ctrl+S)">
            <Icons name="save" size={13} />
            <span>保存修改</span>
          </button>
        {/if}
      </div>

      <span class="v-sep" aria-hidden="true"></span>

      <div class="action-cluster">
        <button
          type="button"
          class="btn-secondary"
          onclick={onCompile}
          disabled={compiling || replaying || retranscribing}
          title="调用 1 次配置模型自动抽离运行变量、提炼步骤语义并生成 SKILL.md"
        >
          <Icons name="spark" size={13} />
          <span>{compiling ? "正在编译…" : "1 次 LLM 编译"}</span>
        </button>

        {#if audioSegmentCount > 0}
          <button
            type="button"
            class="btn-secondary"
            onclick={onRetranscribe}
            disabled={retranscribing || compiling || replaying}
            title={`批量离线转写该技能录制的 ${audioSegmentCount} 段语音讲解`}
          >
            <Icons name="mic" size={13} />
            <span>{retranscribing ? "正在转写…" : `转写录音 (${audioSegmentCount})`}</span>
          </button>
        {/if}

        <button
          type="button"
          class="btn-secondary"
          class:active-toggle={exportBarOpen}
          onclick={() => (exportBarOpen = !exportBarOpen)}
          disabled={exporting || replaying}
          title="打包导出隐私脱敏的 .skill 分享文件"
        >
          <Icons name="download" size={13} />
          <span>导出 .skill</span>
        </button>
      </div>

      <div class="view-switch" role="tablist" aria-label="视图模式切换">
        <button
          type="button"
          role="tab"
          aria-selected={viewMode === "canvas"}
          class="view-tab"
          class:active={viewMode === "canvas"}
          onclick={() => (viewMode = "canvas")}
        >
          <Icons name="workflow" size={13} />
          <span>画布编排</span>
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={viewMode === "list"}
          class="view-tab"
          class:active={viewMode === "list"}
          onclick={() => {
            selectedNodeId = null;
            viewMode = "list";
          }}
        >
          <Icons name="list" size={13} />
          <span>线性清单</span>
        </button>
      </div>
    </div>
  </header>

  {#if viewMode === "canvas"}
    {#if exportBarOpen}
      <div class="canvas-export-wrap">
        <section class="export-drawer" aria-label="导出隐私分享设置">
          <div class="export-head">
            <div>
              <strong>导出隐私脱敏 .skill 分享包</strong>
              <p>白名单仅打包 <code>skill.json</code>、<code>SKILL.md</code> 与关键帧截图，自动排除本地录音与私有补丁。</p>
            </div>
          </div>
          <div class="export-options">
            <label class="check-opt">
              <input type="checkbox" bind:checked={exportRedactText} />
              <span>自动脱敏敏感文本（本地路径、API 密钥、手机号、邮箱及隐私声明字段）</span>
            </label>
            <label class="check-opt">
              <input type="checkbox" bind:checked={exportBlurScreenshots} />
              <span>关键帧背景隐私马赛克（仅保留红框目标区域清晰，其余屏幕背景自动模糊）</span>
            </label>
          </div>
          <div class="export-actions">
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
              <Icons name="download" size={13} />
              <span>{exporting ? "正在打包…" : "选择位置并导出 .skill"}</span>
            </button>
          </div>
        </section>
      </div>
    {/if}

    <WorkflowCanvas
      bind:graph={
        () => activeGraph,
        (next) => updateGraph(next)
      }
      bind:selectedNodeId
      {replaying}
      {thumbnails}
      {nodeRunStates}
      {skillPatches}
      {onMarkDirty}
      {onToast}
      {onExtractSubskill}
      {onRecordBranch}
    />
  {:else}
  <div class="canvas-body">
    {#if exportBarOpen}
      <section class="export-drawer" aria-label="导出隐私分享设置">
        <div class="export-head">
          <div>
            <strong>导出隐私脱敏 .skill 分享包</strong>
            <p>白名单仅打包 <code>skill.json</code>、<code>SKILL.md</code> 与关键帧截图，自动排除本地录音与私有补丁。</p>
          </div>
        </div>
        <div class="export-options">
          <label class="check-opt">
            <input type="checkbox" bind:checked={exportRedactText} />
            <span>自动脱敏敏感文本（本地路径、API 密钥、手机号、邮箱及隐私声明字段）</span>
          </label>
          <label class="check-opt">
            <input type="checkbox" bind:checked={exportBlurScreenshots} />
            <span>关键帧背景隐私马赛克（仅保留红框目标区域清晰，其余屏幕背景自动模糊）</span>
          </label>
        </div>
        <div class="export-actions">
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
            <Icons name="download" size={13} />
            <span>{exporting ? "正在打包…" : "选择位置并导出 .skill"}</span>
          </button>
        </div>
      </section>
    {/if}

    {#if !inspectorOpen && skill.inputs.length > 0}
      <button type="button" class="collapsed-vars-banner" onclick={onToggleInspector}>
        <div class="cv-left">
          <Icons name="variable" size={14} />
          <span>当前技能包含 <strong>{skill.inputs.length}</strong> 个运行变量</span>
          <div class="cv-pills">
            {#each skill.inputs.slice(0, 3) as inp (inp.key)}
              <span class="cv-pill mono">
                {inp.key}={varValues[inp.key] || "空"}
              </span>
            {/each}
          </div>
        </div>
        <span class="cv-cta">展开填写参数 →</span>
      </button>
    {/if}

    <section class="timeline-section" aria-label="技能步骤时间轴">
      <div class="filter-bar">
        <div class="filter-pills" role="tablist" aria-label="按动作类型筛选步骤">
          <button
            type="button"
            role="tab"
            aria-selected={stepFilter === "all"}
            class="f-pill"
            class:active={stepFilter === "all"}
            onclick={() => (stepFilter = "all")}
          >
            全部 <span class="mono">{skill.steps.length}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={stepFilter === "type"}
            class="f-pill"
            class:active={stepFilter === "type"}
            onclick={() => (stepFilter = "type")}
          >
            输入
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={stepFilter === "click"}
            class="f-pill"
            class:active={stepFilter === "click"}
            onclick={() => (stepFilter = "click")}
          >
            点击
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={stepFilter === "hotkey"}
            class="f-pill"
            class:active={stepFilter === "hotkey"}
            onclick={() => (stepFilter = "hotkey")}
          >
            快捷键
          </button>
          {#if redlightCount > 0}
            <button
              type="button"
              role="tab"
              aria-selected={stepFilter === "redlight"}
              class="f-pill danger"
              class:active={stepFilter === "redlight"}
              onclick={() => (stepFilter = "redlight")}
            >
              红灯 <span class="mono">{redlightCount}</span>
            </button>
          {/if}
          {#if spokenCount > 0}
            <button
              type="button"
              role="tab"
              aria-selected={stepFilter === "spoken"}
              class="f-pill"
              class:active={stepFilter === "spoken"}
              onclick={() => (stepFilter = "spoken")}
            >
              含口述 <span class="mono">{spokenCount}</span>
            </button>
          {/if}
        </div>

        <div class="step-search">
          <Icons name="search" size={12} />
          <input
            type="text"
            bind:value={stepQuery}
            placeholder="过滤步骤意图或进程…"
            aria-label="过滤步骤"
          />
          {#if stepQuery}
            <button
              type="button"
              class="step-search-clear"
              onclick={() => (stepQuery = "")}
              aria-label="清空步骤过滤"
            >
              <Icons name="x" size={11} />
            </button>
          {/if}
        </div>
      </div>

      {#if indexedSteps.length === 0}
        <div class="steps-empty">
          <p>没有匹配当前筛选条件的步骤</p>
          <button
            type="button"
            class="btn-secondary"
            onclick={() => {
              stepFilter = "all";
              stepQuery = "";
            }}
          >
            重置筛选条件
          </button>
        </div>
      {:else}
        <div class="timeline-list">
          {#each indexedSteps as { step, realIdx }, viewIdx (step.id + "-" + realIdx)}
            {@const badge = actionBadge(step)}
            {@const stepNo = String(realIdx + 1).padStart(2, "0")}
            {@const isRedlight = step.safety.level === "confirm_before"}
            {@const isLiveStep = replaying && activeReplayStepIndex === realIdx + 1}
            {@const stepLog = latestLogByStepId[step.id]}
            {@const isLogMiss =
              stepLog &&
              (stepLog.tier === "Miss" ||
                stepLog.tier === "NeedsTier3" ||
                stepLog.tier === "已跳过")}

            <div class="tl-row" class:last={viewIdx === indexedSteps.length - 1}>
              <div class="tl-rail" aria-hidden="true">
                <span
                  class="tl-node mono"
                  class:redlight={isRedlight}
                  class:live={isLiveStep}
                  class:done={Boolean(stepLog) && !isLogMiss && !isLiveStep}
                >
                  {stepNo}
                </span>
                {#if viewIdx < indexedSteps.length - 1}
                  <span class="tl-line"></span>
                {/if}
              </div>

              <article
                class="step-card"
                class:redlight={isRedlight}
                class:live={isLiveStep}
              >
                <div class="step-content">
                  <div class="step-header">
                    <span class="act-chip {badge.kind}">{badge.label}</span>

                    {#if step.action.type === "hotkey"}
                      <div class="keycap-group" aria-label="快捷键组合">
                        {#each step.action.keys as k, ki (ki)}
                          <kbd>{k}</kbd>
                        {/each}
                      </div>
                    {/if}

                    <input
                      class="intent-input"
                      bind:value={step.intent}
                      oninput={onMarkDirty}
                      aria-label={`第 ${realIdx + 1} 步意图`}
                    />

                    {#if isLiveStep}
                      <span class="live-chip mono">执行中…</span>
                    {:else if stepLog}
                      <span class="log-chip mono" class:miss={isLogMiss}>
                        {stepLog.tier} · {stepLog.latency_ms}ms
                      </span>
                    {/if}
                  </div>

                  {#if step.locator}
                    <div class="locator-row">
                      <span class="proc-pill mono">{step.locator.app.process}</span>
                      {#if step.locator.uia}
                        <span class="loc-type">{step.locator.uia.control_type}</span>
                        {#if step.locator.uia.name}
                          <span class="loc-name">「{step.locator.uia.name}」</span>
                        {/if}
                        {#if step.locator.uia.is_blackbox_pane}
                          <span class="loc-tag warn">视觉模板</span>
                        {/if}
                      {/if}
                      {#if step.locator.visual.ocr_text}
                        <span class="loc-tag ocr">OCR「{step.locator.visual.ocr_text}」</span>
                      {/if}
                    </div>
                  {/if}

                  {#if step.action.type === "type_text"}
                    {@const boundKey = extractBoundVarKey(step.action.text)}
                    <div class="type-editor">
                      <span class="type-label">实际输入</span>
                      <input
                        class="type-input mono"
                        type="text"
                        value={step.action.text}
                        oninput={(e) => onUpdateTypeText(realIdx, e.currentTarget.value)}
                        placeholder="直接填写要输入的文字（如需每次运行改值，请点右侧「设为变量」）"
                        aria-label={`第 ${realIdx + 1} 步实际输入文本`}
                      />
                      {#if boundKey}
                        <button
                          type="button"
                          class="bound-var-pill mono"
                          onclick={() => {
                            if (!inspectorOpen) onToggleInspector();
                          }}
                          title="点击在右侧检查器查看或修改该变量当前运行值"
                        >
                          <span>当前值：{varValues[boundKey] || "未填"}</span>
                        </button>
                      {:else}
                        <button
                          class="promote-var-btn"
                          type="button"
                          title="将此固定输入抽离为运行变量，以后每次运行可填写不同内容"
                          onclick={() => onPromoteVar(realIdx)}
                        >
                          <Icons name="variable" size={12} />
                          <span>设为变量</span>
                        </button>
                      {/if}
                    </div>
                  {:else if step.action.type === "extract_value"}
                    <div class="locator-row">
                      <span class="loc-tag ocr mono">提取 {step.action.target} → {step.action.save_as}</span>
                    </div>
                  {/if}

                  {#if step.spoken_note}
                    <div class="spoken-callout">
                      <Icons name="mic" size={12} />
                      <span>“{step.spoken_note}”</span>
                    </div>
                  {/if}

                  {#if step.safety.level === "confirm_before"}
                    <div class="redlight-callout">
                      <Icons name="shield" size={12} />
                      <span>红灯确认：{step.safety.reason}</span>
                    </div>
                  {/if}
                </div>

                <div class="step-aside">
                  {#if thumbnails[step.id]}
                    <button
                      type="button"
                      class="thumb-frame"
                      aria-label={`放大查看第 ${stepNo} 步红框关键帧`}
                      title="点击放大核验红框定位截图"
                      onclick={() =>
                        onPreviewImage({
                          src: thumbnails[step.id],
                          stepNumber: stepNo,
                          caption: step.intent,
                        })}
                    >
                      <img class="thumb-img" src={thumbnails[step.id]} alt={step.intent} loading="lazy" />
                      <span class="thumb-overlay" aria-hidden="true">
                        <Icons name="zoom" size={13} />
                      </span>
                    </button>
                  {/if}

                  <div class="step-actions">
                    <button
                      type="button"
                      class="icon-btn"
                      class:shield-on={isRedlight}
                      aria-pressed={isRedlight}
                      aria-label={isRedlight ? "取消红灯确认点" : "设为红灯确认点"}
                      title={isRedlight ? "取消红灯确认点" : "设为红灯确认点（执行到此步暂停确认）"}
                      onclick={() => onToggleSafety(realIdx)}
                    >
                      <Icons name="shield" size={14} />
                    </button>
                    <button
                      type="button"
                      class="icon-btn danger"
                      aria-label={`移除第 ${realIdx + 1} 步`}
                      title="移除此步骤"
                      onclick={() => onRemoveStep(realIdx)}
                    >
                      <Icons name="trash" size={14} />
                    </button>
                  </div>
                </div>
              </article>
            </div>
          {/each}
        </div>
      {/if}
    </section>
  </div>
  {/if}
</div>

<style>
  .orchestrator {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }

  .orchestrator.canvas-mode {
    flex: 1;
    min-height: 0;
    height: 100%;
    overflow: hidden;
  }

  .view-switch {
    margin-left: auto;
    display: inline-flex;
    padding: 2px;
    border-radius: var(--radius-xs);
    background: var(--bg-subtle);
    border: 1px solid var(--border);
    gap: 2px;
  }

  .view-tab {
    height: 26px;
    padding: 0 10px;
    border-radius: 5px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--ink-muted);
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .view-tab.active {
    background: var(--bg-surface);
    color: var(--ink);
    box-shadow: var(--shadow-xs);
  }

  .canvas-export-wrap {
    padding: 12px 24px 0;
  }

  .cmd-header {
    position: sticky;
    top: 0;
    z-index: 15;
    background: color-mix(in srgb, var(--bg-canvas) 88%, transparent);
    backdrop-filter: blur(10px);
    border-bottom: 1px solid var(--border);
    padding: 14px 24px 12px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .cmd-top-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    flex-wrap: wrap;
  }

  .meta-crumbs {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 11.5px;
    color: var(--ink-muted);
  }

  .skill-id {
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--bg-subtle);
    border: 1px solid var(--border);
    color: var(--ink-secondary);
    font-size: 11px;
  }

  .crumb-sep {
    opacity: 0.5;
  }

  .crumb-var {
    color: var(--var-blue);
    font-weight: 600;
  }

  .crumb-danger {
    color: var(--danger);
    font-weight: 600;
  }

  .unsaved-pill {
    padding: 1px 7px;
    border-radius: 99px;
    background: var(--warn-soft);
    border: 1px solid var(--warn-border);
    color: var(--warn-ink);
    font-size: 10.5px;
    font-weight: 600;
  }

  .cmd-right-tools {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .v-sep {
    width: 1px;
    height: 18px;
    background: var(--border-strong);
    margin: 0 3px;
  }

  .inspector-toggle {
    height: 30px;
    padding: 0 10px;
    font-size: 12px;
  }

  .ins-badge {
    font-size: 10px;
    padding: 1px 5px;
    border-radius: 99px;
    background: var(--bg-subtle);
    color: var(--ink-secondary);
  }

  .inspector-toggle.active-toggle .ins-badge {
    background: var(--accent);
    color: #ffffff;
  }

  .title-editor {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .title-input {
    border: 1px solid transparent;
    background: transparent;
    padding: 3px 7px;
    margin-left: -7px;
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.025em;
    color: var(--ink);
  }

  .desc-input {
    border: 1px solid transparent;
    background: transparent;
    padding: 3px 7px;
    margin-left: -7px;
    font-size: 13px;
    color: var(--ink-secondary);
  }

  .title-input:hover:not(:focus),
  .desc-input:hover:not(:focus) {
    border-color: var(--border);
    background: var(--bg-surface);
  }

  .title-input:focus,
  .desc-input:focus {
    background: var(--bg-surface);
  }

  .action-ribbon {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }

  .action-cluster {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }

  .run-cta {
    padding: 0 15px;
  }

  .canvas-body {
    max-width: 960px;
    width: 100%;
    margin: 0 auto;
    padding: 18px 24px 56px;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .export-drawer {
    background: var(--bg-surface);
    border: 1px solid var(--accent-border);
    border-radius: var(--radius);
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
    box-shadow: var(--shadow-sm);
  }

  .export-head strong {
    display: block;
    font-size: 13px;
    color: var(--ink);
  }

  .export-head p {
    margin: 3px 0 0;
    font-size: 12px;
    color: var(--ink-secondary);
  }

  .export-options {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .check-opt {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    color: var(--ink);
    cursor: pointer;
  }

  .check-opt input {
    margin: 0;
    accent-color: var(--accent);
  }

  .export-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
  }

  .collapsed-vars-banner {
    width: 100%;
    padding: 9px 14px;
    border-radius: var(--radius-sm);
    background: var(--var-soft);
    border: 1px solid var(--var-border);
    color: var(--var-ink);
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    font-size: 12px;
    transition: opacity 130ms var(--ease-snappy);
  }

  .collapsed-vars-banner:hover {
    opacity: 0.92;
  }

  .cv-left {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-width: 0;
  }

  .cv-pills {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    flex-wrap: wrap;
  }

  .cv-pill {
    font-size: 11px;
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--bg-surface);
    border: 1px solid var(--var-border);
    max-width: 150px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .cv-cta {
    font-weight: 600;
    flex-shrink: 0;
  }

  .timeline-section {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .filter-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    flex-wrap: wrap;
  }

  .filter-pills {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
  }

  .f-pill {
    height: 27px;
    padding: 0 10px;
    border-radius: 99px;
    font-size: 12px;
    font-weight: 500;
    color: var(--ink-secondary);
    background: var(--bg-surface);
    border: 1px solid var(--border);
    display: inline-flex;
    align-items: center;
    gap: 5px;
    transition: background 120ms var(--ease-snappy), border-color 120ms var(--ease-snappy),
      color 120ms var(--ease-snappy);
  }

  .f-pill:hover {
    background: var(--bg-subtle);
    color: var(--ink);
  }

  .f-pill.active {
    background: var(--ink);
    border-color: var(--ink);
    color: var(--bg-canvas);
    font-weight: 600;
  }

  .f-pill.danger.active {
    background: var(--danger);
    border-color: var(--danger);
    color: #ffffff;
  }

  .step-search {
    position: relative;
    display: inline-flex;
    align-items: center;
    color: var(--ink-muted);
  }

  .step-search :global(svg) {
    position: absolute;
    left: 9px;
    pointer-events: none;
  }

  .step-search input {
    height: 28px;
    width: 190px;
    padding: 0 24px 0 27px;
    font-size: 12px;
    border-radius: 99px;
    border: 1px solid var(--border);
    background: var(--bg-surface);
  }

  .step-search-clear {
    position: absolute;
    right: 6px;
    width: 18px;
    height: 18px;
    border-radius: 50%;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--ink-muted);
  }

  .steps-empty {
    padding: 28px 16px;
    border-radius: var(--radius);
    border: 1px dashed var(--border-strong);
    background: var(--bg-surface);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    color: var(--ink-muted);
  }

  .steps-empty p {
    margin: 0;
    font-size: 13px;
  }

  .timeline-list {
    display: flex;
    flex-direction: column;
  }

  .tl-row {
    display: flex;
    align-items: stretch;
    gap: 12px;
  }

  .tl-rail {
    width: 26px;
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    padding-top: 12px;
  }

  .tl-node {
    width: 24px;
    height: 24px;
    border-radius: 7px;
    background: var(--bg-surface);
    border: 1px solid var(--border-strong);
    color: var(--ink-secondary);
    font-size: 10.5px;
    font-weight: 700;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .tl-node.done {
    border-color: var(--safe-border);
    background: var(--safe-soft);
    color: var(--safe-ink);
  }

  .tl-node.live {
    background: var(--accent);
    border-color: var(--accent);
    color: #ffffff;
    box-shadow: 0 0 0 3px var(--ring);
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
    margin: 4px 0;
  }

  .step-card {
    flex: 1;
    min-width: 0;
    margin-bottom: 10px;
    padding: 12px 14px;
    border-radius: var(--radius);
    background: var(--bg-surface);
    border: 1px solid var(--border);
    box-shadow: var(--shadow-xs);
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 14px;
    transition: border-color 140ms var(--ease-snappy);
  }

  .tl-row.last .step-card {
    margin-bottom: 0;
  }

  .step-card:hover {
    border-color: var(--border-strong);
  }

  .step-card.live {
    border-color: var(--accent);
    box-shadow: 0 0 0 3px var(--ring);
  }

  .step-card.redlight {
    border-color: var(--danger-border);
  }

  .step-content {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .step-header {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
  }

  .act-chip {
    font-size: 11px;
    font-weight: 700;
    padding: 2px 7px;
    border-radius: 5px;
    background: var(--bg-subtle);
    border: 1px solid var(--border);
    color: var(--ink);
    flex-shrink: 0;
  }

  .act-chip.type {
    background: var(--var-soft);
    border-color: var(--var-border);
    color: var(--var-ink);
  }

  .act-chip.hotkey {
    background: var(--macro-soft);
    border-color: var(--macro-border);
    color: var(--macro);
  }

  .act-chip.var {
    background: var(--safe-soft);
    border-color: var(--safe-border);
    color: var(--safe-ink);
  }

  .keycap-group {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    flex-shrink: 0;
  }

  .intent-input {
    flex: 1;
    min-width: 180px;
    border: 1px solid transparent;
    background: transparent;
    padding: 3px 6px;
    font-weight: 600;
    font-size: 13.5px;
    color: var(--ink);
  }

  .intent-input:hover:not(:focus) {
    border-color: var(--border);
    background: var(--bg-canvas);
  }

  .intent-input:focus {
    background: var(--bg-canvas);
  }

  .live-chip {
    font-size: 10.5px;
    font-weight: 700;
    padding: 1px 7px;
    border-radius: 99px;
    background: var(--accent-soft);
    color: var(--accent-ink);
  }

  .log-chip {
    font-size: 10.5px;
    font-weight: 600;
    padding: 1px 7px;
    border-radius: 99px;
    background: var(--safe-soft);
    color: var(--safe-ink);
  }

  .log-chip.miss {
    background: var(--danger-soft);
    color: var(--danger);
  }

  .locator-row {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 6px;
    font-size: 11.5px;
    color: var(--ink-muted);
  }

  .proc-pill {
    padding: 0 6px;
    border-radius: 4px;
    background: var(--bg-subtle);
    color: var(--ink-secondary);
    font-weight: 500;
  }

  .loc-name {
    color: var(--ink-secondary);
  }

  .loc-tag {
    padding: 0 6px;
    border-radius: 4px;
    font-size: 10.5px;
    font-weight: 600;
  }

  .loc-tag.warn {
    background: var(--warn-soft);
    color: var(--warn-ink);
  }

  .loc-tag.ocr {
    background: var(--var-soft);
    color: var(--var-ink);
  }

  .type-editor {
    display: flex;
    align-items: center;
    gap: 7px;
    flex-wrap: wrap;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    border: 1px solid var(--border);
  }

  .type-label {
    font-size: 11px;
    font-weight: 600;
    color: var(--ink-muted);
    flex-shrink: 0;
  }

  .type-input {
    flex: 1;
    min-width: 160px;
    padding: 4px 8px;
    font-size: 12.5px;
    border-radius: var(--radius-xs);
    background: var(--bg-surface);
  }

  .promote-var-btn {
    height: 26px;
    padding: 0 9px;
    border-radius: var(--radius-xs);
    background: var(--var-soft);
    border: 1px solid var(--var-border);
    color: var(--var-ink);
    font-size: 11.5px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    flex-shrink: 0;
    transition: opacity 120ms var(--ease-snappy);
  }

  .promote-var-btn:hover {
    opacity: 0.88;
  }

  .bound-var-pill {
    height: 26px;
    padding: 0 8px;
    border-radius: var(--radius-xs);
    background: var(--var-soft);
    border: 1px solid var(--var-border);
    color: var(--var-ink);
    font-size: 11px;
    font-weight: 600;
    max-width: 190px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .spoken-callout {
    display: inline-flex;
    align-items: flex-start;
    gap: 6px;
    align-self: flex-start;
    padding: 4px 9px;
    border-radius: var(--radius-xs);
    background: var(--accent-soft);
    border: 1px solid var(--accent-border);
    color: var(--accent-ink);
    font-size: 12px;
    font-weight: 500;
  }

  .redlight-callout {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    align-self: flex-start;
    padding: 3px 8px;
    border-radius: var(--radius-xs);
    background: var(--danger-soft);
    border: 1px solid var(--danger-border);
    color: var(--danger);
    font-size: 11.5px;
    font-weight: 600;
  }

  .step-aside {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-shrink: 0;
  }

  .thumb-frame {
    position: relative;
    padding: 0;
    border-radius: 7px;
    overflow: hidden;
    border: 1px solid var(--border);
    background: var(--bg-canvas);
    display: block;
  }

  .thumb-img {
    width: 120px;
    height: 68px;
    object-fit: cover;
    display: block;
    transition: transform 160ms var(--ease-out);
  }

  .thumb-overlay {
    position: absolute;
    inset: 0;
    background: rgba(11, 13, 18, 0.48);
    color: #ffffff;
    display: flex;
    align-items: center;
    justify-content: center;
    opacity: 0;
    transition: opacity 140ms var(--ease-snappy);
  }

  .thumb-frame:hover .thumb-overlay,
  .thumb-frame:focus-visible .thumb-overlay {
    opacity: 1;
  }

  .thumb-frame:hover .thumb-img {
    transform: scale(1.03);
  }

  .step-actions {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  @media (max-width: 760px) {
    .step-card {
      flex-direction: column;
    }
    .step-aside {
      width: 100%;
      justify-content: space-between;
    }
    .step-actions {
      flex-direction: row;
    }
  }
</style>
