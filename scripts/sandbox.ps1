# Theme sandbox: a live-reloading copy of Metro Notch next to the installed one.
# - builds with Slint live preview (edits to ui/*.slint restyle the running window; Rust changes need a re-run)
# - uses its own data folder (a copy of your settings, with launch at startup off) so your real setup is untouched
# - opens the island on Home and keeps it open
# Usage: powershell -File scripts/sandbox.ps1 [-Theme 8] [-Page 0] [-Fresh]
param([int]$Theme = -1, [int]$Page = 0, [switch]$Fresh)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$target = Join-Path $root '.build\live'
$data = Join-Path $target 'sandbox'
$dir = Join-Path $data 'Notch'

if ($Fresh -and (Test-Path $dir)) { Remove-Item -Recurse -Force $dir }
if (-not (Test-Path $dir)) {
    New-Item -ItemType Directory -Force $dir | Out-Null
    $real = Join-Path $env:APPDATA 'Notch'
    if (Test-Path $real) { Copy-Item (Join-Path $real '*') $dir -Recurse -Force }
}
$st = Join-Path $dir 'settings.toml'
if (Test-Path $st) {
    $t = Get-Content $st -Raw
    $t = $t -replace '(?m)^launch_at_startup = true', 'launch_at_startup = false'
    if ($Theme -ge 0) { $t = $t -replace '(?m)^theme = \d+', "theme = $Theme" }
    [IO.File]::WriteAllText($st, $t)   # UTF-8 without BOM: the TOML reader rejects a BOM
}

# stop a running sandbox first: its exe is locked while it runs
Get-CimInstance Win32_Process -Filter "name='notch.exe'" | Where-Object { $_.ExecutablePath -like "$target*" } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
$env:SLINT_LIVE_PREVIEW = '1'
$env:CARGO_TARGET_DIR = $target
Push-Location $root
try { cargo build --features live } finally { Pop-Location }
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$env:NOTCH_DATA_DIR = $data
$env:NOTCH_ALLOW_MULTI = '1'
$env:NOTCH_PAGE = "$Page"
Start-Process (Join-Path $target 'debug\notch.exe')
Write-Host "Sandbox running from $target (data: $dir). Edit ui/*.slint and the window restyles live."
