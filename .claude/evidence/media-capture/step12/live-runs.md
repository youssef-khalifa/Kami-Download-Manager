# Step 12 (accessibility): live runs

Release build of 2026-12-04 21:21, built after the window fix. The extension was built from the fixed `popup-page.ts`. Paths under the user profile read `%USERPROFILE%`.

| Run | What | Result |
| --- | --- | --- |
| RED 1 | `run.ps1 -Build release` before the fix | 31/33: the name read `Live check HLS (180p).mp4Video stream`, and no reason was shown for the protected row |
| RED 2 | `browser-e2e.mjs release` before the fix | 33/35: after Download the focus was on `BODY`; after a redraw the focus left the summary for `BODY` |
| GREEN 1 | `run.ps1 -Build release` | 23/23 and 33/33, all live checks passed (transcript below, `window.png`) |
| GREEN 2 | `browser-e2e.mjs release` | 34/35. The three new checks passed. The HLS check failed as in Step 10 (T10-3): the popup closed before it showed the result while another program (Chrome) held the focus, from before the click. The two files still arrived |
| GREEN 3 | `browser-e2e.mjs release` again | 35/35 (transcript below) |
| Mutant | GREEN 3 with the `aria-disabled` guard removed from `onListClick` | Caught: "pressing it again sends nothing" failed with `Sending to Sluice…`, and a third file arrived. The source and the build were restored |

## GREEN 1: run.ps1

