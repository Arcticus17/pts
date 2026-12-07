# PTS (Products to Skills) — Architecture & Product Design

> **像教实习生一样，边操作边说一遍，电脑就学会了。**

## 1. Product Positioning

- **Name**: **PTS (Products to Skills)**
- **Target Audience**: Mass-market personal Windows desktop & productivity users, while staying 100% open to the AI developer / Agent ecosystem.
- **Distribution & Growth**: B 站 / 小红书 / Product Hunt / GitHub — strong 5-second visual demos where every generated Skill also produces a shareable red-boxed illustrated `SKILL.md` guide and self-contained `.skill` bundle.
- **Core Rule**: Clean standalone engineering workspace (`pts/`), zero legacy dependency on external scaffolding.

---

## 2. Four Core Product Spikes

1. **Show-to-Skill (Demonstrate + Offline Narration + Canvas Branch Recording)**
   - Users press record and perform a real task across desktop software and browsers, optionally speaking rules aloud (e.g., *"highlight rows over 500 in red"*), or trigger **local branch recording** directly from any canvas edge or `Condition` (`True` / `Else`) port.
   - **Audio Stack**: Windows native `WinMM` (16 kHz mono PCM) → adaptive noise-floor VAD → **SenseVoice-Small INT8** + `sherpa-onnx` v2 batch offline transcription (downloaded on-demand with WinHTTP mirror fallback to `%LOCALAPPDATA%\PTS\`, keeping the main installer `< 5 MB`).
   - Audio segments and input events share a monotonic clock (`monotonic_ms`) to align spoken rules with captured steps.

2. **Visual DAG Workflow Engine (`pts-workflow` + `WorkflowCanvas`)**
   - Seamless dual-view **Workflow DAG Canvas & Timeline Step Editor**, with automatic lossless migration from legacy linear `steps` to v2 directed acyclic graphs (`workflow`).
   - Rich node palette: `Start` (typed `inputs`), `UiAction`, `Condition` (`If / Else` on variables, window, UIA, or OCR checks), `Loop` (`ForEach` list / fixed `Repeat` container), `Llm` (reasoning, structured JSON Schema extraction, vision analysis), `HumanGate` (pause for user approval or mid-run form variables), `SubSkill` (nested skill execution with cycle detection), `Extract` (UIA / OCR / clipboard / window title), `Transform` (template / regex / JSON path / split list), sticky `Comment` notes, `StageGroup` frames, and structured `End.outputs`.

3. **4-Tier Locator Cascade (Compile Once, Run at 0 Token, Self-Heal on Drift)**
   - **Tier 1 — Deterministic Semantic Locator (5–30 ms, 0 Token)**: Windows UI Automation (`AutomationId`, `ControlType`, `Name`, `AriaRole`, ancestor chain, normalized bounds, desktop `SysListView32` overlay penetration, Electron `TextPattern`, and immersive `SearchHost` WebView2 traversal).
   - **Tier 2 & 2.5 — Local Visual & Offline OCR Fallback (30–80 ms, 0 Token)**: Pre-click cropped pyramid NCC template matching (rejecting uniform `stddev < 6.0` blocks) + Windows WinRT offline OCR (`OcrEngine`) with CJK whitespace folding.
   - **Tier 3 — Vision LLM Self-Healing (1–3 s, 1 Token on-demand)**: Invoked when UIA and local visual matching fail; writes healed locators back into `patches/` (`LocatorPatch`, persisting `new_app`) so subsequent runs return to 0-Token Tier 1/2 speed.
   - **Tier 4 — Teach-Once Pause**: Graceful pause asking the user to click once; records the new anchor (including cross-window/Desktop targets & auto-completing `DoubleClick`) and resumes automatically.

4. **Trustworthy Foreground Execution, Safety Guardrails & Standard MCP Server (`pts-mcp`)**
   - Foreground execution guided by a `420×76` transparent obsidian **Dynamic Island HUD**, global `Ctrl+Alt+Space` **Quick Launcher**, system tray residency, and once-granted per-user scheduled-task silent elevation (`PTS_LaunchElevated`).
   - **Instant Physical Emergency Abort**: Double-`Esc` (`< 600 ms`) or throwing cursor to top-left corner immediately halts replay.
   - **Red-Light Checkpoints (`confirm_before`)**: Irreversible actions (发送 / 发布 / 提交 / 删除 / 支付 / Send / Submit / Delete) pause for explicit human confirmation in Studio and are strictly blocked in MCP unless `approve_confirmations=true` (or `dry_run=true`).
   - **Standard stdio MCP Server (`pts-mcp.exe`)**: Zero-runtime-dependency console binary executing v2 DAG workflows, resolving archived `SubSkill` dependencies internally, and returning structured `End.outputs`.

---

## 3. Open Dual-Use Skill Package Schema (`*.skill/`)

Every Skill is a self-contained directory (exported cleanly as a `.skill` ZIP whitelist bundle for sharing):

```text
<skill-id>.skill/
├── SKILL.md                  # Human-readable illustrated guide + Agent-compatible SKILL.md
├── skill.json                # Structured execution schema (steps + v2 workflow DAG)
├── assets/
│   ├── step-01-crop.png      # Local crop for Tier 2 template matching
│   └── step-01-context.png   # Context frame (red bounding box; blurred background on share)
├── subskills/                # Recursively bundled transitive SubSkill packages (on export)
│   └── <child-slug>/
│       ├── SKILL.md
│       ├── skill.json
│       └── assets/*.png
└── patches/                  # Local self-healing / Teach-Once patches (excluded from share bundles)
```

- `privacy.redact_on_share` scrubs sensitive inputs/paths and blurs non-focus context pixels when exporting `.skill` bundles; importing automatically deduplicates collisions and remaps `NodeKind::SubSkill.skill_id` references.
- **1-Shot & Workflow-Aware Incremental LLM Compiler Pipeline**:
  1. **Deterministic Pre-pass (Rust, 0 Token)**: Merge keystrokes (reconciling Chinese IME commits via UIA `ValuePattern`/`TextPattern` and password redaction), merge scroll bursts, deduplicate `WH_MOUSE_LL` vs Raw Input clicks, drop no-op clicks, and index evidence in `EvidenceTable[ev_id]`.
  2. **Structured LLM Compilation (1-Shot or Incremental)**: Reads interleaved timeline or uncompiled `UiAction` nodes; preserves manually orchestrated `Condition`, `Loop`, `Llm`, `HumanGate`, `SubSkill`, `Extract`, `Transform`, `Comment`, and `StageGroup` blocks via `compile_workflow_incremental` while merging new `Start.inputs`.
  3. **Deterministic Binder (Rust, 0 Token)**: Hydrates `LocatorBundle` + `assets/*.png`, validates DAG topology, and renders red-boxed `SKILL.md`.

---

## 4. Engineering Architecture & Discipline

- **Workspace Layout**:
  - `crates/pts-core`: Pure domain models (`SkillPackage`, `WorkflowGraph`), Stage 1 prepass, pyramid NCC template matching, privacy redaction, `.skill` ZIP whitelist archive rules, `SKILL.md` renderer.
  - `crates/pts-win`: Windows capture & execution (`PerMonitorV2`, `< 1ms` `WH_MOUSE_LL`/`WH_KEYBOARD_LL` + `RIDEV_INPUTSINK`, dedicated MTA COM `UiaWorker`, `FrameRingBuffer`, WinRT OCR, Tier 1–2.5 cascade, Desktop/`SearchHost`/GPU-terminal/`UAC` handling, focus blur, recursive bundle export/import).
  - `crates/pts-workflow`: Headless v2 DAG workflow executor (`Condition`, `Loop`, `Llm`, `HumanGate`, `SubSkill` cycle guard, `Extract`, `Transform`, `Comment`, `End.outputs`).
  - `crates/pts-compiler`: Native WinHTTP BYOK LLM 1-shot & incremental workflow compiler, workflow `Llm` node execution (including JSON Schema & vision), and Tier 3 VLM self-healing.
  - `crates/pts-asr`: `WinMM` microphone capture, noise-floor VAD, SenseVoice-Small + `sherpa-onnx` v2 batch offline transcription & WinHTTP streaming mirror installer.
  - `crates/pts-mcp`: Dedicated console-subsystem stdio JSON-RPC 2.0 MCP Server (`pts-mcp.exe`) exposing `pts_list_skills`, `pts_get_skill_guide`, `pts_run_skill`, dynamic `run_skill_<id>` tools, and `pts://skills/<id>/*` resources.
  - `crates/pts-probe`: CLI technical probe & diagnostics (`self-test`, `diagnose`, `mic-test`, `record`, `compile`, `replay`).
  - `apps/desktop`: Tauri v2 + Svelte 5 **Precision Studio** 3-column dual-theme workbench, isolated WebView2 windows (`main`, `hud`, `launcher`), native system tray, Win32 global hotkeys, and NSIS installer (`v0.5.0`).
- **Code Rules**:
  - Zero `use crate::*;` wildcard imports across modules.
  - Zero COM/UIA/Disk I/O inside Win32 low-level hook callbacks.
  - Dedicated MTA COM thread for `IUIAutomation` with bounded tree search.
  - Structured error codes via `PtsError::code()`.
  - Keep `autocfg`-heavy dependencies out of the workspace; stay aligned on `tauri` and `@tauri-apps/api` minor versions (`2.13.0`).

---

## 5. Milestone Evolution & v1.0+ Roadmap

- **Shipped Milestones**:
  - **M1–M2.3 (`v0.2.x`)**: Show-to-Skill record–compile–replay loop, WinRT OCR Tier 2.5, Teach-Once Tier 4, `.skill` privacy export/import, and offline SenseVoice-Small voice narration.
  - **M3.1–M3.3 (`v0.3.0`)**: Native system tray, global hotkey Spotlight Quick Launcher, stdio MCP Server `pts-mcp.exe`, brand icons, and Windows NSIS installer.
  - **Precision Studio (`v0.4.0`)**: 3-column workbench with cross-window light/dark/system theme synchronization.
  - **Visual DAG Workflow Studio (`v0.5.0`)**: `pts-workflow` engine, `WorkflowCanvas` & `NodeInspector`, `Comment` & `StageGroup`, `Ctrl+D` node/loop cloning, incremental AI compile, local branch recording, MCP v2 `End.outputs`, recursive `SubSkill` bundling, skill archive actions, `allow_desktop` hotkeys, and redesigned `420×76` transparent Dynamic Island HUD.
- **v1.0+ Candidates**:
  - Scheduled / event-driven workflow triggers & persisted run history panel
  - Windows Authenticode signing & automated GitHub Actions release pipeline
  - Cross-machine `.skill` registry index & optional cloud sync
