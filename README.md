# PTS — Products to Skills

> **像教实习生一样，边操作边说一遍，电脑就学会了。**

[![Release: v0.5.0](https://img.shields.io/badge/Release-v0.5.0-4f46e5.svg)](https://github.com/Arcticus17/pts/releases/tag/v0.5.0)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](./LICENSE)
[![Platform: Windows 10/11](https://img.shields.io/badge/Platform-Windows_10%2F11_x64-0078D6.svg)](https://github.com/Arcticus17/pts/releases)

`PTS` 是一个面向 Windows 桌面的 **Show-to-Skill** 自动化、**可视化 DAG 工作流编排**、图文技能生成与 **标准 MCP Server** 工具。详细产品与架构蓝图见 [DESIGN.md](./DESIGN.md)，版本更新见 [RELEASE_NOTES.md](./RELEASE_NOTES.md)。

## 直接下载安装（Windows 10 / 11 x64）

前往 [**GitHub Releases**](https://github.com/Arcticus17/pts/releases/latest) 下载 `PTS_0.5.0_x64-setup.exe`（约 4.04 MB，内置 `pts-mcp.exe` 侧车，支持直接覆盖升级并保留原有 `%USERPROFILE%\.pts` 技能库与配置）一键安装即可使用。

## 核心能力（v0.5.0）

- **双轨桌面录制与画布局部插录（`pts-win` + `pts-core`）**：`PerMonitorV2` DPI、`< 1ms` `WH_MOUSE_LL`/`WH_KEYBOARD_LL` + `RIDEV_INPUTSINK` 时间戳双向去重、`CUIAutomation8` 独立 MTA COM 采集（支持桌面图标、透明覆盖层穿透与 Windows 搜索沉浸式窗口）、点击前环形帧缓冲、中文输入法 `ValuePattern` / `TextPattern` 上屏捕获；支持在工作流画布任意连线或 `If / Else` 分支端口直接发起**局部插录**并自动接入分支。
- **可视化 DAG 工作流引擎（`pts-workflow` + `WorkflowCanvas`）**：画布 / 时间轴双视图无缝切换，旧版线性技能自动无损升级为 v2 图工作流；内置 `If / Else 条件分支`（变量 / 窗口 / UIA / OCR 状态判断）、`Loop 循环容器`（列表遍历与固定次数重复）、`LLM 大模型推理`（文本推理 / JSON Schema 提取 / 屏幕识图）、`人工介入（HumanGate）`、`SubSkill 子技能`（嵌套复用与防环检测）、`读取屏幕 / 剪贴板（Extract）`、`变量变换（Transform）`、`阶段分组（StageGroup）` 与 `注释便签（Comment）`，支持 `Ctrl+D` / `Ctrl+C`+`Ctrl+V` 节点与循环容器克隆。
- **离线语音边做边说（`pts-asr`）**：WinMM 16 kHz 单声道采集 → 自适应噪声底 VAD → 内置 WinHTTP 流式校验与镜像回退一键安装 **SenseVoice-Small INT8** + `sherpa-onnx` v2 离线批量转写，与操作步骤时间轴毫秒级对齐并直接显示在步骤下方。
- **Workflow-aware 增量 AI 编译与 4 级定位自愈（`pts-compiler` + `pts-win`）**：原生 WinHTTP 直连 BYOK 模型（DeepSeek / 通义千问 / OpenAI / Ollama），编译时保留手工分支、循环、LLM 与分组结构，仅增量编译新增 `UiAction` 节点并合并输入变量，同步生成红框图文教程 `SKILL.md`；回放默认 0-Token **Tier 1 (UIA) → Tier 2 (视觉 NCC) → Tier 2.5 (WinRT 离线 OCR)**，漂移时按需触发 **Tier 3 VLM 自愈** 或 **Tier 4 断点示教学习**（持久化至 `patches/`）。
- **Precision Studio 双主题三栏工作台、灵动岛 HUD 与 Quick Launcher（`apps/desktop`）**：浅色（`#f8f9fb`）/ 深色（`#0b0d12`）/ 跟随系统三态跨隔离 WebView2 窗口实时同步；三栏工作台（技能归档管理、画布/时间轴编排、可折叠运行变量与可复制换行控制台）+ `420×76` 全透明曜石**灵动岛录演胶囊（HUD）**（拖拽握把、同心雷达信标、5 态徽标、5 柱动态声波与底部回放进度细线）+ Spotlight 悬浮快速启动器（默认 `Ctrl+Alt+Space`，快捷录屏 `Ctrl+Alt+R`）+ 系统托盘常驻与一次授权免重复 UAC 静默提权。
- **自包含子技能隐私分享（`.skill`）**：纯 Rust 零依赖 ZIP 白名单打包导出与一键导入，自动递归打包传递依赖的 `SubSkill`、执行敏感文本脱敏与焦点外背景马赛克打码，并在导入时自动去重与重映射子技能引用 ID。
- **标准 MCP Server v2（`pts-mcp`）**：独立控制台二进制 `pts-mcp.exe`（stdio JSON-RPC 2.0），支持完整 DAG 工作流执行、已归档子技能内部解析与 `End.outputs` 结构化结果输出；自动暴露 `pts_list_skills`、`pts_get_skill_guide`、`pts_run_skill` 与动态 `run_skill_<id>` 工具及 `pts://skills/<id>/*` 资源，内置红灯确认拦截与物理急停护栏。

---

## 工作区模块结构（Workspace Architecture）

| 模块路径 | 职责说明 |
|---|---|
| `crates/pts-core` | 技能数据模型（`SkillPackage` / `WorkflowGraph`）、Stage 1 预清洗、视觉 NCC 匹配、脱敏与 `.skill` ZIP 白名单打包 |
| `crates/pts-win` | Windows 键鼠钩子、UIA COM 采集、WinRT OCR、桌面/搜索/终端/UAC 启动适配、`pts-mcp` 执行器与焦点打码 |
| `crates/pts-workflow` | v2 DAG 工作流执行引擎（`Condition`、`Loop`、`Llm`、`HumanGate`、`SubSkill`、`Extract`、`Transform`、`End.outputs`） |
| `crates/pts-compiler` | BYOK LLM 增量工作流编译器、`SKILL.md` 生成、Workflow `Llm` 节点推理与 VLM 定位自愈 |
| `crates/pts-asr` | WinMM 麦克风采集、VAD 分段、`sherpa-onnx` v2 + SenseVoice-Small 离线转写与流式安装器 |
| `crates/pts-mcp` | 标准 stdio JSON-RPC 2.0 MCP Server（产出独立控制台二进制 `pts-mcp.exe`） |
| `crates/pts-probe` | CLI 探针与诊断工具（自检、录演、编译、回放） |
| `apps/desktop` | Tauri v2 + Svelte 5 Precision Studio 三栏主工作台、灵动岛 HUD 与全局 Quick Launcher |

---

## 快速开始

### 1. 开发模式启动 PTS Studio（推荐管理员权限 PowerShell）

```powershell
git clone https://github.com/Arcticus17/pts.git
cd pts/apps/desktop
npm install
npm run tauri dev
```

### 2. 一键构建 Windows NSIS 正式安装包（含 `pts-mcp.exe`）

```powershell
cd pts
powershell -ExecutionPolicy Bypass -File .\scripts\build-release.ps1
```

构建完成后安装包位于 `target\release\bundle\nsis\PTS_0.5.0_x64-setup.exe`。

### 3. 接入外部 AI Agent（MCP Server · stdio）

在 PTS Studio 的 **「设置与 MCP → 快捷与 MCP」** 中点击 **「复制客户端 JSON」**（可先点「一键自检 MCP」验证握手），粘贴到 Claude Desktop / Cursor / Antigravity 的 MCP 配置中：

```json
{
  "mcpServers": {
    "pts": {
      "command": "C:\\Users\\<你的用户名>\\AppData\\Local\\PTS\\pts-mcp.exe",
      "args": []
    }
  }
}
```

也可通过 `--skills-dir <目录>` 显式指定技能库路径；或从命令行验证：

```powershell
.\target\release\pts-mcp.exe --version
```

### 4. CLI 探针命令（`pts-probe`）

```powershell
# 环境自检与麦克风 / ASR 诊断
cargo run -p pts-probe -- self-test
cargo run -p pts-probe -- diagnose
cargo run -p pts-probe -- mic-test --duration 6

# 边操作边说录制（双击 Esc 或鼠标甩入左上角随时停止）
cargo run -p pts-probe -- record --out .\probe-runs\voice1 --duration 45 --voice

# 1 次 LLM 编译（将语音规则与操作序列编译为变量化 Skill + SKILL.md）
$env:DEEPSEEK_API_KEY = "你的Key"
cargo run -p pts-probe -- compile --dir .\probe-runs\voice1

# 0-Token 回放（先 --dry-run 预演定位，再前台执行；可选 --heal 开启 VLM 自愈）
cargo run -p pts-probe -- replay --dir .\probe-runs\voice1 --dry-run
cargo run -p pts-probe -- replay --dir .\probe-runs\voice1 --delay-ms 500 --var keyword="Rust"
```

### 5. 本地离线 SenseVoice-Small 语音引擎

推荐直接在 PTS Studio **「设置与 MCP → 离线语音与麦克风」** 中选择「国内镜像加速」并点击 **「一键安装 SenseVoice 离线语音」**，将自动安装至：
- 模型目录：`%LOCALAPPDATA%\PTS\models\sense-voice\`（`model.int8.onnx` + `tokens.txt`）
- 推理引擎：`%LOCALAPPDATA%\PTS\asr\sherpa-onnx-offline.exe`
