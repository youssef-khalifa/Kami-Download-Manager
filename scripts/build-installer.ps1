<#
.SYNOPSIS
    Builds the Sluice installer: target\release\bundle\nsis\Sluice_<version>_x64-setup.exe.
.DESCRIPTION
    In order:
      1. the browser extension (npm ci, npm run build), which the installer ships in
         %LOCALAPPDATA%\Sluice\extension;
      2. the release browser host, copied to app\src-tauri\binaries\ under the name Tauri expects
         for a sidecar (sluice-host-<target triple>.exe);
      3. the app and the installer: cargo tauri build with tauri.installer.conf.json, which adds
         the sidecar, the host manifests, the extension and the install hooks
         (app\src-tauri\installer\hooks.nsh) to tauri.conf.json.
    The installer is per user and needs no administrator rights. It registers the browser host
    for Chrome, Edge and Firefox, and its uninstaller removes those registrations. Check it with
    node scripts\live\installer-check.mjs.
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
#>
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Invoke-Step {
    param([string]$Name, [string]$Folder, [scriptblock]$Command)
    Write-Output "== $Name"
    Push-Location -LiteralPath $Folder
    try {
        & $Command
        if ($LASTEXITCODE -ne 0) { throw "$Name failed (exit $LASTEXITCODE)" }
    }
    finally {
        Pop-Location
    }
}

Invoke-Step 'Extension' (Join-Path $root 'extension') { npm.cmd ci; if ($LASTEXITCODE -eq 0) { npm.cmd run build } }

Invoke-Step 'Browser host' $root { cargo build --release -p sluice-host }
$triple = (rustc -vV | Select-String -Pattern '^host: (.+)$').Matches[0].Groups[1].Value
$binaries = Join-Path $root 'app\src-tauri\binaries'
New-Item -ItemType Directory -Force -Path $binaries | Out-Null
Copy-Item -LiteralPath (Join-Path $root 'target\release\sluice-host.exe') -Destination (Join-Path $binaries "sluice-host-$triple.exe") -Force

Invoke-Step 'App and installer' (Join-Path $root 'app') { cargo tauri build --config src-tauri/tauri.installer.conf.json }

$installer = Get-ChildItem -LiteralPath (Join-Path $root 'target\release\bundle\nsis') -Filter '*-setup.exe' |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
$hash = (Get-FileHash -LiteralPath $installer.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
Write-Output "Installer: $($installer.FullName)"
Write-Output "SHA-256:   $hash"
