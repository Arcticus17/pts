<script lang="ts">
  import { onMount } from "svelte";
  import Icons from "./Icons.svelte";

  let {
    src,
    stepNumber,
    caption,
    onClose,
  }: {
    src: string;
    stepNumber: string;
    caption: string;
    onClose: () => void;
  } = $props();

  let fitMode = $state<"contain" | "actual">("contain");
  let closeBtnEl = $state<HTMLButtonElement | null>(null);
  let zoomBtnEl = $state<HTMLButtonElement | null>(null);

  onMount(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeBtnEl?.focus();
    return () => {
      opener?.focus?.();
    };
  });

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === "Tab") {
      const focusables = [zoomBtnEl, closeBtnEl].filter(Boolean) as HTMLElement[];
      if (focusables.length === 0) return;
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<div
  class="lightbox-backdrop"
  role="dialog"
  aria-modal="true"
  aria-label={`第 ${stepNumber} 步截图预览`}
>
  <button
    class="backdrop-dismiss"
    type="button"
    tabindex="-1"
    aria-label="关闭截图预览"
    onclick={onClose}
  ></button>

  <div class="lightbox-frame">
    <header class="lightbox-bar">
      <div class="lightbox-title">
        <span class="lb-idx mono">STEP {stepNumber}</span>
        <span class="lb-caption">{caption}</span>
      </div>
      <div class="lightbox-actions">
        <button
          bind:this={zoomBtnEl}
          class="btn-secondary lb-zoom-btn"
          type="button"
          onclick={() => (fitMode = fitMode === "contain" ? "actual" : "contain")}
        >
          <Icons name="zoom" size={13} />
          <span>{fitMode === "contain" ? "1:1 原图" : "适应窗口"}</span>
        </button>
        <button
          bind:this={closeBtnEl}
          class="icon-btn"
          type="button"
          onclick={onClose}
          aria-label="关闭预览 (Esc)"
          title="关闭预览 (Esc)"
        >
          <Icons name="x" size={16} />
        </button>
      </div>
    </header>
    <div class="lightbox-stage" class:actual={fitMode === "actual"}>
      <img class="lightbox-img" class:actual={fitMode === "actual"} {src} alt={caption} />
    </div>
  </div>
</div>

<style>
  .lightbox-backdrop {
    position: fixed;
    inset: 0;
    z-index: 120;
    background: var(--bg-scrim);
    backdrop-filter: blur(4px);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 24px;
    animation: fadeIn 140ms var(--ease-out);
  }

  .backdrop-dismiss {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    cursor: default;
  }

  .lightbox-frame {
    position: relative;
    z-index: 1;
    width: min(1100px, 94vw);
    max-height: 90vh;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-float);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    animation: popIn 160ms var(--ease-out);
  }

  .lightbox-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding: 10px 12px 10px 16px;
    border-bottom: 1px solid var(--border);
    background: var(--bg-surface);
  }

  .lightbox-title {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .lb-idx {
    font-size: 11px;
    font-weight: 700;
    padding: 2px 7px;
    border-radius: 5px;
    background: var(--accent-soft);
    color: var(--accent-ink);
    border: 1px solid var(--accent-border);
    flex-shrink: 0;
  }

  .lb-caption {
    font-size: 13px;
    font-weight: 600;
    color: var(--ink);
    word-break: break-word;
  }

  .lightbox-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .lb-zoom-btn {
    height: 28px;
    padding: 0 10px;
    font-size: 12px;
  }

  .lightbox-stage {
    padding: 16px;
    background: var(--bg-canvas);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: auto;
    flex: 1;
    min-height: 0;
  }

  .lightbox-stage.actual {
    align-items: flex-start;
    justify-content: flex-start;
  }

  .lightbox-img {
    max-width: 100%;
    max-height: 76vh;
    object-fit: contain;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border);
    box-shadow: var(--shadow-sm);
    display: block;
  }

  .lightbox-img.actual {
    max-width: none;
    max-height: none;
  }

  @keyframes fadeIn {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }

  @keyframes popIn {
    from {
      opacity: 0;
      transform: scale(0.975);
    }
    to {
      opacity: 1;
      transform: scale(1);
    }
  }
</style>
