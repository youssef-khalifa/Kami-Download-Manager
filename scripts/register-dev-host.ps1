<#
.SYNOPSIS
    Registers the development native-messaging host for Chrome, Edge and Firefox (current user).

.DESCRIPTION
    Writes two host manifests to %LOCALAPPDATA%\Sluice\dev-host\ and points each browser's
    per-user registry key at them:
      HKCU:\Software\Google\Chrome\NativeMessagingHosts\local.sluice.host
      HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\local.sluice.host
      HKCU:\Software\Mozilla\NativeMessagingHosts\local.sluice.host
    Only the development extension may start the host: the Chromium id is derived from the
    "key" in extension\manifest.json, the Firefox id is its gecko id. The installer takes
    over this job in the deployment flow. Undo with unregister-dev-host.ps1.

    -WhatIf shows every step without writing anything.

.PARAMETER HostPath
    The sluice-host.exe to register. Default: target\debug\sluice-host.exe of this repository.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\register-dev-host.ps1
#>
[CmdletBinding(SupportsShouldProcess)]
param(
    [string]$HostPath
)

$ErrorActionPreference = 'Stop'
$hostName = 'local.sluice.host'
# Windows PowerShell 5.1 leaves $PSScriptRoot empty inside param() defaults, so the default
# host path is set here.
$root = Split-Path -Parent $PSScriptRoot
if (-not $HostPath) {
    $HostPath = Join-Path $root 'target\debug\sluice-host.exe'
}

$hostExe = (Resolve-Path -LiteralPath $HostPath).ProviderPath
$extension = Get-Content -Raw -LiteralPath (Join-Path $root 'extension\manifest.json') | ConvertFrom-Json

# Chromium extension id: SHA-256 of the public key, first 32 hex digits mapped 0-f to a-p.
$sha256 = [System.Security.Cryptography.SHA256]::Create()
try {
    $hash = $sha256.ComputeHash([Convert]::FromBase64String($extension.key))
}
finally {
    $sha256.Dispose()
}
$chromiumId = -join ($hash[0..15] | ForEach-Object { [char](97 + ($_ -shr 4)); [char](97 + ($_ -band 15)) })
$geckoId = $extension.browser_specific_settings.gecko.id

$description = 'Sluice browser helper (development)'
$chromium = [ordered]@{
    name            = $hostName
    description     = $description
    path            = $hostExe
    type            = 'stdio'
    allowed_origins = @("chrome-extension://$chromiumId/")
}
$firefox = [ordered]@{
    name               = $hostName
    description        = $description
    path               = $hostExe
    type               = 'stdio'
    allowed_extensions = @($geckoId)
}

$dir = Join-Path $env:LOCALAPPDATA 'Sluice\dev-host'
$chromiumManifest = Join-Path $dir 'chromium.json'
$firefoxManifest = Join-Path $dir 'firefox.json'
# UTF-8 without a byte-order mark: browsers refuse a manifest that starts with one.
$utf8 = New-Object System.Text.UTF8Encoding($false)
if ($PSCmdlet.ShouldProcess($dir, 'write the host manifests')) {
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    [System.IO.File]::WriteAllText($chromiumManifest, ($chromium | ConvertTo-Json), $utf8)
    [System.IO.File]::WriteAllText($firefoxManifest, ($firefox | ConvertTo-Json), $utf8)
}

$registrations = @(
    @{ Key = "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$hostName"; Manifest = $chromiumManifest },
    @{ Key = "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$hostName"; Manifest = $chromiumManifest },
    @{ Key = "HKCU:\Software\Mozilla\NativeMessagingHosts\$hostName"; Manifest = $firefoxManifest }
)
foreach ($registration in $registrations) {
    if ($PSCmdlet.ShouldProcess($registration.Key, "point at $($registration.Manifest)")) {
        if (-not (Test-Path -LiteralPath $registration.Key)) {
            New-Item -Path $registration.Key -Force | Out-Null
        }
        Set-Item -LiteralPath $registration.Key -Value $registration.Manifest
    }
}

Write-Output "Host:      $hostExe"
Write-Output "Chromium:  chrome-extension://$chromiumId/"
Write-Output "Firefox:   $geckoId"
