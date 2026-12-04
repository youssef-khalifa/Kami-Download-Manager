# Installer check (deployment flow, windows-installer)

The installer is `target\release\bundle\nsis\Sluice_0.1.0_x64-setup.exe`, 6.6 MiB, built on 2026-12-04 by `scripts\build-installer.ps1` from `90f81f7` plus this flow's installer files. Its SHA-256 is `902cf89175bb55963c679270cf24ab0213a71da17f87dbcc34027e2fa19c7e32`. The check is `node scripts/live/installer-check.mjs`. Paths under the user profile read `%USERPROFILE%`.

| Run | Installer | Result |
| --- | --- | --- |
| RED 1 | Built from `tauri.conf.json` alone, before this flow's files | 7/15. It installs and uninstalls, but ships no host, no host manifests and no extension, and registers nothing. The check installed into the short (8.3) temp path, so the uninstaller's shortcut test did not match, and both shortcuts stayed. They pointed into the run's folder and were removed by hand. The check now uses the long path, and its clean-up removes such shortcuts itself |
| RED 2 | The same | 8/16, failing for the same reasons. No shortcuts were left |
| GREEN 1 | `build-installer.ps1` | 24/29. Everything installed and was registered, and the uninstall left nothing. The round trip from Edge got no answer: the check's first DevTools call to a service worker that was still starting went unanswered |
| GREEN 2 | The same | 24/29. Unchanged after the check learned to report a port Edge closes, which showed that the DevTools call itself got no answer |
| GREEN 3 | The same | 30/30, after the check polled the worker until it answered, as `browser-e2e.mjs` does |
| GREEN 4 | The same | 30/30 (transcript below) |

The check confirms each of these:
- The silent install (`/S /D=`) put the app, the host, both host manifests and the extension in place.
- The manifests name `sluice-host.exe` by a relative path, and only Sluice's extension or add-on.
- The keys of Chrome, Edge and Firefox point at the installed manifests.
- Edge, with a throwaway profile and the installed extension, reached the installed host through those keys (`welcome`). The host started the installed `sluice.exe`, which accepted an offer, downloaded the file whole (SHA-256 matched) and had it marked `ZoneId=3`.
- `--quit` ended the app, and closing Edge ended the host.
- The silent uninstall removed every installed file, the three keys, the shortcuts and the entry in installed apps, and nothing was written to `%LOCALAPPDATA%\Sluice`.
- The template keeps its install-location key (`HKCU\Software\Sluice\Sluice`), and the check deletes it.

## GREEN 4

```text
Installer: D:\projects\idm\target\release\bundle\nsis\Sluice_0.1.0_x64-setup.exe
Work folder: %USERPROFILE%\AppData\Local\Temp\sluice-installer-e3af0ee1
chrome host registration before: none
edge host registration before: none
firefox host registration before: none
PASS the installer ran silently and succeeded (exit 0)
PASS the app, the host, the host manifests and the extension are installed
PASS the Chromium host manifest names the host next to it and only Sluice's extension ({"name":"local.sluice.host","description":"Sluice browser helper","path":"sluice-host.exe","type":"stdio","allowed_origins":["chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/"]})
PASS the Firefox host manifest names the host next to it and only Sluice's add-on ({"name":"local.sluice.host","description":"Sluice browser helper","path":"sluice-host.exe","type":"stdio","allowed_extensions":["{2b175754-08db-4396-8472-168054c8043f}"]})
PASS the installed extension has the repository's key, so its id matches
PASS chrome is pointed at the installed manifest (%USERPROFILE%\AppData\Local\Temp\sluice-installer-e3af0ee1\install\sluice-host.chromium.json)
PASS edge is pointed at the installed manifest (%USERPROFILE%\AppData\Local\Temp\sluice-installer-e3af0ee1\install\sluice-host.chromium.json)
PASS firefox is pointed at the installed manifest (%USERPROFILE%\AppData\Local\Temp\sluice-installer-e3af0ee1\install\sluice-host.firefox.json)
PASS Windows lists Sluice under installed apps
PASS the installed extension's service worker answers, with native messaging
PASS Edge reached the installed host through the registry and the installed manifest ({"welcome":{"v":1,"re":1,"type":"welcome","body":{"app_running":false}},"result":{"v":1,"re":2,"type":"offer_result","body":{"decision":"accepted","download_id":1}},"closed":null})
PASS the host started the app, which took the offer ({"v":1,"re":2,"type":"offer_result","body":{"decision":"accepted","download_id":1}})
PASS the app that runs is the installed one (sluice-host.exe, sluice.exe)
PASS the file arrived whole (955a011294e6917dedf1ba26e1f67b95abe6c1ac1594ef08e5a162e98f13eaeb)
PASS Windows marked it as from the Internet ([ZoneTransfer] | ZoneId=3 | HostUrl=http://127.0.0.1:19519/installer-check.bin |)
PASS the installed app quit
PASS nothing runs from the install folder
PASS the uninstaller ran
PASS the uninstaller removed every installed file
PASS the uninstaller removed chrome's registration
PASS the uninstaller removed edge's registration
PASS the uninstaller removed firefox's registration
PASS the uninstaller removed the shortcuts
INFO the install location key is left, as the template does
PASS the app wrote nothing to %LOCALAPPDATA%\Sluice
PASS chrome's host registration is back as it was (none)
PASS edge's host registration is back as it was (none)
PASS firefox's host registration is back as it was (none)
PASS the shortcuts are back as they were (none)
PASS the install location key is back as it was
PASS Windows no longer lists Sluice
30/30 checks passed
```
