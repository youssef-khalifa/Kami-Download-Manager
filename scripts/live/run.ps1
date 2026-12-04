<#
.SYNOPSIS
    Live check of built Sluice executables: the browser path, then the window, with real
    downloads from a local file server.

.DESCRIPTION
    file-server.mjs serves generated files on 127.0.0.1 at a capped rate; nothing leaves the
    machine. browser-sim.mjs starts sluice-host.exe the way Chrome does and speaks native
    messaging to it: hello and ping with the app closed, an offer that starts the app and its
    download, a refused address, a link hiding a right-to-left override, and --quit while the
    first download still runs, which must close the app within 5 s. ui-check.mjs then opens
    the window with WebView2's DevTools protocol on a local port (for this check only), reads
    what the interface shows, adds a third download through the form, sends the window's
    commands through its own IPC (pause, start, settings, add, remove), and waits until all
    three are complete. A second launch with --add then hands a fourth address to the running
    app, which must download it at once. Each saved file is then compared with the served one
    (size, SHA-256) and its Mark of the Web is read; no part file may be left, the download the
    quit cut short must have resumed with If-Range rather than started over, your Downloads
    folder must get nothing, and the logs are searched for addresses and file names.

    With FFmpeg on PATH, the file server also makes test streams (HLS in TS with separate
    audio, HLS in fragmented MP4, DASH, an AES-128 playlist and a live one). browser-sim.mjs
    asks probe_media about them and offers each one, ui-check.mjs waits until they are complete
    or refused, and each output is read back with ffprobe (picture, sound, length) and for its
    Mark of the Web. A refused stream must leave no file and no request past its playlist.
    Without FFmpeg these checks are skipped, and the last line says so.

    A throwaway data folder (which holds the download folder) and pipe name keep your own
    Sluice data and Downloads folder out of it. The data folder is deleted when every check
    passes and kept for inspection otherwise. Needs Node.js 22.18 or later and the
    executables built for the chosen profile.

.PARAMETER Build
    debug (default) or release: which target folder to test.

.PARAMETER DevToolsPort
    Local port for WebView2's DevTools protocol during the window check.

.PARAMETER Evidence
    Optional folder for a capture of the window (window.png), taken once every download is
    complete. The folder is created if missing and kept whatever the outcome.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File scripts\live\run.ps1 -Build release
