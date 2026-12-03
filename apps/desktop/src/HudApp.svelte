<script lang="ts">
  import { onMount } from "svelte";
  import { ptsBridge } from "./bridge";
  import Icons from "./components/Icons.svelte";

  let mode = $state<"record" | "replay" | "teach">("record");
  let stepCount = $state(0);
  let totalSteps = $state(0);
  let elapsedMs = $state(0);
  let label = $state("准备就绪");
  let voiceActive = $state(false);
  let voiceRms = $state(0);
  let voiceSpeaking = $state(false);
  let speechSegments = $state(0);

  const waveHeight = $derived(Math.min(15, Math.max(3, Math.round(3 + voiceRms * 135))));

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
          stepCount = evt.step_count;
          elapsedMs = evt.elapsed_ms;
          label = evt.last_label;
          voiceActive = evt.voice_active;
          voiceRms = evt.voice_rms;
          voiceSpeaking = evt.voice_speaking;
          speechSegments = evt.speech_segments;
        }
      });
      unRep = await ptsBridge.onReplayEvent((evt) => {
        if (evt.phase === "teach_required") {
          mode = "teach";
          stepCount = evt.step_index;
          totalSteps = evt.total_steps;
          label = `请直接点击目标：${evt.intent}`;
        } else if (
          evt.phase === "started" ||
          evt.phase === "step_progress" ||
          evt.phase === "confirm_required" ||
          evt.phase === "waiting_launch"
        ) {
          mode = "replay";
          stepCount = evt.step_index;
          totalSteps = evt.total_steps;
          label = evt.intent || evt.detail;
        }
      });
    })();
    return () => {
      unRec?.();
      unRep?.();
    };
  });
</script>

<div
  class="hud-island"
  class:teach={mode === "teach"}
  class:run={mode === "replay"}
  data-tauri-drag-region
  role="region"
  aria-label="PTS 实时状态悬浮胶囊"
