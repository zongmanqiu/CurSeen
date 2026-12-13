# 依赖方向体检（PowerShell 兼容入口）。
#
# 规则本体已合并到 `build/layering_scan.py`（`5_test.bat` 用的是它）：
#   - 分层只允许高层知道低层；
#   - core / modules 禁用 windui / windows；
#   - `#[cfg(test)]` 区按测试豁免。
# 旧版这里另写了一套简化规则，与 layering_scan 长期漂移：非平台目录的
# `use windows::`（如 runtime/overlay/toasts.rs 取工作区）被误判，而颜色/尺寸
# 字面量规则又因路径正则筛不到任何文件而从未生效。保留本文件只为兼容
# 习惯调用，输出与退出码一律以 layering_scan.py 为准。
$ErrorActionPreference = 'Stop'
$script = Join-Path $PSScriptRoot 'layering_scan.py'

if (-not (Test-Path -LiteralPath $script)) {
    Write-Host "X 找不到 $script" -ForegroundColor Red
    exit 1
}

& python $script @args
exit $LASTEXITCODE
