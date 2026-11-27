<#
.SYNOPSIS
    Live check of built Sluice executables: the browser path, then the window.

.DESCRIPTION
    browser-sim.mjs starts sluice-host.exe the way Chrome does and speaks native messaging to
    it: hello and ping with the app closed, an offer that starts the app, a refused address,
    a link hiding a right-to-left override, and --quit. ui-check.mjs then opens the window
    with WebView2's DevTools protocol on a local port (for this check only) and reads what
    the interface shows. Finally the logs are searched for addresses and file names.

    A throwaway data folder and pipe name keep the user's own Sluice data out of it. The
    folder is deleted when every check passes and kept for inspection otherwise. Needs
    Node.js 22.18 or later and the executables built for the chosen profile.

.PARAMETER Build
    debug (default) or release: which target folder to test.

.PARAMETER DevToolsPort
    Local port for WebView2's DevTools protocol during the window check.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\live\run.ps1 -Build release
#>
[CmdletBinding()]
param(
    [ValidateSet('debug', 'release')]
    [string]$Build = 'debug',
    [int]$DevToolsPort = 9333
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$appExe = Join-Path $repo "target\$Build\sluice.exe"
$hostExe = Join-Path $repo "target\$Build\sluice-host.exe"
foreach ($exe in @($appExe, $hostExe)) {
    if (-not (Test-Path $exe)) { throw "Build first: $exe is missing." }
}
# A running Sluice would receive the window check's launch (single instance) and its pipe
# would not be the throwaway one.
if (Get-Process -Name sluice -ErrorAction SilentlyContinue) {
    throw 'Quit Sluice first (tray menu, or sluice.exe --quit): the check starts its own instance.'
}

$suffix = [guid]::NewGuid().ToString('N').Substring(0, 8)
$data = Join-Path ([IO.Path]::GetTempPath()) "sluice-live-$suffix"
$env:SLUICE_DATA_DIR = $data
$env:SLUICE_PIPE = "\\.\pipe\sluice-live-$suffix"
Write-Host "Data folder: $data"
Write-Host "Pipe: $env:SLUICE_PIPE"
$failed = 0

Write-Host "`n== Browser path ($Build)"
& node (Join-Path $PSScriptRoot 'browser-sim.mjs') $hostExe $appExe
if ($LASTEXITCODE -ne 0) { $failed++ }

Write-Host "`n== Window ($Build)"
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$DevToolsPort"
$app = Start-Process -FilePath $appExe -PassThru
$null = $app.Handle # keeps the exit code readable after the process ends
Remove-Item Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
try {
    & node (Join-Path $PSScriptRoot 'ui-check.mjs') $DevToolsPort 'live-check.zip,invoice_fdp.exe'
    if ($LASTEXITCODE -ne 0) { $failed++ }
}
finally {
    $quit = Start-Process -FilePath $appExe -ArgumentList '--quit' -PassThru -Wait
    if (-not $app.WaitForExit(30000)) {
        Stop-Process -Id $app.Id
        Write-Host 'FAIL the app did not quit within 30 s'
        $failed++
    }
}
if ($quit.ExitCode -eq 0 -and $app.ExitCode -eq 0) {
    Write-Host 'PASS a second launch with --quit closed the app (both exit 0)'
}
else {
    Write-Host "FAIL --quit exited $($quit.ExitCode), the app exited $($app.ExitCode)"
    $failed++
}

Write-Host "`n== Logs"
$logs = Join-Path $data 'logs'
Get-ChildItem $logs -File | ForEach-Object {
    Write-Host "--- $($_.Name)"
    Get-Content $_.FullName | ForEach-Object { Write-Host $_ }
}
$leaks = Select-String -Path (Join-Path $logs '*') -Pattern 'invoice|/files/|%E2|ui-check|live-check'
if ($leaks) {
    Write-Host 'FAIL addresses or file names reached the logs:'
    $leaks | ForEach-Object { Write-Host "  $($_.Line)" }
    $failed++
}
else {
    Write-Host 'PASS the logs hold no address or file name'
}

if ($failed -eq 0) {
    Remove-Item -Recurse -Force $data
    Write-Host "`nAll live checks passed."
    exit 0
}
Write-Host "`n$failed group(s) of live checks failed; data kept in $data"
exit 1
