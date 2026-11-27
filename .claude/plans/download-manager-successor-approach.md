# Spike: approach for an original download manager (Rust)

| | |
| --- | --- |
| **Date** | 2026-11-27 |
| **Input** | [Teardown of IDM 6.42.35.2](../specs/teardown/internet-download-manager-teardown.md): Observed / Inferred / Unknown and Openings W1-W65 |
| **Question** | Which architecture and Rust stack should the new app use (engine, interface, browser capture, media, storage, packaging), and what does version 1 contain? |
| **Success** | One decision document: chosen stack and architecture, capture design, version 1 scope, main risks, and the build flow to run next |
| **Status** | Closed 2026-11-27: option C chosen, next flow `onboarding` |

## Step 1 — Constraints (confirmed 2026-11-27)

The user accepted every recommendation of the first round and added one rule: **Rust**. Later the same day they delegated every remaining choice ("just don't ask me for anything else, just do whatever is best").

- **Language:** Rust for everything that runs on the desktop. The browser extension is TypeScript, because browsers run only JavaScript and WebAssembly in extensions.
- **Platforms:** Windows first, with a core that can move to macOS and Linux later. Browsers: Chrome, Edge and Firefox.
- **Who and how much:** the user working with Claude. A personal tool built to the quality of a public app; a first usable version in a few weeks of part-time work.
- **Video:** general media only in the core (files, HLS, DASH that pages load). Site support through yt-dlp may come later as an optional add-on. Protected (DRM) streams are always refused.
- **Footprint:** a typical modern desktop app is fine; heavy runtimes are not.
- **Ruled out:** kernel drivers, running inside Explorer, global keyboard and mouse hooks, windows drawn over the browser, the registry as the data store, keeping a Manifest V2 extension alive through policy settings.
- **Clean room:** the new app has its own name, protocol and assets, and is built from the teardown, never from decompiled code.
- **Licence:** not decided (only relevant if the app is published); dependencies stay permissive so a release remains possible.

## Step 2 — Research

No recommendation in this section. "Checked" means confirmed by a search on 2026-11-27 (sources at the end); "known" means general knowledge not re-checked in this spike.

### Findings

| # | Finding | Basis |
| --- | --- | --- |
| F1 | This machine has MSVC 14.51 (Build Tools 18), Windows SDK 10.0.26100, WebView2 158, Node 22.23, Python 3.14, .NET 8, Go 1.21, FFmpeg 9.0.1 and yt-dlp 2026.08.19. **Rust is not installed**; rustup with the MSVC toolchain works on top of what is there. | looked up on this machine |
| F2 | Chrome and Edge, Manifest V3: blocking web requests are gone for store-installed extensions; observing requests and their headers is still possible. | checked |
| F3 | The downloads API offers `onCreated`, `onDeterminingFilename` (a listener can answer later, and the download does not complete until it does), and pause, resume and cancel. Firefox has no `onDeterminingFilename`, and its pause cancels while keeping partial data. | checked |
| F4 | A native-messaging connection keeps a Manifest V3 service worker alive (Chrome 105 and later); the extension should reconnect when the port closes. Reports from 2023 say the host can still be stopped in some cases (for example when all windows close). | checked |
| F5 | Native messaging is authenticated by the browser: only the extension ids listed in the host's manifest can start the host, and no network port is opened. This answers the loopback weaknesses of the teardown (W16, W52, W53). | known |
| F6 | Firefox keeps blocking web requests in its Manifest V3 (still the case in August 2026 reports). | checked |
| F7 | Tauri 2: Rust backend, interface in the system WebView2; installers about 5-15 MB; memory while a window is open is close to a Chromium page. Built-in plug-ins cover tray, notifications, single instance, start with Windows, updater, dialogs and installers. Rust interfaces (Leptos, Yew, Sycamore) are supported; the Rust bindings to Tauri's calls are uneven (one needs nightly Rust, one is unmaintained; a small hand-written wrapper is the usual way round). | checked |
| F8 | Dioxus 0.7: the desktop renderer runs the interface logic as native Rust and draws in a WebView (no WebAssembly). A GPU-drawn native renderer (Blitz) exists; 0.8 is in alpha with breaking changes. | checked |
| F9 | Slint: Rust plus its own `.slint` markup, drawn natively, stable 1.x releases (1.17 seen), built-in system tray icon, works with Windows Narrator. Its free licence for desktop apps requires showing a Slint attribution; GPLv3 or a paid licence otherwise. | checked |
| F10 | egui works with Narrator but looks like a tool, not a Windows app; iced lacked Narrator support in a 2025 survey; gpui is less mature and thinly documented. | checked |
| F11 | Rust HTTP: HTTP/1.1 and HTTP/2 are mature (hyper, reqwest); HTTP/3 is experimental (h3 0.0.x on quinn). | checked |
| F12 | Media crates: `dash-mpd` 0.20 parses DASH and can download and mux through FFmpeg or mkvmerge, but not HLS; `vsd` handles DASH and HLS with FFmpeg muxing; `m3u8-rs` parses HLS playlists. | checked (m3u8-rs known) |
| F13 | BitTorrent: `librqbit` 8.1 (session API; last release found June 2025). Packaging and updates: Velopack has a Rust crate, delta updates and a .NET packaging tool; Tauri has its own bundler and signed updater. | checked |
| F14 | Windows services usable without drivers or hooks: `IAttachmentExecute` (save with antivirus scan and mark-of-the-web, W11), Task Scheduler (start or wake when the app is closed, W41), waitable timers, tray icons, toast notifications, named pipes restricted to the current user, clipboard listener. | known |
| F15 | Engine building blocks: tokio, hyper/reqwest with rustls and the platform certificate verifier (W7), `governor` token bucket (W9), SQLite through `rusqlite` with WAL (W8, W42), positioned writes into one preallocated file (W6). | known |

