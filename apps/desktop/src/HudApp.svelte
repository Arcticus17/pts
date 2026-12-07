<script lang="ts">
  import { onMount } from "svelte";
  import { ptsBridge } from "./bridge";
  import Icons from "./components/Icons.svelte";

  type HudMode = "record" | "replay" | "teach";
  type ReplaySubMode = "running" | "waiting_launch" | "confirm_required";

  const WAVE_WEIGHTS = [0.42, 0.8, 1.0, 0.72, 0.46] as const;

  let mode = $state<HudMode>("record");
  let replaySub = $state<ReplaySubMode>("running");
  let stepCount = $state(0);
  let totalSteps = $state(0);
  let elapsedMs = $state(0);
  let label = $state("准备就绪");
  let voiceActive = $state(false);
  let voiceRms = $state(0);
  let voiceSpeaking = $state(false);
  let speechSegments = $state(0);
  let stepPulse = $state(false);
  let statusAnnouncement = $state("PTS 实时状态悬浮胶囊准备就绪");

  let pulseTimer: ReturnType<typeof setTimeout> | null = null;

  const wavePeakPx = $derived(Math.min(13, Math.max(4, Math.round(4 + voiceRms * 130))));
  const replayProgressPct = $derived(
    totalSteps > 0 ? Math.min(100, Math.max(5, Math.round((stepCount / totalSteps) * 100))) : 0,
  );
  const effectiveTone = $derived(
    mode === "record"
      ? "rec"
      : mode === "teach" || replaySub === "confirm_required"
        ? "teach"
        : replaySub === "waiting_launch"
          ? "wait"
          : "run",
  );
  const modeBadgeLabel = $derived(
    mode === "record"
      ? "REC"
      : mode === "teach"
        ? "示教"
        : replaySub === "waiting_launch"
          ? "启动"
          : replaySub === "confirm_required"
            ? "确认"
            : "RUN",
  );

  function triggerStepPulse() {
    stepPulse = true;
    if (pulseTimer) clearTimeout(pulseTimer);
    pulseTimer = setTimeout(() => {
      stepPulse = false;
      pulseTimer = null;
    }, 320);
  }

  function fmtElapsed(ms: number): string {
    const secs = Math.floor(ms / 1000);
    const m = Math.floor(secs / 60);
    const s = secs % 60;
    return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  }

  async function handleAction() {
    if (mode === "record") {
      await ptsBridge.stopRecording();
    } else {
      await ptsBridge.abortReplay();
    }
  }

  async function handleTeachSkip() {
    await ptsBridge.respondTeach("skip");
  }

  onMount(() => {
    let unRec: (() => void) | null = null;
    let unRep: (() => void) | null = null;
    void (async () => {
      unRec = await ptsBridge.onRecordEvent((evt) => {
        if (evt.phase === "started" || evt.phase === "tick" || evt.phase === "step") {
          mode = "record";
          replaySub = "running";
          stepCount = evt.step_count;
          elapsedMs = evt.elapsed_ms;
          label = evt.last_label;
          voiceActive = evt.voice_active;
          voiceRms = evt.voice_rms;
          voiceSpeaking = evt.voice_speaking;
          speechSegments = evt.speech_segments;
          if (evt.phase === "started") {
            statusAnnouncement = evt.voice_active
              ? "开始录演与语音讲解"
              : "开始录演桌面操作";
          } else if (evt.phase === "step") {
            triggerStepPulse();
            statusAnnouncement = `已捕获第 ${evt.step_count} 步：${evt.last_label}`;
          }
        }
      });
      unRep = await ptsBridge.onReplayEvent((evt) => {
        if (evt.phase === "teach_required") {
          mode = "teach";
          replaySub = "running";
          stepCount = evt.step_index;
          totalSteps = evt.total_steps;
          label = `请直接点击目标：${evt.intent}`;
          statusAnnouncement = `断点示教第 ${evt.step_index} / ${evt.total_steps} 步：${evt.intent}`;
        } else if (
          evt.phase === "started" ||
          evt.phase === "step_progress" ||
          evt.phase === "confirm_required" ||
          evt.phase === "waiting_launch"
        ) {
          mode = "replay";
          replaySub =
            evt.phase === "waiting_launch"
              ? "waiting_launch"
              : evt.phase === "confirm_required"
                ? "confirm_required"
                : "running";
          stepCount = evt.step_index;
          totalSteps = evt.total_steps;
          label = evt.intent || evt.detail;
          if (evt.phase === "step_progress") {
            triggerStepPulse();
          } else if (evt.phase === "started") {
            statusAnnouncement = `开始执行技能，共 ${evt.total_steps} 步`;
          } else if (evt.phase === "confirm_required") {
            statusAnnouncement = `等待安全确认：${evt.intent}`;
          } else if (evt.phase === "waiting_launch") {
            statusAnnouncement = `正在等待应用窗口启动`;
          }
        }
      });
    })();
    return () => {
      if (pulseTimer) clearTimeout(pulseTimer);
      unRec?.();
      unRep?.();
    };
  });
