# Onboarding: Sluice (working name)

| | |
| --- | --- |
| **Flow** | onboarding, slug `onboarding-sluice` |
| **Started** | 2026-11-27 |
| **Inputs** | [Spike decision](download-manager-successor-approach.md) (option C and the version 1 scope), [teardown](../specs/teardown/internet-download-manager-teardown.md) (Openings W1-W65), [ADR 0001](../../docs/adr/0001-desktop-stack-tauri-leptos.md) |
| **Decided by** | The owner delegated every choice on 2026-11-27 ("just don't ask me for anything else, just do whatever is best"); the one fixed rule is Rust for desktop code. Each decision below carries its reason so it can be revisited. |

## Step 1 — Project definition

No questions were put to the owner (standing delegation); each answer is decided here.

| # | Question | Decision | Why |
| --- | --- | --- | --- |
| D1 | What is the project? | A Windows desktop download manager in four parts: the **app** (Tauri 2 shell: tray, window, single instance), the **engine** (Rust library: downloads, queue, store), the **host** (Rust native-messaging host), and the **extension** (TypeScript, Chrome, Edge and Firefox). No server; a command line only for handing URLs to the running app. | Spike option C |
| D2 | Stack | Rust edition 2024 on the current stable MSVC toolchain. Tauri 2.12, Leptos 0.8 (client-side rendering) built by Trunk 0.22, tokio 1.54, reqwest 0.13 with rustls, rusqlite 0.43 with bundled SQLite, governor 0.10, serde, thiserror 2, tracing. Extension: TypeScript (strict), bundled by esbuild, typed with `@types/chrome`. | Latest stable releases on 2026-11-27. Tauri 3 and Leptos 0.9 are pre-releases, so they wait |
| D3 | Database | SQLite, one file per user, WAL journal, plain SQL migrations counted by `PRAGMA user_version`, no ORM | Embedded, single user, crash-safe; the teardown's registry and flat-file storage is what it replaces (W8, W42) |
| D4 | Auth | No accounts. Trust between the parts instead: the browser lets only our extension id start the host; the pipe is open only to the current user and refuses remote clients; the app validates every message as untrusted input | Single-user desktop tool; the IPC paths are the real attack surface (W16, W52, W53) |
| D5 | Languages | English in version 1. Every UI string lives in one table, and CSS uses logical properties so a right-to-left language can be added later through `i18n-update` | Keeps version 1 small without blocking Arabic later |
| D6 | Permissions model | None | Single user |
| D7 | Testing | `cargo test` (unit and integration), `cargo clippy` with warnings as errors, `cargo fmt --check`. Extension: `tsc --noEmit` and Node's built-in test runner (Node 22 runs TypeScript directly). The interface is checked in a normal browser with the app calls mocked, in later flows | No extra test runners to install or learn |
| D8 | Deployment | Windows 10 and 11, x64. Per-user NSIS installer from Tauri's bundler (no administrator rights), which also registers the host for the three browsers under the current user's registry key. Signed updates through Tauri's updater come later. A development script registers the development build | Per-user install matches the per-user design |
| D9 | Repository | One repository in this folder: a Cargo workspace plus `extension/`. Local git, no remote; nothing is committed unless the owner asks | Everything versions together |
| D10 | Names and ids | Working name **Sluice**. App id `local.sluice.desktop`, host name `local.sluice.host`, Firefox add-on id a random GUID, data folder `%LOCALAPPDATA%\Sluice`, partial files `*.sluice-part`. The names are replaced before any public release (trademark check) | Own name and protocol (clean room); `local.` claims nobody's domain |
| D11 | Tool installs | rustup (current user only: stable MSVC toolchain, `wasm32-unknown-unknown` target, clippy, rustfmt), prebuilt Trunk and Tauri CLI through cargo-binstall, npm packages inside `extension/` only | Spike open question O6, covered by the delegation |

Step 1 output: `questions_asked` false (delegated), `answers_received` true (the delegation is the answer), `ambiguities_resolved` true (D1-D11).

## Step 2 — Architecture plan

**Goal:** a Cargo workspace and a browser extension that build, pass their checks and run as one thin working slice: the window lists and adds downloads stored in SQLite, and an offer from the browser travels extension → host → pipe → app into the same list. Nothing is downloaded yet; that is the first feature flow.

**Architecture:** one process per user (`sluice.exe`, Tauri) owns the engine and the SQLite store. Its WebView2 window runs the Leptos interface, which reaches the app only through Tauri commands and events. Browsers start `sluice-host.exe` through native messaging; the host relays checked JSON messages over a named pipe that only the current user can open, and starts the app in the tray when an offer arrives while the app is closed. Message types live in one crate that also compiles to WebAssembly, so the app, host and interface share a single definition.

**Tech stack:** D2.

### Runtime picture