```text
Data folder: %USERPROFILE%\AppData\Local\Temp\sluice-live-348f4823
Download folder: %USERPROFILE%\AppData\Local\Temp\sluice-live-348f4823\downloads
Your Downloads folder, which must stay untouched: %USERPROFILE%\Downloads
Pipe: \\.\pipe\sluice-live-348f4823

== File server
Serving 4 files on http://127.0.0.1:10645, 16 MiB/s in total

== Browser path (release)
-> {"v":1,"id":1,"type":"hello","body":{"extension_version":"0.1.0","browser":"chrome"}}
<- {"v":1,"re":1,"type":"welcome","body":{"app_running":false}}
PASS hello answered by the host while the app is closed
-> {"v":1,"id":2,"type":"ping"}
<- {"v":1,"re":2,"type":"pong"}
PASS ping answered
-> {"v":1,"id":3,"type":"offer","body":{"url":"http://127.0.0.1:10645/files/live-check.zip","referrer":"http://127.0.0.1:10645/downloads","source":"context_menu"}}
<- {"v":1,"type":"app_state","body":{"app_running":true}}
<- {"v":1,"re":3,"type":"offer_result","body":{"decision":"accepted","download_id":1}}
PASS the host started the app and announced it
PASS the app accepted the offer (download_id 1)
-> {"v":1,"id":4,"type":"hello","body":{"extension_version":"0.1.0","browser":"chrome","user_agent":"LiveCheck/1.0"}}
<- {"v":1,"re":4,"type":"welcome","body":{"app_running":true,"app_version":"0.1.0","capture":{"enabled":true,"extensions":["7z","bz2","cab","gz","iso","lz","lzma","rar","tar","tgz","xz","zip","zst","apk","appx","appxbundle","deb","dmg","exe","msi","msix","msixbundle","pkg","rpm","aac","avi","flac","flv","m4a","m4v","mkv","mov","mp3","mp4","mpeg","mpg","ogg","opus","wav","webm","wma","wmv","epub","pdf","bin","img"],"min_bytes":0,"private_windows":false,"start_app":true}}}
PASS hello now answered by the running app (app 0.1.0)
-> {"v":1,"id":5,"type":"offer","body":{"url":"ftp://127.0.0.1/x.zip","source":"context_menu"}}
<- {"v":1,"re":5,"type":"error","body":{"code":"unsupported_scheme","field":"url","message":"Only http and https addresses can be downloaded"}}
PASS a bad address is refused with unsupported_scheme
-> {"v":1,"id":6,"type":"offer","body":{"url":"http://127.0.0.1:10645/files/invoice%E2%80%AEfdp.exe","source":"context_menu"}}
<- {"v":1,"re":6,"type":"offer_result","body":{"decision":"accepted","download_id":2}}
PASS a link hiding a right-to-left override is accepted (its name is checked in the window) (download_id 2)
-> {"v":1,"id":7,"type":"probe_media","body":{"items":[{"url":"http://127.0.0.1:10645/streams/hls-ts/master.m3u8","stream":"hls","referrer":"http://127.0.0.1:10645/page"},{"url":"http://127.0.0.1:10645/streams/hls-ts/video/index.m3u8","stream":"hls","referrer":"http://127.0.0.1:10645/page"},{"url":"http://127.0.0.1:10645/streams/hls-fmp4/index.m3u8","stream":"hls","referrer":"http://127.0.0.1:10645/page"},{"url":"http://127.0.0.1:10645/streams/dash/manifest.mpd","stream":"dash","referrer":"http://127.0.0.1:10645/page"},{"url":"http://127.0.0.1:10645/streams/locked/index.m3u8","stream":"hls","referrer":"http://127.0.0.1:10645/page"},{"url":"http://127.0.0.1:10645/streams/live/index.m3u8","stream":"hls","referrer":"http://127.0.0.1:10645/page"}]}}
<- {"v":1,"re":7,"type":"media_info","body":{"items":[{"duration_ms":8000,"media":"video","quality":"180p"},{"duration_ms":8000,"part_of":0},{"duration_ms":8000},{"duration_ms":8000,"media":"video","quality":"180p"},{"duration_ms":8000,"problem":{"code":"protected","message":"The stream is protected. Sluice never fetches keys or decrypts"}},{"problem":{"code":"live_stream","message":"This is a live stream. Sluice downloads only streams that have ended"}}]}}
PASS probe_media is answered with media_info, one entry per address ({"items":[{"duration_ms":8000,"media":"video","quality":"180p"},{"duration_ms":8000,"part_of":0},{"duration_ms":8000},{"duration_ms":8000,"media":"video","quality":"180p"},{"duration_ms":8000,"problem":{"code":"protected","message":"The stream is protected. Sluice never fetches keys or decrypts"}},{"problem":{"code":"live_stream","message":"This is a live stream. Sluice downloads only streams that have ended"}}]})
PASS the HLS master is a 180p video of 8 s that Sluice can download ({"duration_ms":8000,"media":"video","quality":"180p"})
PASS the master's video playlist points to it (part_of 0) ({"duration_ms":8000,"part_of":0})
PASS the fragmented MP4 playlist is 8 s and downloadable ({"duration_ms":8000})
PASS the DASH manifest is a 180p video of 8 s and downloadable ({"duration_ms":8000,"media":"video","quality":"180p"})
PASS the AES-128 playlist is refused as protected ({"duration_ms":8000,"problem":{"code":"protected","message":"The stream is protected. Sluice never fetches keys or decrypts"}})
PASS the playlist without an end is refused as live ({"problem":{"code":"live_stream","message":"This is a live stream. Sluice downloads only streams that have ended"}})
-> {"v":1,"id":8,"type":"offer","body":{"url":"http://127.0.0.1:10645/streams/hls-ts/master.m3u8","referrer":"http://127.0.0.1:10645/page","stream":"hls","title":"Live check HLS","source":"popup"}}
<- {"v":1,"re":8,"type":"offer_result","body":{"decision":"accepted","download_id":3}}
PASS the app accepted the popup offer of hls-ts/master.m3u8 (download_id 3)
-> {"v":1,"id":9,"type":"offer","body":{"url":"http://127.0.0.1:10645/streams/hls-fmp4/index.m3u8","referrer":"http://127.0.0.1:10645/page","stream":"hls","title":"Live check fMP4","source":"popup"}}
<- {"v":1,"re":9,"type":"offer_result","body":{"decision":"accepted","download_id":4}}
PASS the app accepted the popup offer of hls-fmp4/index.m3u8 (download_id 4)
-> {"v":1,"id":10,"type":"offer","body":{"url":"http://127.0.0.1:10645/streams/dash/manifest.mpd","referrer":"http://127.0.0.1:10645/page","source":"context_menu"}}
<- {"v":1,"re":10,"type":"offer_result","body":{"decision":"accepted","download_id":5}}
PASS the app accepted the context_menu offer of dash/manifest.mpd (download_id 5)
-> {"v":1,"id":11,"type":"offer","body":{"url":"http://127.0.0.1:10645/streams/locked/index.m3u8","referrer":"http://127.0.0.1:10645/page","stream":"hls","title":"Live check locked","source":"popup"}}
<- {"v":1,"re":11,"type":"offer_result","body":{"decision":"accepted","download_id":6}}
PASS the app accepted the popup offer of locked/index.m3u8 (download_id 6)
-> {"v":1,"id":12,"type":"offer","body":{"url":"http://127.0.0.1:10645/streams/live/index.m3u8","referrer":"http://127.0.0.1:10645/page","stream":"hls","title":"Live check live","source":"popup"}}
<- {"v":1,"re":12,"type":"offer_result","body":{"decision":"accepted","download_id":7}}
PASS the app accepted the popup offer of live/index.m3u8 (download_id 7)
PASS a second launch with --quit exits cleanly (exit 0)
<- {"v":1,"type":"app_state","body":{"app_running":false}}
PASS the host reports the app closed
PASS the app closed within 5 s of --quit, with a download running (132 ms)
PASS the host exits when the browser closes stdin (exit 0)
23/23 checks passed

== Window (release)
page: about:blank http://tauri.localhost/
PASS Leptos rendered the interface
PASS the window title is Sluice (Sluice)
PASS the list shows live-check.zip, offered earlier by the browser
PASS the list shows invoice_fdp.exe, offered earlier by the browser
PASS no right-to-left override reaches the page
PASS the status line reports the app version
PASS adding through the form lists the new download
PASS a bad address shows the engine's error next to the field
PASS the field is marked aria-invalid (aria-invalid=true)
PASS list_downloads answers through the IPC and holds the form's download (8 rows)
PASS pause_download pauses it (paused)
PASS the window shows it paused (paused)
PASS start_download starts it again (active)
PASS the window shows it running again (active)
PASS start_download of an unknown id is refused with not_found ({"code":"not_found","field":"id","message":"download 2147483647 not found"})
PASS update_settings saves a change that get_settings reads back (asked 4, read 4)
PASS add_download stores a paused download (paused)
PASS the window lists remove-check.zip
PASS remove_download removes it
PASS the window no longer lists remove-check.zip
PASS the window shows live-check.zip as complete (active → completed)
PASS the window shows invoice_fdp.exe as complete (completed)
PASS the window shows ui-check.zip as complete (active → completed)
PASS the window showed ui-check.zip downloading before it was complete (active → completed)
PASS hls-ts/master.m3u8 is complete as Live check HLS (180p).mp4, a hls stream at 180p (completed, Live check HLS (180p).mp4)
PASS hls-fmp4/index.m3u8 is complete as Live check fMP4.mp4, a hls stream (completed, Live check fMP4.mp4)
PASS dash/manifest.mpd is complete as manifest (180p).mp4, a dash stream at 180p (completed, manifest (180p).mp4)
PASS locked/index.m3u8 failed with protected (failed, Live check locked.mp4, protected: The stream is protected. Sluice never fetches keys or decrypts)
PASS live/index.m3u8 failed with live_stream (failed, Live check live.mp4, live_stream: This is a live stream. Sluice downloads only streams that have ended)
PASS the window shows Live check HLS (180p).mp4 as a video stream (Live check HLS (180p).mp4 Video stream)
PASS the window says why Live check locked.mp4 failed (This stream is protected, so Sluice will not download it.)
PASS no script errors or CSP violations in the page
PASS the window was captured (D:\projects\idm\.claude\evidence\media-capture\step12\window.png)
33/33 checks passed
PASS a second launch with --add hands the address over and exits (exit 0) (exit 0)
PASS the app downloaded cli-check.zip from --add with no start from anyone
PASS a second launch with --quit closed the app (both exit 0) (--quit exited 0, the app exited 0)

== Files
Windows puts http://127.0.0.1:10645 in zone 3 (3 is Internet)
PASS live-check.zip has the served size and SHA-256 (67108864 bytes)
PASS live-check.zip carries the Mark of the Web with ZoneId=3 and its addresses
PASS invoice_fdp.exe has the served size and SHA-256 (262144 bytes)
PASS invoice_fdp.exe carries the Mark of the Web with ZoneId=3 and its addresses
PASS ui-check.zip has the served size and SHA-256 (67108864 bytes)
PASS ui-check.zip carries the Mark of the Web with ZoneId=3 and its addresses
PASS cli-check.zip has the served size and SHA-256 (4194304 bytes)
PASS cli-check.zip carries the Mark of the Web with ZoneId=3 and its addresses

== Streams
PASS Live check HLS (180p).mp4 holds picture and sound of 8 s (streams: video, audio; 8.021333 s)
PASS Live check HLS (180p).mp4 carries the Mark of the Web with the manifest's address
PASS Live check fMP4.mp4 holds picture and sound of 8 s (streams: video, audio; 8.021406 s)
PASS Live check fMP4.mp4 carries the Mark of the Web with the manifest's address
PASS manifest (180p).mp4 holds picture and sound of 8 s (streams: video, audio; 8 s)
PASS manifest (180p).mp4 carries the Mark of the Web with the manifest's address
PASS Live check locked.mp4 (protected) left no file
PASS Live check live.mp4 (live_stream) left no file
PASS the download folder holds those files and nothing else (no .sluice-part, no .sluice-media folder left)
PASS your Downloads folder got none of the check's files (%USERPROFILE%\Downloads)
PASS the file server reported what it served
INFO the file server answered 94 requests: 43 for a range (39 with If-Range), 10 cut short by a stop or the quit
PASS the quit cut a running transfer short (10 cut short)
PASS live-check.zip was opened once: the next start resumed it with If-Range (1 opening(s), 39 ranged requests with If-Range)
PASS no If-Range named a stale copy (0 stale)
PASS Sluice asked for nothing past locked/index.m3u8 (protected)
PASS Sluice asked for nothing past live/index.m3u8 (live_stream)

== Logs
--- app.2026-12-04.log
2026-12-04T19:21:27.059578Z  INFO sluice_engine::store::migrate: database migrated version=1
2026-12-04T19:21:27.060265Z  INFO sluice_engine::store::migrate: database migrated version=2
2026-12-04T19:21:27.063287Z  INFO sluice_engine::store::migrate: database migrated version=3
2026-12-04T19:21:27.063584Z  INFO sluice: Sluice started version="0.1.0" data_dir=%USERPROFILE%\AppData\Local\Temp\sluice-live-348f4823
2026-12-04T19:21:27.064977Z  INFO sluice::pipe: browser pipe open pipe=\\.\pipe\sluice-live-348f4823
2026-12-04T19:21:27.259558Z  INFO sluice::pipe: browser host connected family=chromium origin=chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/ host_version=0.1.0
2026-12-04T19:21:27.261145Z  INFO sluice_engine::engine: download added id=1 source=browser host=127.0.0.1
2026-12-04T19:21:27.261626Z  INFO sluice_engine::transfer::session: transfer started id=1 host=127.0.0.1
2026-12-04T19:21:27.262516Z  INFO sluice::pipe: extension said hello browser=chrome extension_version=0.1.0
2026-12-04T19:21:27.265068Z  INFO sluice_engine::engine: download added id=2 source=browser host=127.0.0.1
2026-12-04T19:21:27.265481Z  INFO sluice_engine::transfer::session: transfer started id=2 host=127.0.0.1
2026-12-04T19:21:27.304800Z  INFO sluice_engine::engine: media probed items=6 problems=2
2026-12-04T19:21:27.306470Z  INFO sluice_engine::engine: download added id=3 source=browser host=127.0.0.1
2026-12-04T19:21:27.306787Z  INFO sluice_engine::media::session: stream download started id=3 host=127.0.0.1
2026-12-04T19:21:27.308226Z  INFO sluice_engine::engine: download added id=4 source=browser host=127.0.0.1
2026-12-04T19:21:27.308534Z  INFO sluice_engine::media::session: stream download started id=4 host=127.0.0.1
2026-12-04T19:21:27.310014Z  INFO sluice_engine::engine: download added id=5 source=browser host=127.0.0.1
2026-12-04T19:21:27.310333Z  INFO sluice_engine::media::session: stream download started id=5 host=127.0.0.1
2026-12-04T19:21:27.311769Z  INFO sluice_engine::engine: download added id=6 source=browser host=127.0.0.1
2026-12-04T19:21:27.312124Z  INFO sluice_engine::media::session: stream download started id=6 host=127.0.0.1
2026-12-04T19:21:27.313097Z  INFO sluice_engine::engine: download added id=7 source=browser host=127.0.0.1
2026-12-04T19:21:27.313404Z  INFO sluice_engine::media::session: stream download started id=7 host=127.0.0.1
2026-12-04T19:21:27.320886Z  WARN sluice_engine::media::session: stream download failed id=6 error=protected: The stream is protected. Sluice never fetches keys or decrypts
2026-12-04T19:21:27.321681Z  WARN sluice_engine::media::session: stream download failed id=7 error=live_stream: This is a live stream. Sluice downloads only streams that have ended
2026-12-04T19:21:27.342717Z  INFO sluice::cli: asked to quit from the command line
2026-12-04T19:21:27.343121Z  INFO sluice_engine::scheduler: stopping the transfers transfers=5
2026-12-04T19:21:27.343762Z  INFO sluice_engine::media::session: stream download stopped id=5 received=0
2026-12-04T19:21:27.344523Z  INFO sluice_engine::media::session: stream download stopped id=3 received=0
2026-12-04T19:21:27.344521Z  INFO sluice_engine::media::session: stream download stopped id=4 received=0
2026-12-04T19:21:27.358071Z  INFO sluice_engine::transfer::session: transfer stopped id=1 received=1507328
2026-12-04T19:21:27.415295Z  INFO sluice_engine::transfer::session: download completed id=2 bytes=262144
2026-12-04T19:21:27.415494Z  INFO sluice_engine::scheduler: every transfer has stopped
2026-12-04T19:21:27.432206Z  INFO sluice: Sluice stopped code=0
2026-12-04T19:21:27.522813Z  INFO sluice: Sluice started version="0.1.0" data_dir=%USERPROFILE%\AppData\Local\Temp\sluice-live-348f4823
2026-12-04T19:21:27.524373Z  INFO sluice::pipe: browser pipe open pipe=\\.\pipe\sluice-live-348f4823
2026-12-04T19:21:27.526311Z  INFO sluice_engine::transfer::session: transfer started id=1 host=127.0.0.1
2026-12-04T19:21:27.527046Z  INFO sluice_engine::media::session: stream download started id=3 host=127.0.0.1
2026-12-04T19:21:27.527471Z  INFO sluice_engine::media::session: stream download started id=4 host=127.0.0.1
2026-12-04T19:21:27.527838Z  INFO sluice_engine::media::session: stream download started id=5 host=127.0.0.1
2026-12-04T19:21:28.182275Z  INFO sluice_engine::media::session: stream download completed id=4 bytes=760839
2026-12-04T19:21:28.336353Z  INFO sluice_engine::media::session: stream download completed id=5 bytes=760815
2026-12-04T19:21:28.406128Z  INFO sluice_engine::media::session: stream download completed id=3 bytes=762124
2026-12-04T19:21:28.595742Z  INFO sluice_engine::engine: download added id=8 source=manual host=127.0.0.1
2026-12-04T19:21:28.596286Z  INFO sluice_engine::transfer::session: transfer started id=8 host=127.0.0.1
2026-12-04T19:21:29.133307Z  INFO sluice_engine::transfer::session: transfer stopped id=8 received=1769472
2026-12-04T19:21:29.139091Z  INFO sluice_engine::transfer::session: transfer started id=8 host=127.0.0.1
2026-12-04T19:21:29.151842Z  INFO sluice_engine::engine: settings saved
2026-12-04T19:21:29.156887Z  INFO sluice_engine::engine: settings saved
2026-12-04T19:21:29.161445Z  INFO sluice_engine::engine: download added id=9 source=manual host=127.0.0.1
2026-12-04T19:21:29.168732Z  INFO sluice_engine::scheduler: download removed id=9 delete_file=true
2026-12-04T19:21:35.250415Z  INFO sluice_engine::transfer::session: download completed id=8 bytes=67108864
2026-12-04T19:21:35.618155Z  INFO sluice_engine::transfer::session: download completed id=1 bytes=67108864
2026-12-04T19:21:35.850094Z  INFO sluice_engine::engine: download added id=9 source=command_line host=127.0.0.1
2026-12-04T19:21:35.850349Z  INFO sluice_engine::transfer::session: transfer started id=9 host=127.0.0.1
2026-12-04T19:21:36.096390Z  INFO sluice_engine::transfer::session: download completed id=9 bytes=4194304
2026-12-04T19:21:37.178749Z  INFO sluice::cli: asked to quit from the command line
2026-12-04T19:21:37.179326Z  INFO sluice_engine::scheduler: stopping the transfers transfers=0
2026-12-04T19:21:37.179542Z  INFO sluice_engine::scheduler: every transfer has stopped
2026-12-04T19:21:37.193470Z  INFO sluice: Sluice stopped code=0
--- host.2026-12-04.log
2026-12-04T19:21:26.670585Z  INFO sluice_host: host started family=chromium
2026-12-04T19:21:26.848304Z  INFO sluice_host::relay: started the app for an offer
2026-12-04T19:21:27.259395Z  INFO sluice_host::relay: connected to the app
2026-12-04T19:21:27.444246Z  INFO sluice_host::relay: the app closed the pipe
2026-12-04T19:21:27.446135Z  INFO sluice_host: browser closed the connection
PASS the logs hold no address or file name

All live checks passed.
```

