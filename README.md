# Sluice

A download manager for Windows, written in Rust: a tray app with a small window, a download engine with its own SQLite store, and a browser extension that hands links to the app.

**Status: early.** Downloads added from the window, the command line, or "Download with Sluice" in the browser are transferred, three at a time from the Main queue, over several connections. They resume after a pause or a restart, and Windows Attachment Services checks and marks each finished file. The extension also lists the video and audio a page loads, HLS and DASH streams included. From its toolbar popup Sluice downloads a stream's pieces and joins them into one file. The window lists downloads but does not show live progress or start and pause buttons yet; the app already exposes both. Design decisions live in [docs/adr](docs/adr) and changes in [docs/Change-Log.md](docs/Change-Log.md). The plans are [onboarding](.claude/plans/onboarding-sluice.md), [the transfer engine](.claude/plans/transfer-engine.md) and [media capture](.claude/plans/media-capture.md).

## Install, step by step

You build Sluice from this repository: there is no published download yet. The quickest way is to build its installer after steps 1 and 2 (see [Install with the installer](#install-with-the-installer)); steps 3 to 7 run it from the build folder instead, for development. These steps use PowerShell on Windows 10 or 11 (64-bit). The first build downloads the Rust toolchain and many libraries, so it takes several minutes.

### 1. Install the tools (once)

```powershell
winget install --id Git.Git -e
winget install --id Rustlang.Rustup -e
winget install --id OpenJS.NodeJS.LTS -e
winget install --id Microsoft.VisualStudio.BuildTools -e --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

- **Build Tools:** they bring the MSVC linker that Rust needs on Windows (the "Desktop development with C++" workload). Visual Studio 2022 with that workload works too. Microsoft's licence terms apply; Visual Studio Community's terms cover individuals and open-source work.
- **FFmpeg (optional, for streams):** `winget install --id Gyan.FFmpeg -e`. Sluice uses it to join a stream's separate video and audio, and to turn a stream's pieces into one `.mp4`. Without it, a stream with one track is saved as its pieces came (often `.ts`), and a stream with separate video and audio fails with "FFmpeg is needed…". Sluice looks for `ffmpeg.exe` in the folders on `PATH`, so start Sluice again after installing it.
- **WebView2:** Sluice draws its window with the WebView2 runtime, which is part of Windows 11. On Windows 10 it usually comes with Edge. If the window stays blank, install it with `winget install --id Microsoft.EdgeWebView2Runtime -e`.

Close PowerShell and open a new window, so that it finds the new programs. Then install the two build helpers:

```powershell
cargo install --locked trunk@0.22.2
cargo install --locked tauri-cli@2.12.6
```

`rust-toolchain.toml` pins the Rust compiler (1.100.0) and the WebAssembly target, and rustup installs them by itself on the first build.

### 2. Get the code

```powershell
git clone https://github.com/youssef-khalifa/Kami-Download-Manager.git
cd Kami-Download-Manager
```

Run every later command from this folder.

### Install with the installer

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
```

This builds the extension, the browser helper and the app, then `target\release\bundle\nsis\Sluice_0.1.0_x64-setup.exe`. Run that file:

- **No administrator rights.** Sluice installs for your Windows user only, in `%LOCALAPPDATA%\Sluice`, with a Start menu entry; the last page offers a desktop shortcut. The installer also connects Chrome, Edge and Firefox to Sluice, so step 6 is done for you.
- **"Windows protected your PC".** The installer is not signed. A copy you built yourself runs without a warning, but a copy that was downloaded makes SmartScreen warn. Choose **More info**, then **Run anyway**.
- **WebView2.** If the WebView2 runtime is missing (rare on Windows 10 with Edge, never on Windows 11), the installer downloads Microsoft's installer for it.

Then load the extension as in step 7, from `%LOCALAPPDATA%\Sluice\extension` instead of `extension\dist` (in Firefox, choose the `manifest.json` in that folder). Start Sluice from the Start menu and continue at step 8.

### 3. Build Sluice

```powershell
cd app; cargo tauri build --no-bundle; cd ..
cargo build --release -p sluice-host
```

The first line builds the window's interface and `target\release\sluice.exe`. The second builds `target\release\sluice-host.exe`, the small program that browsers start to reach Sluice.

### 4. Start Sluice

```powershell
.\target\release\sluice.exe
```

The window opens, and Sluice puts its icon in the tray. Closing the window keeps Sluice running in the tray; **Quit Sluice** in the tray menu stops it. Downloads go to your Downloads folder. The download list and the logs live in `%LOCALAPPDATA%\Sluice`.

You can already paste an address into **Address to download** and press **Add**.

### 5. Build the browser extension

```powershell
cd extension; npm ci; npm run build; cd ..
```

This creates the `extension\dist` folder.

### 6. Connect your browsers to Sluice

```powershell
powershell -ExecutionPolicy Bypass -File scripts\register-dev-host.ps1 -HostPath target\release\sluice-host.exe
```

This registers `sluice-host.exe` with Chrome, Edge and Firefox, for your Windows user only. Add `-WhatIf` to see the steps without changing anything. The script prints a line that starts with `Chromium:  chrome-extension://`; you need it in the next step. If you move the repository folder, run this step again.

### 7. Load the extension

- **Chrome:** open `chrome://extensions`, turn on **Developer mode** (top right), click **Load unpacked** and choose the `extension\dist` folder.
- **Edge:** do the same at `edge://extensions`; **Developer mode** is in the left pane.
- **Firefox:** open `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on…** and choose `extension\dist\manifest.json`. Firefox removes the add-on when it closes, so repeat this after each restart.

In Chrome and Edge, check that the ID on the Sluice card matches the `chrome-extension://` line from step 6. The ID comes from the public key in `extension\manifest.json`; no private key exists in this repository.

### 8. Download something

Right-click a link, or an image, video or audio element whose address starts with http or https, and choose **Download with Sluice**. If Sluice is not running, the browser starts it in the tray, and the download appears in its window. A red **!** on the extension's icon means the last offer failed; hover over the icon to read why.

### 9. Capture video and audio from a page

1. Click the Sluice icon in the browser's toolbar. The first time, press **Allow on all sites** and accept the browser's prompt. Sluice needs to see the responses pages receive, so that it notices the video and audio they load. Addresses go to the Sluice app only when you open this list or press **Download**.
2. Open the page and start playing the video. The number on the icon counts what the tab loaded: video files of 1 MiB or more, audio files of 256 KiB or more, and HLS playlists (`.m3u8`) and DASH manifests (`.mpd`).
3. Click the icon again. While Sluice runs, each entry shows its quality, length and size; the qualities of one stream are folded under it. Press **Download** next to the one you want.
4. The download appears in Sluice's window as a **Video stream** or **Audio stream**, with "*n* of *m* parts" until its size is known. It arrives as one file named after the page's title, such as `My talk (1080p).mp4`, checked and marked by Windows like any other download.

Sluice takes the highest quality the stream offers, with the audio track its author marked as the main one. A stream can be paused, and it resumes after a restart, like a file.

What Sluice does not download:

- **Protected streams.** Any encrypted stream, DRM or not. Sluice never fetches keys and never decrypts. The entry says why and has no **Download**.
- **Live streams.** Only streams that have ended (video on demand).
- **Manifests it cannot read safely:** larger than 16 MiB, an HLS playlist of more than 400,000 lines, or a DASH manifest of more than 150,000 elements.

Known limits:

- A page whose service worker fetches the manifests shows nothing in the list. The browser does not say which tab such a request belongs to.
- When the download folder and the file name together pass about 258 characters, FFmpeg cannot start in the stream's work folder, and the download fails as if FFmpeg were missing. Choose a shorter download folder.

### Updating

**With the installer:** `git pull`, build the installer again and run it. It finds the installed version and offers to replace it, closing Sluice if it runs. The download list and the settings stay, and the browsers stay connected. Then press the reload arrow on the Sluice card in the extensions page of Chrome or Edge.

**From the build folder:** first quit Sluice from the tray and close your browsers (or turn the Sluice extension off). Windows does not let a build replace a program that is running. Then:

```powershell
git pull
cd app; cargo tauri build --no-bundle; cd ..
cargo build --release -p sluice-host
cd extension; npm ci; npm run build; cd ..
```

Reopen your browsers, and in Chrome or Edge press the reload arrow on the Sluice card in the extensions page.

### Uninstalling

**Installed with the installer:** open **Settings → Apps**, choose **Sluice** and **Uninstall**. This removes the program, its shortcuts and the browsers' connection to it, and keeps the download list and the logs in `%LOCALAPPDATA%\Sluice`; delete that folder too to remove them. Then remove the extension from each browser.

**Run from the build folder:**

1. Disconnect the browsers: `powershell -ExecutionPolicy Bypass -File scripts\unregister-dev-host.ps1`.
2. Remove the extension from each browser.
3. Quit Sluice from the tray, then delete the repository folder.
4. To remove the download list and the logs too, delete `%LOCALAPPDATA%\Sluice`. Downloaded files stay where they are.

## How it fits together

```text
Browser extension (TypeScript, Manifest V3)
  │  native messaging: 4-byte length + JSON on stdin/stdout
  └─ sluice-host.exe   started by the browser; starts the app when a link is offered
       │  named pipe \\.\pipe\local.sluice.<user SID>, open only to the current user
       └─ sluice.exe   tray app (Tauri 2), one per user
            ├─ engine (tokio) ── SQLite (WAL) in %LOCALAPPDATA%\Sluice
            │    ├─ transfers: HTTP/1.1 ── <name>.sluice-part ── Attachment Services
            │    └─ streams: HLS / DASH ── parts in <name>.sluice-media ── FFmpeg ── Attachment Services
            └─ window (WebView2, created on demand) ── Leptos interface (WebAssembly)
```

## How a download runs

This section summarises the engine's contract. The details are in two specs: the [API spec](.claude/specs/api/transfer-engine.md) covers commands, events, error codes and every request Sluice sends. The [database spec](.claude/specs/db/transfer-engine.md) covers queries, migration 2 and the order of writes.

- **Queue.** Downloads wait in the Main queue, which runs three at a time (the queue's `max_active`). A download added to start now runs at once, outside the queue. `start_download` starts a waiting, paused or failed download at once. `pause_download` stops one and returns once its progress is saved.
- **Connections.**
  - The first request asks for a bounded range (`bytes=0-…`), which tells Sluice the size and whether the server accepts ranges.
  - If it does, the connections double every 500 ms up to `max_connections` (8 by default). There is at most one connection per whole MiB still missing.
  - A free connection takes over the second half of the segment with the most bytes left.
  - Each connection is an HTTP/1.1 keep-alive connection that asks for pieces of about 2 seconds of data (1 to 32 MiB). HTTP/2 is not used for transfers: it carries every segment over one TCP connection, which cancels the gain.
  - A server without ranges gets one connection that streams the whole file.
- **Writing.**
  - Bytes go straight to their offset in a sparse `<name>.sluice-part` file, through one writer thread per download, so there is no assembly step at the end.
  - Every 5 seconds the part file is flushed to disk first, and only then is the progress saved to SQLite. So after a crash or a power loss, the saved progress never claims bytes that are not on disk.
- **Resuming.**
  - After a pause or a restart, each request carries `If-Range` with the server's strong ETag or its Last-Modified date, and each answer is compared with the first one.
  - When the file has changed on the server, the download starts again from byte 0 by itself rather than joining two versions. After 3 such restarts it fails.
- **Failures.**
  - Retried: network errors, stalls (under 1 KiB in 30 seconds) and the answers 408, 429, 500, 502, 503 and 504. The retry comes after a random back-off of up to 60 seconds, or after the server's `Retry-After` (at most 10 minutes).
  - Ten failures in a row without a new byte fail the download.
  - Any other error answer fails it at once, with one exception: a 401, 403 or 410 for a later piece, at an address reached through a redirect. Sluice then asks the original address again, which is what an expired signed link needs.
- **Limits.** `speed_limit_bps` is one budget shared by all downloads, and `max_connections_per_host` counts connections across all downloads. Changed settings reach running transfers at once.
- **Names.**
  - When neither you nor the browser chose the name, the server's name replaces the one made when the download was added, before any byte is written. That is `Content-Disposition`, else the last segment of the final address.
  - Every name is cleaned for Windows: reserved device names get a `_` prefix, and direction-changing characters are replaced. Those characters, such as U+202E, could make `.exe` look like `.pdf`.
  - A name already taken becomes `name (1).ext`.
- **Finishing.**
  - When every byte is in, Sluice saves a last checkpoint and checks the SHA-256 when the download has an expected one. It then renames the part file to its final name, never replacing a file.
  - Then Windows Attachment Services runs your antivirus on the file and writes its Mark of the Web (`Zone.Identifier`). The mark holds the zone Windows gives the address, the address the bytes came from, and the referrer. If Attachment Services cannot run, Sluice writes that stream itself.
  - A file the antivirus refuses or removes fails with `blocked`.
  - A checksum mismatch fails with `checksum_mismatch` and keeps the part file. Starting the download again fetches it from byte 0.
- **A file already in place.**
  - If Sluice stops between the rename and the end of the antivirus scan, the next start finds the finished file under its final name. When the part file is known to be gone and the file holds exactly the bytes received, Sluice finishes it there instead of downloading it again.
  - If the file no longer matches the expected SHA-256, Sluice marks it but leaves it where it is, even when the download is removed. The file is no longer what Sluice wrote, so it may be someone else's. Starting that download again saves a fresh copy under the next free name.
- **Quitting.** A clean quit (`--quit`, or **Quit Sluice** in the tray) gives the transfers 3 seconds to save their progress, then puts them back in the queue, so the next start continues them. After a crash or a power loss, or when the 3 seconds run out, they come back `paused` instead. That way a crash cannot become a crash loop.
- **Staying awake.** While a download runs, Windows is asked not to sleep; the display may still turn off.
- **Not in this version:**
  - cookies, and taking over the browser's own downloads
  - schedules and other queues
  - FTP, HTTP authentication, and proxies other than the system's
  - recording live streams, and protected streams (never: Sluice does not decrypt)
  - per-download speed limits
  - completion notifications

## Repository layout

| Path | What it is |
| --- | --- |
| `crates/protocol` | `sluice-protocol`: every message, error code, setting and limit shared by the app, the host and the interface (also builds for wasm32) |
| `crates/engine` | `sluice-engine`: the queue, transfers, stream downloads (HLS, DASH, FFmpeg), file names, the Mark of the Web, the SQLite store and its migrations; no interface code |
| `crates/ipc` | `sluice-ipc`: length-prefixed frames and the owner-only Windows named pipe |
| `crates/host` | `sluice-host.exe`: the native-messaging host |
| `app/src-tauri` | `sluice.exe`: tray, window, commands, events, pipe server, command line |
| `app/ui` | `sluice-ui`: the Leptos interface, built by Trunk |
| `extension` | One Manifest V3 extension for Chrome, Edge and Firefox |
| `scripts` | Icons, registering the development host with the browsers, and the live check (`scripts\live`) |
| `docs` | Architecture decision records (`docs/adr`), the change log and the enhancements log |
| `.claude` | Plans, API and database specs, live-check evidence, and the teardown of IDM that the design started from |

## Commands

For development. The tools are the ones from [step 1 of the install](#1-install-the-tools-once); the extension's tests need Node.js 22.18 or later, because they run TypeScript directly. Run from the repository root unless a folder is named.

| Purpose | Command |
| --- | --- |
| Format check | `cargo fmt --all --check` |
| Lint the native crates | `cargo clippy --workspace --exclude sluice-ui --all-targets -- -D warnings` |
| Lint the interface | `cargo clippy -p sluice-ui --target wasm32-unknown-unknown -- -D warnings` |
| Tests | `cargo test --workspace` (the interface's unit tests run natively too) |
| Build the interface | `trunk build --release` (in `app\ui`) |
| Develop with live reload | `cargo tauri dev` (in `app`) |
| Release executables, no installer | `cargo tauri build --no-bundle` (in `app`), then `cargo build --release -p sluice-host` |
| Installer | `powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1` (the extension, the host as a Tauri sidecar, then `cargo tauri build --config src-tauri/tauri.installer.conf.json`) |
| Installer check | `node scripts/live/installer-check.mjs` (installs silently into a throwaway folder, uses it through Edge, uninstalls; quit Sluice first, and uninstall a real install first) |
| Extension | `npm ci`, `npm run check`, `npm test`, `npm run build` (in `extension`) |
| Icons | `powershell -ExecutionPolicy Bypass -File scripts\make-icon.ps1` |
| Live check of the built executables | `powershell -ExecutionPolicy Bypass -File scripts\live\run.ps1` (add `-Build release` for the release build and `-Evidence <folder>` to keep a screenshot of the window; quit Sluice first) |
| Browser check of media capture | `node scripts/live/browser-e2e.mjs release <evidence folder>` (needs `npm run build` in `extension`, Edge, and FFmpeg with `ffprobe` on `PATH`; quit Sluice first) |

The live check plays the browser against `sluice-host.exe`, then reads the window through WebView2's DevTools protocol on a local port, which is open only while the check runs. It downloads about 128 MiB from a local file server on 127.0.0.1 (`scripts\live\file-server.mjs`), so nothing leaves the machine. The server caps its rate, so quitting the app interrupts a running download and the next start resumes it. Afterwards the check compares each file's SHA-256 with the served one and reads its Mark of the Web (`Zone.Identifier`). It also checks that no `.sluice-part` file is left and that your Downloads folder received nothing. A throwaway data folder, download folder and pipe name keep your own downloads and settings out of it.

The browser check drives a real Edge with the unpacked extension, through Edge's DevTools protocol on a local port. It uses a throwaway profile and a page of test streams served on 127.0.0.1. It grants the extension access, presses **Download** in the popup with Sluice closed and then running, and reads both files back with `ffprobe` and their Mark of the Web. For the run, it registers the native host with Edge for your Windows user and puts the earlier registration back at the end. Edge starts with `--disable-features=CalculateNativeWinOcclusion` and `--disable-backgrounding-occluded-windows`, so a window covering it does not pause the page. A popup closes when another window takes the focus. If you use the computer during the run, the popup may close before it shows a result, and the check says so. The work folder is deleted when every check passed and kept otherwise.

The engine's tests never reach the internet: they download from a test server on 127.0.0.1. The Mark-of-the-Web tests, in `cargo test` and in the live check, need Windows to put `127.0.0.1` in the Internet zone. In the Local intranet zone, where `localhost` usually is, Attachment Services writes no mark. If only those tests fail, run `[System.Security.Policy.Zone]::CreateFromUrl('http://127.0.0.1:8080/a.zip').SecurityZone` in PowerShell; it should print `Internet`. The tests are not relaxed for other zones, because a missing mark is what they exist to catch.

`cargo build` and `cargo test` work before the interface is built: the app's build script writes a placeholder page into `app\ui\dist` when it is missing. For a debug build with the real window, run `trunk build --release` in `app\ui` once, then `cargo build -p sluice-host -p sluice`. Without `-HostPath`, `scripts\register-dev-host.ps1` registers that debug host, `target\debug\sluice-host.exe`.

## Environment variables

Only the two executables read these; the libraries take explicit configuration.

| Name | Read by | Default | Purpose |
| --- | --- | --- | --- |
| `SLUICE_DATA_DIR` | app, host | `%LOCALAPPDATA%\Sluice` | Database and logs; use a temporary folder for experiments |
| `SLUICE_DOWNLOAD_DIR` | app | your Downloads folder | Where downloads go while the data folder has no settings yet; after that the `download_dir` setting decides. The live check points it at a throwaway folder |
| `SLUICE_LOG` | app, host | `info` | Log filter, for example `sluice_engine=debug,info` |
| `SLUICE_PIPE` | app, host | `\\.\pipe\local.sluice.<user SID>` | Pipe name, for tests and a second development instance |

There are no secrets and no `.env` file.

## Command line

```text
sluice.exe [--background] [--add <url>]... [--quit]
```

No arguments opens the window (or focuses the running one). `--background` starts in the tray only. `--add` queues an address (repeatable). `--quit` asks the running instance to exit.

## Privacy

- Sluice itself contacts nothing except the addresses you download and the addresses they redirect to: no telemetry, no accounts, no update checks yet.
- Finished files go through Windows Attachment Services, which runs your antivirus. What that antivirus sends anywhere is set in Windows, not in Sluice.
- Logs (`%LOCALAPPDATA%\Sluice\logs`, kept 14 days) never contain cookies or full addresses with their query strings.
- The extension keeps each tab's list of media in the browser's session storage, which the browser clears when it closes. Probes log counts only, never addresses.
- Browser cookies, once the capture feature passes them, stay in memory and are never written to disk.
- Removing a download deletes its record; there is no hidden history.
