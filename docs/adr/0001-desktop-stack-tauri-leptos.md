# ADR 0001: Desktop stack: Tauri 2 shell, Rust engine crate, Leptos interface

**Date:** 27/11/2026
**Status:** accepted

The download manager that follows the IDM study must be Rust on the desktop (the owner's rule), feel like a Windows app and reach a first usable version in a few part-time weeks. We chose a Tauri 2 shell, a Rust engine crate with no interface dependency, and a Leptos interface compiled to WebAssembly, because Tauri's plug-ins already provide tray, notifications, single instance, start with Windows, signed updates and installers, and a web interface can be tested in an ordinary browser. The browser extension is TypeScript, because browsers run nothing else in extensions, and it reaches the app through a Rust native-messaging host and a named pipe open only to the current user.

## Considered options

- **Slint (native Rust UI):** lightest and stable, but its free licence requires a visible attribution (or GPLv3), and progress cells, drag and drop, notifications, single instance and updates would be custom work.
- **Dioxus desktop:** all-Rust UI without WebAssembly, but 0.8 (alpha) breaks 0.7 and there are no updater, single-instance or autostart plug-ins.
- **Headless engine with a browser UI:** smallest, but it needs a local web API with its own authentication (the weakness class the teardown recorded as W16, W52 and W53) and gives up desktop integration.
- **Ruled out:** Electron (not Rust, heavy runtime), iced (no screen-reader support in the 2025 survey), egui (tool-like look), gpui (maturity), WinUI 3 from Rust (thin support).

## Consequences

- Two build targets (native and `wasm32-unknown-unknown`). Tauri and Leptos versions are pinned, and a small hand-written wrapper around `window.__TAURI__.core.invoke` replaces the uneven binding crates.
- WebView2 memory is paid only while a window is open: closing the window destroys it, and the app keeps running in the tray as one Rust process.
- The engine crate never depends on Tauri or Leptos, so the shell can be replaced by Slint or Dioxus without touching download logic.
- Full analysis: [.claude/plans/download-manager-successor-approach.md](../../.claude/plans/download-manager-successor-approach.md).