## GREEN 3: browser-e2e.mjs

```text
Work folder: %USERPROFILE%\AppData\Local\Temp\sluice-e2e-166b8160
Edge: C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe
Extension: chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/ from D:\projects\idm\extension\dist
Edge's host registration before: none
Serving the page at http://127.0.0.1:10960/page
PASS Edge loaded the unpacked extension (chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/background.js)
PASS the extension starts without access to sites
PASS the toolbar popup opens
PASS the popup asks for access to all sites (Sluice lists the video and audio that pages load. To see them, it needs access to all sites. Addresses go to the Sluice app only when you open this list or press Download.)
PASS Edge asked, and its Allow was pressed (pressed 'Allow' in 'about:blank - Profile 1 - Microsoft​ Edge')
PASS the extension now has access to sites
PASS the page plays its clip ({"paused":false,"ended":false,"time":0.531687,"ready":4,"network":1,"error":null,"page":"visible","focus":false})
PASS the extension listed the page's five streams and nothing else (the clip is under 1 MiB) (http://127.0.0.1:10960/streams/dash/manifest.mpd, http://127.0.0.1:10960/streams/hls-fmp4/index.m3u8, http://127.0.0.1:10960/streams/hls-ts/master.m3u8, http://127.0.0.1:10960/streams/live/index.m3u8, http://127.0.0.1:10960/streams/locked/index.m3u8)
PASS the toolbar badge counts them (badge "5")
PASS with Sluice closed the popup says so (Sluice is not running, so details are missing. Download starts it.)
PASS with Sluice closed the list stays flat, and every stream can be downloaded (["master.m3u8","hls-fmp4/index.m3u8","manifest.mpd","locked/index.m3u8","live/index.m3u8"])
saved .claude\evidence\media-capture\step12\t17-popup-sluice-closed.png
INFO which process had the focus after Download, which started Sluice: -2 ms chrome
PASS Download on the HLS master started Sluice, which took it (Added to Sluice.)
PASS the HLS master shows its quality and length, with Download (180p · 0:08)
PASS the DASH manifest shows its quality and length, with Download (180p · 0:08)
PASS the fragmented MP4 playlist shows its length, with Download (0:08)
PASS the protected stream says why it is refused and has no Download (This stream is protected, so Sluice will not download it.)
PASS the live stream says why it is refused and has no Download (Sluice does not record live streams.)
saved .claude\evidence\media-capture\step12\t17-popup-details.png
PASS Download on the DASH manifest was taken (Added to Sluice.)
PASS after Download the keyboard stays on the pressed button, which says it is unavailable ({"tag":"BUTTON","url":"http://127.0.0.1:10960/streams/dash/manifest.mpd","inert":"true"})
PASS pressing it again sends nothing (Added to Sluice.)
PASS a redraw keeps the keyboard on a stream's playlist summary ({"focusedSummary":true,"stayed":{"here":true,"focused":"SUMMARY"}})
PASS two files arrived in the download folder, named by the page's title (Sluice live check (180p) (1).mp4, Sluice live check (180p).mp4)
PASS Sluice live check (180p) (1).mp4 holds picture and sound of 8 s (video, audio; 8 s)
PASS Sluice live check (180p) (1).mp4 carries the Mark of the Web with its manifest's address and the page's origin ([ZoneTransfer] | ZoneId=3 | ReferrerUrl=http://127.0.0.1:10960/ | HostUrl=http://127.0.0.1:10960/streams/dash/manifest.mpd | )
PASS Sluice live check (180p).mp4 holds picture and sound of 8 s (video, audio; 8.021333 s)
PASS Sluice live check (180p).mp4 carries the Mark of the Web with its manifest's address and the page's origin ([ZoneTransfer] | ZoneId=3 | ReferrerUrl=http://127.0.0.1:10960/ | HostUrl=http://127.0.0.1:10960/streams/hls-ts/master.m3u8 | )
PASS one file comes from each manifest
PASS the download folder holds those files and nothing else
PASS your Downloads folder got none of the check's files (%USERPROFILE%\Downloads)
PASS nothing past locked/index.m3u8 was asked for
PASS nothing past live/index.m3u8 was asked for
PASS sluice.exe --quit closes the app Edge's host started (exit 0)
PASS the app has exited
PASS Edge's native-host registration is back as it was (none)
PASS the logs hold no address or file name
35/35 checks passed
```
