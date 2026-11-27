# Sluice

A download manager for Windows, written in Rust: a tray app with a small window, a download engine with its own SQLite store, and a browser extension that hands links to the app.

**Status: scaffold.** You can add downloads (from the window, the command line, or "Download with Sluice" in the browser), and they are stored and listed. Nothing is transferred yet: that is the next piece of work (`backend-feature`). Design decisions live in [docs/adr](docs/adr) and the onboarding plan in [.claude/plans/onboarding-sluice.md](.claude/plans/onboarding-sluice.md).

## How it fits together

```text
Browser extension (TypeScript, Manifest V3)
  │  native messaging: 4-byte length + JSON on stdin/stdout
  └─ sluice-host.exe   started by the browser; starts the app when a link is offered
       │  named pipe \\.\pipe\local.sluice.<user SID>, open only to the current user
       └─ sluice.exe   tray app (Tauri 2), one per user
            ├─ engine (tokio) ── SQLite (WAL) in %LOCALAPPDATA%\Sluice
            └─ window (WebView2, created on demand) ── Leptos interface (WebAssembly)
```

## Repository layout

| Path | What it is |
| --- | --- |
| `crates/protocol` | `sluice-protocol`: every message, error code, setting and limit shared by the app, the host and the interface (also builds for wasm32) |
| `crates/engine` | `sluice-engine`: downloads, file names, the SQLite store and its migrations; no interface code |
| `crates/ipc` | `sluice-ipc`: length-prefixed frames and the owner-only Windows named pipe |
| `crates/host` | `sluice-host.exe`: the native-messaging host |
| `app/src-tauri` | `sluice.exe`: tray, window, commands, events, pipe server, command line |
| `app/ui` | `sluice-ui`: the Leptos interface, built by Trunk |
| `extension` | One Manifest V3 extension for Chrome, Edge and Firefox |
| `scripts` | Icons, registering the development host with the browsers, and the live check (`scripts\live`) |
| `docs/adr` | Architecture decision records |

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
| Live check of the built executables | `powershell -ExecutionPolicy Bypass -File scripts\live\run.ps1` (add `-Build release` for the release build; quit Sluice first) |

The live check plays the browser against `sluice-host.exe`, then reads the window through WebView2's DevTools protocol on a local port, which is open only while the check runs. It uses a throwaway data folder and pipe name, so your own downloads and settings are not touched.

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
| `SLUICE_LOG` | app, host | `info` | Log filter, for example `sluice_engine=debug,info` |
| `SLUICE_PIPE` | app, host | `\\.\pipe\local.sluice.<user SID>` | Pipe name, for tests and a second development instance |

There are no secrets and no `.env` file.

## Command line

```text
sluice.exe [--background] [--add <url>]... [--quit]
```

No arguments opens the window (or focuses the running one). `--background` starts in the tray only. `--add` queues an address (repeatable). `--quit` asks the running instance to exit.

## Privacy

- Sluice itself contacts nothing except the addresses you download: no telemetry, no accounts, no update checks yet.
- Logs (`%LOCALAPPDATA%\Sluice\logs`, kept 14 days) never contain cookies or full addresses with their query strings.
- Browser cookies, once the capture feature passes them, stay in memory and are never written to disk.
- Removing a download deletes its record; there is no hidden history.