```text
Browser (Chrome, Edge, Firefox)
 └─ extension (TypeScript, Manifest V3)
     │  native messaging: stdin/stdout, 4-byte length + UTF-8 JSON
     └─ sluice-host.exe (one per browser connection, started by the browser)
         │  named pipe \\.\pipe\local.sluice.<user SID>: 4-byte length + JSON, current user only
         └─ sluice.exe (Tauri, tray; one instance per user)
             ├─ engine (tokio) ── SQLite (WAL) in %LOCALAPPDATA%\Sluice
             └─ main window (WebView2, created on demand, destroyed on close)
                 └─ Leptos UI (wasm) ── Tauri commands (requests) and events (pushes)
Command line: sluice.exe --add <url>  → handed to the running instance (single instance)
```

### Folder structure

```text
d:\projects\idm\
├─ Cargo.toml                 workspace: members, default-members (all but the UI), shared versions, lints
├─ rust-toolchain.toml        pinned stable version, wasm32-unknown-unknown target, clippy, rustfmt
├─ .gitignore  .editorconfig  README.md
├─ docs\adr\                  architecture decisions (0001 = stack)
├─ crates\
│  ├─ protocol\  sluice-protocol: wire vocabulary shared by app, host and UI; serde only, builds for wasm32
│  │   src\lib.rs        version constant, re-exports
│  │   src\envelope.rs   Envelope {v, id, re, type, body}: request, reply, event; encode and parse
│  │   src\error.rs      ErrorCode, ErrorBody (the one error shape everywhere)
│  │   src\types.rs      DownloadStatus, DownloadSource, BrowserKind
│  │   src\browser.rs    extension ↔ app messages (hello, welcome, offer, offer_result, ...)
│  │   src\ui.rs         Tauri command requests and responses, event payloads, command and event names
│  │   src\settings.rs   Settings with defaults and ranges, SettingsPatch
│  │   src\validate.rs   size limits, URL and text checks
│  ├─ engine\    sluice-engine: download domain and storage; no Tauri, no Leptos
│  │   src\lib.rs  error.rs  model.rs (DownloadId, Download, NewDownload)
│  │   src\paths.rs      data folder, database, logs, default download folder
│  │   src\filename.rs   Windows-safe names, name from URL, unique target
│  │   src\store\mod.rs  open + pragmas, download and settings queries
│  │   src\store\migrate.rs + src\store\sql\0001_init.sql
│  │   src\engine.rs     Engine facade and EngineEvent broadcast
│  │   src\http.rs       HTTP client builder (rustls, HTTP/2); used by the download feature
│  │   tests\store.rs  tests\engine.rs
│  ├─ ipc\       sluice-ipc: Windows named-pipe transport for host and app
│  │   src\frame.rs      length-prefixed frames with a size cap
│  │   src\name.rs       pipe name from the user SID (or SLUICE_PIPE)
│  │   src\security.rs   owner-only security descriptor (unsafe Win32 calls live only here and in name.rs)
│  │   src\server.rs  src\client.rs
│  │   tests\pipe.rs     client-server exchange; reads back the pipe DACL
│  └─ host\      sluice-host (binary): native-messaging host
│      src\main.rs  stdio.rs (browser framing)  origin.rs (argv → browser and extension id)
│      src\relay.rs      browser side always on; app side connects, polls, launches on offer
│      src\launch.rs     starts sluice.exe --background from the host's own folder
├─ app\
│  ├─ src-tauri\  package `sluice` (binary sluice.exe)
│  │   Cargo.toml  build.rs (placeholder UI page if ui\dist is missing; app command permissions)
│  │   tauri.conf.json  capabilities\main.json  icons\
│  │   src\main.rs (builder, plugins, run loop)  state.rs  commands.rs  dto.rs (engine → wire, CommandError)
│  │   src\events.rs (engine events → UI)  tray.rs  window.rs  cli.rs  pipe.rs (pipe server)  logging.rs
│  └─ ui\        sluice-ui: Leptos client-side app built by Trunk
│      Cargo.toml  Trunk.toml  index.html  styles\app.css
│      src\main.rs  app.rs  api.rs (typed calls)  bridge.rs (window.__TAURI__ invoke/listen, in-browser mock)
│      src\i18n.rs (every visible string)  src\components\ (add_form.rs, download_list.rs, format.rs)
├─ extension\    one Manifest V3 extension for Chrome, Edge and Firefox
│   package.json  tsconfig.json  build.mjs (esbuild → dist\)  manifest.json  icons\
│   src\background.ts (wiring)  api.ts (browser/chrome shim)  host.ts (port, reconnect, request/reply)
│   src\protocol.ts (mirrors sluice-protocol)  capture.ts (pure decisions)  menus.ts
│   test\capture.test.ts  test\host.test.ts
└─ scripts\      register-dev-host.ps1  unregister-dev-host.ps1  make-icon.ps1
```

### Modules from day 1

| Module | Scaffold delivers | Later flows add |
| --- | --- | --- |
| `sluice-protocol` | Envelope, error shape, browser and UI messages, settings, validation, unit tests | New message types (additive within version 1) |
| `sluice-engine` | Store with migrations, settings, add / list / get / remove, events, file names, HTTP client builder | Downloading: ranges, splitting, resume, limiter, preallocation, SHA-256, antivirus save; queue and scheduler |
| `sluice-ipc` | Frames, pipe name, owner-only pipe, server and client | Nothing planned |
| `sluice-host` | Full relay: hello answered locally when the app is closed, app launched on offer, polling reconnect | Nothing planned |
| `sluice` (app) | Tray, single instance, on-demand window, commands, events, pipe server answering hello, ping and offer, command line | Notifications, autostart, open file or folder, updater |
| `sluice-ui` | Add-URL form, download list, error banner, string table, mock mode for a plain browser | Progress, details, settings, queue screens |
| `extension` | Host connection with reconnect, context menu "Download with Sluice", capture decision function | Takeover of browser downloads with cookies (downloads API), options page |