### Open questions

| # | Question | How it gets answered |
| --- | --- | --- |
| O1 | Can every download be taken over from the downloads API with its context (cookies, headers, POST body)? POST bodies and one-time links are the weak spots (W15, W23). | A test extension during the build: correlate `onBeforeRequest` bodies and `onSendHeaders` headers with the download id |
| O2 | How reliably does the service worker stay alive for days with a native port open (F4)? | A long-running test during the build |
| O3 | How large and smooth is a list of 10,000 downloads in the chosen interface? | A prototype screen in the first build cycle |
| O4 | Which FFmpeg build may ship, if the app is ever published (LGPL vs GPL)? | Only needed before a public release |
| O5 | Code signing and SmartScreen for a public release (cost, certificate type). | Only needed before a public release |
| O6 | Installing Rust (rustup, MSVC toolchain, wasm target) changes the machine. | Covered by the user's delegation; done at scaffolding, user-level only |

### Risks

| # | Risk | Effect |
| --- | --- | --- |
| R1 | Chrome's Manifest V3 cannot hold a request while the app decides, so some downloads (POST, one-time links, blob and data URLs) cannot be handed over safely. | Those stay with the browser, or are offered after the fact |
| R2 | The browser may stop the native host or the service worker (F4). | The app must work without the extension, and the extension must reconnect |
| R3 | WebView-based interfaces use about as much memory as a Chromium page while a window is open (F7, F8). | Tray-only idle must close the window, not just hide it |
| R4 | Rust interface frameworks change: Dioxus 0.8 breaks 0.7 (F8), Leptos changed between 0.6, 0.7 and 0.8, Tauri's Rust bindings are uneven (F7). | Version pinning and a thin wrapper; keep the engine independent of the interface |
| R5 | HTTP/3 crates are pre-1.0 (F11). | HTTP/3 waits for a later version |
| R6 | Media muxing depends on FFmpeg as a separate program (F12). | FFmpeg is found or installed separately when media support arrives |
| R7 | The target's licence forbids derivative works; the user states they have Tonec's permission. | Keep the permission in writing; keep the clean-room boundary |
| R8 | Site-specific downloading (yt-dlp) can conflict with sites' terms. | Optional add-on, installed by the user, off by default |
| R9 | The user's Rust experience is not known; long compile times slow early work. | Small crates, a working skeleton first |
| R10 | Unsigned download managers are often flagged by SmartScreen and antivirus. | Matters only for a public release (O5) |

