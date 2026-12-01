# Sluice

A download manager for Windows, written in Rust: a tray app with a small window, a download engine with its own SQLite store, and a browser extension that hands links to the app.

**Status: early.** Downloads added from the window, the command line, or "Download with Sluice" in the browser are transferred, three at a time from the Main queue, over several connections. They resume after a pause or a restart, and Windows Attachment Services checks and marks each finished file. The window lists downloads but does not show live progress or start and pause buttons yet; the app already exposes both. Design decisions live in [docs/adr](docs/adr) and changes in [docs/Change-Log.md](docs/Change-Log.md). The onboarding plan is [.claude/plans/onboarding-sluice.md](.claude/plans/onboarding-sluice.md), and the transfer engine plan is [.claude/plans/transfer-engine.md](.claude/plans/transfer-engine.md).

## How it fits together

```text
Browser extension (TypeScript, Manifest V3)
  │  native messaging: 4-byte length + JSON on stdin/stdout
  └─ sluice-host.exe   started by the browser; starts the app when a link is offered
       │  named pipe \\.\pipe\local.sluice.<user SID>, open only to the current user
       └─ sluice.exe   tray app (Tauri 2), one per user
            ├─ engine (tokio) ── SQLite (WAL) in %LOCALAPPDATA%\Sluice
            │    └─ transfers: HTTP/1.1 ── <name>.sluice-part ── Attachment Services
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
  - streaming media
  - per-download speed limits
  - completion notifications

## Repository layout

| Path | What it is |
| --- | --- |
| `crates/protocol` | `sluice-protocol`: every message, error code, setting and limit shared by the app, the host and the interface (also builds for wasm32) |
| `crates/engine` | `sluice-engine`: the queue, transfers, file names, the Mark of the Web, the SQLite store and its migrations; no interface code |
| `crates/ipc` | `sluice-ipc`: length-prefixed frames and the owner-only Windows named pipe |
| `crates/host` | `sluice-host.exe`: the native-messaging host |
| `app/src-tauri` | `sluice.exe`: tray, window, commands, events, pipe server, command line |
| `app/ui` | `sluice-ui`: the Leptos interface, built by Trunk |
| `extension` | One Manifest V3 extension for Chrome, Edge and Firefox |
| `scripts` | Icons, registering the development host with the browsers, and the live check (`scripts\live`) |
| `docs` | Architecture decision records (`docs/adr`), the change log and the enhancements log |
| `.claude` | Plans, API and database specs, live-check evidence, and the teardown of IDM that the design started from |

## Prerequisites

- Windows 10 or 11 (64-bit) with the WebView2 runtime (part of Windows 11; Windows 10 usually has it through Edge).
- Visual Studio Build Tools with the "Desktop development with C++" workload (the MSVC linker).
- [rustup](https://rustup.rs). `rust-toolchain.toml` pins the compiler (1.100.0), clippy, rustfmt and the `wasm32-unknown-unknown` target; rustup installs them on first use.
- Trunk and the Tauri CLI:

  ```powershell
  cargo install --locked trunk@0.22.2
  cargo install --locked tauri-cli@2.12.6
  ```

- Node.js 22.18 or later (the extension's tests run TypeScript directly).

## Commands

Run from the repository root unless a folder is named.

| Purpose | Command |
| --- | --- |
| Format check | `cargo fmt --all --check` |
| Lint the native crates | `cargo clippy --workspace --exclude sluice-ui --all-targets -- -D warnings` |
| Lint the interface | `cargo clippy -p sluice-ui --target wasm32-unknown-unknown -- -D warnings` |
| Tests | `cargo test --workspace` (the interface's unit tests run natively too) |
| Build the interface | `trunk build --release` (in `app\ui`) |
| Develop with live reload | `cargo tauri dev` (in `app`) |
| Release executables, no installer | `cargo tauri build --no-bundle` (in `app`), then `cargo build --release -p sluice-host` |
| Extension | `npm ci`, `npm run check`, `npm test`, `npm run build` (in `extension`) |
| Icons | `powershell -ExecutionPolicy Bypass -File scripts\make-icon.ps1` |
| Live check of the built executables | `powershell -ExecutionPolicy Bypass -File scripts\live\run.ps1` (add `-Build release` for the release build and `-Evidence <folder>` to keep a screenshot of the window; quit Sluice first) |

The live check plays the browser against `sluice-host.exe`, then reads the window through WebView2's DevTools protocol on a local port, which is open only while the check runs. It downloads about 128 MiB from a local file server on 127.0.0.1 (`scripts\live\file-server.mjs`), so nothing leaves the machine. The server caps its rate, so quitting the app interrupts a running download and the next start resumes it. Afterwards the check compares each file's SHA-256 with the served one and reads its Mark of the Web (`Zone.Identifier`). It also checks that no `.sluice-part` file is left and that your Downloads folder received nothing. A throwaway data folder, download folder and pipe name keep your own downloads and settings out of it.

The engine's tests never reach the internet: they download from a test server on 127.0.0.1. The Mark-of-the-Web tests, in `cargo test` and in the live check, need Windows to put `127.0.0.1` in the Internet zone. In the Local intranet zone, where `localhost` usually is, Attachment Services writes no mark. If only those tests fail, run `[System.Security.Policy.Zone]::CreateFromUrl('http://127.0.0.1:8080/a.zip').SecurityZone` in PowerShell; it should print `Internet`. The tests are not relaxed for other zones, because a missing mark is what they exist to catch.

`cargo build` and `cargo test` work before the interface is built: the app's build script writes a placeholder page into `app\ui\dist` when it is missing.

## Trying it with a browser

1. Build: `cargo build -p sluice-host -p sluice`, and `npm ci` then `npm run build` in `extension`.
2. Register the development host for Chrome, Edge and Firefox (current user only; `-WhatIf` shows the steps first):

   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts\register-dev-host.ps1
   ```

3. Load `extension\dist`: in Chrome or Edge as an unpacked extension (developer mode); in Firefox through `about:debugging` as a temporary add-on.
4. Right-click a link and choose **Download with Sluice**. The host starts the app in the tray if it is not running; the download appears in the window.

Undo step 2 with `scripts\unregister-dev-host.ps1`. The development extension's fixed id comes from the public key in `extension\manifest.json`; no private key exists in this repository.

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
- Browser cookies, once the capture feature passes them, stay in memory and are never written to disk.
- Removing a download deletes its record; there is no hidden history.
