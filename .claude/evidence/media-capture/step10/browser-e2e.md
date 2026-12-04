# Step 10 browser check: scripts/live/browser-e2e.mjs release (2026-12-04)

A real Edge with the unpacked extension, the release host and app (`sluice.exe` built 12:39),
and the streams of `file-server.mjs`, all throwaway (an Edge profile, Sluice's data, download folder
and pipe through `SLUICE_*`, and Edge's host registration, put back at the end). The profile path is
written as `%USERPROFILE%`.

## The runs

| Run | Result | What it showed |
| --- | --- | --- |
| 1 | 31 of 32 | "the page plays its clip" failed, without saying why |
| 2 | 31 of 32 | The same, now with the clip's state: `"page":"hidden"`, `"ready":0`. Edge took its window for covered (native window occlusion), and a hidden page neither loads nor plays its clip. The script now starts Edge with `--disable-features=CalculateNativeWinOcclusion` and `--disable-backgrounding-occluded-windows`, as automation does |
| 3 | 32 of 32 | The clip plays (`"page":"visible"`, 0.55 s) |
| 4 | hung | The popup closed after Download started Sluice, and the script waited for ever on a DevTools call to the closed popup, so its clean-up never ran. Sluice, Edge, the file server and the registration were put back by hand, by process id and through Sluice's own pipe. DevTools calls now end with an error when their target closes or after 15 s |
| 5 | 31 of 32 | The same popup closing, now reported ("the popup closed before it showed the result") with the clean-up done |
| 6 | 32 of 32 | |
| 7, 8 | 31 of 32 | The popup closed again. The process holding the focus was another browser the owner was using at the time |
| 9, 10 | 32 of 32 | With a trace of which process holds the focus, sampled every 50 ms around the first Download |
| 11 | 32 of 32 | The trace: the other browser held the focus from before Download and for the 8 s after it, while Sluice started. Sluice's start takes no focus, so the popups that closed were closed by activity outside Sluice. The download was added in every run either way |

The transcript of run 11:

```text
Work folder: %USERPROFILE%\AppData\Local\Temp\sluice-e2e-03ed4fa1
Edge: C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe
Extension: chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/ from D:\projects\idm\extension\dist
Edge's host registration before: none
Serving the page at http://127.0.0.1:4009/page
PASS Edge loaded the unpacked extension (chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/background.js)
PASS the extension starts without access to sites
PASS the toolbar popup opens
PASS the popup asks for access to all sites (Sluice lists the video and audio that pages load. To see them, it needs access to all sites. Addresses go to the Sluice app only when you open this list or press Download.)
PASS Edge asked, and its Allow was pressed (pressed 'Allow' in 'about:blank - Profile 1 - Microsoft​ Edge')
PASS the extension now has access to sites
PASS the page plays its clip ({"paused":false,"ended":false,"time":0.580578,"ready":4,"network":1,"error":null,"page":"visible","focus":false})
PASS the extension listed the page's five streams and nothing else (the clip is under 1 MiB) (http://127.0.0.1:4009/streams/dash/manifest.mpd, http://127.0.0.1:4009/streams/hls-fmp4/index.m3u8, http://127.0.0.1:4009/streams/hls-ts/master.m3u8, http://127.0.0.1:4009/streams/live/index.m3u8, http://127.0.0.1:4009/streams/locked/index.m3u8)
PASS the toolbar badge counts them (badge "5")
PASS with Sluice closed the popup says so (Sluice is not running, so details are missing. Download starts it.)
PASS with Sluice closed the list stays flat, and every stream can be downloaded (["master.m3u8","hls-fmp4/index.m3u8","manifest.mpd","locked/index.m3u8","live/index.m3u8"])
saved .claude\evidence\media-capture\step10\t17-popup-sluice-closed.png
INFO which process had the focus after Download, which started Sluice: -1 ms chrome
PASS Download on the HLS master started Sluice, which took it (Added to Sluice.)
PASS the HLS master shows its quality and length, with Download (180p · 0:08)
PASS the DASH manifest shows its quality and length, with Download (180p · 0:08)
PASS the fragmented MP4 playlist shows its length, with Download (0:08)
PASS the protected stream says why it is refused and has no Download (This stream is protected, so Sluice will not download it.)
PASS the live stream says why it is refused and has no Download (Sluice does not record live streams.)
saved .claude\evidence\media-capture\step10\t17-popup-details.png
PASS Download on the DASH manifest was taken (Added to Sluice.)
PASS two files arrived in the download folder, named by the page's title (Sluice live check (180p) (1).mp4, Sluice live check (180p).mp4)
PASS Sluice live check (180p) (1).mp4 holds picture and sound of 8 s (video, audio; 8 s)
PASS Sluice live check (180p) (1).mp4 carries the Mark of the Web with its manifest's address and the page's origin ([ZoneTransfer] | ZoneId=3 | ReferrerUrl=http://127.0.0.1:4009/ | HostUrl=http://127.0.0.1:4009/streams/dash/manifest.mpd | )
PASS Sluice live check (180p).mp4 holds picture and sound of 8 s (video, audio; 8.021333 s)
PASS Sluice live check (180p).mp4 carries the Mark of the Web with its manifest's address and the page's origin ([ZoneTransfer] | ZoneId=3 | ReferrerUrl=http://127.0.0.1:4009/ | HostUrl=http://127.0.0.1:4009/streams/hls-ts/master.m3u8 | )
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