#>
[CmdletBinding()]
param(
    [ValidateSet('debug', 'release')]
    [string]$Build = 'debug',
    [int]$DevToolsPort = 9333,
    [string]$Evidence = ''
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
$downloads = Join-Path $data 'downloads'
$null = New-Item -ItemType Directory -Path $data
$env:SLUICE_DATA_DIR = $data
$env:SLUICE_DOWNLOAD_DIR = $downloads
$env:SLUICE_PIPE = "\\.\pipe\sluice-live-$suffix"

# Your Downloads folder as Windows knows it: the folder the app would use without
# SLUICE_DOWNLOAD_DIR. Only the names this check creates are looked for in it.
$userDownloads = $null
try { $userDownloads = (New-Object -ComObject Shell.Application).NameSpace('shell:Downloads').Self.Path } catch { }
if (-not $userDownloads) { $userDownloads = Join-Path $env:USERPROFILE 'Downloads' }
$checkPatterns = @('live-check*', 'ui-check*', 'cli-check*', 'remove-check*', 'invoice?fdp*', '*.sluice-part',
    'Live check*', 'manifest (180p)*', '*.sluice-media')
function Get-CheckFile([string]$Folder) {
    if (-not (Test-Path -LiteralPath $Folder)) { return }
    foreach ($pattern in $checkPatterns) {
        Get-ChildItem -LiteralPath $Folder -Filter $pattern -Force -ErrorAction SilentlyContinue |
            ForEach-Object { $_.FullName }
    }
}
$alreadyThere = @(Get-CheckFile $userDownloads)

Write-Host "Data folder: $data"
Write-Host "Download folder: $downloads"
Write-Host "Your Downloads folder, which must stay untouched: $userDownloads"
Write-Host "Pipe: $env:SLUICE_PIPE"
$failed = 0
function Write-Check([string]$Name, [bool]$Ok, [string]$Detail = '') {
    $line = "$(if ($Ok) { 'PASS' } else { 'FAIL' }) $Name"
    if ($Detail) { $line += " ($Detail)" }
    Write-Host $line
    if (-not $Ok) { $script:failed++ }
}

Write-Host "`n== File server"
$manifest = Join-Path $data 'files.json'
$serverScript = Join-Path $PSScriptRoot 'file-server.mjs'
$server = Start-Process -FilePath node -ArgumentList "`"$serverScript`" `"$manifest`"" -NoNewWindow -PassThru `
    -RedirectStandardOutput (Join-Path $data 'file-server.log') -RedirectStandardError (Join-Path $data 'file-server.err')
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    while (-not (Test-Path -LiteralPath $manifest)) {
        if ($server.HasExited -or [DateTime]::UtcNow -gt $deadline) {
            throw "The file server did not start; see $(Join-Path $data 'file-server.err')"
        }
        Start-Sleep -Milliseconds 200
    }
    $served = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
    Write-Host "Serving $(@($served.files).Count) files on $($served.base), $($served.rate_bps / 1MB) MiB/s in total"

    Write-Host "`n== Browser path ($Build)"
    & node (Join-Path $PSScriptRoot 'browser-sim.mjs') $hostExe $appExe $manifest
    if ($LASTEXITCODE -ne 0) { $failed++ }

    Write-Host "`n== Window ($Build)"
    $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$DevToolsPort"
    $app = Start-Process -FilePath $appExe -PassThru
    $null = $app.Handle # keeps the exit code readable after the process ends
    Remove-Item Env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS
    $uiArgs = @($DevToolsPort, $manifest)
    if ($Evidence) {
        $null = New-Item -ItemType Directory -Force -Path $Evidence
        $uiArgs += (Join-Path (Resolve-Path $Evidence).Path 'window.png')
    }
    try {
        & node (Join-Path $PSScriptRoot 'ui-check.mjs') @uiArgs
        if ($LASTEXITCODE -ne 0) { $failed++ }

        # AC-07: a second launch hands --add to the running app, which starts it at once.
        $cli = @($served.files | Where-Object { $_.via -eq 'command line' })[0]
        $added = Start-Process -FilePath $appExe -ArgumentList @('--background', '--add', $cli.url) -PassThru -Wait
        Write-Check 'a second launch with --add hands the address over and exits (exit 0)' ($added.ExitCode -eq 0) "exit $($added.ExitCode)"
        $target = Join-Path $downloads $cli.saved_as
        $deadline = [DateTime]::UtcNow.AddSeconds(60 + 4 * $cli.size / $served.rate_bps)
        $marked = $false
        while (-not $marked -and [DateTime]::UtcNow -lt $deadline) {
            Start-Sleep -Milliseconds 250
            $marked = (Test-Path -LiteralPath $target) -and
                ($null -ne (Get-Item -LiteralPath $target -Stream Zone.Identifier -ErrorAction SilentlyContinue))
        }
        Write-Check "the app downloaded $($cli.saved_as) from --add with no start from anyone" $marked
    }
    finally {
        $quit = Start-Process -FilePath $appExe -ArgumentList '--quit' -PassThru -Wait
        if (-not $app.WaitForExit(30000)) {
            Stop-Process -Id $app.Id
            Write-Host 'FAIL the app did not quit within 30 s'
            $failed++
        }
    }
    Write-Check 'a second launch with --quit closed the app (both exit 0)' ($quit.ExitCode -eq 0 -and $app.ExitCode -eq 0) `
        "--quit exited $($quit.ExitCode), the app exited $($app.ExitCode)"

    Write-Host "`n== Files"
    $zone = [int][System.Security.Policy.Zone]::CreateFromUrl($served.base).SecurityZone
    Write-Host "Windows puts $($served.base) in zone $zone (3 is Internet)"
    foreach ($file in $served.files) {
        $name = $file.saved_as
        $path = Join-Path $downloads $name
        if (-not (Test-Path -LiteralPath $path)) {
            Write-Check "$name was saved in the download folder" $false
            continue
        }
        $length = (Get-Item -LiteralPath $path).Length
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Check "$name has the served size and SHA-256" ($length -eq $file.size -and $hash -eq $file.sha256) "$length bytes"
        # Mark of the Web: the zone, and the addresses Attachment Services was given.
        $mark = @(Get-Content -LiteralPath $path -Stream Zone.Identifier -ErrorAction SilentlyContinue)
        $wanted = @("ZoneId=$zone", "HostUrl=$($file.url)")
        if ($file.referrer) { $wanted += "ReferrerUrl=$($file.referrer)" }
        $missing = @($wanted | Where-Object { $mark -cnotcontains $_ })
        Write-Check "$name carries the Mark of the Web with ZoneId=$zone and its addresses" ($missing.Count -eq 0) `
            $(if ($missing.Count -gt 0) { "missing $($missing -join ', '); the stream holds: $($mark -join ' | ')" })
    }
    # Media capture (plan T16): each completed stream is one file with its picture and sound, of
    # the stream's length, marked with the manifest's address; a refused stream left nothing.
    $streams = @($served.streams)
    if ($streams.Count -eq 0) {
        Write-Host "`n== Streams`nSKIP the stream checks: the file server made no streams (FFmpeg is not on PATH)"
    }
    else {
        Write-Host "`n== Streams"
        foreach ($stream in $streams) {
            $name = $stream.saved_as
            $path = Join-Path $downloads $name
            if ($stream.expect -ne 'completed') {
                Write-Check "$name ($($stream.expect)) left no file" (-not (Test-Path -LiteralPath $path))
                continue
            }
            if (-not (Test-Path -LiteralPath $path)) {
                Write-Check "$name was saved in the download folder" $false
                continue
            }
            $probe = & ffprobe -v error -show_entries 'stream=codec_type:format=duration' -of json $path | Out-String | ConvertFrom-Json
            $kinds = @($probe.streams | ForEach-Object { $_.codec_type })
            $seconds = [double]$probe.format.duration
            $expected = $stream.duration_ms / 1000
            Write-Check "$name holds picture and sound of $expected s" `
                (($kinds -contains 'video') -and ($kinds -contains 'audio') -and [Math]::Abs($seconds - $expected) -le 0.5) `
                "streams: $($kinds -join ', '); $seconds s"
            $mark = @(Get-Content -LiteralPath $path -Stream Zone.Identifier -ErrorAction SilentlyContinue)
            $wanted = @("ZoneId=$zone", "HostUrl=$($stream.url)", "ReferrerUrl=$($stream.referrer)")
            $missing = @($wanted | Where-Object { $mark -cnotcontains $_ })
            Write-Check "$name carries the Mark of the Web with the manifest's address" ($missing.Count -eq 0) `
                $(if ($missing.Count -gt 0) { "missing $($missing -join ', '); the stream holds: $($mark -join ' | ')" })
        }
    }

    $names = @($served.files | ForEach-Object { $_.saved_as }) +
        @($streams | Where-Object { $_.expect -eq 'completed' } | ForEach-Object { $_.saved_as })
    $extra = @(Get-ChildItem -LiteralPath $downloads -Force -ErrorAction SilentlyContinue |
            Where-Object { $names -notcontains $_.Name } | ForEach-Object { $_.Name })
    Write-Check 'the download folder holds those files and nothing else (no .sluice-part, no .sluice-media folder left)' ($extra.Count -eq 0) ($extra -join ', ')
    $arrived = @(Get-CheckFile $userDownloads | Where-Object { $alreadyThere -notcontains $_ })
    $inside = $downloads.StartsWith($userDownloads.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)
    Write-Check "your Downloads folder got none of the check's files ($userDownloads)" (-not $inside -and $arrived.Count -eq 0) ($arrived -join ', ')

    $stats = $null
    try { $stats = Invoke-RestMethod -Uri "$($served.base)/stats" -TimeoutSec 10 } catch { Write-Host "the file server's counts: $_" }
    Write-Check 'the file server reported what it served' ($null -ne $stats)
    if ($stats) {
        Write-Host ("INFO the file server answered $($stats.requests) requests: $($stats.ranged) for a range " +
            "($($stats.with_if_range) with If-Range), $($stats.cut_short) cut short by a stop or the quit")
        # SD-04: the quit stopped live-check.zip mid-transfer, and the next start continued it.
        $openings = [int]$stats.openings.'live-check.zip'
        Write-Check 'the quit cut a running transfer short' ($stats.cut_short -ge 1) "$($stats.cut_short) cut short"
        Write-Check 'live-check.zip was opened once: the next start resumed it with If-Range' `
            ($openings -eq 1 -and $stats.with_if_range -ge 1) "$openings opening(s), $($stats.with_if_range) ranged requests with If-Range"
        Write-Check 'no If-Range named a stale copy' ($stats.stale_if_range -eq 0) "$($stats.stale_if_range) stale"
        # C7: a refused stream is refused from its playlist alone. No key, no segment.
        foreach ($stream in @($streams | Where-Object { $_.expect -ne 'completed' })) {
            $folder = $stream.path.Substring(0, $stream.path.LastIndexOf('/') + 1)
            $asked = @($stats.streams.PSObject.Properties | Where-Object { $_.Name.StartsWith($folder) -and $_.Name -ne $stream.path })
            Write-Check "Sluice asked for nothing past $($stream.path) ($($stream.expect))" ($asked.Count -eq 0) `
                (($asked | ForEach-Object { "$($_.Name) x$($_.Value)" }) -join ', ')
        }
    }
}
finally {
    if (-not $server.HasExited) { Stop-Process -Id $server.Id }
    $null = $server.WaitForExit(10000)
}

Write-Host "`n== Logs"
$logs = Join-Path $data 'logs'
Get-ChildItem $logs -File | ForEach-Object {
    Write-Host "--- $($_.Name)"
    Get-Content $_.FullName | ForEach-Object { Write-Host $_ }
}
$leaks = Select-String -Path (Join-Path $logs '*') -Pattern 'invoice|/files/|%E2|ui-check|live-check|cli-check|remove-check|127\.0\.0\.1:|Live check|/streams/|manifest \(180p\)'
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
    if (@($served.streams).Count -eq 0) {
        Write-Host "`nAll live checks that ran passed. The stream checks did not run: FFmpeg is not on PATH."
    }
    else {
        Write-Host "`nAll live checks passed."
    }
    exit 0
}
Write-Host "`n$failed failure(s) in the live checks; data kept in $data"
exit 1
