# PTS (Products to Skills) — Engineering Guardrails, Project State & Hard-Won Lessons

> 本规则文件沉淀实机开发中踩过的关键坑、已完成里程碑与已定型的前端设计体系，所有后续功能开发、重构与修 Bug 必须先对照以下约束检查。

## 1. UI / UX 与数据一致性铁律

1. **展示字段与执行字段禁止割裂**：步骤卡片上所有决定真实回放行为的参数（如 `TypeText` 的 `step.action.text`、快捷键等）必须直接可编辑并与步骤标题同步；绝不能让用户只能改标题 (`intent`) 而实际执行字段 (`action.text`) 保持只读，导致运行时顶掉用户输入。
2. **输入框占位符禁止误导用户输入语法符号**：普通输入框 placeholder 不要写「支持 `{{变量名}}`」诱使用户手包花括号；变量抽离应提供显式「设为变量」按钮，同时在回放替换 `substitute_vars` 中对未声明且含中文/空格/标点的意外 `{{...}}` 做自动剥离容错。
3. **运行日志与错误必须完整可读且可一键复制**：日志详情禁止用 `white-space: nowrap; text-overflow: ellipsis` 截断报错，必须自动换行、允许选中（`user-select: text`），并提供「一键复制日志」按钮；异常分支必须记录真实耗时，禁止硬编码 `0 ms`。
4. **耗时操作绝不阻塞 UI 线程**：涉及网络（LLM / VLM / ASR）或原生系统对话框（`IFileOpenDialog`）的 Tauri 命令必须为 `pub async fn` + `tauri::async_runtime::spawn_blocking`。
5. **画布弹层层叠与滚轮事件隔离**：可缩放画布（`WorkflowCanvas`）上的所有悬浮下拉菜单（如顶部「+ 添加节点」与 `Loop` 容器内「+ 内部节点」）必须通过 `onwheel={(e) => e.stopPropagation()}` 阻止滚轮事件冒泡触发画布缩放，且打开内部菜单的 `Loop` 容器必须提升 `z-index`（如 `.menu-open` 抬升至子节点之上），防止菜单被相邻子节点遮盖。

## 2. Windows 桌面端权限、窗口与状态管理铁律

1. **WebView2 多窗口严禁共享 `userDataFolder`**：Tauri v2 中普通窗口（`main`）、透明悬浮窗（`hud`）与快速启动器（`launcher`）共享默认目录会触发 `HRESULT(0x800700AA) ERROR_BUSY`。必须在 `.setup()` 中顺序创建并各自隔离 `data_directory` + 真实写入探针，且冲突时支持回退到 per-PID 目录；`launcher` 失焦自动隐藏需保留 ~300 ms 宽限期防唤出瞬间闪烁关闭。
2. **目录写入必须经过真实写入探针，且不得写入 `src-tauri/`**：禁止假设 `C:\Users\<user>` 或 `%LOCALAPPDATA%` 一定可写（受限终端 / Defender 受控文件夹访问会报 `os error 5`）。默认回退目录必须位于 `src-tauri/` 之外（如 `pts/.pts-data`）以免触发 `tauri dev` 无限重编，并保留原生目录选择器。
3. **受保护目录删除必须优雅降级**：`fs::remove_dir_all` 遇 `PermissionDenied (os error 5)` 时，自动加入 `hidden_skills` 从技能库列表隐藏并清晰告知用户，不要直接阻断操作。
4. **全局任务锁必须先校验后加锁 + RAII 释放**：`recorder_stop` / `replay_abort` 等状态锁必须在目录创建等前置校验完成后再获取，后台线程顶部必须使用 `Drop` Guard 确保任何提前退出或 panic 都能释放锁；前端启动与 HMR 后需主动拉取 `get_runtime_status` 同步真实状态。
5. **一次授权免重复弹窗提权与非管理员提示护栏**：Release 正式版首次普通权限启动时仅弹一次系统 UAC（`initial_admin_prompted = true`）：若用户拒绝则保留普通权限与顶部「以管理员身份重启」提示条且后续不再主动弹 UAC；若用户同意，则管理员实例自动按当前用户 SID 注册按需 `HighestAvailable` 计划任务 `PTS_LaunchElevated`（含 `.elevated-ack` 握手与 `NORMAL_PRIORITY_CLASS` 校准），后续打开免 UAC 静默提权启动，并可在设置页随时开关。
6. **原生全局快捷键与 MCP 子系统规范**：Win32 `RegisterHotKey` 专用消息线程必须在发布 `thread_id` 前先调用一次 `PeekMessageW` 创建线程消息队列，并禁用无修饰键或纯 `Shift+字母` 以免拦截正常打字；标准 stdio MCP Server 必须独立为控制台子系统二进制 `pts-mcp.exe`（绝不可复用带 `windows_subsystem = "windows"` 的 GUI 主进程），`stdout` 仅输出合法 JSON-RPC 行，含 `ConfirmBefore` 红灯步骤的技能在未传 `approve_confirmations=true` 时默认拦截。
7. **透明 WebView2 窗口严禁根 `<html>` 残留画布底色**：全局样式若对 `html, body` 设置了 `background: var(--bg-canvas)`，仅覆盖 `body.hud-body { background: transparent !important }` 会导致根元素 `<html>` 仍在阴影外边距区渲染浅白方框；必须对 `html.transparent-window` / `html:has(body.hud-body)` / `html:has(body.launcher-body)` 同步强制 `background: transparent !important`，且 HUD 预留阴影安全区（`420×76` 舞台承载 `396×52` 胶囊）避免阴影被窗口边界硬裁切。

