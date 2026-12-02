<script lang="ts">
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

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      onClose();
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
    aria-label="关闭截图预览"
    onclick={onClose}
  ></button>

  <div class="lightbox-frame">
    <header class="lightbox-bar">
      <div class="lightbox-title">
        <span class="lb-idx mono">{stepNumber}</span>
        <span class="lb-caption">{caption}</span>
      </div>
      <button class="icon-btn" type="button" onclick={onClose} aria-label="关闭预览">
        <Icons name="x" size={16} />
      </button>
    </header>
    <div class="lightbox-stage">
      <img class="lightbox-img" {src} alt={caption} />
    </div>
  </div>
</div>

<style>
  .lightbox-backdrop {
    position: fixed;
    inset: 0;
    z-index: 90;
    background: rgba(25, 24, 21, 0.72);
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 28px;
    animation: fadeIn 160ms var(--ease-out);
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
    max-width: min(1080px, 92vw);
    max-height: 88vh;
    background: var(--bg-surface);
    border-radius: 14px;
    box-shadow: var(--shadow-float);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    animation: popIn 180ms var(--ease-out);
  }

  .lightbox-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    padding: 12px 14px 12px 18px;
    border-bottom: 1px solid var(--border);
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
    border-radius: 6px;
    background: var(--bg-subtle);
    color: var(--ink-secondary);
    flex-shrink: 0;
  }

  .lb-caption {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--ink);
    word-break: break-word;
  }

  .lightbox-stage {
    padding: 16px;
    background: var(--bg-canvas);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: auto;
  }

  .lightbox-img {
    max-width: 100%;
    max-height: 74vh;
    object-fit: contain;
    border-radius: 8px;
    border: 1px solid var(--border);
    display: block;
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
      transform: scale(0.97);
    }
    to {
      opacity: 1;
      transform: scale(1);
    }
  }
</style>