### Shared utilities

- **Envelope** (`sluice_protocol::envelope`): one message shape for native messaging and the pipe. A request has `id`, a reply has `re`, an event has neither.
- **ErrorBody and ErrorCode** (`sluice_protocol::error`): the single error shape for Tauri commands, pipe replies and the extension (the "response wrapper").
- **Validation** (`sluice_protocol::validate`): length limits, `http`/`https` only, no control characters (the "request validator").
- **Frames** (`sluice_ipc::frame`, `sluice-host::stdio`): 4-byte little-endian length plus JSON, capped at 1 MiB.
- **Pipe name and owner-only security** (`sluice_ipc::name`, `sluice_ipc::security`).
- **Paths and file names** (`sluice_engine::paths`, `sluice_engine::filename`).
- **Logging:** `tracing` to daily files in `<data>\logs` (`app-*.log`, `host-*.log`). No telemetry. Cookies and full URLs with query strings are never logged.
- **CommandError** (`sluice::dto`): engine errors → ErrorBody for the interface.
- **Bridge** (`sluice-ui::bridge`): `invoke` and `listen` over `window.__TAURI__`, with an in-memory mock when the page runs in an ordinary browser.
- **Extension shim and host link** (`api.ts`, `host.ts`).

### Environment variables

| Name | Read by | Default | Purpose |
| --- | --- | --- | --- |
| `SLUICE_DATA_DIR` | app, host | `%LOCALAPPDATA%\Sluice` | Data folder (database, logs); tests and portable development runs |
| `SLUICE_LOG` | app, host | `info` | `tracing` filter, for example `sluice_engine=debug,info` |
| `SLUICE_PIPE` | app, host | `\\.\pipe\local.sluice.<user SID>` | Pipe name; integration tests and a second development instance |

No secrets exist in this project. Nothing reads a `.env` file, so there is no `.env.example`; the README lists these variables. Libraries never read the environment: binaries read it once and pass explicit configuration down (edition 2024 makes `set_var` unsafe, and tests stay deterministic).

### Database setup notes

- One file, `<data>\sluice.db`, in WAL mode. On open: `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`, then migrations.
- Migrations are SQL files embedded with `include_str!`, applied in order, each in a transaction that also sets `PRAGMA user_version`. A database with a higher `user_version` than the app knows is refused, never downgraded.
- `Store` owns one connection behind a mutex; async code reaches it through `spawn_blocking`. One writer is enough for one user.
- Download progress is checkpointed, not streamed: the partial file is flushed before the segment progress it covers is committed (download feature flow).
- Cookies never reach the database.
- Each test uses its own temporary folder.
- Schema, indexes and relationships: [`.claude/specs/db/onboarding-sluice.md`](../specs/db/onboarding-sluice.md).

### Commands