## 3. Windows 采集与回放引擎铁律

1. **多路输入捕获必须按点击时间戳双向去重，禁止互相误杀或双发**：`WH_MOUSE_LL` 收到 `WM_MOUSEMOVE` 绝不能关闭 `GetAsyncKeyState` 与 Raw Input (`RIDEV_INPUTSINK`) 兜底；`WH_MOUSE_LL` 与 `WM_INPUT` 需分槽记录时间戳（`last_ll_click_ms` / `last_raw_click_ms`，跨源 ≤40 ms 窗口去重），防止同一次物理点击双发被预清洗误合并成假 `DoubleClick`。
2. **Electron / 富文本中文输入法上屏采集**：不能只读取 `IUIAutomationValuePattern`，必须补 `IUIAutomationTextPattern::DocumentRange().GetText(...)` 回退（带短文本行数限制防误抓整页），并过滤浏览器内置新标签页 URL（`ntp.msn.com` / `edge://newtab` / `chrome://newtab`）。
3. **窗口查找、透明覆盖层绕过与桌面图标回放**：`find_window_by_app` 不能在 `OpenProcess` 返回空进程名时直接丢弃，需支持 `class_name + title` 回退、最小化 (`IsIconic`) 与隐藏托盘窗口；针对 Windows 桌面（`Progman` / `WorkerW` -> `SHELLDLL_DefView` -> `SysListView32`），UIA 采集与查找必须直接穿透 `NVIDIA GeForce Overlay DT` 等全屏点击穿透覆盖层（核对 PID 并在桌面场景直查 `SysListView32`），回放桌面步骤前先幂等最小化遮挡窗口（`reveal_desktop_if_needed`）。
4. **定位失败、桌面启动与 GPU 终端输入护栏**：真实回放遇元素或窗口未命中时，先执行智能轮询等待（`locate_step_with_wait`），仍未命中则进入 **Tier 4 断点示教**；`LocatorPatch` 必须持久化 `new_app` 以便跨窗口/桌面示教能真正学会；对 `DoubleClick` 示教若用户仅单击一次则自动补全双击，桌面双击打开应用后须轮询等待新应用前景窗口及终端 Shell 初始化完毕再继续后续键入，且严禁在焦点仍在桌面（`Progman`/`WorkerW`）时盲发 `TypeText` / `Enter`；对 WezTerm / Windows Terminal / Alacritty 等会丢弃 `KEYEVENTF_UNICODE` (`VK_PACKET`) 的 GPU 终端，自动通过临时备份/恢复 Windows 剪贴板 + 带真实硬件扫描码（`MapVirtualKeyW`）的 `Ctrl+Shift+V`（`mintty` 用 `Shift+Insert`）完成跨输入法稳定上屏。
5. **视觉与 OCR 定位防护**：Tier 2 NCC 模板匹配必须保留 `stddev < 6.0` 纯色块拦截；Tier 2.5 WinRT OCR 匹配前必须折叠汉字之间自动插入的空格（如 `"发 送"` → `"发送"`）。
5.1 **Windows 搜索 / UWP 沉浸式窗口与 UAC 启动护栏**：Win8+ 的 `EnumWindows` **不会枚举** `SearchHost.exe` / `StartMenuExperienceHost.exe` 等沉浸式 `Windows.UI.Core.CoreWindow`，窗口查找必须合并 `GetForegroundWindow` + `FindWindowExW(NULL, …, "Windows.UI.Core.CoreWindow")`，UIA 根扫描未命中时还要穿透其内嵌 WebView2 子 HWND；HUD 必须 `.focused(false)`，避免抢走搜索栏焦点。`ConfirmBefore` 红灯确认必须在唤起搜索栏**之前**完成；搜索栏/桌面启动类点击（含 Tier 4 示教点击）之后，若下一步不在搜索栏，必须先拍点击前窗口快照，再调用 `wait_for_launched_app_window` 等新窗口出现（UAC 安全桌面期间 `GetForegroundWindow()==NULL`，最长等 25 s），等到终端 Shell 就绪后才能继续 `TypeText` / `Enter`；`SendInput` 返回 0 时要区分 UAC 安全桌面和 UIPI 两种原因，给出明确报错。
6. **大文件流式下载完整性与镜像回退**：WinHTTP 流式下载严禁只做粗略最小体积检查，必须严格比对 `Content-Length` 与 API `expected_size`（任何中途断流立即删 `.part` 并切换下一镜像），且将压缩包解压校验纳入镜像回退环；`sherpa-onnx` Windows 优先拉取 `win-x64-shared-MT-Release-no-tts`（~17 MB，避免 250 MB+ 静态包代理截断）并递归复制全部 `*.dll`。
7. **Sherpa-ONNX v2 离线转写与麦克风 VAD 防护**：`sherpa-onnx-offline.exe` v2.x 将 JSON 结果输出到 `stdout`、文件名/耗时输出到 `stderr`（禁止混合解析时让 `stderr` 文件名覆盖 `stdout` 转写文本），且其 Windows ANSI `main` 不支持中文路径，批量推理需设 `current_dir` 传 ASCII 文件名并对非 ASCII 模型路径用 `GetShortPathNameW`；语音录制禁止 `.ok()` 吞掉麦克风启动错误，VAD 需保留全段音频回退兜底并将转写结果直接绑定到 `step.spoken_note` 立即可见。
8. **无宿主窗口快捷键、增量工作流编译与子技能自包含护栏**：`Hotkey` 节点需支持桌面 / Windows 搜索栏等无明确宿主窗口场景（`allow_desktop` 直发或自动识别系统搜索组合键如 `Win+S`）；对已编排分支/循环/LLM/`StageGroup` 的工作流执行 AI 编译必须走 `compile_workflow_incremental` 保留手工 DAG 结构；已归档技能（`archived_skills`）在主列表与 MCP `tools/list` 中隐藏，但作为 `SubSkill` 被引用时仍须可正常解析加载；`.skill` 导出必须递归打包 `subskills/<slug>/*`（含脱敏与打码）并在导入冲突时自动重映射 `NodeKind::SubSkill.skill_id`。

