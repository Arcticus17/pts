# PTS (Products to Skills) — Architecture & Product Design

> **像教实习生一样，边操作边说一遍，电脑就学会了。**

## 1. Product Positioning

- **Name**: **PTS (Products to Skills)**
- **Target Audience**: Mass-market personal Windows desktop & productivity users, while staying 100% open to the AI developer / Agent ecosystem.
- **Distribution & Growth**: B 站 / 小红书 / Product Hunt / GitHub — strong 5-second visual demos where every generated Skill also produces a shareable red-boxed illustrated `SKILL.md` guide.
- **Core Rule**: Clean standalone engineering workspace (`pts/`), zero legacy dependency on `dynamic-island`.

---

## 2. Three Core Product Spikes

1. **Show-to-Skill (Demonstrate + Optional Offline Narration)**
   - Users press record and perform a real task across desktop software and browsers, optionally speaking rules aloud (e.g., *"highlight rows over 500 in red"*).
   - **Audio Stack (v1)**: `cpal` (WASAPI 16kHz mono PCM) → **Silero VAD** (~2 MB ONNX) → **SenseVoice-Small INT8** (~180 MB, downloaded on-demand to `%LOCALAPPDATA%`, keeping the main installer `< 15 MB`).
   - Audio segments and input events share a monotonic clock (`monotonic_ms`) to form an interleaved timeline.

2. **4-Tier Locator Cascade (Compile Once, Run at 0 Token, Self-Heal on Drift)**
   - **Tier 1 — Deterministic Semantic Locator (5–30 ms, 0 Token)**: Windows UI Automation (`AutomationId`, `ControlType`, `Name`, `AriaRole`, ancestor chain, normalized bounds) and optional browser semantics.
   - **Tier 2 — Local Visual Fallback (30–80 ms, 0 Token)**: Pre-click cropped template matching (coarse-to-fine NCC) + local WinRT OCR anchor, automatically used for custom-drawn blackbox panes (e.g. WeChat / canvas regions).
   - **Tier 3 — Vision LLM Self-Healing (1–3 s, 1 Token on-demand)**: Invoked only when UIA and local visual matching fail; writes healed locator back into `patches/` so subsequent runs return to 0-Token Tier 1/2 speed.
   - **Tier 4 — Teach-Once Pause**: Graceful pause asking the user to click once; records the new anchor and resumes automatically.

3. **Trustworthy Foreground Execution & Safety Guardrails**
   - Visible foreground cursor guidance + target element highlight HUD + minimal status pill.
   - **Instant Physical Emergency Abort**: Double-`Esc` (`< 600 ms`) or throwing cursor to top-left corner (`x <= 2, y <= 2`) immediately halts replay.
   - **Red-Light Checkpoints (`confirm_before`)**: Irreversible actions (发送 / 发布 / 提交 / 删除 / 支付 / Send / Submit / Delete) pause for explicit confirmation before clicking.

---

## 3. Open Dual-Use Skill Package Schema (`*.skill/`)

Every Skill is a self-contained directory (zipped as `.skill` for sharing):

```text
<skill-id>.skill/
├── SKILL.md          # Human-readable illustrated guide + Agent-compatible SKILL.md
├── skill.json          # Structured execution schema (schema_version: 1)
├── assets/
│   ├── step-01-crop.png      # Local crop for Tier 2 template matching
│   └── step-01-context.png   # Context frame with red bounding box
└── patches/          # Local self-healing / Teach-Once patches (isolated from base package)
```

- `privacy.redact_on_share` strips sensitive inputs/paths when exporting `.skill` packages for sharing.
- **1-Shot LLM Compiler Pipeline**:
  1. **Deterministic Pre-pass (Rust, 0 Token)**: Merge keystrokes (`type_text`, redact password fields), merge scroll bursts, drop no-op clicks, store full locators/screenshots in `EvidenceTable[ev_id]`.
  2. **Single Structured LLM Call**: Reads interleaved timeline + `ev_id` summaries; outputs Skill IR (`inputs`, `foreach_*`, `if_condition` max depth 2, implicit `extract_value`, `confirm_before` flags) referencing `ev_id` — LLM never invents raw `AutomationId`s or pixel coordinates.
  3. **Deterministic Binder (Rust, 0 Token)**: Hydrates `LocatorBundle` + `assets/*.png` by `ev_id`, validates references, renders `SKILL.md`.
  4. **5-Second Human Confirmation Card**: Visual review of variables, loops, and red-light checkpoints before saving.

---

## 4. Engineering Architecture & Discipline

- **Workspace Layout**:
  - `crates/pts-core`: Pure cross-platform domain models, `SkillPackage` schema, `PtsError` (`thiserror` + machine error codes), UIA candidate scoring, coarse-to-fine NCC template matching, `SKILL.md` renderer.
  - `crates/pts-win`: Windows-native capture & execution (`PerMonitorV2` DPI awareness, `< 1ms` `WH_MOUSE_LL`/`WH_KEYBOARD_LL` hook enqueue, dedicated MTA COM `UiaWorker`, pre-click GDI `FrameRingBuffer`, Tier 1/2 locator cascade, `SendInput` virtual-desktop replay).
  - `crates/pts-probe`: Phase 0 technical probe CLI (`self-test`, `inspect`, `record`, `replay`).
  - Future `apps/desktop`: Tauri v2 + Svelte 5 UI shell consuming `pts-core` and `pts-win`.
- **Code Rules**:
  - Zero `use crate::*;` wildcard imports across modules.
  - Zero COM/UIA/Disk I/O inside Win32 low-level hook callbacks.
  - Dedicated MTA COM thread for `IUIAutomation` with bounded tree search.
  - Structured error codes via `PtsError::code()`.

---

## 5. MVP Scope & Phase 0 Probe Gate

- **Phase 0 (2-Day Probe Gate — Go/No-Go)**:
  - Test against **Chrome + Excel + File Explorer + WeChat** on Windows:
    - `0` mouse stutter during `WH_MOUSE_LL` recording;
    - `< 30 ms` average UIA capture latency per click;
    - `>= 85%` Tier 1 + Tier 2 hit rate after moving and resizing windows;
    - Instant double-`Esc` / corner-throw abort during replay.
- **v1 MVP (2–3 Weeks)**: Record (input + UIA + pre-click frames + optional offline voice) → 1-shot LLM Skill compilation + `SKILL.md` export → Foreground Tier 1/2 replay + VLM self-healing/Teach-Once + safety abort/confirmations + 2–3 flagship cross-app demos.
- **Deferred to v2**: Scheduled runs, headless background browser execution, Screen Studio motion video editor export, hosted MCP server, online Skill marketplace, cloud accounts/billing.
