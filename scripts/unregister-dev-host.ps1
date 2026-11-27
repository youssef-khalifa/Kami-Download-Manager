<#
.SYNOPSIS
    Removes what register-dev-host.ps1 created: three registry keys and the host manifests.

.DESCRIPTION
    Deletes only Sluice's own entries (local.sluice.host) under the current user's browser
    keys and the folder %LOCALAPPDATA%\Sluice\dev-host. -WhatIf shows the steps without
    removing anything.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\unregister-dev-host.ps1
#>
[CmdletBinding(SupportsShouldProcess)]
param()

$ErrorActionPreference = 'Stop'
$hostName = 'local.sluice.host'

$keys = @(
    "HKCU:\Software\Google\Chrome\NativeMessagingHosts\$hostName",
    "HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\$hostName",
    "HKCU:\Software\Mozilla\NativeMessagingHosts\$hostName"
)
foreach ($key in $keys) {
    if ((Test-Path -LiteralPath $key) -and $PSCmdlet.ShouldProcess($key, 'remove')) {
        Remove-Item -LiteralPath $key -Recurse -Force
    }
}

$dir = Join-Path $env:LOCALAPPDATA 'Sluice\dev-host'
if ((Test-Path -LiteralPath $dir) -and $PSCmdlet.ShouldProcess($dir, 'remove')) {
    Remove-Item -LiteralPath $dir -Recurse -Force
}

Write-Output "Unregistered $hostName"
