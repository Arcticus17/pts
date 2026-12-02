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

  let waveHeight = $derived(Math.min(16, Math.max(4, Math.round(4 + voiceRms * 130))));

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
          label = `请直接点击：${evt.intent}`;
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

<div class="hud-pill" class:teach={mode === "teach"} class:run={mode === "replay"} data-tauri-drag-region>
  <span
    class="dot"
    class:rec={mode === "record"}
    class:run={mode === "replay"}
    class:teach={mode === "teach"}
  ></span>

  <div class="hud-info" data-tauri-drag-region>
    <div class="hud-top">
      {#if mode === "record"}
        <span class="hud-badge rec">REC</span>
        <span class="hud-time mono">{fmtElapsed(elapsedMs)}</span>
        <span class="hud-sep">·</span>
        <span class="hud-count tabular">{stepCount} 步</span>
        {#if voiceActive}
          <span class="hud-voice" class:speaking={voiceSpeaking} title="语音讲解录音中">
            <span class="bar" style="height: {Math.max(4, Math.round(waveHeight * 0.62))}px"></span>
            <span class="bar" style="height: {waveHeight}px"></span>
            <span class="bar" style="height: {Math.max(4, Math.round(waveHeight * 0.76))}px"></span>
            {#if speechSegments > 0}
              <span class="voice-cnt tabular">{speechSegments}</span>
            {/if}
          </span>
        {/if}
      {:else if mode === "teach"}
        <span class="hud-badge teach">示教</span>
        <span class="hud-count tabular">{stepCount}/{totalSteps} · 点一次即学会</span>
      {:else}
        <span class="hud-badge run">RUN</span>
        <span class="hud-count tabular">{stepCount}/{totalSteps}</span>
      {/if}
    </div>
    <div class="hud-label">{label}</div>
  </div>

  {#if mode === "teach"}
    <button class="hud-skip" onclick={handleTeachSkip} title="跳过此步继续后续步骤">
      跳过
    </button>
  {/if}

  <button class="hud-stop" onclick={handleAction}>
    <Icons name="stop" size={11} />
    <span>{mode === "record" ? "完成" : "急停"}</span>
  </button>
</div>

<style>
  .hud-pill {
    height: 50px;
    margin: 4px;
    padding: 0 9px 0 14px;
    border-radius: 999px;
    background: #171614;
    border: 1px solid rgba(255, 255, 255, 0.13);
    box-shadow: 0 10px 26px rgba(0, 0, 0, 0.34), inset 0 1px 0 rgba(255, 255, 255, 0.11);
    color: #f7f5f0;
    display: flex;
    align-items: center;
    gap: 11px;
    transition: border-color 180ms var(--ease-out);
  }

  .hud-pill.teach {
    border-color: rgba(245, 158, 11, 0.55);
  }

  .hud-pill.run {
    border-color: rgba(74, 222, 128, 0.32);
  }

  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    flex-shrink: 0;
  }

  .dot.rec {
    background: #ef5335;
    animation: breathe 1.4s ease-in-out infinite;
  }

  .dot.run {
    background: #34d399;
  }

  .dot.teach {
    background: #fbbf24;
    animation: breathe 1.05s ease-in-out infinite;
  }

  @keyframes breathe {
    0%,
    100% {
      opacity: 1;
      transform: scale(1);
    }
    50% {
      opacity: 0.42;
      transform: scale(0.84);
    }
  }

  .hud-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
    line-height: 1.2;
  }

  .hud-top {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 11px;
  }

  .hud-badge {
    font-weight: 700;
    letter-spacing: 0.05em;
  }

  .hud-badge.rec {
    color: #ff947d;
  }

  .hud-badge.run {
    color: #6ee7b7;
  }

  .hud-badge.teach {
    color: #fcd34d;
  }

  .hud-sep {
    color: rgba(247, 245, 240, 0.35);
  }

  .hud-time,
  .hud-count {
    color: rgba(247, 245, 240, 0.8);
  }

  .hud-label {
    font-size: 12px;
    font-weight: 500;
    color: #f7f5f0;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .hud-voice {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    height: 16px;
    padding: 0 6px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.09);
    color: rgba(247, 245, 240, 0.7);
    transition: background 140ms var(--ease-out), color 140ms var(--ease-out);
  }

  .hud-voice.speaking {
    background: rgba(52, 211, 153, 0.2);
    color: #6ee7b7;
  }

  .hud-voice .bar {
    width: 2px;
    border-radius: 2px;
    background: currentColor;
    transition: height 110ms ease-out;
  }

  .voice-cnt {
    font-size: 10px;
    font-weight: 600;
    margin-left: 2px;
  }

  .hud-skip {
    padding: 6px 10px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.12);
    color: #f7f5f0;
    font-size: 12px;
    font-weight: 500;
    flex-shrink: 0;
    transition: background 140ms var(--ease-out);
  }

  .hud-skip:hover {
    background: rgba(255, 255, 255, 0.22);
  }

  .hud-stop {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 6px 12px;
    border-radius: 999px;
    background: #d64527;
    color: #ffffff;
    font-size: 12px;
    font-weight: 600;
    flex-shrink: 0;
    transition: background 140ms var(--ease-out);
  }

  .hud-stop:hover {
    background: #bc381d;
  }
</style>