## Step 3 — Options

Common to every option, so not a choice: a Rust **engine crate** (tokio, hyper/reqwest with rustls and the platform verifier, SQLite store) with no interface dependency; one **TypeScript extension** for Chrome, Edge and Firefox; a small **Rust native-messaging host** that relays to the running app over a named pipe open to the current user only; one per-user process, no drivers, no hooks.

| | A. Native Rust UI (Slint), one process | B. Rust UI in a WebView (Dioxus desktop), one process | C. Tauri 2 shell, Rust UI (Leptos) compiled to WebAssembly | D. Headless engine, UI in the browser |
| --- | --- | --- | --- | --- |
| **Pros** | Lightest (no WebView); native drawing, Fluent style, Narrator; built-in tray; stable 1.x API | All UI code is native Rust (no WebAssembly, no IPC layer); HTML and CSS layout; WebView2 accessibility; hot reload | Most complete platform: tray, notifications, single instance, start with Windows, signed updater, dialogs, installers; the UI is a web app, so it can be tested in a normal browser with app calls mocked; WebView2 accessibility; the window can be destroyed on close so the tray app idles small; hard boundary between UI and engine | Smallest desktop part; remote control and a web interface almost free (W49) |
| **Cons** | Free licence needs a visible Slint attribution (or GPLv3); custom work for progress cells, drag and drop, multi-select; notifications, single instance, autostart and updates from separate crates; UI hard to test outside the app | Dioxus 0.8 (alpha) breaks 0.7; no updater, single-instance or autostart plug-ins; WebView memory while open; freeing it by closing the window is less documented | Two build targets (native and wasm32), longer builds; the Rust bindings to Tauri calls are uneven (a small wrapper is needed); Leptos version changes; WebView memory while a window is open | Managing downloads needs the browser open; a local web API needs its own authentication (the W16, W52, W53 class of weakness); no desktop integration; least like a desktop app |
| **Effort** | medium-high | medium | medium | medium |
| **Risk** | low-medium | medium | medium | medium-high |

### Dead ends

- Electron: not Rust, heavy runtime.
- iced: no screen-reader support in the 2025 survey (F10).
- egui: tool-like look for a public-quality app (F10).
- gpui: maturity and documentation (F10).
- WinUI 3 from Rust: thin Rust support.
- Kernel driver, Explorer hosting, global hooks: ruled out in Step 1.
- Loopback WebSocket transport: unauthenticated (W16, W52).
- Chrome blocking web requests through enterprise policy: not available to ordinary users (F2).
- Capture through declarative rules only: rules cannot ask the app per download (F2).

## Step 4 — Recommendation

**Option C: Tauri 2 shell, Rust engine crate, Rust (Leptos) interface compiled to WebAssembly.**

Rationale, tied to the Step 1 constraints:

- **Rust:** engine, host, app shell and interface are all Rust; only the browser extension is TypeScript, which browsers require.
- **A few weeks part-time:** Tauri's plug-ins already solve tray, notifications, single instance, start with Windows, updater and installer, which would otherwise be weeks of platform work (A, B).
- **Public quality:** WebView2 brings accessibility, DPI handling and text rendering; the updater is signed; installers come from the bundler.
- **Moderate footprint:** installers in the 5-15 MB range (F7); closing the window destroys the WebView, so the app idles in the tray as one small Rust process (R3).
- **Verifiable while building with Claude:** the interface runs in an ordinary browser for screenshots and DOM checks, and the engine is tested with `cargo test` against a local test server.
- **Escape hatch:** the engine crate has no interface dependency, so A or B stays possible if C disappoints (R4).

### Version 1 scope

