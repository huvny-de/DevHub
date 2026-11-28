<#
.SYNOPSIS
  Build (when sources changed), install and launch DevHub.

.DESCRIPTION
  - Builds src-tauri\target\release\devhub.exe if it is missing or older than the sources.
  - Installs it to %LOCALAPPDATA%\Programs\DevHub\DevHub.exe (so rebuilding never fights a running exe).
  - Creates Desktop + Start Menu shortcuts.
  - Starts DevHub (an already-running instance is just brought to front).

.EXAMPLE
  .\start.cmd                 # normal start
  .\start.cmd -Rebuild        # force a fresh release build
  .\start.cmd -Dev            # hot-reload dev mode (pnpm tauri dev)
  .\start.cmd -Autostart      # also start DevHub when Windows starts
  .\start.cmd -NoAutostart    # remove the Windows startup entry
#>
param(
    [switch]$Rebuild,
    [switch]$Dev,
    [switch]$Autostart,
    [switch]$NoAutostart
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$builtExe = Join-Path $root 'src-tauri\target\release\devhub.exe'
$installDir = Join-Path $env:LOCALAPPDATA 'Programs\DevHub'
$installedExe = Join-Path $installDir 'DevHub.exe'

function Write-Step($msg) { Write-Host "» $msg" -ForegroundColor Cyan }

function Assert-Tool($name, $hint) {
    if (-not (Get-Command $name -ErrorAction SilentlyContinue)) {
        throw "Thiếu '$name'. $hint"
    }
}

Set-Location $root

if ($Dev) {
    Assert-Tool 'pnpm' 'Cài Node + pnpm trước.'
    if (-not (Test-Path (Join-Path $root 'node_modules'))) { pnpm install }
    pnpm tauri dev
    exit $LASTEXITCODE
}

# ---------- build when needed ----------
function Test-NeedsBuild {
    if ($Rebuild -or -not (Test-Path $builtExe)) { return $true }
    $exeTime = (Get-Item $builtExe).LastWriteTimeUtc
    $watch = @('src', 'src-tauri\src', 'src-tauri\capabilities', 'src-tauri\icons', 'agent') |
        ForEach-Object { Join-Path $root $_ } | Where-Object { Test-Path $_ }
    $files = @(Get-ChildItem $watch -Recurse -File)
    $files += @('package.json', 'pnpm-lock.yaml', 'index.html', 'vite.config.ts',
        'src-tauri\Cargo.toml', 'src-tauri\Cargo.lock', 'src-tauri\tauri.conf.json', 'src-tauri\build.rs') |
        ForEach-Object { Join-Path $root $_ } | Where-Object { Test-Path $_ } | ForEach-Object { Get-Item $_ }
    return [bool]($files | Where-Object { $_.LastWriteTimeUtc -gt $exeTime } | Select-Object -First 1)
}

if (Test-NeedsBuild) {
    Assert-Tool 'pnpm' 'Cài Node + pnpm trước.'
    Assert-Tool 'cargo' 'Cài Rust (rustup) trước.'
    if (-not (Test-Path (Join-Path $root 'node_modules'))) {
        Write-Step 'pnpm install'
        pnpm install
        if ($LASTEXITCODE -ne 0) { throw 'pnpm install thất bại' }
    }
    Write-Step 'Build bản release (lần đầu mất vài phút)…'
    pnpm tauri build --no-bundle
    if ($LASTEXITCODE -ne 0) { throw 'Build thất bại' }
}

# ---------- install ----------
New-Item -ItemType Directory -Force -Path $installDir | Out-Null
$needCopy = -not (Test-Path $installedExe) -or
    ((Get-FileHash $builtExe).Hash -ne (Get-FileHash $installedExe).Hash)

if ($needCopy) {
    $running = @(Get-Process -Name 'DevHub' -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and ($_.Path -ieq $installedExe) })
    if ($running.Count -gt 0) {
        Write-Step 'Đóng DevHub đang chạy để cập nhật (vault sẽ khóa lại)…'
        $running | ForEach-Object { [void]$_.CloseMainWindow() }
        $running | ForEach-Object { if (-not $_.WaitForExit(5000)) { Stop-Process -Id $_.Id -Force } }
    }
    Write-Step "Cài vào $installDir"
    Copy-Item $builtExe $installedExe -Force
}

# ---------- shortcuts ----------
function Set-Shortcut($path) {
    $shell = New-Object -ComObject WScript.Shell
    $lnk = $shell.CreateShortcut($path)
    if ($lnk.TargetPath -ne $installedExe) {
        $lnk.TargetPath = $installedExe
        $lnk.WorkingDirectory = $installDir
        $lnk.IconLocation = "$installedExe,0"
        $lnk.Description = 'DevHub — projects, servers, domains & agent access'
        $lnk.Save()
        Write-Step "Shortcut: $path"
    }
}

Set-Shortcut (Join-Path ([Environment]::GetFolderPath('Desktop')) 'DevHub.lnk')
Set-Shortcut (Join-Path ([Environment]::GetFolderPath('Programs')) 'DevHub.lnk')

$startupLnk = Join-Path ([Environment]::GetFolderPath('Startup')) 'DevHub.lnk'
if ($Autostart) { Set-Shortcut $startupLnk }
if ($NoAutostart -and (Test-Path $startupLnk)) {
    Remove-Item $startupLnk -Force
    Write-Step 'Đã bỏ tự chạy cùng Windows'
}

# ---------- launch ----------
Write-Step 'Mở DevHub'
Start-Process -FilePath $installedExe -WorkingDirectory $installDir
