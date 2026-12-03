<script lang="ts">
  import Icons from "./Icons.svelte";

  let {
    recording,
    importing,
    launcherHotkey = "Ctrl+Alt+Space",
    recordHotkey = "Ctrl+Alt+R",
    onStartRecord,
    onImportSkill,
    onOpenSettings,
  }: {
    recording: boolean;
    importing: boolean;
    launcherHotkey?: string;
    recordHotkey?: string;
    onStartRecord: () => void;
    onImportSkill: () => void;
    onOpenSettings?: () => void;
  } = $props();
</script>

<section class="empty-stage" aria-labelledby="empty-hero-title">
  <div class="hero-panel">
    <div class="eyebrow">
      <span class="eyebrow-dot" aria-hidden="true"></span>
      <span class="mono">SHOW-TO-SKILL STUDIO · 0-TOKEN REPLAY</span>
    </div>

    <div class="hero-copy">
      <h1 id="empty-hero-title">像教实习生一样，演示一遍即成可复用技能</h1>
      <p class="hero-desc">
        正常操作一遍 Windows 桌面应用或浏览器，PTS 同步采集 UIA 语义节点、中文输入法上屏文本、离线口述讲解与红框关键帧，单次编译为支持动态填参、毫秒级本地回放与 MCP 调用的桌面技能。
      </p>
    </div>

    <div class="hero-actions">
      <button class="hero-rec-cta" onclick={onStartRecord} disabled={recording}>
        <Icons name="record" size={14} />
        <span>开始第一次演示录制</span>
      </button>
      <button class="btn-secondary hero-btn" onclick={onImportSkill} disabled={importing || recording}>
        <Icons name="upload" size={14} />
        <span>{importing ? "正在导入…" : "导入 .skill 技能包"}</span>
      </button>
      {#if onOpenSettings}
        <button class="btn-ghost hero-btn" onclick={onOpenSettings}>
          <Icons name="plug" size={14} />
          <span>配置模型与 MCP</span>
        </button>
      {/if}
    </div>

    <div class="pipeline-grid" role="list">
      <article class="pipe-card" role="listitem">
        <div class="pipe-head">
          <span class="pipe-step mono">01</span>
          <span class="pipe-icon rec">
            <Icons name="mic" size={14} />
          </span>
        </div>
        <h2>边操作边口述规则</h2>
        <p>工作台自动退居后台，顶部灵动岛实时显示步数与麦克风声波，双击 Esc 随时收尾保存。</p>
      </article>

      <article class="pipe-card" role="listitem">
        <div class="pipe-head">
          <span class="pipe-step mono">02</span>
          <span class="pipe-icon var">
            <Icons name="spark" size={14} />
          </span>
        </div>
        <h2>单次编译抽离变量与红灯</h2>
        <p>1 次 LLM 结合口述提炼动态输入变量、标记高危红灯确认点，并自动生成红框 SKILL.md。</p>
      </article>

      <article class="pipe-card" role="listitem">
        <div class="pipe-head">
          <span class="pipe-step mono">03</span>
          <span class="pipe-icon safe">
            <Icons name="bolt" size={14} />
          </span>
        </div>
        <h2>0-Token 稳态回放与自愈</h2>
        <p>UIA + 模板视觉 + WinRT 离线 OCR 多级定位；遇软件改版进入断点示教，点一次永久学会。</p>
      </article>
    </div>

    <footer class="shortcut-strip" aria-label="全局效率快捷键">
      <div class="sc-item">
        <kbd>{recordHotkey || "Ctrl+Alt+R"}</kbd>
        <span>全局启停录制</span>
      </div>
      <span class="sc-sep" aria-hidden="true"></span>
      <div class="sc-item">
        <kbd>{launcherHotkey || "Ctrl+Alt+Space"}</kbd>
        <span>唤出快速启动器</span>
      </div>
      <span class="sc-sep" aria-hidden="true"></span>
      <div class="sc-item">
        <kbd>Esc × 2</kbd>
        <span>物理毫秒级急停</span>
      </div>
    </footer>
  </div>
</section>

<style>
  .empty-stage {
    flex: 1;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 32px 28px;
    min-height: 100%;
  }

  .hero-panel {
    max-width: 780px;
    width: 100%;
    display: flex;
    flex-direction: column;
    gap: 26px;
  }

  .eyebrow {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    align-self: flex-start;
    padding: 4px 10px;
    border-radius: 999px;
    background: var(--bg-surface);
    border: 1px solid var(--border);
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.04em;
    color: var(--ink-secondary);
    box-shadow: var(--shadow-xs);
  }

  .eyebrow-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--rec);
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
    letter-spacing: -0.03em;
    line-height: 1.22;
    color: var(--ink);
    text-wrap: balance;
  }

  .hero-desc {
    margin: 0;
    max-width: 64ch;
    font-size: 13.5px;
    line-height: 1.68;
    color: var(--ink-secondary);
  }

  .hero-actions {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }

  .hero-rec-cta {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    height: 38px;
    padding: 0 18px;
    border-radius: var(--radius-sm);
    background: var(--rec);
    color: #ffffff;
    font-weight: 600;
    font-size: 13px;
    box-shadow: var(--shadow-sm);
    transition: background 140ms var(--ease-snappy);
  }

  .hero-rec-cta:hover:not(:disabled) {
    background: var(--rec-hover);
  }

  .hero-btn {
    height: 38px;
    padding: 0 15px;
    font-size: 13px;
  }

  .pipeline-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
  }

  .pipe-card {
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    box-shadow: var(--shadow-xs);
    transition: border-color 150ms var(--ease-snappy);
  }

  .pipe-card:hover {
    border-color: var(--border-strong);
  }

  .pipe-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 2px;
  }

  .pipe-step {
    font-size: 11px;
    font-weight: 700;
    color: var(--ink-muted);
  }

  .pipe-icon {
    width: 26px;
    height: 26px;
    border-radius: 7px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

  .pipe-icon.rec {
    background: var(--rec-soft);
    color: var(--rec);
  }

  .pipe-icon.var {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .pipe-icon.safe {
    background: var(--safe-soft);
    color: var(--safe);
  }

  .pipe-card h2 {
    margin: 0;
    font-size: 13.5px;
    font-weight: 650;
    color: var(--ink);
    letter-spacing: -0.01em;
  }

  .pipe-card p {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.56;
    color: var(--ink-secondary);
  }

  .shortcut-strip {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 14px;
    padding: 10px 14px;
    border-radius: var(--radius-sm);
    background: var(--bg-rail);
    border: 1px solid var(--border);
    font-size: 12px;
    color: var(--ink-secondary);
  }

  .sc-item {
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .sc-sep {
    width: 1px;
    height: 13px;
    background: var(--border-strong);
  }

  @media (max-width: 820px) {
    .pipeline-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
