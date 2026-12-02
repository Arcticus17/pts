param(
    [switch]$SkipTests
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$DesktopDir = Join-Path $RepoRoot "apps\desktop"
$BinariesDir = Join-Path $DesktopDir "src-tauri\binaries"
$McpTarget = Join-Path $BinariesDir "pts-mcp-x86_64-pc-windows-msvc.exe"

Write-Host "==> PTS v0.3.0 Windows NSIS 正式安装包构建" -ForegroundColor Cyan

Push-Location $RepoRoot
try {
    if (-not $SkipTests) {
        Write-Host "[1/4] 运行工作区 Rust 单元测试..." -ForegroundColor Yellow
        cargo test --workspace --exclude pts-desktop
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    Write-Host "[2/4] 编译 pts-mcp.exe (release)..." -ForegroundColor Yellow
    cargo build --release -p pts-mcp
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    New-Item -ItemType Directory -Force -Path $BinariesDir | Out-Null
    Copy-Item -Force (Join-Path $RepoRoot "target\release\pts-mcp.exe") $McpTarget
    $mcpSizeMb = [Math]::Round((Get-Item $McpTarget).Length / 1MB, 2)
    Write-Host "    已打包侧车：$McpTarget ($mcpSizeMb MB)" -ForegroundColor Green

    Write-Host "[3/4] 校验前端 TypeScript 与 Svelte 5..." -ForegroundColor Yellow
    Push-Location $DesktopDir
    try {
        npm run check
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

        Write-Host "[4/4] 构建 Tauri v2 Release 与 NSIS 安装器 (.exe)..." -ForegroundColor Yellow
        npx tauri build --bundles nsis --config src-tauri/tauri.release.conf.json
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }

    $nsisDir = Join-Path $RepoRoot "target\release\bundle\nsis"
    $installers = Get-ChildItem -Path $nsisDir -Filter "*.exe" -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending
    if ($installers) {
        $latest = $installers[0]
        $sizeMb = [Math]::Round($latest.Length / 1MB, 2)
        Write-Host "`n构建完成！安装程序：" -ForegroundColor Green
        Write-Host "  $($latest.FullName) ($sizeMb MB)" -ForegroundColor White
    } else {
        Write-Host "`n未在 $nsisDir 找到生成的 .exe 安装包，请检查上方 Tauri 构建日志。" -ForegroundColor Red
        exit 1
    }
} finally {
    Pop-Location
}