</script>

<div class="hud-stage">
  <div
    class="hud-island tone-{effectiveTone}"
    class:step-flash={stepPulse}
    data-tauri-drag-region
    role="region"
    aria-label="PTS 实时状态悬浮胶囊"
  >
    <span class="sr-only" role="status" aria-live="polite" aria-atomic="true">
      {statusAnnouncement}
    </span>

    <div class="drag-grip" data-tauri-drag-region aria-hidden="true" title="按住拖拽调整位置">
      <span></span><span></span>
      <span></span><span></span>
      <span></span><span></span>
    </div>

    <div class="beacon-wrap tone-{effectiveTone}" data-tauri-drag-region aria-hidden="true">
      <span class="beacon-ring"></span>
      <span class="beacon-core"></span>
    </div>

    <div class="hud-body-col" data-tauri-drag-region>
      <div class="hud-meta" data-tauri-drag-region>
        <span class="mode-pill tone-{effectiveTone}" data-tauri-drag-region>
          {modeBadgeLabel}
        </span>

        {#if mode === "record"}
          <span class="hud-timer mono" data-tauri-drag-region>{fmtElapsed(elapsedMs)}</span>
          <span class="step-chip tabular" class:pulse={stepPulse} data-tauri-drag-region>
            {stepCount} 步
          </span>
          {#if voiceActive}
            <span
              class="voice-meter"
              class:speaking={voiceSpeaking}
              title={voiceSpeaking ? "正在收录讲解语音" : "麦克风已开启，等待语音"}
              data-tauri-drag-region
            >
              <span class="mic-dot" aria-hidden="true">
                <Icons name="mic" size={10} />
              </span>
              <span class="eq-bars" aria-hidden="true">
                {#each WAVE_WEIGHTS as w, idx (idx)}
                  <span
                    class="v-bar"
                    style={`height: ${Math.max(3, Math.round(wavePeakPx * w))}px`}
                  ></span>
                {/each}
              </span>
              {#if speechSegments > 0}
                <span class="seg-count mono">{speechSegments}</span>
              {/if}
            </span>
          {/if}
        {:else if mode === "teach"}
          <span class="step-chip warn tabular" data-tauri-drag-region>
            {stepCount}/{totalSteps}
          </span>
          <span class="meta-hint" data-tauri-drag-region>点一次即学会</span>
        {:else}
          <span class="step-chip run tabular" class:pulse={stepPulse} data-tauri-drag-region>
            {stepCount}/{totalSteps}
          </span>
          {#if replaySub === "waiting_launch"}
            <span class="meta-hint" data-tauri-drag-region>等待窗口就绪</span>
          {:else if replaySub === "confirm_required"}
            <span class="meta-hint warn" data-tauri-drag-region>红灯待审批</span>
          {/if}
        {/if}
      </div>

      <div class="hud-caption" title={label} data-tauri-drag-region>
        {label}
      </div>
    </div>

    <div class="hud-actions">
      {#if mode === "teach"}
        <button
          type="button"
          class="hud-btn skip"
          onclick={handleTeachSkip}
          title="跳过当前步骤继续后续流程"
          aria-label="跳过当前断点示教步骤"
        >
          <span>跳过</span>
        </button>
      {/if}

      <button
        type="button"
        class="hud-btn primary"
        class:is-run={mode !== "record"}
        onclick={handleAction}
        title={mode === "record" ? "结束录制并保存技能" : "立即急停（也可连按两次 Esc）"}
        aria-label={mode === "record" ? "完成录制" : "紧急停止回放"}
      >
        <Icons name={mode === "record" ? "check" : "stop"} size={11} />
        <span>{mode === "record" ? "完成" : "急停"}</span>
      </button>
    </div>

    {#if mode === "replay" || mode === "teach"}
      <div class="progress-track" aria-hidden="true">
        <div
          class="progress-fill tone-{effectiveTone}"
          style={`width: ${replayProgressPct}%`}
        ></div>
      </div>
    {/if}
  </div>
</div>

<style>
  :global(html),
  :global(body),
  :global(#hud) {
    width: 100%;
    height: 100%;
    margin: 0;
    padding: 0;
    background: transparent !important;
    overflow: hidden;
  }

  .hud-stage {
    width: 100%;
    height: 100%;
    padding: 8px 12px 16px;
    display: flex;
    align-items: flex-start;
    justify-content: center;
  }

  .hud-island {
    position: relative;
    width: 100%;
    height: 52px;
    padding: 0 9px 0 14px;
    border-radius: 999px;
    background: linear-gradient(180deg, #161b26 0%, #0d1017 100%);
    border: 1px solid rgba(255, 255, 255, 0.16);
    box-shadow:
      0 0 0 1px rgba(5, 7, 11, 0.72),
      0 8px 18px -4px rgba(0, 0, 0, 0.56),
      inset 0 1px 0 rgba(255, 255, 255, 0.16);
    color: #f4f6fb;
    display: flex;
    align-items: center;
    gap: 8px;
    overflow: hidden;
    cursor: grab;
    transition:
      border-color 180ms var(--ease-out),
      box-shadow 180ms var(--ease-out);
  }

  .hud-island:active {
    cursor: grabbing;
  }

  /* Subtle top-left state ambient illumination */
  .hud-island::before {
    content: "";
    position: absolute;
    inset: 0;
    pointer-events: none;
    opacity: 0.9;
    transition: background 200ms var(--ease-out);
  }

  .hud-island.tone-rec::before {
    background: radial-gradient(
      140px 52px at 34px 50%,
      rgba(240, 82, 58, 0.15) 0%,
      rgba(240, 82, 58, 0) 100%
    );
  }

  .hud-island.tone-run::before {
    background: radial-gradient(
      140px 52px at 34px 50%,
      rgba(52, 211, 153, 0.14) 0%,
      rgba(52, 211, 153, 0) 100%
    );
  }

  .hud-island.tone-wait::before {
    background: radial-gradient(
      140px 52px at 34px 50%,
      rgba(99, 102, 241, 0.18) 0%,
      rgba(99, 102, 241, 0) 100%
    );
  }

  .hud-island.tone-teach::before {
    background: radial-gradient(
      150px 52px at 34px 50%,
      rgba(251, 191, 36, 0.18) 0%,
      rgba(251, 191, 36, 0) 100%
    );
  }

  .hud-island.tone-wait {
    border-color: rgba(129, 140, 248, 0.42);
  }

  .hud-island.tone-teach {
    border-color: rgba(251, 191, 36, 0.46);
  }

  .hud-island.step-flash {
    box-shadow:
      0 0 0 1px rgba(5, 7, 11, 0.72),
      0 8px 20px -4px rgba(0, 0, 0, 0.6),
      inset 0 1px 0 rgba(255, 255, 255, 0.28);
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    padding: 0;
    margin: -1px;
    overflow: hidden;
    clip: rect(0, 0, 0, 0);
    white-space: nowrap;
    border: 0;
  }

  /* 6-dot tactile grip */
  .drag-grip {
    position: relative;
    z-index: 1;
    display: grid;
    grid-template-columns: repeat(2, 2px);
    grid-template-rows: repeat(3, 2px);
    gap: 2.5px;
    padding: 4px 1px;
    flex-shrink: 0;
    opacity: 0.24;
    transition: opacity 160ms var(--ease-out);
  }

  .hud-island:hover .drag-grip {
    opacity: 0.54;
  }

  .drag-grip span {
    width: 2px;
    height: 2px;
    border-radius: 50%;
    background: #cbd5e1;
  }

  /* Concentric live status beacon */
  .beacon-wrap {
    position: relative;
    z-index: 1;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.04);
    border: 1px solid rgba(255, 255, 255, 0.09);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .beacon-ring {
    position: absolute;
    inset: 2px;
    border-radius: 50%;
    opacity: 0;
    pointer-events: none;
  }

  .beacon-core {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    transition: background 180ms var(--ease-out), box-shadow 180ms var(--ease-out);
  }

  .beacon-wrap.tone-rec .beacon-core {
    background: #f0523a;
    box-shadow: 0 0 8px rgba(240, 82, 58, 0.72);
  }

  .beacon-wrap.tone-rec .beacon-ring {
    border: 1.5px solid rgba(240, 82, 58, 0.75);
    animation: radarPulse 1.55s var(--ease-out) infinite;
  }

  .beacon-wrap.tone-run .beacon-core {
    background: #34d399;
    box-shadow: 0 0 8px rgba(52, 211, 153, 0.65);
  }

  .beacon-wrap.tone-wait .beacon-core {
    background: #818cf8;
    box-shadow: 0 0 8px rgba(129, 140, 248, 0.72);
  }

  .beacon-wrap.tone-wait .beacon-ring {
    border: 1.5px solid rgba(129, 140, 248, 0.75);
    animation: radarPulse 1.3s var(--ease-out) infinite;
  }

  .beacon-wrap.tone-teach .beacon-core {
    background: #fbbf24;
    box-shadow: 0 0 8px rgba(251, 191, 36, 0.75);
  }

  .beacon-wrap.tone-teach .beacon-ring {
    border: 1.5px solid rgba(251, 191, 36, 0.85);
    animation: radarPulse 1.05s var(--ease-out) infinite;
  }

  @keyframes radarPulse {
    0% {
      transform: scale(0.7);
      opacity: 0.9;
    }
    100% {
      transform: scale(1.45);
      opacity: 0;
    }
  }

  /* Center telemetry column */
  .hud-body-col {
    position: relative;
    z-index: 1;
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    line-height: 1.15;
  }

  .hud-meta {
    display: flex;
    align-items: center;
    gap: 5px;
    min-width: 0;
    font-size: 10.5px;
  }

  .mode-pill {
    display: inline-flex;
    align-items: center;
    height: 16px;
    padding: 0 6px;
    border-radius: 999px;
    font-family: var(--font-mono);
    font-size: 9.5px;
    font-weight: 700;
    letter-spacing: 0.05em;
    flex-shrink: 0;
    border: 1px solid transparent;
  }

  .mode-pill.tone-rec {
    background: rgba(240, 82, 58, 0.18);
    border-color: rgba(240, 82, 58, 0.38);
    color: #ffc2b8;
  }

  .mode-pill.tone-run {
    background: rgba(52, 211, 153, 0.16);
    border-color: rgba(52, 211, 153, 0.36);
    color: #a7f3d0;
  }

  .mode-pill.tone-wait {
    background: rgba(99, 102, 241, 0.22);
    border-color: rgba(129, 140, 248, 0.42);
    color: #c7d2fe;
  }

  .mode-pill.tone-teach {
    background: rgba(251, 191, 36, 0.18);
    border-color: rgba(251, 191, 36, 0.42);
    color: #fde68a;
  }

  .hud-timer {
    font-size: 11px;
    font-weight: 600;
    color: #e2e8f0;
    letter-spacing: 0.02em;
    flex-shrink: 0;
  }

  .step-chip {
    display: inline-flex;
    align-items: center;
    height: 16px;
    padding: 0 5px;
    border-radius: 5px;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #cbd5e1;
    font-size: 10px;
    font-weight: 600;
    flex-shrink: 0;
    transition:
      background 180ms var(--ease-out),
      border-color 180ms var(--ease-out),
      color 180ms var(--ease-out);
  }

  .step-chip.pulse {
    background: rgba(240, 82, 58, 0.24);
    border-color: rgba(255, 148, 130, 0.55);
    color: #ffffff;
  }

  .step-chip.run.pulse {
    background: rgba(52, 211, 153, 0.24);
    border-color: rgba(110, 231, 183, 0.55);
    color: #ffffff;
  }

  .step-chip.warn {
    background: rgba(251, 191, 36, 0.14);
    border-color: rgba(251, 191, 36, 0.3);
    color: #fde68a;
  }

  .meta-hint {
    font-size: 10.5px;
    color: #94a3b8;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta-hint.warn {
    color: #fde68a;
  }

  /* 5-bar symmetric voice equalizer */
  .voice-meter {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 16px;
    padding: 0 6px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.1);
    color: #94a3b8;
    flex-shrink: 0;
    transition:
      background 140ms var(--ease-out),
      border-color 140ms var(--ease-out),
      color 140ms var(--ease-out);
  }

  .voice-meter.speaking {
    background: rgba(16, 185, 129, 0.2);
    border-color: rgba(52, 211, 153, 0.42);
    color: #6ee7b7;
  }

  .mic-dot {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    opacity: 0.9;
  }

  .eq-bars {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    height: 13px;
  }

  .v-bar {
    width: 2px;
    border-radius: 99px;
    background: currentColor;
    transition: height 90ms ease-out;
  }

  .seg-count {
    font-size: 9.5px;
    font-weight: 700;
    color: #e2e8f0;
  }

  .hud-caption {
    font-size: 12px;
    font-weight: 500;
    color: #f4f6fb;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    letter-spacing: 0.01em;
  }

  /* Action pills */
  .hud-actions {
    position: relative;
    z-index: 1;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .hud-btn {
    height: 32px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    flex-shrink: 0;
    cursor: pointer;
    transition:
      background 130ms var(--ease-snappy),
      border-color 130ms var(--ease-snappy),
      transform 90ms var(--ease-snappy),
      box-shadow 130ms var(--ease-snappy);
  }

  .hud-btn:focus-visible {
    outline: 2px solid #818cf8;
    outline-offset: 2px;
  }

  .hud-btn:active {
    transform: scale(0.96);
  }

  .hud-btn.skip {
    padding: 0 11px;
    background: rgba(255, 255, 255, 0.1);
    border: 1px solid rgba(255, 255, 255, 0.18);
    color: #f4f6fb;
  }

  .hud-btn.skip:hover {
    background: rgba(255, 255, 255, 0.18);
    border-color: rgba(255, 255, 255, 0.28);
  }

  .hud-btn.primary {
    padding: 0 13px;
    background: linear-gradient(180deg, #ef4b32 0%, #d4321c 100%);
    border: 1px solid rgba(255, 173, 158, 0.35);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.28),
      0 2px 8px rgba(212, 50, 28, 0.36);
    color: #ffffff;
  }

  .hud-btn.primary:hover {
    background: linear-gradient(180deg, #f65840 0%, #df3821 100%);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.34),
      0 3px 10px rgba(224, 62, 38, 0.45);
  }

  .hud-btn.primary.is-run {
    background: linear-gradient(180deg, #ef4444 0%, #c81e1e 100%);
    border-color: rgba(254, 202, 202, 0.32);
    box-shadow:
      inset 0 1px 0 rgba(255, 255, 255, 0.24),
      0 2px 8px rgba(200, 30, 30, 0.35);
  }

  .hud-btn.primary.is-run:hover {
    background: linear-gradient(180deg, #f85757 0%, #dc2626 100%);
  }

  /* Bottom hairline progress track during replay & teach */
  .progress-track {
    position: absolute;
    left: 20px;
    right: 20px;
    bottom: 0;
    height: 2px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.08);
    overflow: hidden;
    pointer-events: none;
  }

  .progress-fill {
    height: 100%;
    border-radius: 999px;
    transition: width 240ms var(--ease-out);
  }

  .progress-fill.tone-run {
    background: linear-gradient(90deg, #10b981 0%, #6ee7b7 100%);
  }

  .progress-fill.tone-wait {
    background: linear-gradient(90deg, #6366f1 0%, #a5b4fc 100%);
  }

  .progress-fill.tone-teach {
    background: linear-gradient(90deg, #f59e0b 0%, #fde68a 100%);
  }

  @media (prefers-reduced-motion: reduce) {
    .beacon-ring {
      animation: none !important;
      opacity: 0.45;
    }

    .hud-island,
    .step-chip,
    .voice-meter,
    .v-bar,
    .hud-btn,
    .progress-fill {
      transition: none !important;
    }
  }
</style>
