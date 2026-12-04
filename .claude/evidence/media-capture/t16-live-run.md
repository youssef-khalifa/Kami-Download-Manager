# T16 live check: release build, 2026-12-04

Command: `powershell -ExecutionPolicy Bypass -File scripts\live\run.ps1 -Build release -Evidence .claude\evidence\media-capture`, exit 0. The user profile path is written as `%USERPROFILE%`. `window.png` in this folder is the window once every download had settled.

```text
Data folder: %USERPROFILE%\AppData\Local\Temp\sluice-live-34a09f07
Download folder: %USERPROFILE%\AppData\Local\Temp\sluice-live-34a09f07\downloads
Your Downloads folder, which must stay untouched: %USERPROFILE%\Downloads
Pipe: \\.\pipe\sluice-live-34a09f07

== File server
Serving 4 files on http://127.0.0.1:45060, 16 MiB/s in total

== Browser path (release)
-> {"v":1,"id":1,"type":"hello","body":{"extension_version":"0.1.0","browser":"chrome"}}
<- {"v":1,"re":1,"type":"welcome","body":{"app_running":false}}
PASS hello answered by the host while the app is closed
-> {"v":1,"id":2,"type":"ping"}
<- {"v":1,"re":2,"type":"pong"}
PASS ping answered
-> {"v":1,"id":3,"type":"offer","body":{"url":"http://127.0.0.1:45060/files/live-check.zip","referrer":"http://127.0.0.1:45060/downloads","source":"context_menu"}}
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
-> {"v":1,"id":6,"type":"offer","body":{"url":"http://127.0.0.1:45060/files/invoice%E2%80%AEfdp.exe","source":"context_menu"}}
<- {"v":1,"re":6,"type":"offer_result","body":{"decision":"accepted","download_id":2}}
PASS a link hiding a right-to-left override is accepted (its name is checked in the window) (download_id 2)
-> {"v":1,"id":7,"type":"probe_media","body":{"items":[{"url":"http://127.0.0.1:45060/streams/hls-ts/master.m3u8","stream":"hls","referrer":"http://127.0.0.1:45060/page"},{"url":"http://127.0.0.1:45060/streams/hls-ts/video/index.m3u8","stream":"hls","referrer":"http://127.0.0.1:45060/page"},{"url":"http://127.0.0.1:45060/streams/hls-fmp4/index.m3u8","stream":"hls","referrer":"http://127.0.0.1:45060/page"},{"url":"http://127.0.0.1:45060/streams/dash/manifest.mpd","stream":"dash","referrer":"http://127.0.0.1:45060/page"},{"url":"http://127.0.0.1:45060/streams/locked/index.m3u8","stream":"hls","referrer":"http://127.0.0.1:45060/page"},{"url":"http://127.0.0.1:45060/streams/live/index.m3u8","stream":"hls","referrer":"http://127.0.0.1:45060/page"}]}}
<- {"v":1,"re":7,"type":"media_info","body":{"items":[{"duration_ms":8000,"media":"video","quality":"180p"},{"duration_ms":8000,"part_of":0},{"duration_ms":8000},{"duration_ms":8000,"media":"video","quality":"180p"},{"duration_ms":8000,"problem":{"code":"protected","message":"The stream is protected. Sluice never fetches keys or decrypts"}},{"problem":{"code":"live_stream","message":"This is a live stream. Sluice downloads only streams that have ended"}}]}}
PASS probe_media is answered with media_info, one entry per address ({"items":[{"duration_ms":8000,"media":"video","quality":"180p"},{"duration_ms":8000,"part_of":0},{"duration_ms":8000},{"duration_ms":8000,"media":"video","quality":"180p"},{"duration_ms":8000,"problem":{"code":"protected","message":"The stream is protected. Sluice never fetches keys or decrypts"}},{"problem":{"code":"live_stream","message":"This is a live stream. Sluice downloads only streams that have ended"}}]})
PASS the HLS master is a 180p video of 8 s that Sluice can download ({"duration_ms":8000,"media":"video","quality":"180p"})
PASS the master's video playlist points to it (part_of 0) ({"duration_ms":8000,"part_of":0})
PASS the fragmented MP4 playlist is 8 s and downloadable ({"duration_ms":8000})
PASS the DASH manifest is a 180p video of 8 s and downloadable ({"duration_ms":8000,"media":"video","quality":"180p"})
PASS the AES-128 playlist is refused as protected ({"duration_ms":8000,"problem":{"code":"protected","message":"The stream is protected. Sluice never fetches keys or decrypts"}})
PASS the playlist without an end is refused as live ({"problem":{"code":"live_stream","message":"This is a live stream. Sluice downloads only streams that have ended"}})
-> {"v":1,"id":8,"type":"offer","body":{"url":"http://127.0.0.1:45060/streams/hls-ts/master.m3u8","referrer":"http://127.0.0.1:45060/page","stream":"hls","title":"Live check HLS","source":"popup"}}
<- {"v":1,"re":8,"type":"offer_result","body":{"decision":"accepted","download_id":3}}
PASS the app accepted the popup offer of hls-ts/master.m3u8 (download_id 3)
-> {"v":1,"id":9,"type":"offer","body":{"url":"http://127.0.0.1:45060/streams/hls-fmp4/index.m3u8","referrer":"http://127.0.0.1:45060/page","stream":"hls","title":"Live check fMP4","source":"popup"}}
<- {"v":1,"re":9,"type":"offer_result","body":{"decision":"accepted","download_id":4}}
PASS the app accepted the popup offer of hls-fmp4/index.m3u8 (download_id 4)
-> {"v":1,"id":10,"type":"offer","body":{"url":"http://127.0.0.1:45060/streams/dash/manifest.mpd","referrer":"http://127.0.0.1:45060/page","source":"context_menu"}}
<- {"v":1,"re":10,"type":"offer_result","body":{"decision":"accepted","download_id":5}}
PASS the app accepted the context_menu offer of dash/manifest.mpd (download_id 5)
-> {"v":1,"id":11,"type":"offer","body":{"url":"http://127.0.0.1:45060/streams/locked/index.m3u8","referrer":"http://127.0.0.1:45060/page","stream":"hls","title":"Live check locked","source":"popup"}}
<- {"v":1,"re":11,"type":"offer_result","body":{"decision":"accepted","download_id":6}}
PASS the app accepted the popup offer of locked/index.m3u8 (download_id 6)
-> {"v":1,"id":12,"type":"offer","body":{"url":"http://127.0.0.1:45060/streams/live/index.m3u8","referrer":"http://127.0.0.1:45060/page","stream":"hls","title":"Live check live","source":"popup"}}
<- {"v":1,"re":12,"type":"offer_result","body":{"decision":"accepted","download_id":7}}
PASS the app accepted the popup offer of live/index.m3u8 (download_id 7)
PASS a second launch with --quit exits cleanly (exit 0)
<- {"v":1,"type":"app_state","body":{"app_running":false}}
PASS the host reports the app closed
PASS the app closed within 5 s of --quit, with a download running (77 ms)
PASS the host exits when the browser closes stdin (exit 0)
23/23 checks passed

== Window (release)
page: Sluice http://tauri.localhost/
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
PASS the window shows Live check HLS (180p).mp4 as a video stream (Live check HLS (180p).mp4Video stream)
PASS the window says why Live check locked.mp4 failed (This stream is protected, so Sluice will not download it.)
PASS no script errors or CSP violations in the page
PASS the window was captured (D:\projects\idm\.claude\evidence\media-capture\window.png)
33/33 checks passed
PASS a second launch with --add hands the address over and exits (exit 0) (exit 0)
PASS the app downloaded cli-check.zip from --add with no start from anyone
PASS a second launch with --quit closed the app (both exit 0) (--quit exited 0, the app exited 0)

== Files
Windows puts http://127.0.0.1:45060 in zone 3 (3 is Internet)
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
INFO the file server answered 96 requests: 46 for a range (42 with If-Range), 9 cut short by a stop or the quit
PASS the quit cut a running transfer short (9 cut short)
PASS live-check.zip was opened once: the next start resumed it with If-Range (1 opening(s), 42 ranged requests with If-Range)
PASS no If-Range named a stale copy (0 stale)
PASS Sluice asked for nothing past locked/index.m3u8 (protected)
PASS Sluice asked for nothing past live/index.m3u8 (live_stream)

== Logs
--- app.2026-12-04.log
2026-12-04T09:01:32.474443Z  INFO sluice_engine::store::migrate: database migrated version=1
2026-12-04T09:01:32.475132Z  INFO sluice_engine::store::migrate: database migrated version=2
2026-12-04T09:01:32.478160Z  INFO sluice_engine::store::migrate: database migrated version=3
2026-12-04T09:01:32.478649Z  INFO sluice: Sluice started version="0.1.0" data_dir=%USERPROFILE%\AppData\Local\Temp\sluice-live-34a09f07
2026-12-04T09:01:32.479880Z  INFO sluice::pipe: browser pipe open pipe=\\.\pipe\sluice-live-34a09f07
2026-12-04T09:01:32.645344Z  INFO sluice::pipe: browser host connected family=chromium origin=chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/ host_version=0.1.0
2026-12-04T09:01:32.648892Z  INFO sluice_engine::engine: download added id=1 source=browser host=127.0.0.1
2026-12-04T09:01:32.650028Z  INFO sluice_engine::transfer::session: transfer started id=1 host=127.0.0.1
2026-12-04T09:01:32.651660Z  INFO sluice::pipe: extension said hello browser=chrome extension_version=0.1.0
2026-12-04T09:01:32.655588Z  INFO sluice_engine::engine: download added id=2 source=browser host=127.0.0.1
2026-12-04T09:01:32.656029Z  INFO sluice_engine::transfer::session: transfer started id=2 host=127.0.0.1
2026-12-04T09:01:32.707507Z  INFO sluice_engine::engine: media probed items=6 problems=2
2026-12-04T09:01:32.709388Z  INFO sluice_engine::engine: download added id=3 source=browser host=127.0.0.1
2026-12-04T09:01:32.709761Z  INFO sluice_engine::media::session: stream download started id=3 host=127.0.0.1
2026-12-04T09:01:32.712154Z  INFO sluice_engine::engine: download added id=4 source=browser host=127.0.0.1
2026-12-04T09:01:32.713114Z  INFO sluice_engine::media::session: stream download started id=4 host=127.0.0.1
2026-12-04T09:01:32.714209Z  INFO sluice_engine::engine: download added id=5 source=browser host=127.0.0.1
2026-12-04T09:01:32.714530Z  INFO sluice_engine::media::session: stream download started id=5 host=127.0.0.1
2026-12-04T09:01:32.715804Z  INFO sluice_engine::engine: download added id=6 source=browser host=127.0.0.1
2026-12-04T09:01:32.716063Z  INFO sluice_engine::media::session: stream download started id=6 host=127.0.0.1
2026-12-04T09:01:32.717350Z  INFO sluice_engine::engine: download added id=7 source=browser host=127.0.0.1
2026-12-04T09:01:32.717585Z  INFO sluice_engine::media::session: stream download started id=7 host=127.0.0.1
2026-12-04T09:01:32.723174Z  WARN sluice_engine::media::session: stream download failed id=6 error=protected: The stream is protected. Sluice never fetches keys or decrypts
2026-12-04T09:01:32.738675Z  WARN sluice_engine::media::session: stream download failed id=7 error=live_stream: This is a live stream. Sluice downloads only streams that have ended
2026-12-04T09:01:32.743730Z  INFO sluice::cli: asked to quit from the command line
2026-12-04T09:01:32.744096Z  INFO sluice_engine::scheduler: stopping the transfers transfers=5
2026-12-04T09:01:32.744160Z  INFO sluice_engine::media::session: stream download stopped id=3 received=0
2026-12-04T09:01:32.745028Z  INFO sluice_engine::media::session: stream download stopped id=4 received=0
2026-12-04T09:01:32.745748Z  INFO sluice_engine::media::session: stream download stopped id=5 received=0
2026-12-04T09:01:32.747967Z  INFO sluice_engine::transfer::session: transfer stopped id=1 received=1703936
2026-12-04T09:01:32.773489Z  INFO sluice_engine::transfer::session: download completed id=2 bytes=262144
2026-12-04T09:01:32.773614Z  INFO sluice_engine::scheduler: every transfer has stopped
2026-12-04T09:01:32.784170Z  INFO sluice: Sluice stopped code=0
2026-12-04T09:01:32.857301Z  INFO sluice: Sluice started version="0.1.0" data_dir=%USERPROFILE%\AppData\Local\Temp\sluice-live-34a09f07
2026-12-04T09:01:32.858411Z  INFO sluice::pipe: browser pipe open pipe=\\.\pipe\sluice-live-34a09f07
2026-12-04T09:01:32.858507Z  INFO sluice_engine::transfer::session: transfer started id=1 host=127.0.0.1
2026-12-04T09:01:32.859109Z  INFO sluice_engine::media::session: stream download started id=3 host=127.0.0.1
2026-12-04T09:01:32.859490Z  INFO sluice_engine::media::session: stream download started id=4 host=127.0.0.1
2026-12-04T09:01:32.859864Z  INFO sluice_engine::media::session: stream download started id=5 host=127.0.0.1
2026-12-04T09:01:33.478400Z  INFO sluice_engine::media::session: stream download completed id=4 bytes=760839
2026-12-04T09:01:33.566211Z  INFO sluice_engine::media::session: stream download completed id=5 bytes=760815
2026-12-04T09:01:33.625205Z  INFO sluice_engine::media::session: stream download completed id=3 bytes=762124
2026-12-04T09:01:34.091428Z  INFO sluice_engine::engine: download added id=8 source=manual host=127.0.0.1
2026-12-04T09:01:34.091921Z  INFO sluice_engine::transfer::session: transfer started id=8 host=127.0.0.1
2026-12-04T09:01:34.640985Z  INFO sluice_engine::transfer::session: transfer stopped id=8 received=1572864
2026-12-04T09:01:34.651625Z  INFO sluice_engine::transfer::session: transfer started id=8 host=127.0.0.1
2026-12-04T09:01:34.668083Z  INFO sluice_engine::engine: settings saved
2026-12-04T09:01:34.678525Z  INFO sluice_engine::engine: settings saved
2026-12-04T09:01:34.682480Z  INFO sluice_engine::engine: download added id=9 source=manual host=127.0.0.1
2026-12-04T09:01:34.687582Z  INFO sluice_engine::scheduler: download removed id=9 delete_file=true
2026-12-04T09:01:40.478589Z  INFO sluice_engine::transfer::session: download completed id=8 bytes=67108864
2026-12-04T09:01:40.968188Z  INFO sluice_engine::transfer::session: download completed id=1 bytes=67108864
2026-12-04T09:01:41.092851Z  INFO sluice_engine::engine: download added id=9 source=command_line host=127.0.0.1
2026-12-04T09:01:41.093252Z  INFO sluice_engine::transfer::session: transfer started id=9 host=127.0.0.1
2026-12-04T09:01:41.338002Z  INFO sluice_engine::transfer::session: download completed id=9 bytes=4194304
2026-12-04T09:01:42.403452Z  INFO sluice::cli: asked to quit from the command line
2026-12-04T09:01:42.403626Z  INFO sluice_engine::scheduler: stopping the transfers transfers=0
2026-12-04T09:01:42.403775Z  INFO sluice_engine::scheduler: every transfer has stopped
2026-12-04T09:01:42.414505Z  INFO sluice: Sluice stopped code=0
--- host.2026-12-04.log
2026-12-04T09:01:32.278309Z  INFO sluice_host: host started family=chromium
2026-12-04T09:01:32.442058Z  INFO sluice_host::relay: started the app for an offer
2026-12-04T09:01:32.645007Z  INFO sluice_host::relay: connected to the app
2026-12-04T09:01:32.793822Z  INFO sluice_host::relay: the app closed the pipe
2026-12-04T09:01:32.795232Z  INFO sluice_host: browser closed the connection
PASS the logs hold no address or file name

All live checks passed.
```