## 4. 工作区工程与构建纪律

1. **独立仓库规范**：当前 `E:\pts` 为完全独立仓库；全工作区保持 `0` 处 `use crate::*;` 通配符导入。
2. **轻量零坑依赖**：避免引入触发 `autocfg`（如 `chrono` / `num-traits`）或重型 C/TLS 链的 crate，优先纯 Rust 与 Windows 原生能力（WinHTTP、WinMM、WinRT OCR、`IFileOpenDialog` / `IFileSaveDialog`）。
3. **版本与 Shell 规范**：Rust `tauri` 与 npm `@tauri-apps/api` 保持同次版本（当前 `2.13.0`）；PowerShell 5.1 不支持 `&&`，统一使用 `; if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }`；读取 UTF-8 文件使用 `-Encoding UTF8`。
4. **实机调试说明**：Windows 全局输入捕获与跨权限窗口交互建议在原生管理员 PowerShell 中运行 `cd E:\pts\apps\desktop; npm run tauri dev`；用户已录制技能默认存放在 `%USERPROFILE%\.pts\skills`，已下载的离线 SenseVoice 模型与推理引擎存放在 `%LOCALAPPDATA%\PTS\`。

## 5. 当前项目进度与设计体系快照（供新会话直接接续）

- **已完成并通过实机验证的里程碑**：
  - **M1（录—编—跑闭环）**：Windows 键鼠/UIA/中文 IME 上屏采集、Stage 1 预清洗、1 次 BYOK LLM 编译抽变量与红灯确认、Tier 1 UIA + Tier 2 NCC 0-Token 回放、红框 `SKILL.md`。
  - **M2.1（鲁棒性与自愈）**：Tier 2.5 Windows WinRT 离线 OCR、智能轮询等待、Tier 4 断点示教学习（写回 `patches/`）、最小化/托盘/高权限窗口唤起、完整可换行日志与一键复制。
  - **M2.2（隐私分享生态）**：纯 Rust 零依赖 `.skill` ZIP 白名单打包导出 & 一键导入、敏感文本脱敏 + `*-context.png` 焦点隐私马赛克。
  - **M2.3（离线语音边做边说）**：SenseVoice-Small INT8 单进程批量离线转写（`sherpa-onnx-offline.exe` v2.x）、WinHTTP 流式镜像一键安装器（优先 ~17 MB `shared-MT-Release-no-tts`）、多麦克风切换与 2.5 秒实时试说测试、停止录制即刻对齐 `step.spoken_note`。
  - **M3.1（系统托盘常驻 + 全局快捷键 Quick Launcher）**：Tauri v2 原生系统托盘（关闭最小化至托盘 + 完整右键菜单）、Win32 `RegisterHotKey` 动态热更新线程（`pts-win::hotkey`，默认 `Ctrl+Alt+Space` 唤出启动器 / `Ctrl+Alt+R` 快捷录屏）、独立隔离 WebView2 的 Spotlight 风格 `LauncherApp.svelte`（支持搜索、内联变量填参即跑、`Ctrl+Enter` 跳回工作台）。
  - **M3.2（标准 MCP Server）**：新增零依赖纯 Rust stdio JSON-RPC 2.0 crate `crates/pts-mcp`（产出 `pts-mcp.exe`），暴露 `pts_list_skills` / `pts_get_skill_guide` / `pts_run_skill` 与动态 `run_skill_<id>` 工具、`pts://skills/<id>/*` 资源、红灯确认拦截与物理急停护栏；设置页支持一键实机握手自检与复制客户端 JSON。
  - **M3.3（Windows 正式安装器与发布说明）**：重新生成多分辨率 Warm Paper Studio 品牌图标（`32x32` / `128x128` / `128x128@2x` / 多帧 `icon.ico`）、NSIS 简体中文/英文 LZMA 打包配置（`tauri.release.conf.json` 同目录打包 `pts-mcp.exe` 侧车）、`scripts/build-release.ps1` 一键发布脚本与 `RELEASE_NOTES.md`。
  - **M4（`v0.5.0` 可视化 DAG 工作流引擎 Phase 1–3 & 灵动岛胶囊重塑）**：新增 `crates/pts-workflow` v2 DAG 执行引擎（`Condition`、`Loop`、`Llm` JSON Schema/Vision、`HumanGate`、`SubSkill` 防环嵌套、`Extract`、`Transform`、`Comment` 注释节点、`StageGroup` 分组、`End.outputs` 结构化输出），旧版线性技能无损自动迁移；Workflow-aware 增量 AI 编译、连线/分支端口画布局部插录（`.branch-rec` 自动拼接）、节点与循环容器复制（`Ctrl+D` / `Ctrl+C`+`Ctrl+V`）、单技能归档/取消归档、`pts-mcp` v2 图工作流执行以及 `.skill` 子技能递归打包与重映射导入；重塑 `420×76` 全透明无裁切曜石灵动岛 HUD（左侧拖拽握把、同心雷达信标、5 态徽标、5 柱对称动态声波与底部回放进度细线）。