| Purpose | Command (repository root unless stated) |
| --- | --- |
| Format check | `cargo fmt --all --check` |
| Lint native crates | `cargo clippy --workspace --exclude sluice-ui --all-targets -- -D warnings` |
| Lint interface | `cargo clippy -p sluice-ui --target wasm32-unknown-unknown -- -D warnings` |
| Tests | `cargo test --workspace` (the interface's unit tests run natively, S15) |
| Build interface | `trunk build --release` (in `app\ui`) |
| Develop | `cargo tauri dev` (in `app`) |
| Release executable, no installer | `cargo tauri build --no-bundle` (in `app`) |
| Extension | `npm ci`, `npm run check`, `npm test`, `npm run build` (in `extension`) |
| Register development host | `powershell -ExecutionPolicy Bypass -File scripts\register-dev-host.ps1` |

### Cycle 2 tasks (Step 6)

| Task | Files | Done when |
| --- | --- | --- |
| T0 Toolchain | none in the repository | `rustc -V` prints the pinned stable version; `trunk -V` prints 0.22.x; `cargo tauri -V` prints 2.12.x |
| T1 Workspace | `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `.editorconfig`; `git init` | `cargo metadata --no-deps --format-version 1` lists the workspace members |
| T2 Protocol | `crates/protocol/**` | `cargo test -p sluice-protocol` passes; `cargo build -p sluice-protocol --target wasm32-unknown-unknown` succeeds |
| T3 Engine | `crates/engine/**` | `cargo test -p sluice-engine` passes: migrations, newer database refused, add / list / remove, unique target, settings round trip, file-name rules, HTTP client builds |
| T4 IPC | `crates/ipc/**` | `cargo test -p sluice-ipc` passes: frame limits, client-server exchange, DACL holds only the current user |
| T5 Host | `crates/host/**` | `cargo test -p sluice-host` passes: stdio framing, origin parsing, hello answered while the app is closed |
| T6 Interface | `app/ui/**` | `trunk build --release` writes `dist/index.html` and a `.wasm`; wasm clippy clean |
| T7 App | `app/src-tauri/**`, `scripts/make-icon.ps1` | `cargo build -p sluice` succeeds; `cargo tauri build --no-bundle` writes `target\release\sluice.exe` |
| T8 Extension | `extension/**` | `npm run check`, `npm test` and `npm run build` pass; `extension/dist/manifest.json` exists |
| T9 Development scripts | `scripts/register-dev-host.ps1`, `scripts/unregister-dev-host.ps1` | Both parse without errors; not run during onboarding (registry writes belong to the capture flow) |
| T10 README | `README.md` | Lists layout, prerequisites, commands, environment variables |

### Decision points (settled in Step 5)

| # | Options (one-line trade-off) | Chosen | Why |
| --- | --- | --- | --- |
| DP1 | **a** `crates/` + `app/{src-tauri,ui}` + `extension/`: clear boundaries · **b** create-tauri-app layout, UI crate at the root: familiar, but mixes UI and workspace root | a | The engine stays a separate, reusable crate (ADR 0001) |
| DP2 | **a** named pipe: per-user ACL, no port · **b** loopback TCP or WebSocket: any local process can connect · **c** single-instance arguments: one-way only | a | Avoids the teardown's loopback weaknesses (W16, W52) |
| DP3 | **a** host launches the app when an offer arrives · **b** host only reports "app not running" | a | Capture keeps working after the app was closed; launching only on an offer means quitting the app is respected |
| DP4 | **a** one connection behind a mutex + `spawn_blocking` · **b** connection pool · **c** dedicated database thread | a | Single user, single writer; least code |
| DP5 | **a** hand-written `user_version` migrations · **b** `rusqlite_migration` · **c** refinery | a | About 30 lines, no dependency |
| DP6 | **a** small wasm-bindgen bridge over `window.__TAURI__` · **b** tauri-sys (unmaintained) · **c** tauri-interop (nightly) | a | Stable Rust, no abandoned dependency (ADR 0001) |
| DP7 | **a** esbuild + `tsc --noEmit` + `node --test` · **b** Vite or webpack · **c** `tsc` emit only | a | One fast bundler, type-checking by the compiler, no test framework |
| DP8 | **a** cookies in memory only · **b** stored encrypted with DPAPI · **c** stored plain | a | Nothing sensitive at rest; after a restart the extension can supply fresh cookies (capture flow) |
| DP9 | **a** removing deletes the row · **b** soft delete | a | The list is the history; removing means gone (privacy) |
| DP10 | **a** scaffold captures through the context menu only; download takeover in the capture flow · **b** takeover in the scaffold | a | Takeover is the riskiest logic (O1, O2) and deserves its own tests |
| DP11 | **a** unknown fields ignored, known fields validated · **b** unknown fields rejected | a | Additive changes stay compatible across extension and app versions |
| DP12 | **a** integer ids · **b** UUIDs | a | Local single-user data; nothing merges databases |
| DP13 | **a** JSON field names in snake_case everywhere · **b** camelCase on the wire | a | Matches Rust names with no rename attributes; TypeScript types mirror them |
| DP14 | **a** fixed development extension id through the manifest `key` · **b** id derived from the folder path | a | The host manifest needs a stable id; store ids are added at publish time |
| DP15 | **a** engine owns domain types and uses the protocol's small enums; the app maps to DTOs · **b** engine uses DTOs directly · **c** fully separate enums | a | The wire format can stay stable while the engine changes, without duplicate enums |

### Risks

| # | Risk | Early check | Fallback |
| --- | --- | --- | --- |
| P1 | reqwest's default rustls provider (aws-lc-rs) may need CMake or NASM | T3 builds the HTTP client | `rustls-no-provider` plus the `ring` provider |
| P2 | Tauri needs `frontendDist` at compile time | T7 `cargo build` before any Trunk build | `build.rs` writes a placeholder page when `app/ui/dist` is missing |
| P3 | Trunk and wasm-bindgen versions drift | T6 | Trunk fetches the wasm-bindgen CLI that matches `Cargo.lock`; pin if needed |
| P4 | A wrong pipe DACL would open the pipe to other users | T4 test reads back the DACL | Blocks the task until fixed |
| P5 | Node 22.23 may not strip TypeScript types by default | T8 | `node --experimental-strip-types --test` |
| P6 | One manifest for Chrome and Firefox (`service_worker` plus `scripts`) | Loaded in both browsers in the capture flow | Per-browser manifests generated by `build.mjs` |
| P7 | The first Tauri build compiles hundreds of crates | Builds run in the background with long timeouts | none needed |
| P8 | SmartScreen or antivirus may block the unsigned development executable | Step 8 live run | Run from the target folder; record it |
| P9 | Edition 2024 makes `std::env::set_var` unsafe | Tests pass configuration explicitly | none needed |

### Out of scope for onboarding

- Downloading itself (HTTP ranges, splitting, resume, speed limit, SHA-256, antivirus save): `backend-feature`.
- Taking over browser downloads with cookies: `fullstack-feature`.
- Queue and scheduler; full main window (details, settings, progress, notifications).
- Installer registration of the host, updater, code signing: `deployment`.
- Media, yt-dlp, BitTorrent, HTTP/3, grabber; languages other than English; CI.

Step 2 output: `folder_structure` (tree above), `modules` (7, table above), `shared_utilities` (10, list above), `env_vars` (`SLUICE_DATA_DIR`, `SLUICE_LOG`, `SLUICE_PIPE`).

## Step 3 and Step 4 outputs

- Database: [`.claude/specs/db/onboarding-sluice.md`](../specs/db/onboarding-sluice.md) — 4 STRICT tables (`queues`, `downloads`, `segments`, `settings`), 2 secondary indexes each tied to a query, orphan rule per reference, no soft delete.
- API: [`.claude/specs/api/onboarding-sluice.md`](../specs/api/onboarding-sluice.md) — 7 day-1 Tauri commands and 3 events, browser protocol version 1, pipe handshake, command line, engine API, one error shape with 14 codes.

## Step 5 — Post-plan clarification (confirmed 2026-11-27)

No questions were put to the owner (standing delegation). Every decision point is settled as recommended and is final for Cycle 2:

- **DP1-DP15** (Step 2 table): option **a** in every row.
- **S1** Name clashes always get a unique name (`setup (1).exe`) whatever the name's source; `conflict` is kept for status clashes and races.
- **S2** URLs with a user name or password inside are refused in version 1 (`invalid_request`), so no credentials reach the database or the logs.
- **S3** A context-menu offer is accepted even when automatic capture is off: it is an explicit user action.
- **S4** The host starts the app only for an offer with `start_app` true, so quitting the app from the tray is respected.
- **S5** `list_downloads` is keyset-paginated (default 200, maximum 1,000, newest first).
- **S6** A completed download always leaves its queue (enforced by a check constraint).
- **S7** `rust-toolchain.toml` pins the stable version that T0 installs.
- **S8** `app/src-tauri/build.rs` writes a placeholder page when `app/ui/dist` is missing, so `cargo build` and `cargo test` work before the interface is built.
- **S9** Tauri 2.12 and Leptos 0.8 stay; Tauri 3 and Leptos 0.9 are pre-releases.

Open items carried forward, none blocking the scaffold: O1 and O2 (capture flow), O3 (10,000-row list, interface flow), O4 and O5 (only before a public release).

Step 5 output: `questions_asked` false (delegated), `answers_received` true (delegation), `ambiguities_resolved` true (DP1-DP15, S1-S9).

## Step 6 — Scaffolding (Cycle 2, 2026-11-27)

### What exists

97 files outside `.claude/`. Every task's "done when" was run; the results are below.

| Task | Result |
| --- | --- |
| T0 Toolchain | rustc 1.100.0 (pinned), Trunk 0.22.2, tauri-cli 2.12.6 |
| T1 Workspace | 6 members (`app/ui` is not a default member); `git init -b main`, nothing committed |
| T2 Protocol | 28 tests pass; builds for wasm32 (through the interface) |
| T3 Engine | 9 unit + 6 store + 6 engine tests pass |
| T4 IPC | 5 unit + 4 pipe tests pass (exchange, missing pipe, squatted name refused, DACL holds only the current user) |
| T5 Host | 8 tests pass (origin parsing, launcher, relay with the app closed and running) |
| T6 Interface | `trunk build --release` writes `dist/index.html`, a 1.1 MB `.wasm`, JS and CSS; wasm clippy clean; 5 unit tests also run natively |
| T7 App | 10 tests pass (command line, browser count, error shape, pipe handshake, offers, capture rules, rate limit); release build in Step 8 |
| T8 Extension | `tsc` exit 0, 13 tests pass, esbuild writes `dist/manifest.json` and a 9.6 KB `background.js`; `npm audit`: 0 vulnerabilities |
| T9 Scripts | All three scripts parse; `register-dev-host.ps1 -WhatIf` derives `chrome-extension://bncghnghjmcmgojnpjkobbakmgkebakb/` from the manifest key and writes nothing (checked: no registry key, no folder) |
| T10 README | Layout, prerequisites, commands, environment variables, browser trial, privacy |

Workspace-wide: `cargo fmt --all --check` and `cargo clippy --workspace --exclude sluice-ui --all-targets -- -D warnings` pass.

**Start check (debug build, throwaway data folder and pipe name):** a script playing the browser started `sluice-host.exe` with the development origin. 9 of 9 checks passed:

- With the app closed, the host answered `hello` and `ping` itself.
- An offer made the host start `sluice.exe --background`, announce `app_state`, and get `offer_result` accepted (`download_id` 1).
- A second `hello` was answered by the running app, with the capture settings.
- `ftp:` was refused with `unsupported_scheme`.
- `sluice.exe --quit` exited 0 and the app stopped (`Sluice stopped code=0` in its log); the host reported `app_state` false and exited 0 when stdin closed.

The logs held the host name only, never the address. Git Bash rewrites `\\.\pipe\...` in environment variables, so live checks run from PowerShell.

Step 6 output: `files_created` 97 files (tables above), `dependencies_installed` true (Cargo workspace resolved and built; `extension` npm install of 8 packages), `server_starts` true (start check above).

### Decisions made while building (delegated, as in Step 5)

| # | Decision | Why |
| --- | --- | --- |
| S10 | An explicit "Download with Sluice" click skips both capture rules (`capture_enabled` and `capture_private_windows`) | Extends S3: the rules govern automatic takeover; in a private window the user has already allowed the extension there and asked explicitly |
| S11 | An offer stores its original `url`; `final_url` is not stored in version 1 | The engine follows redirects itself and can fetch a fresh link later, which an expiring signed link would not allow |
| S12 | Extension permissions on day 1: `contextMenus` and `nativeMessaging` only, plus an `action` badge for failures | Least privilege: `downloads` and `storage` arrive with the capture flow, which uses them |
| S13 | Trunk's wasm-opt is off (`data-wasm-opt="0"`) | It would download binaryen during onboarding; the deployment flow turns it on |
| S14 | rustfmt defaults (100 columns), no `rustfmt.toml` | Community style; nothing to maintain |
| S15 | The test command becomes `cargo test --workspace`: the interface's pure logic runs natively | Its tests (formatting, string table, list ordering) then run with everything else |
| S16 | Extension tools pinned exactly: TypeScript 7.0.2 (native compiler, `latest` since 2026-07), esbuild 0.28.2, @types/chrome 0.3.8, @types/node 22.20.7; npm's block on esbuild's postinstall script stays | Reproducible; esbuild's binary comes from its platform package without the script |
| S17 | Engine events carry `Arc<Download>` and `Arc<Settings>` | The broadcast channel clones events per subscriber; also clippy `large_enum_variant` |
| S18 | Git ignores tauri-build's generated permission files and the machine-local `.claude` files (metrics, hook markers, handoffs) | Generated from `command::ALL` on every build; local state is not project history |

### Deviations from Step 2

- Host framing uses `sluice_ipc::frame` for stdin/stdout too, so there is no `crates/host/src/stdio.rs` (one implementation of frames).
- `EngineError::Invalid` carries an `ErrorBody` (code and field together) instead of `{ field, reason }`; `NewDownload.save_dir` is a `String` (validated by `check_dir`). The API design is updated to match.
- Trunk and the Tauri CLI came from `cargo install --locked`, not cargo-binstall (D11).
- The development dry run of `register-dev-host.ps1` needs a built host; the script stops with a clear error otherwise.

### Follow-ups (not blocking)

- A startup failure (for example a database written by a newer Sluice) is only logged; a native message box needs the dialog plug-in (first interface flow).
- The app does not yet push `capture_settings` to connected extensions when settings change (capture flow, as planned).
- Each browser keeps one host process alive while it runs (Chrome keeps the service worker alive while the port is open); revisit with O1 in the capture flow.

## Step 7 — Security baseline (Cycle 2, 2026-11-27)

The audit worked from the code, not the specs. It covered every command, every message type, the command line, the pipe, the host and the extension. The scaffold opens no HTTP port, so each web baseline item maps to a desktop counterpart:

| Baseline item | Sluice counterpart | Evidence | State |
| --- | --- | --- | --- |
| Security headers | The window's Content-Security-Policy, for release and for development: `default-src 'self'`, `script-src 'self' 'wasm-unsafe-eval'`, and `'none'` for `object-src`, `base-uri` and `form-action`. Release builds have no devtools (the `tauri` dependency has only the `tray-icon` feature) | `app/src-tauri/tauri.conf.json:14-35`, `Cargo.toml:47` | Set |
| CORS | Three places decide who may call Sluice. The browser starts the host only for the extension ids in the host manifest. The pipe admits only the current user (owner-only protected DACL, remote clients rejected, first instance only), and the host checks who owns the pipe. The commands are granted to the local `main` window only, with no remote URLs | `scripts/register-dev-host.ps1`, `crates/ipc/src/security.rs:47`, `crates/ipc/src/server.rs:46-54`, `crates/ipc/src/client.rs:45`, `app/src-tauri/capabilities/main.json` | Configured (CORS itself does not apply) |
| Input validation | One set of checks (`sluice_protocol::validate`) runs at the envelope, again on each message body, and again in the engine for every entry point | `crates/protocol/src/envelope.rs:68-88`, `crates/protocol/src/browser.rs:141`, `crates/engine/src/engine.rs:135-156` | Present |
| No secrets | The pattern scan (private keys, cloud and chat tokens, assignments to `key`, `secret`, `password`, `token`) found nothing. So did the key-file search (`*.pem`, `*.key`, `*.pfx`, `*.p12`, `.env*`). The only key in the repository is the extension's public key | `extension/manifest.json:8` | None found |
| Rate limiting | The pipe allows 20 messages per second per connection (bursts of 40), 8 connections, and 5 s for the handshake. Frames on the pipe and on native messaging are at most 1 MiB. Window commands have no limit, because they come from the user's own interface | `app/src-tauri/src/pipe.rs:22-25`, `crates/ipc/src/frame.rs:32` | In place |

**Who can call what.** Sluice has one user, so there is no IDOR surface.

- **Window commands (all 7).** Only the `main` window can call them, and it loads only the bundled `index.html` (`app/src-tauri/src/window.rs:23`). The CSP blocks injected script. Every string from outside is rendered as text: there is no `inner_html`, no link and no `eval` in the interface or the extension.
- **Browser to host to app.**
  - The browser starts `sluice-host.exe` only for the extension ids its manifest lists.
  - The pipe opens only for the current user at medium integrity or higher, and never for AppContainer processes.
  - The host checks the pipe's owner before it writes anything. It connects with identification-only QoS (tokio's default, `SECURITY_IDENTIFICATION`), so a squatted pipe cannot impersonate it.
  - The app reads nothing until `client_hello` with id 0 arrives (`pipe.rs:246-258`). It then checks the version and id of every message, validates each body, and answers unknown types with `unknown_type`.
- **Command line.** An `--add` from a second launch goes through `engine.add` with the same checks (`cli.rs:74-98`), and the address is never logged. Only the user's own processes can start a second instance.

**Each input and where it ends up.**

- `url` passes `check_url` (`validate.rs:38`): http or https, a host, no user name or password, at most 8 KiB, no control characters. It is stored as a bound SQL parameter.
- A file-name hint is limited to 1 KiB without control characters, then goes through `filename::sanitize` (`filename.rs:30`). That keeps only the last path component, replaces forbidden and hidden characters, prefixes reserved device names and caps the length. The result is made unique in the folder, and only then joined to the folder path.
- `save_dir` comes only from the window or the settings, through `check_dir`.
- The context addresses (`referrer`, `final_url`, `tab_url`) are dropped unless they are http(s).
- `user_agent` and `mime` are checked for length and control characters.
- Cookies are a `Secret` (`browser.rs:87`): `Debug` prints a placeholder and there is no `Display`. The day-1 offer path drops them.
- Every SQL value is bound. `format!` adds only `?N` placeholders, the constant column list and a `u32` LIMIT (`store/mod.rs:127-138`).

**What goes out.**

- Database, HTTP-client and task errors reach the window and the browser as a generic message (`error.rs:43-62`); the details go only to the log.
- The log names a download's host, never its address, and cannot print cookies. An unknown command-line argument is cut to 32 characters.
- The one gap is L3 below.

### Findings

| # | Severity | Where | Scenario | Fix | Status |
| --- | --- | --- | --- | --- | --- |
| V1 | Medium | `crates/engine/src/filename.rs:30` | A page links to `…/invoice%E2%80%AEfdp.exe`, or suggests that name. U+202E survived sanitising, so the list showed an executable as `invoiceexe.pdf`, and Explorer would too once files are written | `is_hidden` (`filename.rs:62`) turns into `_` every format character (Unicode Cf: bidi controls, zero-width characters, tags), the line and paragraph separators, and noncharacters. Chromium applies the same rule (control, format and noncharacters) to the names it generates; Sluice adds the two separators | **Fixed in this step.** Two of three new tests failed first; all 12 engine unit tests now pass |
| L1 | Low | `crates/ipc/src/client.rs:45` | A low-integrity process of the same user creates the pipe name before the app starts. The owner check passes (same SID), so offers go to that process | Also check the server: `GetNamedPipeServerProcessId`, then require the image path of the installed `sluice.exe` | Follow-up in the capture flow, before cookies travel |
| L2 | Low (accepted) | `app/src-tauri/src/pipe.rs:74` | A process of the same user holds all 8 connections, so browsers get `busy` | None for now: same-user processes are inside the trust boundary, and an idle timeout would cut the browsers' long-lived hosts. If ever needed, check the client process (`GetNamedPipeClientProcessId`) | Accepted |
| L3 | Low | `app/src-tauri/src/main.rs:124`, `app/src-tauri/src/pipe.rs:63` | A user attaches `app.log` to a public bug report. The data-folder path reveals the account name, and the pipe name reveals the SID | Log `%LOCALAPPDATA%\Sluice` and "default pipe" instead of the expanded values | Follow-up in the first interface flow, with a "copy logs" action |
| L4 | Low | `crates/protocol/src/validate.rs:105` | `check_dir` also accepts device paths (`\\.\pipe\x`, `\\?\…`). Only the window and the settings can name a folder, so a web page cannot reach this | Refuse `\\.\` and `\\?\`. Keep UNC shares, because network folders are a feature | Follow-up in the settings interface flow |
| L5 | Low | `extension/manifest.json:8`, the development host manifests | The development id comes from a public key, so an unpacked extension can claim the same id, though the user must turn on developer mode and load it. The Gecko id is not yet claimed on AMO | Production host manifests list only the store ids. Claim the Gecko id on AMO before publishing (O4, O5) | Follow-up in deployment |

Accepting intranet addresses (`localhost`, private ranges) is deliberate, not a finding. A download manager has to reach intranet servers, and every offer is an address the browser can already open. The request is a plain GET without the browser's credentials (R7 keeps it that way).

**Requirements from this audit** for the transfer engine (`backend-feature`) and the capture flow:

| # | Requirement | Why |
| --- | --- | --- |
| R1 | Save completed files through `IAttachmentExecute`: it scans them with the antivirus and adds Mark-of-the-Web (a `Zone.Identifier` stream with ZoneId 3, plus HostUrl and ReferrerUrl without credentials). If it is unavailable, write the zone stream directly | Browsers do this. Without it, SmartScreen and Office Protected View would skip files that came through Sluice |
| R2 | Follow only http and https redirects, at most 10, and run `check_url` on every hop | Redirects cannot switch the scheme or bring in credentials |
| R3 | Create the part file with `create_new`, and rename it only if the target still does not exist | A file that appeared after naming is never overwritten |
| R4 | `Content-Disposition` names go through `filename::sanitize`, and the 255 limit counts UTF-16 units | The server is as untrusted as the page |
| R5 | Before deleting a completed file, check that no other row points at the same path | A later download may reuse a name the user freed, and would be deleted otherwise |
| R6 | Fail when more bytes arrive than the announced length or the requested range | Stops a lying server from filling the disk |
| R7 | Send browser cookies only to the origin they came with. Never send them across a cross-origin redirect, and never write them to disk or the logs | reqwest drops `Cookie` on cross-host redirects; keep that and test it |

**Dependency advisories.** `npm audit` found 0 for the extension (Step 6). `cargo audit` was **not run**: the session's permission check declined installing `cargo-audit`. To run it, use `cargo install --locked cargo-audit` and then `cargo audit` in the repository (the `dependency-update` flow does this).

Step 7 output:

- `security_headers_set` true.
- `cors_configured` true: there is no HTTP listener, and callers are controlled by the native-messaging allowed origins, the pipe DACL and the window capability.
- `no_secrets_in_code` true.
- `approval_status` approved: no Critical or High findings, V1 fixed, L1 to L5 listed.
- `auth_coverage_confirmed` true: all 7 commands, every message type and the command line were read in code.

## Step 8 — Verification (Cycle 2, 2026-11-27)

Every check was run again after the V1 fix, on Windows 10 Pro 19045:

| Check | Command | Result |
| --- | --- | --- |
| Formatting | `cargo fmt --all --check` | Exit 0 |
| Native lint | `cargo clippy --workspace --exclude sluice-ui --all-targets -- -D warnings` | Exit 0, no warnings |
| Interface lint | `cargo clippy -p sluice-ui --target wasm32-unknown-unknown -- -D warnings` | Exit 0, no warnings |
| Rust tests | `cargo test --workspace` | Exit 0. 84 passed, 0 failed: app 10, engine 12 + 6 + 6, host 8, IPC 5 + 4, protocol 28, interface 5 |
| Extension types | `npm run check` (`tsc --noEmit`, TypeScript 7.0.2) | Exit 0 |
| Extension tests | `npm test` | 13 of 13 pass |
| Extension build | `npm run build` | Exit 0. Writes `dist/background.js` (9.6 KB), the manifest, the locale file and the icons |
| Release build | `cargo tauri build --no-bundle` (which runs `trunk build --release`), then `cargo build --release -p sluice-host` | Exit 0. `sluice.exe` 12.5 MB, `sluice-host.exe` 1.8 MB |

**Live check of the release executables.** Each run used a throwaway data folder and pipe name, from PowerShell.

- **Browser path, 10 of 10.**
  - While the app was closed, the host answered `hello` and `ping` itself.
  - An offer made the host start the app, and the app accepted it.
  - The running app answered `hello` with the capture settings.
  - `ftp:` was refused.
  - A link hiding U+202E was accepted.
  - `--quit` exited 0. The host then reported the app closed, and exited 0 when stdin closed.
- **Window, 10 of 10.** The window was read through the WebView2 DevTools protocol, which was on for this test only.
  - The title, and the interface rendered by Leptos.
  - Both downloads the browser offered are listed. The second appears as `invoice_fdp.exe`, and U+202E is nowhere in the page, which confirms V1 in the running app.
  - The status line shows the version.
  - A download added through the form is listed.
  - For `ftp:`, the error appears next to the field, which is marked `aria-invalid`.
  - There are no script errors or CSP violations.
- **Afterwards:** nothing was left running, and both app runs logged `Sluice stopped code=0`. The logs name the host `example.org` and never an address or a file name.

**S19 (delegated): the live check is kept in the repository.** The two drivers and a runner now live in `scripts/live/`; run `run.ps1 -Build release`. Why: later flows need the same end-to-end check, and the session scratchpad does not last. The runner refuses to start while Sluice is running, because a single-instance launch would reach the user's own instance. It uses a throwaway data folder and pipe, and deletes them when everything passes. Its first run on the release build passed every check, with exit 0.

Auth endpoints do not apply: Sluice has one local user and no accounts. The access checks that take their place (the pipe handshake, the origin and the window capability) were all exercised above.

Step 8 output:

- `server_starts` true: the release app was started by the host and directly, served the browser and the window, and stopped with code 0.
- `tests_passing` true: 84 Rust tests and 13 extension tests pass, and all 20 live checks pass.
- `typescript_compiles` true: `tsc --noEmit` exited 0.
