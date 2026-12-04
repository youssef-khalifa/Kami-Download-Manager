# T17 browser end to end: Edge 158, release build, 2026-12-04

Command: `node scripts/live/browser-e2e.mjs release .claude/evidence/media-capture`, exit 0, then again without the evidence folder, exit 0. Edge 158.0.4370.45 loaded the unpacked extension from `--load-extension` (K2: option a of D4). The user profile path is written as `%USERPROFILE%`.

Screenshots: `t17-popup-sluice-closed.png` (the popup before Sluice ran: the D3 notice and a flat list) and `t17-popup-details.png` (after: quality, length, and the two refusals without Download).

Two earlier runs failed on the script, not on Sluice: the popup did not reopen after the page loaded (fixed by focusing the window before `chrome.action.openPopup`), and once Edge's Allow was pressed while the dialog still ignored input (fixed by pressing 1.5 s after the button appears, and once more if access did not come).

## Run with evidence

```text
Work folder: %USERPROFILE%\AppData\Local\Temp\sluice-e2e-018740c2
Edge: C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe
Extension: chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/ from D:\projects\idm\extension\dist
Edge's host registration before: none
Serving the page at http://127.0.0.1:47576/page
PASS Edge loaded the unpacked extension (chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/background.js)
PASS the extension starts without access to sites
PASS the toolbar popup opens
PASS the popup asks for access to all sites (Sluice lists the video and audio that pages load. To see them, it needs access to all sites. Addresses go to the Sluice app only when you open this list or press Download.)
PASS Edge asked, and its Allow was pressed (pressed 'Allow' in 'about:blank - Profile 1 - Microsoft​ Edge')
PASS the extension now has access to sites
PASS the page plays its clip
PASS the extension listed the page's five streams and nothing else (the clip is under 1 MiB) (http://127.0.0.1:47576/streams/dash/manifest.mpd, http://127.0.0.1:47576/streams/hls-fmp4/index.m3u8, http://127.0.0.1:47576/streams/hls-ts/master.m3u8, http://127.0.0.1:47576/streams/live/index.m3u8, http://127.0.0.1:47576/streams/locked/index.m3u8)
PASS the toolbar badge counts them (badge "5")
PASS with Sluice closed the popup says so (Sluice is not running, so details are missing. Download starts it.)
PASS with Sluice closed the list stays flat, and every stream can be downloaded (["master.m3u8","hls-fmp4/index.m3u8","manifest.mpd","locked/index.m3u8","live/index.m3u8"])
saved .claude\evidence\media-capture\t17-popup-sluice-closed.png
PASS Download on the HLS master started Sluice, which took it (Added to Sluice.)
PASS the HLS master shows its quality and length, with Download (180p · 0:08)
PASS the DASH manifest shows its quality and length, with Download (180p · 0:08)
PASS the fragmented MP4 playlist shows its length, with Download (0:08)
PASS the protected stream says why it is refused and has no Download (This stream is protected, so Sluice will not download it.)
PASS the live stream says why it is refused and has no Download (Sluice does not record live streams.)
saved .claude\evidence\media-capture\t17-popup-details.png
PASS Download on the DASH manifest was taken (Added to Sluice.)
PASS two files arrived in the download folder, named by the page's title (Sluice live check (180p) (1).mp4, Sluice live check (180p).mp4)
PASS Sluice live check (180p) (1).mp4 holds picture and sound of 8 s (video, audio; 8 s)
PASS Sluice live check (180p) (1).mp4 carries the Mark of the Web with its manifest's address and the page's origin ([ZoneTransfer] | ZoneId=3 | ReferrerUrl=http://127.0.0.1:47576/ | HostUrl=http://127.0.0.1:47576/streams/dash/manifest.mpd | )
PASS Sluice live check (180p).mp4 holds picture and sound of 8 s (video, audio; 8.021333 s)
PASS Sluice live check (180p).mp4 carries the Mark of the Web with its manifest's address and the page's origin ([ZoneTransfer] | ZoneId=3 | ReferrerUrl=http://127.0.0.1:47576/ | HostUrl=http://127.0.0.1:47576/streams/hls-ts/master.m3u8 | )
PASS one file comes from each manifest
PASS the download folder holds those files and nothing else
PASS your Downloads folder got none of the check's files (%USERPROFILE%\Downloads)
PASS nothing past locked/index.m3u8 was asked for
PASS nothing past live/index.m3u8 was asked for
PASS sluice.exe --quit closes the app Edge's host started (exit 0)
PASS the app has exited
PASS Edge's native-host registration is back as it was (none)
PASS the logs hold no address or file name
32/32 checks passed
```