>
  <div class="orb-wrap" data-tauri-drag-region aria-hidden="true">
    <span
      class="orb"
      class:rec={mode === "record"}
      class:run={mode === "replay"}
      class:teach={mode === "teach"}
    ></span>
  </div>

  <div class="hud-body-col" data-tauri-drag-region>
    <div class="hud-meta" data-tauri-drag-region>
      {#if mode === "record"}
        <span class="mode-tag rec mono">REC</span>
        <span class="hud-timer mono">{fmtElapsed(elapsedMs)}</span>
        <span class="sep">·</span>
        <span class="hud-steps tabular">{stepCount} 步</span>
        {#if voiceActive}
          <span class="voice-meter" class:speaking={voiceSpeaking} title="边做边说收音中">
            <span class="v-bar" style={`height: ${Math.max(3, Math.round(waveHeight * 0.55))}px`}></span>
            <span class="v-bar" style={`height: ${waveHeight}px`}></span>
            <span class="v-bar" style={`height: ${Math.max(3, Math.round(waveHeight * 0.8))}px`}></span>
            <span class="v-bar" style={`height: ${Math.max(3, Math.round(waveHeight * 0.48))}px`}></span>
            {#if speechSegments > 0}
              <span class="seg-count mono">{speechSegments}</span>
            {/if}
          </span>
        {/if}
      {:else if mode === "teach"}
        <span class="mode-tag teach">断点示教</span>
        <span class="hud-steps tabular">{stepCount}/{totalSteps} · 点一次即学会</span>
      {:else}
        <span class="mode-tag run mono">RUN</span>
        <span class="hud-steps tabular">步骤 {stepCount}/{totalSteps}</span>
      {/if}
    </div>

    <div class="hud-caption" data-tauri-drag-region>{label}</div>
  </div>

  {#if mode === "teach"}
    <button
      type="button"
      class="hud-btn skip"
      onclick={handleTeachSkip}
      title="跳过当前步骤继续后续流程"
    >
      跳过
    </button>
  {/if}

  <button
    type="button"
    class="hud-btn stop"
    class:is-run={mode !== "record"}
    onclick={handleAction}
  >
    <Icons name="stop" size={10} />
    <span>{mode === "record" ? "完成" : "急停"}</span>
  </button>
</div>

<style>
  .hud-island {
    height: 50px;
    margin: 4px;
    padding: 0 8px 0 13px;
    border-radius: 999px;
    background: #0c0f16;
    border: 1px solid rgba(255, 255, 255, 0.14);
    box-shadow: 0 10px 26px rgba(0, 0, 0, 0.42), inset 0 1px 0 rgba(255, 255, 255, 0.1);
    color: #f3f5f9;
    display: flex;
    align-items: center;
    gap: 10px;
    transition: border-color 160ms var(--ease-out);
  }

  .hud-island.run {
    border-color: rgba(52, 211, 153, 0.38);
  }

  .hud-island.teach {
    border-color: rgba(251, 191, 36, 0.55);
  }

  .orb-wrap {
    width: 14px;
    height: 14px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
  }

  .orb {
    width: 8.5px;
    height: 8.5px;
    border-radius: 50%;
  }

  .orb.rec {
    background: #f0523a;
    box-shadow: 0 0 0 3px rgba(240, 82, 58, 0.24);
    animation: hudPulse 1.35s ease-in-out infinite;
  }

  .orb.run {
    background: #34d399;
    box-shadow: 0 0 0 3px rgba(52, 211, 153, 0.22);
  }

  .orb.teach {
    background: #fbbf24;
    box-shadow: 0 0 0 3px rgba(251, 191, 36, 0.26);
    animation: hudPulse 1s ease-in-out infinite;
  }

  @keyframes hudPulse {
    0%,
    100% {
      opacity: 1;
      transform: scale(1);
    }
    50% {
      opacity: 0.45;
      transform: scale(0.84);
    }
  }

  .hud-body-col {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    line-height: 1.18;
  }

  .hud-meta {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: 10.5px;
  }

  .mode-tag {
    font-weight: 700;
    letter-spacing: 0.05em;
  }

  .mode-tag.rec {
    color: #ff9482;
  }

  .mode-tag.run {
    color: #6ee7b7;
  }

  .mode-tag.teach {
    color: #fde68a;
  }

  .sep {
    color: rgba(243, 245, 249, 0.3);
  }

  .hud-timer,
  .hud-steps {
    color: rgba(243, 245, 249, 0.82);
  }

  .hud-caption {
    font-size: 12px;
    font-weight: 500;
    color: #f3f5f9;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .voice-meter {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    height: 15px;
    padding: 0 6px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.08);
    color: rgba(243, 245, 249, 0.68);
    transition: background 120ms ease-out, color 120ms ease-out;
  }

  .voice-meter.speaking {
    background: rgba(52, 211, 153, 0.22);
    color: #6ee7b7;
  }

  .v-bar {
    width: 2px;
    border-radius: 2px;
    background: currentColor;
    transition: height 95ms ease-out;
  }

  .seg-count {
    font-size: 9.5px;
    font-weight: 700;
    margin-left: 2px;
  }

  .hud-btn {
    height: 30px;
    border-radius: 999px;
    font-size: 11.5px;
    font-weight: 600;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 5px;
    flex-shrink: 0;
    transition: background 130ms var(--ease-snappy);
  }

  .hud-btn.skip {
    padding: 0 10px;
    background: rgba(255, 255, 255, 0.12);
    color: #f3f5f9;
  }

  .hud-btn.skip:hover {
    background: rgba(255, 255, 255, 0.22);
  }

  .hud-btn.stop {
    padding: 0 12px;
    background: #e03e26;
    color: #ffffff;
  }

  .hud-btn.stop:hover {
    background: #c5321c;
  }

  .hud-btn.stop.is-run {
    background: rgba(239, 68, 68, 0.9);
  }

  .hud-btn.stop.is-run:hover {
    background: #dc2626;
  }
</style>
