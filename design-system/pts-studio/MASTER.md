# PTS Studio — Master Design System (`Precision Studio`)

> Generated and tailored with `ui-ux-pro-max` for **PTS (Products to Skills)** (`Svelte 5` + `Tauri v2` Windows Desktop Studio).

## 1. Visual Direction & Philosophy
- **Archetype**: Precision Developer & Automation Studio (inspired by Linear, Raycast, and modern IDE debuggers).
- **Theme Modes**: Full parity **Light (`precision-light`)** + **Dark (`precision-dark`)** + **System (`system`)**, synchronized across isolated Tauri WebView2 windows via `pts-theme-changed` IPC events and `localStorage`.
- **Restraint Principles**:
  - 1px crisp structural hairlines (`--border`, `--border-strong`), subtle specular highlights in dark mode, no heavy drop-shadow clutter inside scrollable lists.
  - Zero emoji icons — 100% custom geometric SVG iconography (`1.75px` uniform stroke, `aria-hidden="true"` when decorative).
  - Offline-first local typography (strictly compliant with Tauri CSP `font-src 'self' data:`).

## 2. Semantic Color Tokens (WCAG AA >= 4.5:1 Verified)

| Token | Light Mode (`#f8f9fb` base) | Dark Mode (`#0b0d12` base) | Usage |
|---|---|---|---|
| `--bg-canvas` | `#f8f9fb` | `#0b0d12` | Center workbench canvas |
| `--bg-rail` | `#f1f3f7` | `#10131a` | Left skill rail & right inspector |
| `--bg-surface` | `#ffffff` | `#151922` | Cards, inputs, timeline items |
| `--bg-elevated` | `#ffffff` | `#1b202c` | Floating Launcher, modals, popovers |
| `--bg-subtle` | `#eceff5` | `#1e2330` | Muted badges, kbd, segmented tracks |
| `--border` | `#e2e6ef` | `#242a38` | Primary 1px structural dividers |
| `--border-strong` | `#cbd2e0` | `#343c50` | Input borders, hovered card edges |
| `--ink` | `#0f1218` | `#f2f4f8` | Primary text & headings |
| `--ink-secondary` | `#434a58` | `#b2bac9` | Secondary labels & descriptions |
| `--ink-muted` | `#636b7c` | `#8b95a8` | Metadata & hints (>= 4.8:1 contrast) |
| `--accent` | `#4f46e5` | `#6366f1` | Focus rings, active states, primary interactive |
| `--rec` | `#e03e26` | `#f0523a` | Recording CTA & live capture pulse |
| `--var-blue` | `#1d5bd6` | `#60a5fa` | Variable tokens `{{var}}` & promote actions |
| `--safe` | `#157f41` | `#34d399` | Verified status, save dirty state, Tier 1 hit |
| `--danger` | `#c81e1e` | `#f87171` | Red-light `confirm_before` gate & errors |
| `--warn` | `#b45309` | `#fbbf24` | Admin elevation notice & Teach-Once mode |

## 3. Layout & Ergonomics
- **Main Window (`1160×760`, min `900×600`)**:
  - **Left Rail (`248px`)**: Brand & theme control, Capture pod (Record + Voice-while-doing), Skill search & list with per-skill Archive/Unarchive/Delete actions & archived filter toggle, Footer dock (Quick Launcher, Storage Dir, Settings & MCP).
  - **Center Canvas (`1fr`)**: Sticky skill command bar with **Timeline / Visual Workflow DAG Canvas** view toggle (`WorkflowCanvas` supporting pan/zoom, wheel-isolated menus, `Condition`/`Loop`/`Llm`/`HumanGate`/`SubSkill`/`Extract`/`Transform`/`Comment` nodes, `StageGroup` frames, local branch recording, and `Ctrl+D`/`Ctrl+C`+`Ctrl+V` cloning) alongside the filterable Timeline Step Editor with inline `TypeText` synchronization & keyframe lightbox preview.
  - **Right Inspector (`316px`, collapsible `Ctrl+B`)**: Contextual **`NodeInspector`** for selected DAG nodes plus **`RunInspector`** (`Start.inputs`, `Tier 3` self-heal toggle, structured `End.outputs`, and wrapping, selectable, 1-click copy Live Execution Console).
- **Dynamic Island HUD (`420×76` frameless shadow-safe stage, `396×52` pill)**: Matte obsidian glass pill (`#0d1017` -> `#151a25`) with subtle state ambient glow, drag grip, live radar beacon, tabular timer, step-capture flash badge, 5-bar voice equalizer, replay progress hairline, and skip/stop controls.
- **Quick Launcher (`640×470` frameless)**: Theme-synced Spotlight palette with instant keyboard navigation (`↑↓`, `Enter`, `Ctrl+Enter`, `Esc`) and inline variable runner.
