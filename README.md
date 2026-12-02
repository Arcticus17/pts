# PTS — Products to Skills

> **像教实习生一样，边操作边说一遍，电脑就学会了。**

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](./LICENSE)
[![Platform: Windows 10/11](https://img.shields.io/badge/Platform-Windows_10%2F11_x64-0078D6.svg)](https://github.com/Arcticus17/pts/releases)

`PTS` 是一个面向 Windows 桌面的 **Show-to-Skill** 自动化、图文技能生成与 **MCP Server** 工具。详细产品与架构蓝图见 [DESIGN.md](./DESIGN.md)，版本更新见 [RELEASE_NOTES.md](./RELEASE_NOTES.md)。

## 直接下载安装（Windows 10 / 11 x64）

前往 [**GitHub Releases**](https://github.com/Arcticus17/pts/releases/latest) 下载 `PTS_0.3.0_x64-setup.exe`（约 2.9 MB，内置 `pts-mcp.exe` 侧车）一键安装即可使用。

## 核心能力（v0.3.0）

- **双轨桌面录制（`pts-win` + `pts-core`）**：`PerMonitorV2` DPI、`< 1ms` `WH_MOUSE_LL`/`WH_KEYBOARD_LL` + `RIDEV_INPUTSINK` 多路去重采集、`CUIAutomation8` 独立 MTA COM 采集、点击前 ~50ms 环形帧缓冲、中文输入法 `ValuePattern` / `TextPattern` 上屏捕获、220ms 帧差分预清洗。
- **离线语音边做边说（`pts-asr`）**：Windows 原生 WinMM 16 kHz 单声道采集 → 自适应噪声底 VAD → 内置 WinHTTP 镜像一键安装 **SenseVoice-Small INT8** + `sherpa-onnx` 离线批量转写，与操作步骤时间轴毫秒级对齐并直接显示在步骤下方。
- **1 次 LLM 编译与 4 级定位自愈（`pts-compiler` + `pts-win`）**：原生 WinHTTP 直连 BYOK 模型（DeepSeek / 通义千问 / OpenAI / Ollama），单次编译生成变量化 `skill.json` + 红框图文教程 `SKILL.md`；回放默认 0-Token **Tier 1 (UIA) → Tier 2 (视觉 NCC) → Tier 2.5 (WinRT 离线 OCR)**，漂移时按需 **Tier 3 VLM 自愈** 或 **Tier 4 单次示教学习** 并写入 `patches/`。
- **隐私脱敏分享（`.skill`）**：纯 Rust 零依赖 ZIP 白名单打包导出与一键导入，支持敏感文本脱敏与焦点外背景马赛克。
- **系统托盘常驻 + 全局快捷键 Quick Launcher（`apps/desktop`）**：暖纸工作台浅色 UI + 墨黑灵动岛悬浮 HUD + Spotlight 风格悬浮快速启动器（默认 `Ctrl+Alt+Space`，全局录屏快捷键 `Ctrl+Alt+R`）。
- **标准 MCP Server（`pts-mcp`）**：零外部运行时依赖的 stdio JSON-RPC 2.0 MCP Server，将本地 PTS 技能库直接暴露为 Claude Desktop、Cursor、Antigravity 等外部 AI Agent 可调用的工具与 `SKILL.md` 资源，并强制执行红灯确认与物理急停护栏。
- **Windows 正式安装程序（NSIS）**：支持一键打包简体中文/英文 `PTS_0.3.0_x64-setup.exe`（内置 `pts-mcp.exe` 侧车）。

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

构建完成后安装包位于 `target\release\bundle\nsis\PTS_0.3.0_x64-setup.exe`。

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