1. Engine: HTTP/1.1 and HTTP/2; bounded ranges on pooled connections; dynamic splitting; resume checked with ETag and `If-Range`; retries with jittered back-off that honour `Retry-After`; per-host connection caps; one shared token-bucket limit; one preallocated file with positioned writes (no assembly pass); SHA-256 check when a hash is given; save through `IAttachmentExecute` (antivirus scan and mark-of-the-web).
2. Store: SQLite with WAL for downloads, segments, queue and settings.
3. App: tray; main window (list with progress, add URL, details, settings); notifications; single instance with command-line hand-off; optional start with Windows.
4. Capture: one extension for Chrome, Edge and Firefox (take over browser downloads by asking first, cancelling only after the app accepts, and falling back to the browser otherwise; context menu "download with the app"); Rust native host that starts the app if needed and relays over the current-user pipe.
5. Queue: one queue with N at a time and start and stop times that catch up after a missed start.

**Later versions:** media (HLS and DASH detection, segment downloader, FFmpeg remux), the optional yt-dlp add-on, a local API and command line, BitTorrent and Metalink, HTTP/3, the site grabber, import from IDM's export file.

**Next flow:** `onboarding` (new project from scratch: stack, structure, data design, protocol design, scaffolding, security baseline, verification).

## Step 5 — Decision

- **decision_made:** true, 2026-11-27.
- **chosen_option:** C (Tauri 2 + Rust engine + Leptos interface), with the version 1 scope above.
- **How it was decided:** the user delegated the choice ("just don't ask me for anything else, just do whatever is best"), so the recommendation stands as the decision.
- **next_flow_confirmed:** `onboarding`, started straight away under the same delegation.

## Sources

- Chrome service worker lifecycle and native messaging keep-alive: <https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle>
- Longer extension service worker lifetimes: <https://developer.chrome.com/blog/longer-esw-lifetimes>
- Native messaging stopping when all windows close (2023 report): <https://groups.google.com/a/chromium.org/g/chromium-extensions/c/1ccmfmH8F0o>
- Chrome downloads API: <https://developer.chrome.com/docs/extensions/reference/api/downloads>
- `onDeterminingFilename` design review: <https://codereview.chromium.org/11574006>
- Firefox downloads API: <https://developer.mozilla.org/en-US/Add-ons/WebExtensions/API/downloads>
- Firefox pause behaviour: <https://bugzilla.mozilla.org/show_bug.cgi?id=1245602>
- Replacing blocking web request listeners (Chrome): <https://developer.chrome.com/docs/extensions/develop/migrate/blocking-web-requests>
- Mozilla on Manifest V3 and blocking webRequest: <https://blog.mozilla.org/en/mozilla/firefox-manifest-v3-adblockers/> and <https://blog.mozilla.org/addons/2024/03/13/manifest-v3-manifest-v2-march-2024-update/>
- August 2026 report on Firefox and uBlock Origin: <https://betanews.com/article/firefox-brave-ublock-origin-chrome-edge/>
- Rust GUI survey and accessibility: <https://areweguiyet.com/> and <https://app.daily.dev/posts/a-2025-survey-of-rust-gui-libraries-gyvdgqpur>
- Slint licences: <https://raw.githubusercontent.com/slint-ui/slint/HEAD/LICENSE.md> and <https://unpkg.com/slint-ui@1.12.0/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md>
- Slint system tray icon: <https://docs.slint.dev/latest/docs/slint/reference/window/systemtrayicon/>
- Tauri size: <https://v2.tauri.app/es/concept/size/>; WebView2 memory discussion: <https://github.com/tauri-apps/tauri/issues/5889>
- Tauri and Leptos bindings: <https://docs.rs/crate/tauri-interop/latest>, <https://docs.rs/crate/tauri-wasm/0.2.0/source/src/invoke.rs>, <https://www.github.com/JonasKruckenberg/tauri-sys>
- Dioxus releases and native renderer: <https://github.com/DioxusLabs/dioxus/releases>, <https://docs.rs/crate/dioxus-native/0.7.7>
- reqwest and HTTP/3: <https://redirect.github.com/seanmonstar/reqwest/issues/1558>, <https://github.com/hyperium/hyper/issues/1818>
- dash-mpd: <https://docs.rs/crate/dash-mpd/latest>; vsd: <https://docs.rs/crate/vsd/latest>
- librqbit: <https://docs.rs/librqbit>
- Velopack: <https://docs.rs/velopack>
- tray-icon: <https://docs.rs/tray-icon>
