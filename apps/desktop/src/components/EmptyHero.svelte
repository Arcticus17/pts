<script lang="ts">
  import Icons from "./Icons.svelte";

  let {
    recording,
    importing,
    onStartRecord,
    onImportSkill,
  }: {
    recording: boolean;
    importing: boolean;
    onStartRecord: () => void;
    onImportSkill: () => void;
  } = $props();
</script>

<section class="empty-hero">
  <div class="hero-copy">
    <h1>像教实习生一样，演一遍就会了</h1>
    <p class="hero-desc">
      正常操作一遍 Windows 软件或浏览器，PTS 自动记录语义控件、中文上屏输入、口述规则与红框关键帧，编译成可填变量、0-Token 毫秒级回放的桌面技能。
    </p>
  </div>

  <ol class="flow-sheet">
    <li class="flow-item">
      <span class="flow-num mono">1</span>
      <div class="flow-body">
        <strong>录一遍操作，顺口讲清规则</strong>
        <p>主窗口自动让位，顶部悬浮胶囊实时显示步数与声波，双击 Esc 随时结束。</p>
      </div>
    </li>
    <li class="flow-item">
      <span class="flow-num mono">2</span>
      <div class="flow-body">
        <strong>5 秒确认技能卡与红灯节点</strong>
        <p>1 次 LLM 结合口述抽离运行变量与高危确认点，同时产出带红框的 SKILL.md 教程。</p>
      </div>
    </li>
    <li class="flow-item">
      <span class="flow-num mono">3</span>
      <div class="flow-body">
        <strong>一键 0-Token 快跑，改版点一次即学会</strong>
        <p>窗口挪动或最小化也能自动唤出命中；界面大改版时自动进入断点示教并写入本地补丁。</p>
      </div>
    </li>
  </ol>

  <div class="hero-actions">
    <button class="hero-rec" onclick={onStartRecord} disabled={recording}>
      <Icons name="record" size={14} />
      <span>开始第一次演示录制</span>
    </button>
    <button class="btn-secondary hero-import" onclick={onImportSkill} disabled={importing || recording}>
      <Icons name="upload" size={14} />
      <span>{importing ? "导入中…" : "导入 .skill 技能包"}</span>
    </button>
  </div>
</section>

<style>
  .empty-hero {
    max-width: 660px;
    width: 100%;
    margin: 44px auto 0;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 24px;
    flex-shrink: 0;
  }

  .hero-copy {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  h1 {
    margin: 0;
    font-size: 28px;
    font-weight: 700;
    letter-spacing: -0.028em;
    line-height: 1.24;
    color: var(--ink);
    text-wrap: balance;
  }

  .hero-desc {
    margin: 0;
    max-width: 62ch;
    color: var(--ink-secondary);
    font-size: 14px;
    line-height: 1.65;
  }

  .flow-sheet {
    list-style: none;
    margin: 0;
    padding: 0;
    width: 100%;
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
    flex-shrink: 0;
  }

  .flow-item {
    display: flex;
    align-items: flex-start;
    gap: 14px;
    padding: 16px 20px;
  }

  .flow-item + .flow-item {
    border-top: 1px solid var(--border);
  }

  .flow-num {
    width: 24px;
    height: 24px;
    border-radius: 99px;
    background: var(--bg-subtle);
    border: 1px solid var(--border);
    color: var(--ink);
    font-weight: 700;
    font-size: 12px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    flex-shrink: 0;
    margin-top: 1px;
  }

  .flow-body strong {
    display: block;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--ink);
  }

  .flow-body p {
    margin: 3px 0 0;
    font-size: 13px;
    color: var(--ink-secondary);
    line-height: 1.55;
  }

  .hero-actions {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .hero-rec {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 11px 20px;
    border-radius: 10px;
    background: var(--rec);
    color: #ffffff;
    font-weight: 600;
    font-size: 13.5px;
    transition: background 150ms var(--ease-out), transform 110ms var(--ease-out);
  }

  .hero-rec:hover:not(:disabled) {
    background: var(--rec-hover);
  }

  .hero-rec:active:not(:disabled) {
    transform: translateY(0.5px);
  }

  .hero-import {
    padding: 10px 16px;
    border-radius: 10px;
  }
</style>