## Second run

```text
Work folder: %USERPROFILE%\AppData\Local\Temp\sluice-e2e-74eea8fe
Edge: C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe
Extension: chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/ from D:\projects\idm\extension\dist
Edge's host registration before: none
Serving the page at http://127.0.0.1:47717/page
PASS Edge loaded the unpacked extension (chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/background.js)
PASS the extension starts without access to sites
PASS the toolbar popup opens
PASS the popup asks for access to all sites (Sluice lists the video and audio that pages load. To see them, it needs access to all sites. Addresses go to the Sluice app only when you open this list or press Download.)
PASS Edge asked, and its Allow was pressed (pressed 'Allow' in 'about:blank - Profile 1 - Microsoft​ Edge')
PASS the extension now has access to sites
PASS the page plays its clip
PASS the extension listed the page's five streams and nothing else (the clip is under 1 MiB) (http://127.0.0.1:47717/streams/dash/manifest.mpd, http://127.0.0.1:47717/streams/hls-fmp4/index.m3u8, http://127.0.0.1:47717/streams/hls-ts/master.m3u8, http://127.0.0.1:47717/streams/live/index.m3u8, http://127.0.0.1:47717/streams/locked/index.m3u8)
PASS the toolbar badge counts them (badge "5")
PASS with Sluice closed the popup says so (Sluice is not running, so details are missing. Download starts it.)
PASS with Sluice closed the list stays flat, and every stream can be downloaded (["master.m3u8","hls-fmp4/index.m3u8","manifest.mpd","locked/index.m3u8","live/index.m3u8"])
PASS Download on the HLS master started Sluice, which took it (Added to Sluice.)
PASS the HLS master shows its quality and length, with Download (180p · 0:08)
PASS the DASH manifest shows its quality and length, with Download (180p · 0:08)
PASS the fragmented MP4 playlist shows its length, with Download (0:08)
PASS the protected stream says why it is refused and has no Download (This stream is protected, so Sluice will not download it.)
PASS the live stream says why it is refused and has no Download (Sluice does not record live streams.)
PASS Download on the DASH manifest was taken (Added to Sluice.)
PASS two files arrived in the download folder, named by the page's title (Sluice live check (180p) (1).mp4, Sluice live check (180p).mp4)
PASS Sluice live check (180p) (1).mp4 holds picture and sound of 8 s (video, audio; 8 s)
PASS Sluice live check (180p) (1).mp4 carries the Mark of the Web with its manifest's address and the page's origin ([ZoneTransfer] | ZoneId=3 | ReferrerUrl=http://127.0.0.1:47717/ | HostUrl=http://127.0.0.1:47717/streams/dash/manifest.mpd | )
PASS Sluice live check (180p).mp4 holds picture and sound of 8 s (video, audio; 8.021333 s)
PASS Sluice live check (180p).mp4 carries the Mark of the Web with its manifest's address and the page's origin ([ZoneTransfer] | ZoneId=3 | ReferrerUrl=http://127.0.0.1:47717/ | HostUrl=http://127.0.0.1:47717/streams/hls-ts/master.m3u8 | )
PASS one file comes from each manifest
PASS the download folder holds those files and nothing else
PASS your Downloads folder got none of the check's files (%USERPROFILE%\Downloads)
PASS nothing past locked/index.m3u8 was asked for
PASS nothing past live/index.m3u8 was asked for
PASS sluice.exe --quit closes the app Edge's host started (exit 0)
PASS the app has exited
PASS Edge's native-host registration is back as it was (none)
PASS the logs hold no address or file name
32/32 checks passed
```