- **已定型前端设计体系（请保持一致）**：
  - 风格：**「Precision Studio 极简精密工作台」明暗双主题体系**（见 `design-system/pts-studio/MASTER.md` 与 `apps/desktop/src/theme.ts`，支持浅色 `#f8f9fb` / 深色 `#0b0d12` / 跟随系统三态切换并通过 `pts-theme-changed` 事件跨隔离 WebView2 窗口实时同步；信号朱红录制 `--rec`、电光靛蓝交互 `--accent`、钴蓝变量 `--var-blue`），100% 矢量 SVG 图标（零 emoji）、WCAG AA 对比度与离线本地字体栈（适配严格 CSP）。
  - 三栏架构与组件拆分：`apps/desktop/src/components/{Sidebar,SkillInspector,WorkflowCanvas,NodeInspector,RunInspector,SettingsPanel,EmptyHero,Lightbox,Icons}.svelte` 与 `apps/desktop/src/workflowUtils.ts`（左侧技能库与采集栏支持归档管理 + 中央吸顶命令栏、可视化 DAG 画布与可筛选步骤时间轴双视图 + 右侧可折叠 `Ctrl+B` 上下文 `NodeInspector` 与「运行变量填参 & 结构化输出 & 实时运行控制台」`RunInspector`）+ 曜石黑灵动岛悬浮窗 `HudApp.svelte` + 双主题同步 Spotlight 快速启动器 `LauncherApp.svelte`；设置页为四栏分 Tab（AI 模型 / 离线语音与麦克风 / 技能存放目录 / 快捷与 MCP）；全局提示为右下角可选中悬浮 Toast。
- **后续演进方向（v1.0+ 候选）**：
  - 定时/条件触发任务与执行历史面板
  - 代码签名与 GitHub Releases 自动构建流水线
  - 跨机 `.skill` 市场索引与云端可选同步
