# Auto-reload dev runner for Notch (Windows PowerShell 5.1 compatible)
$ErrorActionPreference = 'Continue'
$root = (Resolve-Path (Split-Path -Parent $PSScriptRoot)).Path
Set-Location $root

$env:CARGO_TARGET_DIR = Join-Path $root '.build\dev'
$exe = Join-Path $root '.build\dev\debug\notch.exe'
$script:proc = $null

function Stop-Notch {
    if ($script:proc -and -not $script:proc.HasExited) {
        Stop-Process -Id $script:proc.Id -Force -ErrorAction SilentlyContinue
        try { $script:proc.WaitForExit(3000) | Out-Null } catch {}
    }
    Get-Process -Name 'notch' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    $deadline = (Get-Date).AddSeconds(3)
    while ((Get-Process -Name 'notch' -ErrorAction SilentlyContinue) -and ((Get-Date) -lt $deadline)) {
        Start-Sleep -Milliseconds 50
    }
    Start-Sleep -Milliseconds 120
    $script:proc = $null
}

function Start-Notch {
    if (Test-Path $exe) {
        $script:proc = Start-Process -FilePath $exe -WorkingDirectory $root -PassThru
        Write-Host "[dev] Launched notch.exe (PID $($script:proc.Id))" -ForegroundColor Green
    } else {
        Write-Host "[dev] Missing binary: $exe" -ForegroundColor Red
    }
}

function Build-And-Run {
    Stop-Notch
    Write-Host "[dev] Building..." -ForegroundColor Cyan
    & cargo build
    $code = $LASTEXITCODE
    if ($code -eq 0) {
        Start-Notch
    } else {
        Write-Host "[dev] Build failed (exit $code). Waiting for next change..." -ForegroundColor Red
    }
}

$script:watchers = @()
$eventPrefix = 'NotchDev_'
$eventNames = @('Changed', 'Created', 'Renamed', 'Deleted')
$watchPattern = '\.(rs|slint|po)$|\\(Cargo\.toml|build\.rs)$'

# Clean up any stale subscriptions from an interrupted run in the same session
Get-EventSubscriber | Where-Object { $_.SourceIdentifier -like "$eventPrefix*" } | Unregister-Event -Force -ErrorAction SilentlyContinue
Get-Event | Where-Object { $_.SourceIdentifier -like "$eventPrefix*" } | Remove-Event -ErrorAction SilentlyContinue

function Add-Watcher([string]$path, [bool]$recursive, [string]$tag) {
    if (-not (Test-Path $path)) { return }
    $w = New-Object System.IO.FileSystemWatcher
    $w.Path = $path
    $w.IncludeSubdirectories = $recursive
    $w.Filter = '*.*'
    $w.NotifyFilter = [System.IO.NotifyFilters]'LastWrite, FileName, CreationTime, Size'
    $w.EnableRaisingEvents = $true
    foreach ($evName in $eventNames) {
        $srcId = "$($eventPrefix)$($tag)_$($evName)"
        Register-ObjectEvent -InputObject $w -EventName $evName -SourceIdentifier $srcId | Out-Null
    }
    $script:watchers += $w
}

$pending = $false
$lastChange = Get-Date
$changedFile = ''

try {
    Add-Watcher (Join-Path $root 'src') $true 'src'
    Add-Watcher (Join-Path $root 'ui') $true 'ui'
    Add-Watcher (Join-Path $root 'lang') $true 'lang'
    Add-Watcher $root $false 'root'

    Build-And-Run
    Write-Host "[dev] Watching src/, ui/, lang/, Cargo.toml, build.rs (Ctrl+C to stop)..." -ForegroundColor Yellow

    while ($true) {
        $ev = Wait-Event -Timeout 1
        while ($ev) {
            $id = $ev.EventIdentifier
            $srcId = $ev.SourceIdentifier
            $fullPath = $null
            if ($ev.SourceEventArgs -and $ev.SourceEventArgs.PSObject.Properties['FullPath']) {
                $fullPath = [string]$ev.SourceEventArgs.FullPath
            }
            Remove-Event -EventIdentifier $id -ErrorAction SilentlyContinue
            if ($srcId -like "$eventPrefix*" -and $fullPath -and ($fullPath -match $watchPattern)) {
                $pending = $true
                $lastChange = Get-Date
                $changedFile = $fullPath
            }
            $ev = Get-Event | Where-Object { $_.SourceIdentifier -like "$eventPrefix*" } | Select-Object -First 1
        }

        if ($pending -and (((Get-Date) - $lastChange).TotalMilliseconds -ge 500)) {
            $pending = $false
            $rel = if ($changedFile.StartsWith($root, [System.StringComparison]::OrdinalIgnoreCase)) {
                $changedFile.Substring($root.Length).TrimStart('\')
            } else {
                $changedFile
            }
            Write-Host "[dev] Change detected: $rel" -ForegroundColor Magenta
            Build-And-Run
        }
    }
} finally {
    Get-EventSubscriber | Where-Object { $_.SourceIdentifier -like "$eventPrefix*" } | Unregister-Event -Force -ErrorAction SilentlyContinue
    Get-Event | Where-Object { $_.SourceIdentifier -like "$eventPrefix*" } | Remove-Event -ErrorAction SilentlyContinue
    foreach ($w in $script:watchers) {
        $w.EnableRaisingEvents = $false
        $w.Dispose()
    }
    Stop-Notch
    Write-Host "[dev] Stopped." -ForegroundColor Yellow
}
