# Plan: media capture (video and audio from web pages)

| | |
| --- | --- |
| **Flow** | fullstack-feature, slug `media-capture` |
| **Asked** | 2026-12-02: "how to install ? and use the extension for video and audio capture in chrome?", then "yes build it" |
| **Scope source** | Spike decision ([download-manager-successor-approach.md](download-manager-successor-approach.md), line 18): general media only (files, HLS and DASH that pages load); site support through yt-dlp maybe later as an optional add-on; protected (DRM) streams always refused. R6 (line 68): joining needs FFmpeg as a separate program |
| **Builds on** | The transfer engine ([transfer-engine.md](transfer-engine.md)), its specs, and the onboarding browser protocol |

## Step 1 — Pre-plan clarification (2026-12-02)

No questions were put to the owner. They delegated every choice ("just dont ask me for anything else just do whatever is best"), so each decision below is the recommendation, recorded with its reason. They can still overturn any of them.

The reviews in this flow run without a pattern file. This is the owner's standing decision ("no pattern file"), and it is not raised again.

### Facts gathered first

**From the teardown** (clean room: behaviour only; `.claude/specs/teardown/internet-download-manager-teardown.md`, checked by reading the cited lines):

- **B27** (line 205): media is recognised by type lists on sub-resources, whatever their size. Manifests with an MPD or M3U8 extension are accepted even against the MIME table.
- **B28** (207): IDM's extension can fetch a manifest again and send its text to the app.
- **B33** (217): no Media Source, EME, `blob:` or object-URL code exists in IDM's extension.
- **B34** (221): IDM's app draws its video panel as a native window over the page. The extension draws nothing in the page.
- **HLS** (M6-M10, lines 353-361):
  - Masters and media playlists are read.
  - Any key line only sets an "encrypted" flag.
  - A segment address of 10,240 characters or more is skipped silently.
- **Fragments** (M11-M14, 365-371):
  - Connections = min(maximum, fragments).
  - A failed fragment restarts from its beginning.
  - There is one temporary file per fragment, with state in the registry. Assembly appends the files.
- **DASH** (M18-M21, 383-389):
  - First period only, at most 20,000 segments per track.
  - Audio is the last representation listed.
- **Protected** (M25-M26, 401-403): any key line stops the download with a "legal reasons" message. Protected DASH tracks are hidden.
- **Finishing** (M27-M31, 407-415):
  - Fragmented MP4 is rewritten as plain MP4.
  - Pairs are mixed as MP4, with Matroska as the fallback. TS pairs are mixed into TS.
  - The MP4 output is not interleaved, and `moov` comes last.
- **Remux only** (I31, 698): every conversion is a remux, never a re-encode.
- **Openings** (W28-W40, 930-954), the ones this flow acts on:
  - W29: no silent truncation
  - W30: audio picked by its role, not its position
  - W31: explicit errors
  - W33: one journal for the state
  - W34: streamable output
  - W39: refusals explained per stream, with no bypass
  - W40: asynchronous progress
- **Boundaries** (1012-1013): "Build from behaviour, not from code." "Protected content stays refused. … A successor keeps that refusal and adds no way around it."

**From the code** (survey, with citations):

- **Extension: manifest.** MV3, with only `contextMenus` and `nativeMessaging`. No host permissions, no popup, no content scripts (`extension/manifest.json`).
- **Extension: menu.** "Download with Sluice" appears on links, images, video and audio, with `targetUrlPatterns` limited to http(s) (`menus.ts`). It sends `linkUrl ?? srcUrl`, with the frame or page as the referrer (`capture.ts` `offerFromClick`).
- **Extension: host link.** One persistent `connectNative` port to `local.sluice.host` (`background.ts:24`, `protocol.ts:7`). The envelope is `{v: 1, id, re, type, body}`.
- **Extension: offer and feedback.**
  - The `offer` fields are url, final_url, referrer, file_name, mime, total_bytes, tab_url, private_window, source, browser_download_id, start_app and cookies (`protocol.ts:81-96`).
  - Problems show as a red "!" badge with the reason in the title (`background.ts:42-65`).
- **Extension: build and tests.** esbuild bundles only `background.ts` (`build.mjs`). There are 13 tests, run with `node --test`.
- **Protocol.**
  - `Offer::checked`: the url passes `check_url`; file_name is at most 1,024 bytes, mime 255 and cookies 16 KiB; bad optional addresses are dropped (`crates/protocol/src/browser.rs:105-163`).
  - Frames are at most 1 MiB, addresses at most 8,192 bytes (`validate.rs:9-17`).
  - `PROTOCOL_VERSION` is 1.
- **Host.** It relays raw frames on one persistent pipe connection. It starts the app only for an `offer`, and answers other types with `app_unavailable` while the app is down (`crates/host/src/relay.rs:134-173`).
- **App.** `pipe.rs:180-243` checks the offer and calls `engine.add(NewDownload { start: Now, referrer, user_agent, total_bytes_hint, mime_hint, .. })`. `final_url`, `tab_url` and `cookies` are not passed on.
- **Engine.**
  - `Engine::add` is the one entry point (`engine.rs:166`), with `NewDownload` in `model.rs:85-99`.
  - The scheduler spawns `transfer::run` (`scheduler.rs:569`, `transfer/mod.rs:211`).
  - Migrations: `0001_init.sql` and `0002_name_locked.sql`.
  - Error codes: `crates/protocol/src/error.rs:9-29`.
  - Settings include `capture_*` and `start_with_windows`.
  - Nothing handles HLS or DASH.
- **Interface.** `app/ui/src/components/download_list.rs` shows name, size, progress, status, added and a remove button. The strings are in `app/ui/src/i18n.rs`.

**Environment** (checked 2026-12-02):

- FFmpeg 9.0.1 (gyan.dev essentials build) is on PATH, and winget offers `Gyan.FFmpeg` 9.1 (GPL-3.0).
- Chrome 158, Edge 158, Firefox 148 and Node 22.23 are installed.

**Checked on the web or with `cargo info`, 2026-12-02:**

- `m3u8-rs` 6.0.1 is MIT.
- `dash-mpd` 0.21.0 is MIT. Its default features pull `native-tls`, so it needs `default-features = false`.
- Branded Chrome 137 and later ignores `--load-extension`; Chromium and Chrome for Testing keep it (chromium-extensions PSA). Edge was not covered by that note.
- Optional host permissions are requested at run time from a user gesture (Chrome permissions API).

### Decisions

| # | Question | Decision | Why |
| --- | --- | --- | --- |
| C1 | What is in this flow? | **In:** <br>• the extension notices media files, HLS manifests and DASH manifests that a page loads (Chrome, Edge and Firefox, one code base) <br>• a toolbar popup lists them for the current tab, with Download on each, and a count on the icon <br>• the engine downloads HLS and DASH on demand: TS and fragmented-MP4 segments, init sections (`EXT-X-MAP`), byte ranges, DASH `SegmentTemplate` (`$Number$`, `$Time$` with `SegmentTimeline`), `SegmentList` and `SegmentBase` <br>• the best quality, picked by the engine <br>• separate video and audio joined by FFmpeg (stream copy) <br>• explicit refusals <br>• pause, resume after a restart, and progress <br>**Out:** <br>• site-specific extractors, YouTube, and the yt-dlp add-on (spike: later, optional) <br>• recording live streams (W28) <br>• choosing quality, language, audio only or subtitles (W30, W37); the engine records what it chose <br>• cookies and signed-in sessions (capture flow, R7) <br>• HDS and F4M, RTMP, rebuilding `blob:` (MSE) data <br>• a button drawn in the page (B34) <br>• re-encoding (I31) | This is the smallest slice that captures what most players load, inside the spike's "general media only" scope. Each "out" item has its own later flow or stays refused |
| C2 | How does the extension see media? | `webRequest.onResponseStarted`, which only observes, for the request types `main_frame`, `sub_frame`, `media`, `xmlhttprequest`, `object` and `other`. <br>• Host access is an **optional** permission (`optional_host_permissions` for http and https), granted from a button in the popup. Until it is granted, nothing is observed. <br>• New required permissions: `webRequest` and `storage` | Players fetch manifests with XHR or fetch, which only `webRequest` sees. B33: there is no MSE data to read either. Optional host access keeps "read and change all your data on all websites" out of the install prompt, and lets the user decide |
| C3 | What counts as media? | **HLS manifest:** the type `application/vnd.apple.mpegurl`, `application/x-mpegurl`, `audio/mpegurl` or `audio/x-mpegurl`, or a path ending in `.m3u8`. Any request type (B27). <br>**DASH manifest:** `application/dash+xml`, or a path ending in `.mpd`. Any request type. <br>**Media file:** `video/*` or `audio/*` from a `media` or `object` request. Status 200, or 206 from byte 0. Not a segment type (`video/mp2t`, `video/iso.segment`, or a path ending in `.ts`, `.m4s`, `.cmfv` or `.cmfa`). When the size is known, at least 1 MiB for video and 256 KiB for audio. <br>**Per tab:** at most 50 entries, one per address (without `#…`). Cleared when the tab loads a new page or closes. Kept in `storage.session`, which lives in memory and is gone when the browser closes | A player that streams fetches its pieces with XHR or fetch, so taking files only from `media` requests keeps stream pieces out of the list. The size floors drop interface sounds and beacons (IDM sets minimum sizes per type, M24) |
| C4 | How does the user see and pick? | <br>• **Popup** (the toolbar button) lists the tab's entries, newest last, each with a label, its kind (Video, Audio, Video stream, Audio stream) and a **Download** button. <br>• **Details:** when the popup opens, it asks Sluice to look up each listed manifest (a new `probe_media` request). The answer gives quality, duration and "protected" or "live", and names the variant playlists that belong to a listed master. Those variants are folded under their master. <br>• **App down:** a probe never starts the app. Entries then show without details, and Download still starts it. <br>• **Icon:** shows the count; the red "!" for a failed offer stays as it is | The probe uses Sluice's own parser, so the popup and the download always agree. It explains a refusal before any byte is fetched (W39), shows quality and length (W37), and stops a click on a video-only variant from giving a file without sound |
| C5 | What crosses the protocol? | <br>• `offer` gains an optional `stream` (`hls` or `dash`; absent means a file) and an optional `title` (the tab title). <br>• New request `probe_media` with a list of addresses, answered by `media_info`. <br>• Exact shapes, limits and versioning go to Step 5 | Additive, so the existing offer path keeps working |
| C6 | Which variant? | **HLS master:** the variant with the highest `BANDWIDTH`, then the highest resolution. A variant listed in `CODECS` with audio only is skipped, unless the master has nothing else. Its `AUDIO` group gives the rendition with `DEFAULT=YES`, else `AUTOSELECT=YES`, else the first. <br>**DASH:** the highest-bandwidth video representation, and the audio set with `Role` "main" (else the first), at its highest bandwidth. <br>The choice (resolution, bandwidth, codecs) is stored on the download | The author's own marks (DEFAULT, Role) choose the main audio, instead of the position (W30) |
| C7 | What is refused, and when? | Refusals are checked on the manifests, before any segment is fetched, each with its own message: <br>• **`protected`:** any `#EXT-X-KEY` or `#EXT-X-SESSION-KEY` whose `METHOD` is not `NONE` (AES-128 included), in the master or the chosen playlists; any `ContentProtection` in the chosen DASH sets. Sluice never fetches a key and never decrypts. <br>• **`live_stream`:** an HLS media playlist without `#EXT-X-ENDLIST`, or a DASH `type="dynamic"`. <br>• **`unsupported_stream`:** several periods; a timeline with no end; more than 100,000 segments in a track; a segment address over 8,192 bytes; a manifest over 16 MiB; nothing playable. <br>• **`ffmpeg_missing`:** separate video and audio need joining and no FFmpeg is found | The teardown's boundary (line 1013) and M25: treating every encryption as protection keeps Sluice clearly outside any bypass. W29 and W31: an explicit error instead of a silent cut |
| C8 | How are segments fetched? | <br>• **Concurrency:** up to min(`max_connections`, segments left) at once (M11), sharing the per-host limit, the speed limit and the transfer client (HTTP/1.1, no cookies, the stored User-Agent and Referer). <br>• **Requests:** a GET, or a bounded `Range` for byte-range segments. The body must match its announced length. <br>• **Failures:** a failed segment is fetched again from its start (no splitting, W32; segments last seconds). The file transfers' back-off and failure rule apply (10 failures in a row without a finished segment). <br>• **Expired addresses:** a 401, 403 or 410 on a segment fetches the manifest again once, for signed addresses that expired. Segments are matched by index, and the count must not change | It reuses the limits and retry rules that four review rounds hardened |
| C9 | Where does the state live? | <br>• **Work folder:** next to the target, `<name>.sluice-media\`, created new (never reused, R3). <br>• **Segment files:** each segment goes to `v\` or `a\` as `NNNNNN.seg`, written as `.tmp` and renamed when complete. So a `.seg` that exists is complete. <br>• **The row:** it holds the chosen tracks, the totals and the done counts, saved every 5 s (for display only). <br>• **Resume:** fetches the manifests again, picks the same tracks, and checks the segment counts. A different count starts over, as a changed file does (B6). <br>• **End:** each track's init section and segments are appended in order into `video.part` and `audio.part`, deleting each segment once appended. Then the join or remux, the finish pipeline (rename without replacing, Attachment Services, completed) and the folder is removed | The folder is the journal (W33). An atomic rename means a crash never trusts half a segment. Deleting while appending keeps the extra disk use near one segment |
| C10 | How is the output made? | <br>• **Finding FFmpeg:** the `ffmpeg_path` setting (an absolute path to an existing `ffmpeg.exe`), else PATH. <br>• **Running it:** no shell, an argument list, `-nostdin`, `-protocol_whitelist file`, `-c copy`, `-movflags +faststart`. Output is MP4; if MP4 refuses the codecs, it runs again as Matroska (M27). <br>• **The process:** it writes inside the work folder, is killed on pause, remove or quit, and its error output is kept (bounded) for the message. <br>• **With FFmpeg,** every stream is remuxed this way. <br>• **Without FFmpeg,** a single track or an already-muxed stream stays as appended: TS as `.ts`, fragmented MP4 as `.mp4` or `.m4a`. A stream that needs joining is refused at the start (C7) | Spike R6. Stream copy keeps the quality (I31), and faststart gives streamable output (W34). The protocol allow-list stops FFmpeg from reaching the network |
| C11 | What is the file called? | <br>• **Streams:** `<tab title> (<quality>).<ext>`, for example `Talk (1080p).mp4`; audio streams `<title>.m4a`. They go through `sanitize` and `unique_name`, and the name is locked. With no title, the manifest's last path segment is used. <br>• **Files from the popup:** today's rules (address or Content-Disposition, unlocked) | The title is what the user saw. The server cannot name a stream |
| C12 | What does the Mark of the Web say? | `HostUrl` is the manifest's final address, and `ReferrerUrl` is the page. It goes through the same Attachment Services step | Same rule as files: the address the bytes came from |
| C13 | What changes in the Sluice window? | <br>• The list shows the kind ("Video stream", "Audio stream") with the name. <br>• Progress is drawn from segments done out of the total while the size is unknown. <br>• An address added in the window or on the command line whose path ends in `.m3u8` or `.mpd` becomes a stream download | Progress has to be readable for streams, and one rule covers every way of adding |
| C14 | How is it tested? | <br>• **Extension unit tests:** classification, the per-tab list, folding variants, the popup's view model. <br>• **Engine unit tests:** parse to plan, variant choice, refusals, names. <br>• **Engine integration tests:** the test server serves playlists and segments, covering resume, expired addresses, failures, byte ranges, and the protected and live refusals. <br>• **FFmpeg tests:** they make tiny real streams with FFmpeg at test time and check the join, the remux and the Matroska fallback. They are `#[ignore]` with a reason, so a machine without FFmpeg still passes, and Step 10 runs them with `--include-ignored`. <br>• **App tests:** offer with `stream`, and the probe. <br>• **End to end in a real browser:** Edge, if it still loads an unpacked extension from the command line, else Chrome for Testing. A throwaway profile visits a local page whose streams `file-server.mjs` serves; the popup's Download leads to a file on disk with sound and picture, checked with ffprobe. <br>• **The live check:** it also offers a stream | Offline and deterministic first. The browser run proves detection end to end |
| C15 | Where does the code go? | <br>• **Extension:** `src/media.ts` (pure classification and per-tab list), `src/popup.ts` with `popup.html`, `background.ts` wiring, the manifest, `build.mjs`, the locales. <br>• **Protocol:** `browser.rs`, `ui.rs`, `error.rs` (`protected`, `live_stream`, `unsupported_stream`, `ffmpeg_missing`), `settings.rs` (`ffmpeg_path`). <br>• **Engine:** a new `media/` module (HLS, DASH, plan, segments, join), the scheduler running it for stream downloads, and migration 3. <br>• **App:** `pipe.rs` (offer and probe). <br>• **Interface:** the download list. <br>• **Live scripts:** test streams in `file-server.mjs`, a stream offer in `browser-sim.mjs`, and a new browser end-to-end script | ADR 0001: the engine stays free of interface code; parsing lives once, in Rust |
| C16 | Which parsers? | `m3u8-rs` 6.0.1 (MIT) for HLS. `dash-mpd` 0.21.0 (MIT) with `default-features = false`, for parsing only | Mature parsers. The default features of `dash-mpd` would pull `native-tls` into a rustls-only build |
| C17 | What about privacy? | <br>• Detected addresses stay in `storage.session` in the browser. <br>• Something leaves the browser only when the user opens the popup (a probe of the listed manifests, without cookies) or presses Download. <br>• Logs name hosts only. <br>• The README's privacy section is updated | The user's browsing is not recorded anywhere, and every network request follows a click |
| C18 | Which limits? | <br>• 50 entries per tab. <br>• A probe carries at most 20 addresses, with 10 s per manifest (B28 uses 10 s). <br>• A manifest is at most 16 MiB. <br>• At most 100,000 segments per track, and 1,000 variants | Bounded memory and time, with every limit an explicit error |
| C19 | When does a popup download start? | At once (`StartMode::Now`), like the context menu | The user just pressed Download |

Step 1 output:

- `questions_asked`: false, because the owner delegated.
- `answers_received`: true, through the standing delegation.
- `ambiguities_resolved`: true, by decisions C1-C19.

## Step 2 — Plan (2026-12-02)

This follows the `writing-plans` quality bar: real paths, no placeholders, and a self-review against Step 1. The code itself belongs to Step 7, within these limits.

### How it works

1. **Detection** (extension, `src/media.ts`, pure, no browser API):
   - `classify(details)` turns one `webRequest` response into a media entry or nothing, by the rules of C3.
   - The per-tab list functions add an entry, deduplicate it, cap the list at 50, and clear it on navigation.
   - `fold(entries, infos)` builds the popup's view: variant playlists sit under their master, and each entry carries its label and state.
   - All of it is unit-tested directly.
2. **Wiring** (extension, `src/background.ts`):
   - The `webRequest.onResponseStarted` listener is registered at the top level (an MV3 rule). It stores entries in `storage.session`, keyed by tab.
   - The icon count is updated on each change.
   - The tab's list is cleared on a `main_frame` request and on `tabs.onRemoved`.
   - It answers the popup's messages (`list`, `probe`, `download`) by sending `probe_media` or `offer` over the existing host port.
3. **Popup** (extension, `popup.html`, `src/popup.ts`, `popup.css`):
   - It renders the current tab's view: the label, kind, quality, duration and state of each entry, with a Download button.
   - It shows a single "Allow on all sites" button while host access is missing; the click requests the permission (C2).
   - Each Download shows its result inline.
   - The popup's view model is pure and unit-tested. The page itself is checked end to end and in the accessibility step.
4. **Protocol** (`crates/protocol`):
   - `Offer.stream` and `Offer.title`.
   - The `probe_media` and `media_info` messages, with their limits.
   - `DownloadView.kind`, plus parts done and parts total.
   - Four error codes (C7) and the `ffmpeg_path` setting.
   - Every shape is mirrored in `extension/src/protocol.ts`, which `extension_mirror.rs` checks.
5. **App** (`app/src-tauri/src/pipe.rs`):
   - An offer with `stream` becomes a stream download: the title gives the name (C11), and it starts at once (C19).
   - `probe_media` calls the engine's probe and replies with `media_info`.
   - The host needs no change: it relays every type while the app runs, and answers `app_unavailable` while it is down. Probes never start the app (C4).
6. **Engine media core** (`crates/engine/src/media/`, new):
   - **`hls.rs`:** `m3u8-rs` parses into Sluice's own model: variants, renditions, segments with absolute addresses, byte ranges, init sections, the key methods and the end flag.
   - **`dash.rs`:** `dash-mpd` parses, then template expansion (`$RepresentationID$`, `$Number%0Nd$`, `$Time$`, `$Bandwidth$`), `SegmentList` and `SegmentBase` (through `sidx.rs`).
   - **`sidx.rs`:** reads a `sidx` box into byte-range segments (D1).
   - **`plan.rs`:**
     - picks the tracks (C6)
     - applies the refusals (C7) and the limits (C18)
     - names the output container and the quality label
     - says whether joining is needed
   - **`probe.rs`:** fetch, parse, plan and summarise for the popup. It has a 10 s budget per manifest and downloads nothing.
   - **`workdir.rs`:** the work folder (C9). It is created new, and segment files are written to a temporary name, then renamed. It scans what is already done, appends a track into its part file while deleting the segments, and cleans up.
   - **`fetcher.rs`:** fetches segments, up to min(`max_connections`, left) at once, through the transfer client, the per-host limit and the speed limit. It reuses `transfer::fetch` for the redirect and `check_url` rules, the back-off and the failure count. It checks each body's length, and fetches the manifest again once after a 401, 403 or 410 (C8).
   - **`mux.rs`:** finds FFmpeg (C10), runs it with stream copy (MP4, then Matroska), kills it on cancel, and keeps a bounded error tail.
   - **`session.rs`:** `media::run(shared, download, live, cancel) -> Ended`, the same signature as `transfer::run`. It runs manifest, plan, work folder, segments, checkpoints, append, join, and then `transfer::finish` (rename without replacing, Attachment Services, completed).
7. **Engine integration:**
   - `Scheduler::launch` (`scheduler.rs:563-575`) spawns `media::run` when the download's kind is a stream, and `transfer::run` otherwise. Pause, remove and shutdown work unchanged, through the same cancel token and `Ended`.
   - `Engine::add` takes the kind and the title. An address ending in `.m3u8` or `.mpd` becomes a stream (C13).
   - `Engine::probe_media` is new.
   - `remove` deletes the work folder of an unfinished stream, never a file it did not create (R3).
8. **Store:** migration 3 adds the download kind and the stream progress. The exact schema and queries are Step 6's.
9. **Interface** (`app/ui`): the list shows the kind with the name, and progress from parts while the size is unknown (C13).
10. **Live and end to end** (`scripts/live`):
    - `file-server.mjs` generates test streams with FFmpeg at start:
      - HLS TS with separate audio
      - HLS fragmented MP4
      - DASH `SegmentTemplate`
      - an AES-128 playlist and a live playlist, for the refusals
      - a page that loads them
    - `browser-sim.mjs` offers a stream.
    - The new `browser-e2e.mjs` drives a real browser with the unpacked extension (D4).

### Phases

| Phase | Cycle | One line | Ends when |
| --- | --- | --- | --- |
| P1 Discovery | 1 | Decisions, plan and task breakdown | This file holds Steps 1-4 |
| P2 Design | 2 | Contracts: the offer and probe messages, the view, errors, settings, the engine API, the requests and FFmpeg calls Sluice makes; migration 3 and its queries | `.claude/specs/api/media-capture.md` and `.claude/specs/db/media-capture.md` written |
| P3 Build | 3 | Media core, engine and app wiring, extension detection and popup, interface, live and browser scripts, test-first in the Step 4 order | `cargo test --workspace`, both clippy runs and the extension's checks pass, and a stream downloads with sound and picture |
| P4 Quality | 4 | Review, security, tests at the edges (FFmpeg and the real browser included), accessibility of the popup, refactoring, documentation | Every check run fresh and recorded; handoff deleted |

### Files affected

Existing (verified 2026-12-02):

- **Extension:**
  - `extension/manifest.json`, `extension/build.mjs`
  - `extension/src/background.ts`, `extension/src/protocol.ts`
  - `extension/_locales/en/messages.json`
- **Protocol:**
  - `crates/protocol/src/browser.rs`, `crates/protocol/src/ui.rs`, `crates/protocol/src/error.rs`
  - `crates/protocol/src/settings.rs`, `crates/protocol/src/validate.rs`, `crates/protocol/src/lib.rs`
  - `crates/protocol/tests/extension_mirror.rs`
- **Engine:**
  - `Cargo.toml`, `crates/engine/Cargo.toml`
  - `crates/engine/src/lib.rs`, `engine.rs`, `model.rs`, `error.rs`, `scheduler.rs`
  - `crates/engine/src/store/mod.rs`, `store/migrate.rs`
  - `crates/engine/src/transfer/mod.rs`, `transfer/fetch.rs`, `transfer/finish.rs`
  - `crates/engine/tests/support/mod.rs`, `crates/engine/tests/store.rs`
- **App:** `app/src-tauri/src/pipe.rs`
- **Interface:** `app/ui/src/components/download_list.rs`, `app/ui/src/components/format.rs`, `app/ui/src/i18n.rs`
- **Live:** `scripts/live/file-server.mjs`, `scripts/live/browser-sim.mjs`, `scripts/live/run.ps1`
- **Docs:** `README.md`, `docs/Change-Log.md`

New:

- `extension/src/media.ts`, `extension/src/popup.ts`, `extension/popup.html`, `extension/popup.css`
- `extension/test/media.test.ts`, `extension/test/popup.test.ts`
- `crates/engine/src/media/` `mod.rs`, `hls.rs`, `dash.rs`, `sidx.rs`, `plan.rs`, `probe.rs`, `workdir.rs`, `fetcher.rs`, `mux.rs`, `session.rs`
- `crates/engine/src/store/sql/0003_streams.sql`
- `crates/engine/tests/media.rs`, `crates/engine/tests/media_ffmpeg.rs`
- `scripts/live/browser-e2e.mjs`
- `.claude/specs/api/media-capture.md`, `.claude/specs/db/media-capture.md`

No breaking change: existing messages, commands and events keep their shapes, and the protocol stays at version 1, because serde ignores unknown fields (no `deny_unknown_fields` in `crates/protocol`).

### Decision points (for Step 3)

| # | Options | Recommendation |
| --- | --- | --- |
| D1 | DASH `SegmentBase`, one file per representation with a `sidx` index: **a** read the `sidx` and fetch its sub-segments as byte-range segments · **b** fetch each representation as a whole file through the file transfer, then join · **c** refuse it in this version | **a.** One pipeline for every stream, with resume per sub-segment. The `sidx` box is small and well specified. b would join two different download engines inside one download |
| D2 | Connections for a stream with two tracks: **a** one pool of `max_connections` shared by both tracks · **b** a pool per track | **a.** The setting means what it says. IDM's pairs can use twice the configured number (I35) |
| D3 | The popup without the app running (no probe): **a** list every manifest flat, without details · **b** fold variants by a guess from the folder and the order | **a.** Honest and simple. The probe folds correctly as soon as Sluice runs |
| D4 | The real browser for the end-to-end test: **a** installed Edge 158, if it still loads an unpacked extension from the command line · **b** Chrome for Testing, downloaded by `@puppeteer/browsers` into a cache outside the repository · **c** Playwright with its own Chromium, as a new dev dependency of the extension · **d** no real browser, only `browser-sim.mjs` | **a, then b if a fails.** No new dependency in the extension. Branded Chrome ignores the flag since 137. d would leave detection without an end-to-end proof |

### Risks

| # | Risk | Early check |
| --- | --- | --- |
| K1 | `dash-mpd` with `default-features = false` may not offer `parse`, or may pull TLS anyway | The first task adds the dependency, parses a fixture MPD, and reads `cargo tree -p sluice-engine -i native-tls` |
| K2 | Edge may ignore `--load-extension` like branded Chrome, and downloading Chrome for Testing may be refused | It is tried early in Step 7, before the browser script is written. If both fail, the end-to-end test is `not_run` with that reason, and the native-messaging path is still covered by `browser-sim.mjs` |
| K3 | An MV3 service worker may sleep and drop entries, or a listener added before the permission is granted may not receive events | Entries live in `storage.session`. The end-to-end test grants the permission after the extension starts and checks that detection begins |
| K4 | FFmpeg output differs between versions | Tests make their streams with the local FFmpeg and check streams and durations with ffprobe, not bytes |
| K5 | Joining TS with ADTS audio into MP4 needs a bitstream filter | A `media_ffmpeg.rs` test joins TS video with TS audio and checks with ffprobe that the result plays both |
| K6 | Signed segment addresses expire during a long download | An integration test serves segments that answer 403 after a time, and checks the manifest refresh (C8) |
| K7 | A download of 100,000 segments holds many addresses in memory | The plan keeps addresses as relative strings next to one base address, and a test builds the largest allowed plan |

### Out of scope

Everything under "Out" in C1, plus:

- splitting a large segment between connections (W32)
- several periods (refused explicitly, W29)
- subtitles and closed captions
- choosing languages
- a quality menu
- cookies
- MSE `blob:` capture
- changing the window's add form beyond the `.m3u8` and `.mpd` rule
- an installer

### Plan summary

The extension observes the responses a page loads (only after the user allows it on all sites) and keeps a per-tab list of media files and HLS and DASH manifests. Its new popup lists them, with quality, length and "protected" or "live", which come from a probe that Sluice answers with its own parser. Download sends the stream to Sluice, which:

- picks the best video and the main audio
- refuses protected, live or unsupported streams before fetching anything
- fetches segments into a work folder that is its own journal, sharing the connection and speed limits
- appends each track, and joins or remuxes them with FFmpeg (stream copy, MP4 or Matroska)
- finishes like any download: rename without replacing, antivirus scan, Mark of the Web

The window shows stream downloads with part-based progress. Nothing is decrypted, nothing is sent before a click, and no cookies are used.

### Self-review against Step 1

| Check | Result |
| --- | --- |
| Every decision has a part above | C1-C3: parts 1-2. C4: parts 2, 3 and 6. C5: part 4. C6 and C7: `plan.rs`. C8: `fetcher.rs`. C9: `workdir.rs`. C10: `mux.rs`. C11 and C19: part 5. C12: `session.rs` and finish. C13: parts 7 and 9. C14: part 10 and the tests named in Step 4. C15-C16: the file list. C17: parts 2-3. C18: `plan.rs` and part 4 |
| Placeholders | None |
| Names consistent | `media::run` matches the `transfer::run` signature seen at `scheduler.rs:569`. `probe_media` and `media_info` are used the same way in parts 2, 4 and 5 |

Step 2 output:

- `plan`: the summary above.
- `phases`: P1-P4.
- `files_affected`: the 22 existing paths and 20 new ones listed above.

## Step 3 — Post-plan clarification (2026-12-02)

The plan was presented in chat in brief, with D1-D4. No question was put to the owner, under the standing delegation. The recommendations are recorded as the choices, and the owner can overturn any of them:

| # | Choice | Recorded reason |
| --- | --- | --- |
| D1 | **a:** a `SegmentBase` representation is fetched through its `sidx` index as byte-range segments | One pipeline and one resume rule for every stream |
| D2 | **a:** one pool of `max_connections` for both tracks | The setting keeps its meaning (unlike IDM's I35) |
| D3 | **a:** without the app, the popup lists manifests flat, without details | No guessing; the probe folds them correctly once Sluice runs |
| D4 | **a, then b:** Edge 158 if it loads an unpacked extension from the command line, else Chrome for Testing in a cache outside the repository | No new dependency in the extension. The outcome is recorded in Step 7 |

Step 3 output:

- `questions_asked`: false, because the owner delegated.
- `answers_received`: true, through the standing delegation.
- `ambiguities_resolved`: true, by D1-D4.

## Step 4 — Task breakdown (2026-12-02)

Every task is test-first: its tests are written and seen failing before the code. The names below are the minimum set; Step 10 adds the edge cases. "Spec" means the Step 5 and Step 6 documents, which fix the exact shapes.

### Tasks

| # | Task | Files | Done when (tests that pass, each seen failing first) |
| --- | --- | --- | --- |
| T1 | **Parsers in** (K1): add `m3u8-rs` 6.0.1 and `dash-mpd` 0.21.0 (`default-features = false`) to the workspace; create `media/mod.rs` | `Cargo.toml`, `crates/engine/Cargo.toml`, `crates/engine/src/lib.rs`, `crates/engine/src/media/mod.rs` | <br>• a unit test parses one fixture playlist and one fixture MPD <br>• `cargo tree -p sluice-engine -i native-tls` finds nothing |
| T2 | **Protocol:** <br>• `Offer.stream` and `Offer.title` <br>• `probe_media` and `media_info` <br>• `DownloadView` kind and parts <br>• the four codes and `ffmpeg_path` <br>• the limits <br>• the TypeScript mirror <br>• strings for the codes in both locales | `crates/protocol/src/{browser,ui,error,settings,validate,lib}.rs`, `crates/protocol/tests/extension_mirror.rs`, `extension/src/protocol.ts`, `extension/_locales/en/messages.json`, `app/ui/src/i18n.rs` | <br>• round-trip tests for each new shape <br>• `checked` refuses an over-long title and more than 20 probe addresses <br>• the mirror test lists the new codes and kinds <br>• each code has interface and extension text |
| T3 | **Store:** migration 3 and its queries, as the DB spec says; `Download` gains its kind and stream fields | `crates/engine/src/store/sql/0003_streams.sql`, `store/mod.rs`, `store/migrate.rs`, `model.rs`, `tests/store.rs` | <br>• migration 3 on a version-2 database keeps every row as a file download <br>• each new query has a test <br>• the store refuses a stream row without its fields |
| T4 | **HLS model** (`hls.rs`): <br>• master and media playlists into Sluice's model, with absolute addresses (relative to the final manifest address) <br>• byte ranges and `EXT-X-MAP` <br>• the key method of every `EXT-X-KEY` and `EXT-X-SESSION-KEY` <br>• the end flag and the playlist type | `crates/engine/src/media/hls.rs` | Unit tests on fixtures: <br>• TS media playlist <br>• fragmented-MP4 playlist with a map <br>• byte ranges, including a range that continues the previous one <br>• master with an audio group <br>• `METHOD=NONE` (clear), AES-128 and SAMPLE-AES (each marked protected) <br>• no `ENDLIST` (marked live) <br>• a segment address of 8,193 bytes (an explicit error) |
| T5 | **DASH model** (`dash.rs`, `sidx.rs`): <br>• template expansion: `$RepresentationID$`, `$Number$` with a width, `$Time$`, `$Bandwidth$` and `$$` <br>• `SegmentTimeline` repeats <br>• `SegmentList` <br>• `SegmentBase` through `sidx` <br>• `BaseURL` resolution at every level | `crates/engine/src/media/dash.rs`, `crates/engine/src/media/sidx.rs` | Unit tests: <br>• number template with `startNumber` and duration <br>• time template with a timeline (`r` > 0) <br>• `r = -1` is refused <br>• several periods are refused <br>• `type="dynamic"` is refused <br>• `ContentProtection` is marked protected <br>• a built `sidx` box (version 0 and 1) gives the right byte ranges <br>• a truncated `sidx` is an error |
| T6 | **Plan** (`plan.rs`): <br>• the track choice (C6), refusals (C7) and limits (C18) <br>• the container, extension and quality label <br>• whether a join is needed <br>• the stream name (C11) | `crates/engine/src/media/plan.rs`, `crates/engine/src/filename.rs` if the name helper belongs there | Unit tests: <br>• highest bandwidth wins, and a tie goes to the larger resolution <br>• an audio-only variant is skipped <br>• the audio group's DEFAULT wins, then AUTOSELECT, then the first <br>• DASH `Role` main <br>• each refusal with its code <br>• 100,001 segments are refused <br>• the label `1080p` and the name `Talk (1080p).mp4` <br>• TS without FFmpeg gives `.ts` <br>• a join without FFmpeg gives `ffmpeg_missing` |
| T7 | **Work folder** (`workdir.rs`): <br>• created new, and an existing folder gives the next free name (R3) <br>• segment `.tmp` then rename <br>• the scan of done segments <br>• append with deletion <br>• cleanup | `crates/engine/src/media/workdir.rs` | Unit tests on temporary folders: <br>• a `.tmp` left by a crash does not count as done <br>• append keeps the order and deletes each segment <br>• a folder Sluice did not create is never reused <br>• cleanup removes only what Sluice wrote |
| T8 | **FFmpeg** (`mux.rs`): <br>• the search (setting, then PATH) <br>• the argument list (pure) <br>• running, with a kill on cancel <br>• the Matroska fallback <br>• a bounded error tail | `crates/engine/src/media/mux.rs`, `crates/engine/tests/media_ffmpeg.rs` | <br>• unit tests: the arguments for join and remux, and `-protocol_whitelist file` is always present <br>• a setting pointing at a missing file is an error <br>• `#[ignore = "needs ffmpeg"]` tests on streams made at test time: TS video with TS audio gives MP4 with two streams; fragmented-MP4 video with audio gives MP4; a codec MP4 refuses gives Matroska; a cancel ends the FFmpeg process |
| T9 | **Segment fetcher** (`fetcher.rs`), plus the test server serving playlists and segments: <br>• concurrency within the limits <br>• length checks and retries <br>• the failure count <br>• refreshing the manifest after a 401, 403 or 410 | `crates/engine/src/media/fetcher.rs`, `crates/engine/tests/support/mod.rs`, `crates/engine/tests/media.rs` | Integration tests: <br>• no more than `max_connections` segments in flight across two tracks (D2) <br>• a segment cut short is fetched again whole <br>• 503 with `Retry-After` is honoured <br>• 10 failures in a row fail with `network` <br>• an expired segment address leads to one manifest fetch and continues <br>• a changed segment count after the refresh starts over |
| T10 | **Session and wiring:** <br>• `session.rs` <br>• the scheduler dispatch by kind <br>• `Engine::add` with kind and title, and the `.m3u8` and `.mpd` rule <br>• checkpoints <br>• the finish reuse <br>• `remove` of the work folder | `crates/engine/src/media/session.rs`, `scheduler.rs`, `engine.rs`, `model.rs`, `error.rs`, `transfer/mod.rs`, `transfer/finish.rs`, `tests/media.rs` | Integration tests: <br>• an HLS TS stream completes as `.ts` without FFmpeg (`ffmpeg_path` set to a missing file) <br>• pause then start fetches only the missing segments <br>• a crash (drop without shutdown) resumes from the folder <br>• protected and live streams fail before any segment request (the server counts none) <br>• a join without FFmpeg fails `ffmpeg_missing` before any segment request <br>• `remove` deletes the work folder and nothing else <br>• the mark's `HostUrl` is the manifest's final address <br>• quitting requeues a stream like a file (D1 of the transfer engine) |
| T11 | **Probe** (`probe.rs`, `Engine::probe_media`) | `crates/engine/src/media/probe.rs`, `engine.rs`, `tests/media.rs` | Tests: <br>• a master gives its label, duration and variant addresses <br>• a protected stream and a live one say so <br>• an unreachable address gives an error for that entry only <br>• a slow server is cut at 10 s (the test shrinks the budget) <br>• the probe never writes to the store or the disk |
| T12 | **App:** an offer with `stream`, and `probe_media` in `pipe.rs` | `app/src-tauri/src/pipe.rs` | App tests: <br>• an offer with `stream: "hls"` adds a stream download named from the title and started at once <br>• `probe_media` returns `media_info` <br>• over 20 addresses get `invalid_request` |
| T13 | **Extension detection:** <br>• `media.ts` (classify, per-tab list, fold) <br>• the `background.ts` wiring (listener, `storage.session`, count, clearing) <br>• the manifest permissions | `extension/src/media.ts`, `extension/src/background.ts`, `extension/manifest.json`, `extension/test/media.test.ts` | Unit tests: <br>• each rule of C3, including the size floors <br>• a segment type is ignored <br>• an XHR video file is ignored while an XHR manifest is kept <br>• dedupe and the cap at 50 <br>• cleared on navigation <br>• fold puts variants under their master <br>`npm run check` passes |
| T14 | **Popup:** <br>• `popup.html`, `popup.ts`, `popup.css` <br>• its build entry <br>• strings <br>• the permission button <br>• probe and download messages | `extension/popup.html`, `extension/popup.css`, `extension/src/popup.ts`, `extension/build.mjs`, `extension/_locales/en/messages.json`, `extension/test/popup.test.ts` | Unit tests of the view model: <br>• empty <br>• no permission <br>• app down (flat list, D3) <br>• details shown <br>• a protected entry has no Download button and says why <br>• a download result <br>`npm run build` puts `popup.html` and `popup.js` in `dist` |
| T15 | **Interface:** the kind with the name, and progress from parts | `app/ui/src/components/download_list.rs`, `format.rs`, `i18n.rs` | Native UI tests: <br>• a stream row shows "Video stream" <br>• parts 3 of 12 draw 25 % |
| T16 | **Live check:** <br>• FFmpeg-generated streams and a test page in `file-server.mjs` <br>• a stream offer in `browser-sim.mjs` <br>• checks in `run.ps1` (ffprobe streams and duration, the mark, no work folder left) | `scripts/live/file-server.mjs`, `browser-sim.mjs`, `run.ps1` | `run.ps1 -Build release` passes with the new checks |
| T17 | **Browser end to end** (`browser-e2e.mjs`): <br>• pick the browser (D4) and a throwaway profile <br>• grant the host access from the popup with a user gesture over DevTools <br>• the page plays and loads streams <br>• the popup lists them with details, and Download leads to a file with sound and picture (ffprobe) <br>• a temporary native-host registration is restored afterwards, and the browser runs with throwaway Sluice folders through environment variables | `scripts/live/browser-e2e.mjs` | The script passes on this machine, or Step 10 records `not_run` with the reason (K2) |

### Dependencies

| Task | Blocked by |
| --- | --- |
| T1 | none |
| T2 | the Step 5 spec |
| T3 | the Step 6 spec |
| T4 | T1 |
| T5 | T1 |
| T6 | T4, T5 |
| T7 | none |
| T8 | none |
| T9 | T1 |
| T10 | T2, T3, T6, T7, T8, T9 |
| T11 | T6, T9 |
| T12 | T10, T11 |
| T13 | T2 |
| T14 | T13 |
| T15 | T2 |
| T16 | T12 |
| T17 | T12, T14, T16 |

### Parallel groups

1. T1, T2, T3, T7, T8
2. T4, T5, T9, T13, T15
3. T6, T14
4. T10, T11
5. T12
6. T16
7. T17

### Complexity estimates

| Task | Estimate | Reason for high |
| --- | --- | --- |
| T1 | low | |
| T2 | medium | |
| T3 | medium | |
| T4 | medium | |
| T5 | high | Template and timeline rules, `BaseURL` levels and binary `sidx` parsing |
| T6 | medium | |
| T7 | medium | |
| T8 | high | A child process that must die on cancel, plus a container fallback |
| T9 | high | Concurrency under shared limits, retries and the refresh |
| T10 | high | The session's resume, cancel and finish paths |
| T11 | medium | |
| T12 | medium | |
| T13 | medium | |
| T14 | medium | |
| T15 | low | |
| T16 | medium | |
| T17 | high | Browser start-up, a permission granted by a gesture, and a native host with throwaway folders |

Step 4 output:

- `tasks`: T1-T17.
- `dependencies`: the table above.
- `complexity_estimates`: the table above.
- `parallel_tasks`: groups 1-7.

## Steps 5 and 6 — API and database design (2026-12-02)

Both ran together after Step 4. The contracts are in [the API design](../specs/api/media-capture.md) and [the database design](../specs/db/media-capture.md). Decisions E1-E19 refine this plan, each with its reason, under the owner's delegation. The main ones:

- **Protocol.**
  - E1: a nested `stream` object on views.
  - E2: a `popup` offer source.
  - E3: `media_info` links variants by request index.
  - E4: probes run in their own task and answer within 12 s.
- **Disk.**
  - E5: a stream is named once, at its first start.
  - E6: the row stores the work folder's name.
  - E7, which refines C9: a track is appended whole and committed by a rename before its parts are deleted.
  - E8: the output's size is stored before it moves.
- **Requests.**
  - E9: FFmpeg runs on relative names with forced input formats, no window, and a job object.
  - E10: a `200` to a ranged part fails.
  - E13: one refresh between two completed parts.
  - E14: a changed stream starts over, three times at most.

Migration 3 was checked against migrations 1 and 2 on a database with rows: 18 of 18 checks passed on SQLite 3.50.4.

Step 5 output:

- `endpoints`, `schemas` and `error_handling`: in the API design's "Validation fields".

Step 6 output:

- `schema`, `migrations` (`0003_streams.sql`) and `indexes` (`downloads_media_dir`): in the database design's "Validation fields".

## Step 7 — Implementation (2026-12-02 to 2026-12-04, done)

Each task is test-first: the failing tests are written and seen RED for the right reason (the missing item), then the code makes them pass. Checks run from PowerShell with cargo, and with npm in `extension/`.

### Deviation from the plan

| Plan said | Done | Why |
| --- | --- | --- |
| C16, T1: `dash-mpd` 0.21.0 with `default-features = false` | `dash-mpd-core` 0.1.0 | `dash-mpd` always compiles its downloader: its own HTTP client, rate limiter, ffprobe calls, and a decryption module (with `pssh-box` and `protox`). `default-features = false` does not remove them, and without the `fetch` feature it does not even export `parse`. `dash-mpd-core` is the same project's parse-only crate: `dash_mpd_core::parse(&str) -> Result<MPD, _>` with the same types. Sluice must not ship decryption code, because protected streams are refused (C7). `native-tls` and `openssl-sys` stay out of the tree |

### Refinements made while building

| Where | Refinement | Why |
| --- | --- | --- |
| G "Finding it", T8 | `mux::find(setting, search)` takes the folders to search. T10 adds `MediaConfig.ffmpeg_search`, which the app fills from `PATH` | The engine never reads environment variables (`lib.rs`): binaries pass everything in. Tests can then give any search list without touching `PATH` |
| G "Finding it", T8 | A relative `ffmpeg_path` is never looked up, even though the settings check already refuses one | The current folder must never pick the program. A defence in depth, with its own test |
| T7 plan text ("an existing folder gives the next free name") | `WorkDir::create` fails with `AlreadyExists` and never reuses a folder. `folder_free` lets T6 and T10 pick the next free name | The naming belongs to the plan step (T6), which already picks free names for the target |
| T8 test codec | The Matroska fallback test uses WMV2. The plan assumed FFV1 | FFmpeg 9.0.1 now accepts FFV1 in MP4 under copy. It still refuses WMV2, FLV1, ADPCM_MS and WMAV2 in MP4 (exit code -22), and Matroska takes all four (checked on 2026-12-02) |
| F "Refresh", T9 | A changed part count after a renewal ends the fetch with `Halt::Changed`. The session (T10) starts over from a new plan | The fetcher holds no plan to redo. The session owns the plan, the work folder and the checkpoint |
| T11 (probe), T9 | `Fetcher::document`, a playlist read under the fetcher's rules, is built in T9 | The renewal needs it first. T10's session and T11's probe read their playlists through it too |
| H "Stored state", T13 | `MediaEntry.master`: the address of the listed master that lists a variant, taken from the probe's `part_of` | `part_of` is an index into one probe's request, which means nothing once the list changes. `fold` needs an address |
| H "Stored state", T13 | An address seen again keeps its place, its facts and its probe answer, and the list is not written again | A live player fetches its playlist every few seconds. Moving it each time would reorder the popup and write storage for nothing |
| H "Stored state", T13 | A list emptied by a page load stays stored as `[]` until its tab closes | A tab's own empty badge text hides the `!` that every tab shares, so the problem repaint must reach every tab that ever had a badge of its own |
| C3, T13 | A manifest counts once it was served (2xx or 304), and its type wins over its path when they disagree | C3 gives statuses only for files: a `.m3u8` answered with 404 is no stream |
| H "Detection", T13 | `tabs.onReplaced` forgets the replaced tab's list too | Chrome can swap a prerendered page in under a new tab id |
| C13 ("no bar until `parts_total` is known"), T15 | Read as "no determinate bar". A stream without a part count gets the bar of a file of unknown size: busy while active, empty while waiting | The existing rule that a waiting row never looks busy holds for streams too |
| F, T9 | `transfer::fetch` is split. `Requester::send` takes a classifier that returns a `Step` (`Redirect`, `Retry` or `Answer`), and file transfers call it with their own `classify` | Both kinds of download keep one request loop: redirects, host permits, the stall timeout on the send, and `check_url` on every hop |
| "Name", T6 | In a name, a label in kb/s is written `kbps`: `Talk (2500 kbps).mp4`. The window and the popup keep `2500 kb/s` | Windows forbids `/` in a name, and `sanitize` would cut the name at it |
| C6, T6 | A variant is audio only when every codec in its `CODECS` is an audio family (`mp4a`, `ac-3`, `ec-3`, `ac-4`, `opus`, `flac`, `alac`, `mp3`, `vorbis`, the `dts` family), compared without case | A variant without `CODECS`, or with any other codec, may carry video, so it is never skipped |
| "Output", T6 | A lone HLS media playlist of packed audio (`.aac`, `.mp3`, `.ac3`, `.ec3` parts) is audio: no label in its name, and `.m4a` or its own extension | Packed audio cannot hold video. "Unknown media counts as video" applies only when the parts cannot tell |
| C7 message, T6 | `protected` says "The stream is protected. Sluice never fetches keys or decrypts", not the API example's "protected by DRM" | C7 refuses every encryption, AES-128 included, not only DRM. `protected()` and `nothing_to_download()` now live in `media/mod.rs`, shared by HLS, DASH and the plan |
| Database design `StoredPlan`, T6 | `audio` is left out of the stored JSON when there is no separate audio track. A stored `null` reads the same | The example shows only a plan with audio. Leaving the key out keeps one-track plans short, and reading stays lenient |
| T6 | An audio track handed to the plan that the choice did not ask for, or a missing one it did, is `internal`: "The audio track does not match the plan's choice" | Only a bug in the caller (T10, T11) can cause it, never a stream |
| T6 | `filename::utf16_units` and `take_utf16_units` are `pub(crate)`. `stream_name` cuts the base first, so the label and the extension always fit in 255 UTF-16 units | A long tab title must never push out the quality or the extension |
| E14, "Name", T6 | Two parts of T6 move to T10: matching a stored `TrackKey` at a later start, and the free-name loop (`unique_name` with the `.sluice-media`, Q17 and Q27 checks) | Both need the store and the disk, which the session owns. `plan.rs` stays pure |
| H "Popup and background", T14 | A probe also asks again about a stream whose answer was `ffmpeg_missing`, as for `network` and `http_status` | FFmpeg may have been installed since. The stream itself did not change |
| H, E3, T14 | After the streams that need a probe (newest first), the answered HLS entries that are no variant go along, within the 20. A variant keeps its master unless that master was asked again and did not list it | `part_of` names only masters in the same request. Without this, a variant a player loads after the popup's first opening would never fold |
| H, T14 | A probe answer is stored only in its documented shape: `media`, a non-empty `quality`, a safe non-negative `duration_ms`, and a checked `problem`. `part_of` becomes `master` and is not stored | The popup draws what is stored, so `storage.session` keeps only typed data |
| H, C17, T14 | The open popup also probes a stream that appears while it is open, once per address | Players load playlists when playback starts, often after the popup opened. Once per address means an answer that keeps failing never loops |
| C4, T14 | Variants folded under a master have no Download. The master's Download takes the best tracks (C6) | The fold exists so that a click on a video-only variant never gives a file without sound |
| C4, T14 | An entry is labelled by its last path segment. While two labels are the same, the folders before it are added, and the host comes last | Many sites name every playlist `index.m3u8`, and only the folder tells them apart |
| C4, C7, T14 | The four refusals (`protected`, `live_stream`, `unsupported_stream`, `ffmpeg_missing`) have no Download. A failed lookup (`network`, `http_status` and the rest) keeps it. Sluice's own words follow the text only when the text gives no reason, so not for `protected`, `live_stream` or `ffmpeg_missing` | A refusal would meet the download too, and a failed lookup may not. The render check showed both texts saying the same thing twice |
| T14 | Once Sluice took a download, its button stays disabled while the popup is open. After a refusal it can be pressed again | Pressing again would add it twice |
| H offer table, T14 | `mime` and `total_bytes` go with files only, as the table says. The API example's `mime` on a stream offer is not sent. The title is made one Sluice takes: control characters become spaces, a lone surrogate becomes U+FFFD, and it is cut to 1,024 bytes of UTF-8 at the end of a character | `Offer::checked` drops a title it cannot take, and the stream then loses its name. A lone surrogate is not valid JSON for the host, and would refuse the whole offer |
| H, T14 | A `media_download` for an address the tab no longer lists answers `declined` with `not_found` and sends nothing. `runtime.onMessage` takes messages from the extension's own pages only (`sender.id`) | The background builds the offer from what it stored, never from what a message claims |
| C15, T14 | `popup.ts` is the pure view model, and the page's wiring is `src/popup-page.ts`, the build entry for `dist/popup.js`. The probe and offer helpers live in `media.ts`, tested in `media.test.ts`. `protocol.ts` gains `MAX_TITLE_BYTES`, and the mirror test pins it and `MAX_PROBE_ITEMS` | The tests run under `node --test`, which has no browser API, as with `host.ts` and `media.ts`. The limits must never drift from the app's |
| Tests, T10 | The session tests live in `tests/media_session.rs`, not `tests/media.rs` | `tests/media.rs` drives the fetcher alone through its own harness. The session tests drive the whole engine through `Engine`, as `tests/engine.rs` does |
| "Name", T6 and T10 | `stream_name` writes the label once. A base that already ends in the label keeps it as it is | A start over, or a name already given by an earlier start, must never become `Talk (1080p) (1080p).ts` |
| G, T6 | The refusal of a join without FFmpeg says the API design's words again: "This stream has separate video and audio. Joining them needs FFmpeg, which was not found" | T6 had changed the text without a row here. It was restored test-first (RED on the message) |
| Later start, T10 | A later start reads the manifests only when a part is missing. When every part is done or a track is committed, it goes straight to the append and the output | The parts on disk are the journal. A server that is gone must not stop a stream whose parts all arrived |
| E17, T10 | A stored plan that needs FFmpeg is checked for it before the work folder is scanned and before any request | E17 fails the download "before fetching more". The test counts the server's requests |
| "Output" step 4, T10 | Whenever the output's extension differs from the name's, the name takes it through the free-name loop (Q17), not only after the Matroska fallback | The first start already names the plan's extension, so this happens after a Matroska fallback, or after a start over whose new plan has another output because FFmpeg was found or lost meanwhile. The file and its name must never disagree |
| Write order, T10 | A lost work folder, a lost output and an unreadable stored plan start over without counting as a restart. Only a stream that changed on the server counts toward `max_restarts` | E14's limit is for a server that keeps changing. A folder the user deleted is not the server's doing |
| Q25, T10 | A checkpoint that cannot be stored is logged with `warn!`, and the fetch goes on | The work folder is the truth for a resume. Q25 only feeds the display and `attempts` |
| D1 `SegmentBase`, T10 | `Fetcher::index(url, range, max_bytes)` reads the index with its byte range. A reversed range, or one longer than the manifest limit, is "The stream's index could not be read" (`sidx::unreadable`) | The range comes from the manifest, so its size is bounded like a manifest's |
| R3, T10 | `WorkDir::at(save_dir, media_dir)` names a row's folder without touching the disk | `remove` and a start over need the folder even when it is gone or partly gone |
| G "Finding it", T10 | `MediaConfig.ffmpeg_search` is in, and the app fills it from `PATH` with `std::env::split_paths` at startup | As recorded for T8 |
| Q17, Q27, T10 | `finish::name_taken` serves both kinds: another unfinished row's target, then for a stream a `.sluice-media` folder on disk or another row's work folder | `put_in_place` and the stream's naming must agree on what a free name is |
| T9, T10 | `Fetcher::parts` takes the `WorkDir` on each call instead of holding it. The T9 tests reach it through a small `Fetch` wrapper | A start over uses a cleared folder, while the fetcher's failure count belongs to the whole download |
| T9, T10 | The fetcher publishes its failures in a row through an atomic, `failures()`, which each checkpoint stores as `attempts` | Q25 stores the attempts, and the count lives inside the fetch |
| T9, T10 | The wait before a part is asked again moved from `fetch_part` into `attempt` | With the folder as an argument, `fetch_part` took one more argument than clippy allows. Moving the wait avoided an `#[allow]` |
| E, T10 | `Engine::add` checks `title` (1,024 bytes, no control characters) for every download. A stream refuses `expected_sha256` (E19), and keeps neither `total_bytes_hint` nor `mime_hint` | As E says. The hints describe the manifest's bytes, not the output's |
| Tests, T10 | The session tests wait up to 120 s for a completion. Microsoft Defender scans a `.ts` file as a script: 0.5 to 1.3 s each, and 10.6 s once in six when it waited for the cloud. `.bin`, `.mp4` and `.m4a` took 25 ms (measured 2026-12-04). Attachment Services scan one file at a time, so the tests that run together queue | With 20 s, five tests timed out on the second run while their outputs waited for the scan. The scan is B10 and stays |
| B "What a probe does", T11 | A probe reads no `SegmentBase` index. For the plan's checks, an indexed representation counts as its init section and one part | "DASH needs one" document. The refusals a probe reports (protection, format, a join without FFmpeg) do not depend on the part count |
| B answer table, T11 | `media` and `quality` come from the choice. A refusal before the choice (a protected master, a protected DASH set, a live DASH manifest) leaves them out. The length stays whenever the manifest gave it | The table fills fields "where they are known", and a refused master or set has no choice. The API's example shows a label on a protected DASH stream, but C7 refuses that set inside the choice |
| B "Documents", T11 | Within one probe, the first item to ask for an address reads it, with its own referrer, and the other items share that answer | "Each address is fetched at most once". The referrer of one item is as good as another's for the same document |
| B "Time", T11 | A document past `probe_fetch_timeout` is `network`: "<host> could not be reached: no answer". An item past the budget gets "No answer within <n> seconds", with "second" when `n` is 1 | The second message is the API's. Test budgets are shorter than 12 s |
| F "Probes", T11 | A probe document is one attempt. A 429 or 503 is the item's `http_status` at once, and `Retry-After` is not waited for | "One attempt per document". The popup must answer within 12 s |
| F "Probes", T11 | A probe draws nothing from the speed limit | Its documents are small, and a low speed limit must not keep the popup from answering. F names no speed limit for probes |
| F, T11 | `Requester::without_host_slots` builds the request loop for probes | "No host permit". The loop, its redirects and its checks stay shared |
| T6, T11 | `HlsChoice::media` and `quality`, `DashChoice::quality` and `plan::lone_playlist_media` are shared by the plan and the probe | The probe reports them even when the plan refuses the stream, and the two must never disagree |
| E, T11 | `media::run` is `pub`, as E shows. During T10 it was `pub(crate)` | E lists it in the engine's public surface, as `transfer::run` is |
| E4, T11 | Each probe item runs as a task in a `JoinSet` that the probe owns, so dropping a probe (its connection closed) ends its requests | T12 drops a connection's probes when the connection closes |
| Logs, T11 | `probe_media` logs the item count and the number of problems, never an address | Addresses can carry tokens. The transfer engine logs hosts only |
| E4, T12 | The connection's single writer is a task fed by an `mpsc` queue of 16 replies. A full queue holds back that connection's reader | The design names the single writer but not how replies reach it. A bounded queue keeps a browser that stops reading from growing the app's memory |
| E15, T12 | The third probe's `busy` says "2 probes are already running; wait for one to finish", with the request's `re`. Probes that already answered are counted out first | E15 gives no text. A probe that answered must never count, or a popup opened again and again would soon get only `busy` |
| B, E4, T12 | The pipe only decodes a `probe_media` body. The 1 to 20 item check runs in `Engine::probe_media`, inside the probe's task, so its `invalid_request` comes back as that probe's reply | One check, in the engine, for every caller. Replies may come in any order (E4) |
| C14, T16 | The live check's streams are 8 s of FFmpeg's `testsrc2` picture at 320x180 and a 440 Hz tone, in H.264 (`libx264`) with AAC. Without `libx264` they fall back to MPEG-4 Part 2, as the engine's FFmpeg tests use | Small enough to make in about 2 s at every run. H.264 plays in a browser, which T17's page needs |
| C14, T16 | Without FFmpeg on `PATH`, the file server makes no streams. The stream checks then print `SKIP`, and the last line says they did not run | A machine without FFmpeg can still run the transfer checks, and a skipped check never reads as a pass |
| C7, T16 | The AES-128 and live playlists are written by hand over copies of the TS segments, with a real `key.bin`. The file server counts every stream request, and `run.ps1` checks that a refused stream got none past its playlist | C7 says refused before any segment request, and Sluice never fetches keys. Counting requests proves it on the release build |
| C13, T16 | The DASH stream is offered from the context menu with no kind and no title | It checks the path rule and naming by address (`manifest (180p).mp4`) in the release build, beside the popup's titled offers |
| T16 | `ui-check.mjs` finds stream rows through `list_downloads` by address, not by the name cell's text | The name cell also holds the kind label (`Video stream`), so its text is no longer the file name |
| D4, K2, T17 | Edge 158 loads the unpacked extension from `--load-extension` (tried on 2026-12-04, before the script was written), so D4's option a stands and Chrome for Testing was not needed | K2's trial, recorded as planned |
| T17 | The popup is opened with `chrome.action.openPopup()` from the extension's worker over DevTools, after `windows.update` focuses the browser window | DevTools cannot press the toolbar button. `openPopup` opens the same popup for the active tab. Without the focus, it did not open again after the page loaded |
| T17 | The browser's own permission dialog is pressed through UI Automation by `scripts/live/press-button.ps1`: only in the windows of the Edge process the script started, 1.5 s after the button appears, and once more if access did not come | DevTools reaches pages, not the browser's dialogs, and `--apps-gallery-install-auto-confirm-for-tests` did not apply to this one (tried). Chromium ignores a press on a dialog that has just appeared, which failed one run. The popup's own button is still a DevTools click, so it is a user gesture |
| T17 | The temporary registration is Edge's key only, written with `reg.exe`. Its earlier value is put back, or the key deleted if there was none, and a check reads it back | Only Edge runs in the check, so Chrome's and Firefox's keys are never touched |
| T17 | The page's clip is under 1 MiB, and the check asserts that exactly the five streams are listed | C3's size floor keeps small files out of the list |

### Notes for Step 8 (review)

- **Job assignment window.** FFmpeg joins the kill-on-close job just after it starts. If Sluice died in between, FFmpeg would finish its remux and exit on its own. Closing the window needs `CREATE_SUSPENDED` or `PROC_THREAD_ATTRIBUTE_JOB_LIST`, which std and tokio do not expose. Accepted.
- **Extension wiring has no unit tests.** As before T13, `background.ts` holds only wiring, and everything with logic is in `media.ts`. The listener, the queue, the private-window rule and the badge repaint are checked end to end in T17. The review should read them closely.
- **Requests made by a service worker.** A page whose service worker fetches the manifest shows that request with `tabId` -1, so it is not listed. This is a limit of C2's design, and the review should decide whether it needs a note in the README.
- **Long work-folder path.** FFmpeg's working folder is the work folder. A path over 260 characters may make the start fail, and that is reported as `ffmpeg_missing`, which misleads. The review should decide whether to report it differently.
- **Popup page wiring has no unit tests.** `popup-page.ts` only draws what `popupView` returns and sends the two messages. It was rendered in five states by headless Edge with a stub API (`.claude/evidence/media-capture/t14-popup.md`), and T17 drives it in a real browser. The review should read the focus and open-details keeping, and the live region.
- **One probe at a time for the browser.** A popup waits behind another tab's probe, at most about 12 s. In Firefox, the access prompt may close the popup, which reads the access state again on every opening.
- **A `.ts` output waits for the antivirus.** Defender scans a `.ts` file as a script, up to about 11 s when it asks the cloud, and Attachment Services scan one file at a time. Meanwhile the row stays active with every part done. The review should decide whether the window needs to say "Scanning".
- **A lone fMP4 playlist is labelled "Stream".** The live check's fMP4 playlist holds video and sound, but a lone media playlist in fMP4 cannot tell its media, so the probe leaves `media` out and the window says "Stream", not "Video stream" (T16's `window.png`). The output is right. The review should decide whether this needs more than the current rule.

### Tasks done

| Task | What changed | Tests added | Checks |
| --- | --- | --- | --- |
| T1 | Workspace dependencies `m3u8-rs` 6.0.1 and `dash-mpd-core` 0.1.0; `pub mod media`; fixtures `media-ts.m3u8` and `template.mpd` | `media::tests::the_parsers_read_a_playlist_and_a_manifest` | RED: the parse function was missing. GREEN after the crate change. `cargo tree -i native-tls` finds nothing. Cargo warns that both crates are unused until T4 and T5 use them outside tests |
| T2 | `StreamKind`, `StreamMedia`, `StreamView`, `DownloadView.stream`, `ProgressTick.parts_done` and `parts_total`, `Offer.stream` and `title`, `OfferSource::Popup`, `kind::PROBE_MEDIA` and `MEDIA_INFO`, `ProbeMedia`, `ProbeItem`, `MediaInfo`, `MediaItemInfo`, `MAX_PROBE_ITEMS`, `MAX_TITLE_BYTES`, the four codes, `Settings.ffmpeg_path` with its rule; the TypeScript mirror; `error_<code>` strings in `messages.json` and `error_text` arms in `i18n.rs`. The `dto.rs` view and the scheduler's ticks set the new fields to absent: T3 maps `Download.stream`, and T10 fills the part counts | `error::media_codes_have_their_spelling`, `types::stream_values_have_their_spelling`, `ui::a_stream_view_says_what_it_knows`, `ui::progress_ticks_carry_parts_only_for_streams`, `browser::a_stream_offer_from_the_popup_parses`, `browser::checked_drops_an_unusable_title_but_keeps_the_offer`, `browser::a_probe_holds_one_to_twenty_items`, `browser::a_bad_probe_address_is_a_problem_for_that_item_only`, `browser::media_info_leaves_out_what_is_unknown`, `settings::ffmpeg_path_is_empty_or_an_absolute_exe`, `extension_mirror::the_extension_mirrors_the_media_messages` | RED: 61 compile errors, each a missing design item, then 3 mirror failures (`protected missing from the ErrorCode type`, `probe_media missing from Kind`, `error_protected missing from messages.json`). GREEN: `cargo test --workspace` 320 passed; `npm run check` clean; `npm test` 13 of 13; clippy clean for the workspace and for `sluice-ui` on wasm; `cargo fmt --check` clean |
| T3 | Migration `0003_streams.sql` as designed; `StreamRow` and `Download.stream`; `NewRow.stream` written by Q3; `StreamPlanRow` with `record_stream_plan` (Q24), `stream_checkpoint` (Q25), `stream_output_ready` (Q26) and `media_dir_taken_by_other` (Q27); Q19 clears `media_dir` and `media_plan`; Q9, Q16 and Q20 refuse a stream row (`Inconsistent`); a clash on `downloads_media_dir` is `TargetInUse`. `dto.rs` maps `Download.stream` to `StreamView`, leaving the folder and the plan inside the app | `store`: `version_2_rows_stay_file_downloads`, `a_stream_is_added_with_its_kind_only`, `recording_a_plan_stores_the_tracks_and_the_work_folder`, `a_plan_is_recorded_only_for_an_active_stream`, `a_stream_checkpoint_stores_parts_bytes_and_attempts`, `the_output_size_is_stored_before_it_moves_and_completion_forgets_the_folder`, `a_work_folder_belongs_to_one_row`, `file_queries_refuse_a_stream_row`, `the_schema_keeps_stream_columns_consistent` (the 18 checks of Step 6 and more), `migrations_apply_once` now expects 3; app `dto::a_stream_row_maps_to_its_stream_view` | RED: 37 compile errors, each a missing design item; the `dto.rs` test failed on `None` with the mapping removed. GREEN: `cargo test --workspace` 330 passed; clippy clean for the workspace and wasm; fmt clean |
| T7 | `media/workdir.rs`: `WorkDir` with `create` (a new folder only, R3), `open`, part `.tmp` then `.seg` (`commit_part`), `scan` (done parts, a committed track, leftovers removed, foreign files counted and kept), `append` into `<stem>.tmp` then `.part` with the parts deleted, `commit_output`, `keep_as_appended`, `output` and `remove` (only Sluice's regular files, then empty folders); `media_dir_name` and `folder_free` | `workdir`: `a_work_folder_is_created_new_next_to_the_target`, `a_folder_sluice_did_not_create_is_never_reused`, `a_part_is_done_only_once_its_seg_file_exists`, `append_keeps_the_order_and_then_deletes_the_parts`, `an_append_cut_short_is_redone_from_the_parts`, `a_missing_part_stops_the_append_and_keeps_the_rest`, `the_output_replaces_the_tracks`, `cleanup_removes_only_what_sluice_wrote` | RED: 87 compile errors, each a missing `WorkDir` item. GREEN: the 8 tests pass |
| T4 | `media::Part` and `ByteRange` (shared with DASH) and `unsupported()`; `media/hls.rs`: `parse(body, base) -> Playlist` (`Master` with `Variant` and `Rendition`, or `Media` with its parts, duration, `ended`, `protected` and `format`). Addresses resolve against the final address and must pass `check_url`. An `#EXT-X-MAP` applies until the next one and counts once. A range without an offset continues the previous segment's range of the same address. Key lines are read from the text, because `m3u8-rs` keeps a key only on the segment after it and drops one after the last segment; a key line without `METHOD` counts as protected. `VOD` without `ENDLIST` counts as ended. New messages: `The playlist has a byte range Sluice cannot read`, `The playlist has an address Sluice cannot fetch`, `A playlist's address is longer than 8,192 bytes` | `hls`: `a_ts_playlist_gives_its_segments_at_absolute_addresses` (CRLF too), `an_init_section_comes_once_before_the_segments_it_applies_to`, `byte_ranges_resolve_and_a_range_without_offset_continues_the_last`, `a_byte_range_with_nothing_to_continue_or_no_bytes_is_refused`, `a_master_lists_its_variants_and_audio_renditions`, `every_key_method_but_none_marks_the_playlist_protected` (AES-128, SAMPLE-AES, SAMPLE-AES-CTR, unknown, no method, `METHOD=NONE` only inside a quoted URI, lower-case `none`, before the last segment only, after it, a session key), `a_playlist_without_endlist_is_live_unless_it_is_vod`, `a_part_address_over_8192_bytes_is_refused` (8,192 fits), `an_address_sluice_cannot_fetch_is_refused` (`file:`, `ftp:`, `data:`, credentials, a bad IPv6 host; as a segment, a map, a variant and a rendition), `packed_audio_is_known_by_the_first_parts_extension`, `a_body_that_is_not_a_playlist_is_refused` | RED: 21 compile errors, each a missing model item. GREEN: 11 of 11. A mutant without the explicit `#EXTM3U` check survived, because the parser already refuses such bodies, so the check was removed |
| T5 | `media/dash.rs`: `parse(body, base) -> Manifest` (its one period's video and audio `Set`s: media, `main` from `Role`, `protected` from `ContentProtection` on the manifest, period, set or any representation; `Representation`s with id, bandwidth, resolution, codecs and the part format from `mimeType`). It refuses `type="dynamic"` (`live_stream`), several periods, and a root that is not `MPD`, because `dash-mpd-core` reads any root as an empty MPD. `Representation::layout(max_parts)` works out the parts only when asked, so only chosen tracks are expanded, and counts them against the limit before building any: `SegmentTemplate` (attributes from the nearest level; `$RepresentationID$`, `$Number$`, `$Time$`, `$Bandwidth$` with `%0<width>d` up to 32, `$$`; a timeline with `t`, `n`, `d`, `r`; or a duration over the period's length, rounded up), `SegmentList`, `SegmentBase` (`Layout::Indexed`, then `indexed_parts`), or the address alone. `BaseURL`s resolve level by level. `media/sidx.rs`: `segments(bytes, index)` reads versions 0 and 1 and refuses a truncated box, another box type, a size smaller than its header, more references than bytes, a nested index, an empty index or reference, and a range past the last byte. Shared from `media/mod.rs` now: `address`, `Fetched`, `byte_range`, `bad_range`, `unfetchable`, `live`, `too_many_parts` (the limit written with commas). New messages: `The stream's segment template cannot be read`, and `A track has more than <max> parts` for any limit | `dash`: `a_number_template_counts_its_parts_from_the_duration`, `a_time_template_follows_its_timeline` (`r` > 0, a `t`-less entry, `$Bandwidth$`, `%03d`, `$$`), `template_attributes_come_from_the_nearest_level`, `a_timeline_without_an_end_is_refused` (`r="-1"`, no count, no length; a period's own duration counts), `several_periods_are_refused`, `a_dynamic_manifest_is_a_live_stream`, `content_protection_marks_the_set_protected_wherever_it_is`, `a_segment_list_gives_its_parts_in_order`, `a_segment_base_is_read_through_its_index`, `a_representation_without_segments_is_one_part`, `base_urls_resolve_level_by_level`, `a_track_over_the_part_limit_is_refused_before_it_is_expanded` (100,000 fits; 100,001, a billion and `r` of 10¹² are refused in under a second), `only_video_and_audio_sets_are_kept`, `an_address_sluice_cannot_fetch_is_refused`, `a_template_or_range_sluice_cannot_read_is_refused`, `a_body_that_is_not_a_manifest_is_refused`; `sidx`: `both_versions_give_the_byte_ranges_of_the_references`, `a_truncated_box_cannot_be_read`, `a_box_that_is_not_a_sidx_or_lies_about_itself_cannot_be_read`, `nested_indexes_and_empty_references_are_refused`, `ranges_past_the_last_nameable_byte_are_refused` | RED: 24 compile errors, each a missing item. GREEN: media tests 51 of 51. Mutants without the root check and without representation-level protection were both caught (`<html>` became "nothing Sluice can download"; a protected representation read as clear). Engine clippy clean; fmt applied |
| T8 | `media::PartFormat` (stored spelling and demuxer); `media/mux.rs`: `Container`, `arguments` (pure, as G "Arguments"), `find` (the setting, else the search list), `run` (out.tmp removed first, MP4 then Matroska, success is exit 0 and a non-empty output, cancel kills and waits, the output removed after a refusal or a cancel), a bounded error tail logged with `warn!` only, `MuxError` with `failure()` (`ffmpeg_missing`, `unsupported_stream`); FFmpeg starts with `CREATE_NO_WINDOW`, null stdin and stdout, `kill_on_drop`, in the work folder; `platform.rs`: `KillJob` (kill-on-close job) and `end_with_sluice`. Engine dependencies: `serde`, tokio `process` and `io-util`, windows `Win32_System_JobObjects` | `media::each_part_format_names_its_demuxer_and_its_stored_spelling`; `mux`: `a_join_reads_each_track_with_its_own_demuxer`, `a_single_track_keeps_its_video_and_audio_only`, `matroska_takes_the_same_inputs_without_faststart`, `every_input_is_local_and_read_with_its_named_demuxer`, `the_setting_is_the_only_place_looked_at_when_set`, `the_search_takes_the_first_real_ffmpeg_in_an_absolute_folder`, `a_relative_setting_is_never_looked_up`, `the_error_tail_keeps_the_last_bytes`, `only_the_errors_of_ffmpeg_itself_fail_the_download`, `a_cancel_ends_ffmpeg` (ignored without FFmpeg; checks with `tasklist` that the PID is gone); `platform`: `a_process_in_the_job_ends_when_the_job_closes`, `a_child_is_tied_to_sluice`; `tests/media_ffmpeg.rs` (7 ignored without FFmpeg): TS video with TS audio into MP4, fragmented MP4 into MP4, one TS track remuxed, WMV2 into Matroska, garbage is `unsupported_stream` with the track kept, a leftover `out.tmp` replaced, a cancelled run leaves no output; and `a_program_that_cannot_start_is_ffmpeg_missing` | RED: 56 compile errors, each a missing design item; then `a_relative_setting_is_never_looked_up` failed (`Some("Cargo.toml")`) until `find` required an absolute setting. GREEN: lib tests with `--include-ignored` 39 of 39 for `media::` and `platform::`; `media_ffmpeg` with `--include-ignored` 8 of 8 against FFmpeg 9.0.1; `cargo test --workspace` 351 passed; clippy clean for the workspace and wasm; fmt clean |
| T9 | `media/fetcher.rs`: `Fetcher` (one per stream download) with `parts(tracks, refresh, on_part)` and `document(url, max_bytes)`. The parts of both tracks share one pool of `max_connections`, taken in index order, each behind its host's permit (D2). Each part is asked with its byte range and no `If-Range`, written to `<n>.tmp` and committed as `.seg` (R1). `classify_part` reads the answer: a 200 to a part without a range, or a 206 with exactly the range asked, is the part; a 200 to a ranged part fails (`The server ignores byte ranges, which this stream needs`); a 206 for another range is asked again; 401, 403 and 410 may be an expired address; 408, 500, 502 and 504 are retried; 429 and 503 slow down. A body is checked against its length. An overrun fails at once and is never written. A body cut short, a stall (time held by the speed limit or the disk is not counted) or a temporary status asks the part again whole, and its bytes leave `Live`. Failures in a row are counted across the stream: a completed part starts the count again, and `max_failures` ends the fetch with the last failure's code. After a 429 or 503, `Retry-After` (or the back-off) holds new requests for every part. An expired address leads to one renewal through `Refresh` for every part that expires meanwhile. The renewal counts as a failure, a part must complete before another renewal, a changed part count is `Halt::Changed`, and an address still refused after its renewal fails with `http_status`. Cancel stops at once and keeps the parts done. `document` reads a playlist with the same redirects, limits and retries, refuses one over its size limit (`The playlist is larger than 16 MiB`) and fails at once on a refusal. Shared with file transfers now: `Requester::send` with a `Step` classifier (the request loop: redirects, host permits, the stall timeout, `check_url`), `Failure::wait`, `failure::disk_error` and `Live::remove`. Test server: `Server::refuse`, and reasons for 401, 403 and 410. Engine dependency: tokio `fs` | `fetcher`: `a_200_to_a_part_without_a_range_is_the_part`, `a_206_with_exactly_the_range_asked_is_the_part`, `a_206_with_another_range_is_retried`, `a_200_to_a_ranged_part_means_the_server_ignores_ranges`, `a_401_403_or_410_may_be_an_address_that_expired`, `temporary_statuses_are_retried_and_busy_ones_slow_down`, `redirects_are_followed_and_other_answers_fail`, `limits_read_in_the_largest_whole_unit`; `tests/media.rs`: `parts_in_flight_stay_within_max_connections_across_both_tracks`, `every_part_waits_for_a_slot_on_its_host`, `only_the_missing_parts_are_fetched` (a duplicate index fetched once), `nothing_to_fetch_ends_at_once`, `a_missing_part_the_track_does_not_have_is_refused`, `parts_carry_the_stream_headers_and_nothing_more`, `a_redirected_part_is_fetched_where_it_points`, `a_part_without_a_length_ends_with_its_connection`, `a_server_that_ignores_byte_ranges_fails_a_ranged_stream`, `a_206_for_another_range_is_asked_again`, `bytes_past_a_parts_range_fail_the_download_and_are_never_written`, `a_part_that_is_not_found_fails_the_download_at_once`, `a_part_cut_short_is_fetched_again_whole`, `a_ranged_part_cut_short_is_asked_again_for_its_whole_range`, `a_ranged_part_that_ends_early_without_a_length_is_asked_again`, `a_stalled_part_is_fetched_again` (within 5 s), `parts_draw_on_the_speed_limit`, `a_503_with_retry_after_holds_new_requests_until_then`, `ten_failures_in_a_row_fail_with_network`, `a_completed_part_starts_the_failure_count_again`, `a_cancel_ends_the_fetch_and_keeps_the_parts_done`, `an_expired_part_address_is_renewed_with_one_playlist_read`, `parts_that_expire_together_share_one_renewal`, `a_renewal_with_another_part_count_means_the_stream_changed`, `an_address_still_refused_after_its_renewal_fails_with_http_status`, `a_completed_part_allows_another_renewal`, `a_renewal_counts_as_a_failed_attempt`, `a_playlist_is_read_after_redirects_and_temporary_failures`, `a_playlist_larger_than_the_limit_is_unsupported` (with and without a length), `a_playlist_that_is_refused_fails_at_once` (404 and 403), `a_playlist_that_keeps_failing_fails_with_network`, `a_cancel_ends_a_playlist_read` | RED: 18 compile errors in the lib, each a missing item, and unresolved imports in `tests/media.rs`. GREEN: `fetcher` 8 of 8; `media` 32 of 32 in 1.5 s. 16 mutants, each caught by the test named for it: one part over the pool, failed bytes kept in `Live`, any 206 range accepted, a renewal left after renewing, a renewal not counted, no hold after a 503, the count not reset by a part, an overrun ignored, a short body accepted, stalls never seen (the test took 60 s), part counts never compared, an expiry during a renewal dropped, the speed limit not drawn, no `Range` header, duplicates kept, a refused playlist retried. Planning them found four gaps, now covered: the expected-length check, a time bound on the stall test (it passed after 60 s anyway), the speed limit, and a duplicate missing index. `cargo test --workspace` 423 passed, with the 8 FFmpeg tests ignored as always (they run with `--include-ignored`); clippy clean for the workspace and wasm; fmt applied |
| T13 | `extension/src/media.ts` (pure): `classify(facts)` applies C3. A manifest is known by its type first, then by its path (`.m3u8`, `.mpd`), from any request type, once it was served (2xx or 304). A file is `video/*` or `audio/*` from a `media` or `object` request, a 200 or a 206 from byte 0 (whose total is its size), not a segment type or path, and at least 1 MiB (video) or 256 KiB (audio) when its size is known. Addresses and referrers lose their fragment. The referrer is Firefox's `documentUrl`, else Chrome's `initiator` as `<origin>/`, else the tab's address (never for a page load) (E11). `addEntry` keeps one entry per address (an address seen again keeps its place, facts and probe answer, and the same list comes back), newest last, at most 50. `afterResponse` clears the list on a page load before classifying the page. `fold` groups variants under their master. `mediaKey`, `tabIdFromKey`, `badgeFor`, and `MediaEntry.master`. `background.ts`: the `onResponseStarted` listener (registered at the top level and again on `permissions.onAdded`, K3), which ignores requests outside tabs and responses that are neither media nor a page load before touching storage; one queue for every `storage.session` change; private windows only when the last welcome allowed them (E12); `media:problem` stored with the red "!", repainted on every tab with a list; the count in white on `#1d4ed8`; a tab's list forgotten on `onRemoved` and `onReplaced`. `manifest.json`: `storage`, `webRequest`, and `optional_host_permissions` for http and https | `test/media.test.ts`: `an HLS playlist is known by its type, whatever fetched it`, `an HLS playlist is known by its path when its type says nothing`, `a DASH manifest is known by its type or its path` (the type wins over the path), `a manifest counts only when it was served`, `a video or audio file comes from a media or object request` (an unreadable or inexact size is unknown), `a video file fetched by a script is ignored while a script's manifest is kept`, `a file is the whole body, or a range from byte 0 that names the total`, `segment types and segment paths are ignored`, `short video and audio files are ignored when their size is known`, `pages, images, untyped bodies and other schemes are not media`, `an address is kept without its fragment`, `the referrer is the requesting document, else its origin, else the tab`, `the list keeps one entry per address, newest last, as first seen`, `a tab keeps its newest 50 entries`, `a page load clears its tab's list before the page itself is classified`, `fold puts variants under their master, and without probe answers the list stays flat`, `the badge shows the tab's count, or the problem instead`, `each tab's list has its own key` | RED: `ERR_MODULE_NOT_FOUND` for `src/media.ts`, with the 13 existing tests passing. GREEN: `npm test` 31 of 31. 28 mutants, each caught by the test named for it: an HLS type dropped, the path winning over the type, a 304 manifest dropped, any status serving a manifest, script requests giving files, audio not media, segment types kept, segment paths kept, a range from anywhere, the floor itself refused, video given the audio floor, the old tab as a page load's referrer, a bare origin, a referrer with its fragment, duplicates kept, the cap keeping the oldest, a page load clearing nothing, an empty list written again, nothing folded, variants holding variants, the problem not shown, negative tab ids, an address with its fragment, the type's case kept, a fractional time, other schemes kept, an inexact size kept, a manifest's type not kept. Planning them found two untested rules, now asserted: the type over the path, and sizes past 2^53. `npm run check` clean; `npm run build` gives `dist/background.js` 18.1 kB and a manifest with the new permissions |
| T15 | `format::row_percent`: a stream's bar comes from its parts until its output exists (`total_bytes` absent), then from its bytes. With no part count yet, it follows the rule for a file of unknown size: busy while active, empty while waiting. `i18n`: `stream_label` (`Video stream`, `Audio stream`, `Stream`) and `parts_text` (`3 of 12 parts`). `download_list.rs`: the kind label next to the name, the parts text under the bar while the parts tell the progress, and a row key that also changes with the stream's media and part counts. `app.css`: `.kind-label` and `.row-parts`, built from the existing light and dark tokens | `download_list::tests`: `a_stream_row_shows_its_kind_next_to_its_name`, `parts_3_of_12_draw_25_percent`, `a_stream_has_no_bar_until_its_parts_are_counted`, `once_its_output_exists_a_stream_counts_bytes`, `a_row_is_rebuilt_when_its_parts_or_its_kind_change` | RED: 13 compile errors, each a missing item (`row_percent`, `kind_label`, `parts_progress`). GREEN: `sluice-ui` 10 of 10. 9 mutants, each caught by the test named for it: a stream's bar from its bytes, parts counted after the output exists, the parts text after the output exists, the parts text reversed, audio called video, an unknown kind called video, a file labelled, the parts left out of the row key, the kind left out of the row key. `cargo test --workspace` 428 passed, with the 8 FFmpeg tests ignored as always; clippy clean for the workspace and wasm; fmt clean |
| T6 | `media/plan.rs` (pure): `choose_hls` (C6: the highest bandwidth, then the larger picture, ties in document order; audio-only variants skipped unless nothing else; the audio group's rendition by `DEFAULT`, then `AUTOSELECT`, then the first, and only one with its own address; refusals of a protected master and of more than 1,000 variants), `choose_dash` (the best video representation across the video sets, the audio set with `Role` main, else the first; an audio-only manifest is one audio track; more than 1,000 representations, nothing to play, and a protected chosen set refused), `plan_hls`, `plan_hls_media` and `plan_dash` (C7 on the chosen playlists: protected, then live; an empty track; more than 100,000 parts; DASH parts in an unknown format), `TrackKey` (each text at most 1,024 bytes), `StoredPlan` and `OutputPlan` as the database design's JSON, `Plan` with `parts_total` and `stored`, `output_extension`, `quality_label` and `stream_name` (C11). `media/mod.rs`: `protected`, `nothing_to_download`, `grouped`. `filename.rs`: two helpers made `pub(crate)` | `plan::tests`: `the_highest_bandwidth_wins_and_a_tie_goes_to_the_larger_resolution`, `an_audio_only_variant_is_skipped_unless_there_is_nothing_else`, `the_audio_groups_default_wins_then_autoselect_then_the_first`, `a_master_is_refused_when_protected_too_large_or_empty`, `a_chosen_playlist_is_refused_when_protected_live_empty_or_too_long`, `ts_without_ffmpeg_gives_ts_and_with_ffmpeg_mp4`, `a_join_without_ffmpeg_is_refused`, `an_audio_track_must_match_the_choice`, `each_output_has_its_extension`, `the_quality_label_is_the_smaller_side_or_the_bandwidth`, `the_label_and_the_extension_name_the_stream`, `a_long_title_is_cut_before_the_label`, `the_stored_plan_is_the_documented_json`, `a_name_in_the_manifest_over_1024_bytes_fails_the_plan`, `dash_takes_the_best_video_and_the_main_audio`, `an_audio_only_manifest_is_one_audio_track`, `a_protected_chosen_set_refuses_the_stream_and_another_set_does_not`, `dash_refuses_too_many_representations_nothing_to_play_and_unknown_parts`, `dash_outputs_follow_the_same_table` | RED: 68 compile errors over 11 missing items. GREEN: `plan` 19 of 19, `media` 77 of 77. 38 mutants, each caught by the test named for it: bandwidth ignored (HLS and DASH), resolution ignored, ties to the last, audio-only variants kept, any audio codec making a variant audio only, codec case kept, `DEFAULT` ignored, `AUTOSELECT` ignored, audio inside the variant taken as separate, another group's audio taken, a protected master or playlist accepted, a live playlist accepted, an empty track accepted, exactly 1,000 variants or representations refused, exactly 100,000 parts refused, a join without FFmpeg accepted, audio given `.mp4` (FFmpeg and appended), packed audio counted as video, the larger side as the label, the bandwidth not rounded, audio labelled by resolution, audio named with its label, a `/` in a name, a locked extension's case mattering, no room kept for the label, one part count for all tracks, key texts one byte longer, `Role` main ignored, a protected audio or video set accepted, an audio-only manifest refused, a mismatch not `internal`, no fallback base, unknown DASH parts taken as ISO BMFF. Planning them found four gaps, now covered: a low variant with the larger picture, exactly 1,000 representations, the mismatch, and the fallback base. `cargo test --workspace` 447 passed, with the 8 FFmpeg tests ignored as always; clippy clean for the workspace (all targets) and wasm; fmt clean |
| T14 | `extension/src/popup.ts` (pure view model): `popupView` gives the access panel while host access is missing, a notice for the probe (on its way; Sluice down, D3; or a failure), the empty text, and one row per folded group: label, kind, quality, length and size, the problem with Sluice's own words where the text gives no reason, Download with its accessible name (none for a refusal; disabled while sending and after Sluice took it), the result, and the folded variants. Also `labelsOf`, `labelOf`, `formatBytes`, `formatDuration` (as the app writes them) and `shouldProbe`. `src/popup-page.ts`: the page's wiring (the active tab's list from `storage.session`, redrawn on `storage.onChanged` with focus and open details kept; `permissions.request` from the button; `media_probe` at opening and once per new stream; `media_download`; a live region). `popup.html`, `popup.css` (light and dark, text contrast at least 4.5:1). `build.mjs`: two entries, `popup.html` and `popup.css` copied. `manifest.json`: `default_popup`. 16 strings. `media.ts`: `MEDIA_ORIGINS`, `PopupMessage`, `ProbeReply`, `popupMessage`, `needsProbe`, `probeTargets`, `probeRequest`, `withProbeAnswers`, `popupOffer`, `offerTitle`. `background.ts`: `media_probe` (one at a time for the browser; the answers stored through the storage queue, after reading the list again) and `media_download` (the offer from the stored entry and the tab; the badge's problem updated); `offer` returns its result. `protocol.ts`: `MAX_TITLE_BYTES` | `test/popup.test.ts`: `with access and nothing listed, the popup says how media gets listed`, `without host access the popup asks for it, and still lists what it has`, `while Sluice is down the list stays flat and bare, and Download still starts it (D3)`, `the notice follows the probe`, `details show quality, length and size, and variants fold under their master`, `a refused stream has no Download button and says why`, `a download shows that it is on its way, then its result`, `an entry is labelled by the last segment of its address`, `labels that would repeat show their folders until they differ`, `sizes and lengths read as the app writes them`, `the open popup probes each unanswered stream once`, `the manifest opens the popup and offers the host access it asks for`; `test/media.test.ts`: `a stream needs a probe until it has an answer that will not change`, `a probe asks about unanswered streams newest first, then the answered HLS entries that may be masters`, `a probe asks about at most 20 addresses, the unanswered ones first`, `a probe request names each stream's address, kind and referrer`, `probe answers are stored in their entries, and part_of becomes the master's address`, `part_of names a master only when it is another asked address`, `a variant leaves its master only when the master was asked again and no longer lists it`, `only well-formed answer fields are stored`, `a popup download offers what the entry and its tab know`, `a tab title is made one Sluice accepts: no control characters, at most 1,024 bytes`, `popup messages are read strictly`; `extension_mirror::the_extension_mirrors_the_media_messages` now pins `MAX_PROBE_ITEMS` and `MAX_TITLE_BYTES` | RED: `ERR_MODULE_NOT_FOUND` for `src/popup.ts` and the missing export `MAX_TITLE_BYTES`, with the 31 existing tests passing. GREEN: 53 of 53. The built popup was then rendered by headless Edge 158 with a stub API: it showed repeated labels (`index.m3u8` twice) and refusals saying the same thing twice. Both were fixed test-first (RED: 2 failures; GREEN: 54 of 54), and the five states are saved in `.claude/evidence/media-capture/`. 76 mutants, each caught by the test named for it: in `media.ts`, fractional, huge or negative tab ids, a download without an address, `ffmpeg_missing` never asked again, files probed, failed answers never asked again, oldest first, masters probed alone, DASH, files or variants taken as masters, masters first, 21 items, files in the request, no referrer, non-object answers kept, an item its own master, `part_of` of any type, a master dropped though not asked or never dropped, a new list every time, any media, an empty quality, inexact or negative durations, unchecked problems, the offer without its referrer, mime, size or stream kind, any tab address, never private, DEL and C1 kept, lone surrogates kept, the byte limit off by one, two-byte and four-byte characters miscounted, a space at the cut, an empty title sent, one origin only; in `popup.ts`, `ffmpeg_missing` or `protected` downloadable, Sluice's words repeating the text, access never asked, the empty text beside rows, wrong notices, empty details shown, every stream downloadable, the button pressable while sending or after Sluice took it, zero playlists announced, a variant's problem hidden, wrong tones, audio files or unknown streams called video, no quality, length or size, another separator, unknown codes saying nothing, every label lengthened, folders joined with spaces, no host, labels not decoded, one round of lengthening only, bytes up to 1000, 1,024 MB left as MB, units past PB, seconds cut down, hours always, minutes unpadded, the same stream asked again and again, a notice always set, one name for every button. Planning them found three rules no test asserted, now asserted: no space at the title's cut, 1,024 MB as `1.0 GB`, and no empty text beside rows. The mirror test fails when `protocol.ts` says `MAX_TITLE_BYTES = 1000` (checked, then restored). `npm run check` clean; `npm run build` gives `dist/background.js` 24.1 kB and `dist/popup.js` 14.5 kB, with `popup.html` and `popup.css` |
| T10 | `media/session.rs`: `run`, with the transfer contract (`Completed`, `Failed`, or `Stopped` with the row still active). **First start:** FFmpeg looked for, the manifests read and planned (C6, C7) before anything is written, the name chosen once through the free-name loop (Q17, Q27, a `.sluice-media` folder on disk), the work folder created new (R3), then Q24. **Later start:** the stored plan read. An output in the folder is finished, and an output already in place (Q26's size) is completed. A lost output or folder starts over. Otherwise: E17, the folder scanned, and, only when a part is missing, the manifests read again for the same tracks (`find_hls`, `find_dash`; anything else means the stream changed). **Then:** the fetch with a checkpoint (Q25, sent as an event) every `checkpoint_interval` and one at the end; renewals through `Refresh`; the append; FFmpeg, or the track kept as appended; the name's extension matched to the output's; Q26; `put_in_place`; the mark with the manifest's final address; the folder removed; Q19. A changed stream starts over up to `max_restarts` times, then fails "The stream kept changing on <host> during the download". **Scheduler:** `media::run` for streams, the part counts in `ProgressTick` with no ETA, and `remove` of an unfinished stream's work folder (only Sluice's files). **`Engine::add`:** the kind from the offer or the path (`media::kind_of`), the title check, `expected_sha256` refused, the size and type hints not kept, and `<base>.mp4` from the title or the address (`filename::choose_stream_name`). **Also:** `MediaConfig`, `EngineConfig.media`, `NewDownload.stream` and `title`; `Shared` with the media limits and the FFmpeg setting; the part counts in `Live`; `finish::name_taken`; `failure::stream_kept_changing`; `Fetcher::index`; `WorkDir::at`; `plan::find_hls`, `find_dash` and `appended_extension`. The app passes the folders of `PATH` as `ffmpeg_search` | `tests/media_session.rs` (30): `add_takes_a_stream_from_the_path_or_the_offer`, `add_checks_the_title_and_refuses_a_checksum_for_a_stream`, `an_hls_ts_stream_completes_as_ts_without_ffmpeg`, `the_mark_names_the_manifests_final_address`, `the_first_start_names_the_stream_and_records_its_plan`, `a_locked_name_keeps_its_base`, `a_work_folder_that_is_not_sluices_gives_the_next_free_name`, `protected_and_live_streams_fail_before_any_segment_request`, `a_join_without_ffmpeg_fails_before_any_segment_request`, `pause_then_start_fetches_only_the_missing_segments`, `a_crash_resumes_from_the_work_folder`, `quitting_requeues_a_stream_like_a_file`, `remove_deletes_the_work_folder_and_nothing_else`, `a_stream_that_changed_starts_over`, `a_stream_that_keeps_changing_fails`, `a_stored_plan_that_needs_ffmpeg_fails_when_ffmpeg_is_gone`, `ffmpeg_that_cannot_start_fails_the_download_and_keeps_the_track`, `an_output_in_the_folder_is_finished_without_fetching`, `an_output_already_in_place_is_completed_without_a_copy`, `a_lost_output_starts_the_stream_over`, `a_work_folder_that_is_gone_starts_the_stream_over`, `every_part_on_disk_finishes_without_reading_the_manifests`, `a_dash_stream_completes_as_appended`, `a_dash_segment_base_stream_reads_its_index`, `a_byte_range_hls_stream_asks_for_its_ranges`, `an_expired_part_address_is_renewed_from_the_playlist`, `progress_and_checkpoints_carry_the_part_counts`; with FFmpeg (ignored by default): `separate_video_and_audio_are_joined_into_an_mp4`, `a_single_track_is_remuxed_into_an_mp4`, `a_matroska_fallback_changes_only_the_extension`. `plan::tests`: `a_later_start_finds_the_stored_hls_tracks`, `a_later_start_finds_the_stored_dash_tracks`, and new assertions in `a_join_without_ffmpeg_is_refused` and `the_label_and_the_extension_name_the_stream` | RED: 10 compile errors over 4 missing items; then 25 of 26 tests failed for the right reasons (no kind, names unchanged, the playlist saved as the file). The one that passed, `the_mark_names_the_manifests_final_address`, passed because a file is marked with its final address too, so it now checks the kind and the content, and it failed. The plan's matching: 15 compile errors, then 2 failures (the message, the doubled label). GREEN: `media_session` 29 of 29 with FFmpeg, twice; `cargo test --workspace -- --include-ignored` with no failure; fmt, clippy (native, all targets) and wasm clippy clean. An earlier run timed out 5 tests at 20 s while their `.ts` outputs waited for Defender (refinement row). 22 mutants: 19 caught at once by the test named for them (the path rule ignored, the path's case kept, a checksum accepted, the title unchecked, the size hint kept, a slash in a title, the address's extension kept, an output in the folder ignored, any file at the target taken as the output, every part fetched again, the restart limit off by one, the folder left after completion, no checkpoints, the folder not cleared at a start over, a lost folder failing, a changed plan accepted, no part counts in the ticks, the folder kept on remove, a `.sluice-media` folder ignored when naming). Three survived and showed gaps, now covered: the extension match matters only after a Matroska fallback (caught by the FFmpeg test); Q26 is invisible once Q19 runs (the row sent before completion, and the remux test's output size, now assert it); and the manifests were read again with every part on disk (`every_part_on_disk_finishes_without_reading_the_manifests`). After them, `media_session` 30 of 30 with FFmpeg |
| T11 | `media/probe.rs`: `probe(shared, request, user_agent)`, behind `Engine::probe_media`. The request is checked again (1 to 20 items, else `invalid_request`), and FFmpeg is looked for once. Each item runs as a task in a `JoinSet` under the whole budget (`probe_budget`, 12 s); an item still running then gets "No answer within <n> seconds". Documents go through `Reader`: at most `probe_parallel` (6) at once, each address read once per probe (`OnceCell`, keyed without its fragment), one attempt with no host slot and nothing drawn from the speed limit, cut at `probe_fetch_timeout` (10 s), and a body past `max_manifest_bytes` refused as soon as its stated length or its bytes go past it. **HLS:** a master lists its variants and audio renditions, and the choice gives `media` and `quality`; the chosen playlist gives the length when it ended, then the plan's checks give the problem (`protected`, `live_stream`, `unsupported_stream`, `ffmpeg_missing` with what is known). A lone media playlist gives its length and its media. **DASH:** one document gives the length, `media` and `quality`; an indexed representation counts as its init and one part. **`part_of`:** the first master in request order that lists the item, never the item itself, and only for HLS items. Logs give the item and problem counts, never an address. **Shared now:** `Requester::without_host_slots`, `HlsChoice::media` and `quality`, `DashChoice::quality`, `plan::lone_playlist_media`; `media::run` is `pub` | `tests/media_probe.rs` (19): `a_probe_asks_about_one_to_twenty_addresses`, `an_address_sluice_cannot_fetch_is_that_items_problem`, `a_master_gives_its_label_and_length_and_the_playlists_it_lists_point_to_it`, `the_first_listed_master_wins_and_a_dash_item_points_nowhere`, `a_join_without_ffmpeg_says_so_with_what_is_known`, `with_ffmpeg_a_join_is_no_problem`, `audio_says_so_and_takes_its_bandwidth_as_its_label`, `dash_video_gives_its_label_and_its_length_from_one_document`, `protected_and_live_streams_say_so`, `what_is_not_a_stream_sluice_can_read_says_so`, `an_address_that_cannot_be_read_fails_that_item_only`, `a_probe_reads_each_document_once_without_retrying`, `a_slow_document_is_cut_at_the_fetch_limit`, `the_whole_probe_answers_within_its_budget`, `at_most_six_documents_are_read_at_once`, `a_probe_sends_the_browsers_user_agent_and_the_items_referrer_only`, `a_running_download_does_not_hold_up_a_probe`, `the_probe_never_writes_to_the_store_or_the_disk`, `a_probe_still_answers_after_shutdown` | RED: 4 compile errors, each the missing `Engine::probe_media`, with `media_session` 30 of 30. GREEN: `media_probe` 19 of 19. 21 mutants. 19 were caught at once by the test named for them: a host slot taken, 64 documents at once, each document read once per item, the budget ignored, the fetch limit ignored, "1 seconds", a master as its own master, the last master winning, a DASH item given a master, a live playlist's length given, a rendition's address not listed, a fragment kept, a lone playlist's media unknown, the body limit unchecked, no user agent, no referrer, FFmpeg never found, a slow document reported as a 504, and (planned after the others) the stated length not checked before the body, which the 1 KiB/s `/big` answer refused in under 600 ms catches. One did not compile, and its compiling form (an indexed representation counting no parts) was caught. One survived: a check for a body cut short of its `Content-Length`, which `chunk` already reports as an error. The check could never run, so it was removed |
| T12 | `app/src-tauri/src/pipe.rs`: an offer passes `stream` and `title` to `Engine::add`, so a popup offer adds a stream that starts at once (C19) and is named by its title (C11). `probe_media` is decoded, then run as a task in the connection's `JoinSet` with the user agent from the browser's `hello`. At most `MAX_PROBES` (2) run at once; a third gets `busy` at once (E15), after the probes that answered are counted out. Its reply, `media_info` or the engine's error, carries its `re`. Every reply goes through the connection's single writer, a task that drains an `mpsc` queue of 16, so other requests are answered while a probe runs (E4). A closed connection drops its probes first, and the writer ends once the last reply is out | `pipe::tests`: `a_popup_stream_offer_adds_a_stream_named_by_its_title_and_started_at_once` (with the offer's kind over the path, and the path rule), `probe_media_is_answered_with_media_info_using_the_browsers_user_agent` (then three more probes in a row), `a_probe_of_no_or_over_20_addresses_gets_invalid_request`, `probes_run_beside_other_requests_at_most_two_at_a_time` (a ping answered meanwhile, and the held requests closed with the connection); a local playlist server, `Playlists`, that can hold its answers, records request heads and counts closed connections | RED: the committed `pipe.rs` with the new tests gave 4 failures, each for the right reason (the stream named `master.mp4`, `probe_media` answered `unknown_type`). GREEN: `cargo test -p sluice` 23 of 23. 11 mutants, each caught by the test named for it: the limit off by one, probes that answered still counted, the offer's kind dropped, the title dropped, no user agent, the probes dropped after the writer (they outlived their connection), probes run one after another, the busy reply without its `re`, a probe's error without its `re`, the wrong reply type, and probes refused as unknown. Planning them found one gap, now covered: probes that answered must be counted out, so the user-agent test sends three more. fmt, clippy (native, all targets) and wasm clippy clean; `cargo test --workspace -- --include-ignored` 510 passed, 0 failed |
| T16 | `scripts/live/file-server.mjs`: with FFmpeg on `PATH`, it makes five test streams at start, in a `streams` folder next to its manifest, and serves them under `/streams/` with their types, byte ranges and a request count per file. The five are: HLS in TS with its audio apart (a master, a video playlist, an audio rendition); HLS in fragmented MP4 with an init section; DASH with a segment template and timeline, one video set and one audio set; an AES-128 playlist; and a playlist without an end. It also serves a page at `/page` that plays a clip and fetches the manifests (for T17). Its manifest lists each stream with its address, its offer, the name Sluice must give it, and `completed` or the refusal's code. `browser-sim.mjs`: `probe_media` about the five and the master's video playlist, then an offer of each (four from the popup with a title, DASH from the context menu with neither kind nor title), before the quit. `ui-check.mjs`: waits through `list_downloads` until each stream row is complete or failed as expected (name, kind, quality, error code), and checks the window's kind label and the refusal's text. `run.ps1`: each output read back with ffprobe (picture, sound, 8 s within 0.5 s) and for its Mark of the Web (`HostUrl` the manifest, `ReferrerUrl` the page). A refused stream leaves no file and no request past its playlist, no `.sluice-media` folder is left, the user's Downloads folder stays untouched, and the logs hold no stream address or name | The live check's new checks: 12 in `browser-sim.mjs` (the probe's reply, its six answers, and five offers), 7 in `ui-check.mjs`, and 10 in `run.ps1` (2 per completed stream, and for each refused stream one for its file and one for its requests); the leftover check now covers `.sluice-media` folders | `run.ps1 -Build release` with release binaries built that day: exit 0. 23 of 23 on the browser path, 33 of 33 in the window, and every file, stream and log check passed; the transcript is `.claude/evidence/media-capture/t16-live-run.md` and the window `window.png`. The probe gave `180p`, 8000 ms and `part_of` 0 as expected; the three outputs had video and audio of 8.02, 8.02 and 8 s; the locked and live streams got no request past their playlist. The quit came 77 ms after the offers and closed the app within 5 s; the streams finished at the next start. The checks passed at their first run, so their failure paths were then fed bad inputs: a file without sound, a 4 s file, a fetched `key.bin` and a fetched live segment each failed its check. The file server was also run on its own first: streams made in 2 s, the DASH manifest `static` with a timeline |
| T17 | `scripts/live/browser-e2e.mjs`: a real Edge 158 with the unpacked extension, the release host and app, and the streams of `file-server.mjs`, all throwaway (an Edge profile; Sluice's data, download folder and pipe through `SLUICE_*`, which Edge passes to the host and the host to the app; Edge's host registration, put back at the end). It grants access to sites from the popup (a DevTools click on its button, the browser's Allow through `scripts/live/press-button.ps1`), opens the page (the clip plays, five manifests load), reads the list and the badge from the extension, opens the popup with Sluice closed (D3) and presses Download on the HLS master, which starts Sluice, then opens it again for the details and presses Download on the DASH manifest. It reads both files back with ffprobe and for their Mark of the Web, checks the leftovers, the user's Downloads folder, the requests of the refused streams and the logs, then quits Sluice and closes Edge | 32 checks in `browser-e2e.mjs` | Two first runs failed on the script: the popup did not open again after the page loaded (now the window is focused first), and Allow was once pressed while the dialog still ignored input (now pressed 1.5 s after it appears, and again if needed). Then two runs in a row: 32 of 32 each, exit 0, with the work folder deleted and the registration back to none. The popup showed `180p · 0:08` for the HLS master and the DASH manifest, `0:08` for the fMP4 playlist, and the refusals without Download; the files were `Sluice live check (180p).mp4` (8.02 s) and `Sluice live check (180p) (1).mp4` (8 s), each with video and audio, `ZoneId=3`, its manifest as `HostUrl` and the page's origin as `ReferrerUrl`. Evidence: `.claude/evidence/media-capture/t17-browser-e2e.md`, `t17-popup-sluice-closed.png`, `t17-popup-details.png` |

### Step 7 output

- `files_modified`:
  - **Protocol:** `crates/protocol/src/{browser,error,lib,settings,types,ui,validate}.rs`, `crates/protocol/tests/extension_mirror.rs`
  - **Engine:** `crates/engine/Cargo.toml`, `src/{engine,filename,lib,model,platform,scheduler}.rs`, `src/store/{mod,migrate}.rs`, `src/store/sql/0003_streams.sql`, `src/transfer/{failure,fetch,finish,mod,request,session,worker}.rs`, and the new `src/media/` (`mod`, `hls`, `dash`, `sidx`, `plan`, `workdir`, `mux`, `fetcher`, `session`, `probe`)
  - **Engine tests:** `tests/{media,media_ffmpeg,media_probe,media_session}.rs` (new), `tests/{engine,logging,store,transfer}.rs`, `tests/support/mod.rs`, `tests/fixtures/`
  - **App:** `app/src-tauri/src/{dto,events,main,pipe}.rs`
  - **Interface:** `app/ui/src/{app,bridge,i18n}.rs`, `app/ui/src/components/{download_list,format}.rs`, `app/ui/styles/app.css`
  - **Extension:** `extension/manifest.json`, `build.mjs`, `popup.html`, `popup.css`, `_locales/en/messages.json`, `src/{background,media,popup,popup-page,protocol}.ts`, `test/{media,popup}.test.ts`
  - **Live scripts:** `scripts/live/{file-server,browser-sim,ui-check,browser-e2e}.mjs`, `run.ps1`, `press-button.ps1`
  - **Workspace:** `Cargo.toml`, `Cargo.lock`
- `tests_added`: every test named in the "Tasks done" table above: the protocol, store, `hls`, `dash`, `sidx`, `plan`, `workdir`, `mux`, `platform` and `fetcher` unit tests; `tests/media.rs`, `media_ffmpeg.rs`, `media_session.rs`, `media_probe.rs`; the app's `dto` and `pipe` tests; the interface's `download_list` tests; the extension's `media.test.ts` and `popup.test.ts`; and the live checks of T16 and T17.
- `summary`: media capture is built end to end. The extension lists the media a page loads and offers it from a popup; the app answers `probe_media` and takes stream offers; the engine reads HLS and DASH, refuses protected and live streams before any segment, fetches parts into a work folder it owns, resumes them, joins tracks with FFmpeg (or keeps them as appended), and finishes like a file (free name, Mark of the Web). Final checks on 2026-12-04: `cargo test --workspace -- --include-ignored` 510 passed, 0 failed; fmt, native clippy (all targets) and wasm clippy clean; `npm run check` clean and `npm test` 54 of 54; `run.ps1 -Build release` passed every check; `browser-e2e.mjs` 32 of 32, twice. Every task's mutants were caught by the test named for them.

## Step 8 — Code Review (@reviewer), 2026-12-04

Run inline, without a pattern file (the owner's standing decision), against the plan's decisions C1-C19 and D1-D4, the refinement rows, both specs, and Rust and TypeScript conventions. The highest-risk code was read line by line: `media/session.rs`, `media/workdir.rs`, `media/fetcher.rs` (the round), `media/mux.rs` (the failures), the scheduler's remove path, `app/src-tauri/src/pipe.rs`, and the extension's `background.ts` wiring, which has no unit tests. `plan.rs`, `hls.rs`, `dash.rs`, `sidx.rs`, `probe.rs`, `media.ts` and `popup.ts` were checked through their tests, whose mutants were all caught (Step 7). Numbering is frozen.

**approval_status:** changes_required (R8-1 is major).

**issues:**

| # | Severity | Where | Problem | Fix |
| --- | --- | --- | --- | --- |
| R8-1 | major | `media/session.rs:283-290` (`later_start`); database design, the resume table | A later start opens the work folder first, and a missing folder starts the stream over. But "Finish" removes the folder (step 3) before Q19 (step 4). After a crash between them, or a Q19 that failed, the output is in place and `total_bytes` is set, yet the next start downloads the whole stream again and saves a second copy (`name (1).mp4`). The Finish row says "the table below finishes it", and row 2 says "No second copy is made" | When the folder is gone and `total_bytes` is set, check the target first: exactly `total_bytes` bytes there means the output is in place, so mark it and run Q19 (row 2), else start over. Amend the resume table to say that row 2 applies whether or not the folder is there. Test first: a session test with the row as Q26 left it, the output at its target and no folder, which must complete without a request |
| R8-2 | minor, for @security | `media/workdir.rs:115-127` (`open`), `184-212` (`scan`) | `open` refuses a root that is not a real folder, but takes a track folder `v` or `a` that already exists without looking at what it is. `scan` then lists it with `read_dir`, which follows a junction, and deletes Sluice-named `NNNNNN.tmp` and `.seg` files in the junction's target. `remove` already skips track folders that are not real folders | Step 9 rates it. Suggested: `open` checks each track folder with `symlink_metadata` and fails with `NotADirectory` when it is not a real folder, so the start fails with a disk error and nothing outside the work folder is touched (R3) |
| R8-3 | minor | `media/mux.rs:159-164` | When FFmpeg cannot start because the work folder's path is too long for a process's working folder (about 258 characters), the download fails as `ffmpeg_missing`, which sends the user looking for FFmpeg | Accept as a known limitation: the save folder's path has to be very long. Step 14 documents it |
| R8-4 | minor | `extension/src/background.ts:137` (`onResponseStarted`) | A manifest fetched by a page's service worker arrives with `tabId` -1 and is never listed. This is C2's design, not a bug | Step 14: one line in the README's capture section |
| R8-5 | minor | `media/plan.rs` (`lone_playlist_media`) | A lone fMP4 media playlist cannot tell its media, so the probe and the row leave `media` out and the window and popup say "Stream" for a video with sound (T16, T17 screenshots) | Accept: "unknown media" is the designed answer when the parts cannot tell (C13). Reading the init section to tell would add a request per probe |
| R8-6 | minor | `media/session.rs:704-727` (`complete`) | A `.ts` output waits for the antivirus scan (up to about 11 s, measured in T10) while its row stays active with every part done | Accept for this flow. A "Scanning" state would be a change to the protocol's statuses, which a later flow can take up |

Routed: R8-2 to @security (Step 9). Nothing routed to @performance: the fetcher's pool, the probe's limits and the append's 1 MiB buffer were each measured or bounded in Step 7.

**Pre-existing, outside this change:** none found.

## Step 9 — Security Audit (@security), 2026-12-04

Run inline, alongside Step 8. Surfaces checked: what a hostile page can put in front of the user (the popup), what a hostile server can make Sluice do (manifests, parts, redirects, FFmpeg's inputs), what the browser can ask of the app (the pipe), and what Sluice keeps (logs, storage).

**Held up:**

- **Protected content stays refused.** Every key method but NONE and any `ContentProtection` refuse the stream before any part request (unit tests in T4, T5, T6; the session test that counts requests; the release live check, where the server saw no request for `key.bin` or any segment of the AES-128 and live playlists). No key is fetched and nothing is decrypted; `dash-mpd-core` carries no decryption code.
- **The popup** draws with `textContent` only (`popup-page.ts`, `make`). No `innerHTML`, `eval` or `new Function` anywhere in `extension/src`. Page titles and addresses are data.
- **Popup messages** are taken from the extension's own pages only (`sender.id`), read strictly (`popupMessage`), and an offer is built from the stored entry and the tab, never from the message.
- **The pipe:** at most 2 probes per connection, 1 to 20 items each, every address through `check_url` and every referrer checked, the existing rate limit and frame cap.
- **Requests:** every redirect hop passes `check_url` (R2), part bytes past a stated length or range fail and are never written, manifests stop at 16 MiB, and a track at 100,000 parts.
- **FFmpeg** reads only local files: relative names in the work folder, `-protocol_whitelist file` and a named demuxer per input, no shell, `CREATE_NO_WINDOW`, and a kill-on-close job.
- **Names:** titles and addresses pass `sanitize` (including the bidi and format characters of the transfer engine's audit); the work folder's name derives from the sanitized name, and part files are numbered.
- **Logs** hold hosts and counts, never an address, title or file name (tests in T10 and T11; both live runs searched the logs).
- **The probe** writes nothing to the store or the disk (test `the_probe_never_writes_to_the_store_or_the_disk`).

**approval_status:** changes_required (V9-1).

**vulnerabilities:**

| # | Severity | Where | Problem | Decision |
| --- | --- | --- | --- | --- |
| V9-1 | low | `media/workdir.rs:121-126` (`open`), `scan` | R8-2, rated: a junction or link put at `v` or `a` inside a stream's work folder makes the next start list the junction's target and delete Sluice-named `NNNNNN.tmp` and `.seg` files there. Putting it there needs write access to the user's download folder, but R3 says Sluice never touches a file it may not own | Fix in the Step 7 rework, test first: `open` fails with `NotADirectory` for a track folder that is not a real folder, and the start fails as a disk error with nothing outside the work folder touched |
| V9-2 | low, accepted | `media/fetcher.rs:633-637` (`Limit::most`) | A part answered without a length and without a range is read to the end of its body, so a server that never ends one part can fill the disk | Accepted: the same as a file of unknown size, which the transfer engine accepts. The window shows the bytes growing, and pause or remove stops it |
| V9-3 | info, accepted | manifests | A manifest can point its parts at any http or https host, including addresses on the local network, which Sluice then asks for with GET (no cookies, no body) once the user presses Download | Accepted: the same model as a file offer, which can name any address too (the transfer engine's R2 checks schemes and credentials, not ranges). Nothing is sent but the request line and the stream's headers |

## Step 7 rework (R8-1, V9-1), 2026-12-04

Both fixes were written test first, and each test was seen to fail for the reason it names before the code changed.

| # | Test (RED first) | Fix |
| --- | --- | --- |
| R8-1 | `media_session.rs`, `an_output_in_place_completes_when_its_work_folder_is_gone`: a row as Q26 left it, its output at the target and no work folder. Before the fix the start fetched the stream again | `session.rs` (`later_start`): when the folder is gone, `output_in_place` (the target holds exactly `total_bytes` bytes) completes the row through the usual `complete` (mark, Q19); otherwise the stream starts over. The same helper decides the case with a folder and no output. The database design's resume table now says that row 2 applies with or without the folder |
| V9-1 | `workdir.rs`, `a_track_folder_that_is_a_junction_is_refused`: a junction at `v` whose target holds `000000.seg` and `000001.tmp`. Before the fix `open` returned the folder (the panic was the `unwrap_err` on `Ok`) | `workdir.rs` (`open`): the root and every track folder that already exists are checked with `symlink_metadata`, and one that is not a real folder fails with `NotADirectory`. `later_start` turns that into a disk error, so nothing at the junction's target is listed or deleted. The resume table has a row for it |
| (gap) | `workdir.rs`, `a_work_folder_that_is_a_junction_is_refused`: the root check had no test of its own; the V3 mutant (no root check) survived the `workdir` tests until this was added | none needed: it tests the existing root check |

**Mutants** (`scratchpad/rework-mutants.json`, nine, all caught): R1 never completes when the folder is gone; R2 completes unless the size is wrong (so `None` completes); R3 ignores the size; R4 starts over before Q26; R5 completes a lost output; V1 and V4 follow links (`metadata`); V2 skips the track-folder check; V3 skips the root check.

**Checks:** `cargo test --workspace -- --include-ignored` 513 passed, 0 failed (510 plus the three tests above); `cargo fmt --check`, native clippy (all targets) and wasm clippy clean.

## Step 10 — Testing (@tester), 2026-12-04

Run inline, after the Step 7 rework for R8-1 and V9-1. The tests of Steps 7 and the rework already covered the happy paths and the designed refusals, so this step went after what a hostile page or server controls and no test fed in: the numbers and the size of a manifest, and lines the parsers might drop. A throwaway exploration (`crates/engine/tests/zz_explore.rs`, deleted afterwards) fed both parsers hostile input. No input made either panic, and the DASH layout's arithmetic held (checked additions, a zero timescale refused, huge repeats and template widths refused). It found two real problems.

**Findings:**

| # | Severity | Where | Problem | Decision |
| --- | --- | --- | --- | --- |
| T10-1 | major | `media/hls.rs`, `media/dash.rs` (`parse`), `media/probe.rs`, `media/session.rs` | The parsers spend memory on every line and element, whatever its kind, and the part limit applies only after parsing. Inside the 16 MiB manifest limit, measured in release: a playlist of the shortest segments peaked at 1.7 GB (2.7 s of CPU), 100,000 segments padded with unknown tags at 1.8 GB, a master of 524,287 variants at 472 MB, 441,500 DASH representations at 1.1 GB, `<AdaptationSet/>` repeated at 2.2 GB and `<Period/>` repeated at 3.0 GB. A probe reads 6 documents at once, a connection runs 2 probes, and parsing ran on the async threads. So a page listing a dozen such manifests could take Sluice past 10 GB when the user opens the popup, and Rust aborts on out-of-memory | Fixed in the Step 7 rework below |
| T10-2 | major | `media/hls.rs` | `m3u8-rs` drops a line it cannot read without a word: an `#EXT-X-BYTERANGE` (`-1@0`, a length past `u64`, `abc`, nothing), an `#EXT-X-MAP` (a bad range, no `URI`, nothing), and a segment whose address is not UTF-8. Sluice would then fetch a segment whole instead of its range, lose an fMP4 track's init section, or leave a segment out, and report a broken output as completed | Fixed in the Step 7 rework below |
| T10-3 | none (the check, not Sluice) | `scripts/live/browser-e2e.mjs` | Re-running the browser check found three weaknesses of the check itself. The page's clip did not play when Edge took its window for covered (`"page":"hidden"`). A DevTools call to a popup that had closed waited for ever, so one run hung and its clean-up never ran (Sluice, Edge, the file server and the registration were put back by hand, by process id and through Sluice's own pipe). And the popup sometimes closed after the first Download | The script now starts Edge without occlusion tracking (as automation does), ends DevTools calls when their target closes or after 15 s, reports a closed popup as such, and traces which process holds the focus around the first Download. The trace showed that Sluice's start takes no focus: the popups that closed were closed by activity outside Sluice (the owner was using another browser). The download was added in every run either way |

### Step 7 rework (T10-1, T10-2)

Each test below was seen to fail for the reason it names before the fix (the three parser tests panicked at their `refusal` helper's `unwrap_err`, because the parsers accepted the input); the gate's test came with `gated` itself, as a missing item, and its mutants prove it.

| # | Test | Fix |
| --- | --- | --- |
| T10-1 | `hls::tests::a_playlist_over_400000_lines_is_refused_before_it_is_parsed` (400,000 fit, one more is refused in under 500 ms); `dash::tests::a_manifest_over_150000_elements_is_refused_before_it_is_parsed` (150,000 fit, end tags, comments and the declaration do not count) | `hls::MAX_LINES` (400,000 line breaks: four lines for each part at the default part limit) and `dash::MAX_ELEMENTS` (150,000 element starts: one per part and room for the rest), checked before the parser sees the body. The worst case per document falls from 1.7-3.0 GB to a few hundred MB |
| T10-1 | `media::tests::manifests_are_parsed_one_at_a_time_off_the_async_thread`: a one-thread runtime goes on while a parse runs; five parses never overlap, one of them abandoned by its caller mid-parse; a parser that panics gives `The manifest cannot be read` and lets the gate go. One test, so that no other test holds the shared gate while it counts | `media::gated`: every manifest is parsed on a blocking thread, one at a time in the whole engine, the gate held until the parse ends. `hls::read` and `dash::read` go through it, and the probe and the download session call only those |
| T10-2 | `hls::tests::a_range_or_init_section_the_parser_drops_is_refused`: four broken range lines, four broken map lines, an address that is not UTF-8; a map after the last segment, a lower-case tag (not a tag under RFC 8216) and an indented tag change nothing | `hls::nothing_dropped` reads the text as `keyed` does: each segment that a range or map line came before must have kept it, and the text's segment count must be the parser's. New messages: `The playlist has an init section Sluice cannot read`, `The playlist has a line Sluice cannot read` |
| both | `media_session.rs`, `unreadable_or_oversized_manifests_fail_before_any_segment_request` (five hostile manifests: no part requested, no work folder); `media_probe.rs`, `hostile_manifests_get_their_problem_and_a_good_stream_still_answers` (seven items: four line floods, a period flood and a dropped range get their problem, and the good stream its 8 s, within 3 s) | none: they hold the fixes through the engine |

**Mutants:** 28, all caught. In `hls.rs`: no line limit, the limit off by one, the drops never checked, a dropped map or range accepted, the tags never reset, the counts not compared, only maps with a `URI` first, lines not trimmed. In `dash.rs`: no element limit, the limit off by one, end tags, comments or the declaration counted. In `mod.rs`: the gate let go when the caller stops waiting, two parses at once, the parse on the async thread, a panic passed on, another message for it. Through the engine: no line limit, no element limit, the drops never checked and the counts not compared, for a download and for a probe. One mutant (two parses at once) first survived: the old one-at-a-time test ran beside another test that held the shared gate, so the two tests were merged into one.

### Step 10 output

- `unit_tests_added`: `hls::tests::a_playlist_over_400000_lines_is_refused_before_it_is_parsed`, `hls::tests::a_range_or_init_section_the_parser_drops_is_refused`, `dash::tests::a_manifest_over_150000_elements_is_refused_before_it_is_parsed`, `media::tests::manifests_are_parsed_one_at_a_time_off_the_async_thread`; and from the rework of Steps 8 and 9, `workdir::tests::a_track_folder_that_is_a_junction_is_refused` and `a_work_folder_that_is_a_junction_is_refused`
- `component_tests_added`: none. The window and the popup did not change in this step; their component tests are T14's and T15's
- `integration_tests_added`: `media_session.rs` `unreadable_or_oversized_manifests_fail_before_any_segment_request`, `media_probe.rs` `hostile_manifests_get_their_problem_and_a_good_stream_still_answers`, and from the rework, `media_session.rs` `an_output_in_place_completes_when_its_work_folder_is_gone`
- `e2e_tests_added`: no new journey; T17's journey in `browser-e2e.mjs` gained: the clip's state on failure, Edge started without occlusion tracking, DevTools calls that end when their target closes or after 15 s, the popup's result read through one helper that reports a closed popup, and a trace of which process holds the focus around the first Download
- `error_paths_covered`: a playlist over 400,000 lines; a manifest over 150,000 elements; dropped `#EXT-X-BYTERANGE` lines (4 forms); dropped `#EXT-X-MAP` lines (4 forms); a dropped segment (an address that is not UTF-8); a parse whose caller gave up; a parser panic; the same refusals through a download (no part requested, no work folder) and through a probe (the other items still answered); and from the rework, an output in place with its work folder gone, and a junction at a track folder or at the work folder
- `openapi_spec_validated`: false. There is no HTTP API (Step 11)
- `coverage_pct`: not measured. Installing the coverage tools was declined in the transfer-engine flow, and no number is invented
- `all_tests_passing`: true. `cargo test --workspace -- --include-ignored` 519 passed, 0 failed; `cargo fmt --check`, native clippy (all targets) and wasm clippy clean; `npm run check` clean and `npm test` 54 of 54
- `live_verification`: passed. Release binaries built that day (`sluice.exe` 12:39). `scripts\live\run.ps1 -Build release`: every check passed (23 of 23 on the browser path, 33 of 33 in the window, and every file, stream and log check). `browser-e2e.mjs release`: 32 of 32 in runs 9, 10 and 11 in a row, after the script's three fixes (T10-3)
- `live_evidence`: `.claude/evidence/media-capture/step10/live-run.md` (the release run, redacted), `step10/window.png` (the window with the three stream outputs complete and the two refusals failed), `step10/browser-e2e.md` (all eleven browser runs and what each showed, then run 11), `step10/t17-popup-sluice-closed.png`, `step10/t17-popup-details.png` (quality and length for the master and the DASH manifest, the refusals without Download)

## Steps 8 and 9 re-check (@reviewer, @security), 2026-12-04

Run inline on the rework: `media/session.rs` (`later_start`, `output_in_place`), `media/workdir.rs` (`open`), `media/hls.rs` (`MAX_LINES`, `nothing_dropped`, `read`), `media/dash.rs` (`MAX_ELEMENTS`, `element_starts`, `read`), `media/mod.rs` (`gated`), the call sites in `media/probe.rs` and `media/session.rs`, and `scripts/live/browser-e2e.mjs`.

### Step 8 re-check

- **R8-1:** resolved. The output in place completes with or without the work folder (test `an_output_in_place_completes_when_its_work_folder_is_gone`, mutants R1-R5), and the database design's resume table says so.
- **R8-2:** resolved as V9-1 (below).
- **R8-3 to R8-6:** accepted as decided in Step 8. R8-3 (a too-long path reported as `ffmpeg_missing`) and R8-4 (a service worker's manifests are not listed) go into the README in Step 14.
- **Notes on the rework:**
  - `output_in_place` reads the target with `fs::metadata`, which follows a link. This is the rule the folder-present case had before the rework, and the rule of R8-9 for files; unchanged.
  - `nothing_dropped` converts the body to text a second time, as `keyed` does. It is bounded by `MAX_LINES`; whether to share the one conversion is for Step 13.
  - The gate is one static for the process, so engines in one process share it (the tests do). That is the intent: what it bounds is the process's memory.
  - A media playlist with a dropped line is now refused as unreadable even when it is also protected or live. Nothing is fetched either way, and the protected and live refusals still come first for every playlist the parser reads whole.

**approval_status:** approved. No new issue.

### Step 9 re-check

- **V9-1:** resolved. `WorkDir::open` checks the work folder and each existing track folder with `symlink_metadata`, and a link or junction fails as `NotADirectory`, so the start fails as a disk error with nothing at the other end listed or deleted (tests for a junction at `v` and at the work folder; mutants V1-V4).
- **Missed by Step 9, found by Step 10:** T10-1 (a hostile page could exhaust Sluice's memory through the popup's probe) is an availability problem this audit should have rated; T10-2 (outputs broken without a word) is an integrity one. Both are fixed and tested (Step 10).
- **The T10-1 fix, tried as an attacker:**
  - The line bound counts `\n` only. A body with CR line endings alone is one line to the parser, which then finds no segment (measured), so it is no way around the bound.
  - One line with millions of attributes stays inside the line bound. Measured in release with a 16 MiB line: `#EXT-X-STREAM-INF` 220 MB at the peak (0.85 s), `#EXT-X-DATERANGE` 357 MB (1.4 s), `#EXT-X-MEDIA` 219 MB (0.89 s).

| # | Severity | Where | Problem | Decision |
| --- | --- | --- | --- | --- |
| V9-4 | low, accepted | `media/hls.rs` (`parse`) | A playlist's attribute lists are parsed into maps, so a single 16 MiB line costs up to about 360 MB while it is parsed | Accepted: bounded per document, and the gate parses one document at a time, so the worst case does not multiply. A further limit would refuse nothing the existing ones do not already bound |

- **The browser check's new focus trace** reads only the name of the process whose window has the focus, to tell a popup that another window closed. It reads nothing else of the desktop.

**approval_status:** approved.

## Step 11 — API documentation (kamis-scribe)

The scribe brought `.claude/specs/api/media-capture.md` up to what was built. It edited only that file, and only by inserting (745 to 845 lines):

- **25 "As built (2026-12-04)" notes**, each citing its row in this plan: the refinements made while building, the Step 7 rework (R8-1, V9-1) and the Step 7 rework (T10-1, T10-2). Pure internals and test scripts got no note.
- **"## Names checked against the code (2026-12-04)"**: 43 rows, one per name in "Names the code uses", each with `path:line`. No name is missing from the code. Five interface types (`StreamView`, `DownloadView.stream`, `ProgressTick.parts_*`, `Settings.ffmpeg_path`, `SettingsPatch.ffmpeg_path`) are not mirrored in `extension/src/protocol.ts`, correctly: they are not browser messages.
- **Message check**: 20 of the 22 strings in the message table are in the code, allowing for numbers written from limits. The two `protected` rows are one string in the code (`media/mod.rs`, `protected()`), as recorded in "C7 message, T6". The note after the table says so. The table itself was left as designed.

Checked in this session, not taken from the report:

- 16 of the 43 citations were opened (protocol, engine, extension, app). Each line holds the name it is cited for.
- The protected-message note is at line 80 and quotes the code's string exactly.
- No CR, no control characters, ends with a newline, no profile path.

Left alone, noted for Step 14: the spec's example `media_info` reply for the protected DASH item still shows `"quality": "1080p"` and the old DRM text. An answer-table note says the code leaves both out. R8-3 and R8-4 are not in the refinement tables, so they go into the README's limits in Step 14.

**Fields:**

- `openapi_spec_created`, `spec_is_valid_openapi3`, `postman_generated_from_spec` and `swagger_ui_wired`: false. There is no HTTP API: the surfaces are native messaging, Tauri commands and events, and the engine API, all in the Markdown spec.
- `all_endpoints_documented`: true. `probe_media` and `media_info`, the two extension messages and the changed offer are in the spec, and every name is checked against the code.
- `validation_passed`: true for the names and messages checks above. They are not an OpenAPI validation.

## Step 12 — Accessibility review (@accessibility-specialist)

Audited in this session against WCAG 2.1 AA: the UI this feature added or changed. That is the toolbar popup (`extension/popup.html`, `src/popup-page.ts`, `src/popup.ts`, `popup.css`) and the window's stream rows (`app/ui/src/components/download_list.rs`, `app/ui/styles/app.css`). The FFmpeg path has no control in the window, so there is no form to audit. Each finding was made test-first: the live check was written, seen RED for the reason below, then the fix made it GREEN.

| # | Severity | Where | The barrier | Fix |
| --- | --- | --- | --- | --- |
| A12-1 | major | popup, Download button | After a press the button became `disabled`, which drops the keyboard focus to the page (RED: the focus was on `BODY`). A keyboard or screen-reader user lost their place in the list after each download (2.4.3) | The button is only marked `aria-disabled="true"`, so it keeps the focus and says it is unavailable. `onListClick` ignores a button so marked, and `popup.css` styles it like a disabled one |
| A12-2 | major | popup, a stream's playlist summary | Every redraw rebuilds the list, and the focus came back only to Download buttons. A redraw (a probe answer, or the page loading more) dropped a focused `<summary>` to `BODY` (2.4.3) | `draw()` gives the focus back to the same control by tag and row address: a Download button or a playlist summary |
| A12-3 | major | window, status cell of a failed row | Why a download failed (for example `FFmpeg is needed…` or `This stream is protected…`) was only in the cell's `title`. A tooltip on a cell that cannot take the focus never reaches a keyboard or touch user, and screen readers read it unreliably (1.3.1, 2.1.1) | The reason is visible text, `.row-detail`, under the status. It wraps, since the table's cells do not. It inherits the row's colour, at 6.1:1 or better in the light theme and 7.0:1 in the dark one |
| A12-4 | minor | window, name cell | The kind label touched the name, so the text read `clip.mp4Video stream`, and a screen reader may say it as one word | A space before the label, with the label's margin halved so the gap looks the same |
| A12-5 | minor, accepted | popup, `#notice` | The notice is a `role="status"` region that is `display: none` while idle. So "Getting details…" may not be announced when it appears, and nothing is said when the probe ends | Accepted: a probe usually ends within a second, the notice is read in order when present, and download results have their own region, which is always present |
| A12-6 | minor, accepted | popup label and window name cell | The full address is only in `title` | Accepted: the label or name identifies the row, and the address is extra. The window's cell has done this since the transfer engine |

Checked and passing, with nothing to fix:

- **Semantics.** Native `button`, `details` and `summary`, and one `h1`. The popup sets `lang`, and `dir` from `@@bidi_dir`. The window's table has `th scope="col"` and a hidden name for the actions column.
- **Accessible names.** Each Download button is named `Download <label>`, so the visible text comes first (2.5.3). The progress bar is named for its file. The parts text (`3 of 12 parts`) is visible text.
- **Colour is never the only signal.** Errors and results are words, and the colour adds to them.
- **Contrast, computed from the CSS values:**
  - Popup, light theme: text 4.5:1 or better throughout; muted 7.6, error 6.6, ok 5.7, and the button 6.7.
  - Popup, dark theme: muted 7.0, error 9.1, the button 5.2, and the focus ring 3.4 (non-text, at least 3).
  - Window detail text: 6.0 to 7.0 in both themes.
  - A disabled or `aria-disabled` button at 60 % opacity is an inactive control, which 1.4.3 exempts.

Noticed, but not accessibility: the window shows the text for an error code, not Sluice's own message. So `unsupported_stream` reads "Sluice cannot download this stream." without the reason, which the popup shows. This is a follow-up idea, recorded in `docs/Enhancements.md` at the end of the flow.

### Tests and verification

- `scripts/live/browser-e2e.mjs` has three new checks:
  - After Download, the focus stays on the pressed button, which is marked `aria-disabled`.
  - Pressing it again sends nothing.
  - A redraw keeps the focus on a stream's playlist summary. To draw one, the check writes a variant into the tab's list the way the background does.
- `scripts/live/ui-check.mjs` now reads the failure reason from the visible `.row-detail`, not from `title`, and requires the name cell to read `<file> Video stream`.
- RED before the fixes: `run.ps1` 31/33 and `browser-e2e` 33/35, each failing for the reasons in the table.
- GREEN after the fixes:
  - `npm run check` passed, `npm test` 54/54, and `npm run build` passed.
  - `cargo fmt --check` and the wasm clippy were clean.
  - The release build passed.
  - `run.ps1 -Build release`: 23/23 and 33/33.
  - `browser-e2e`: 35/35. One earlier run reached 34/35: it hit the Step 10 popup flake (T10-3, another program holding the focus), while the three new checks passed.
- The "sends nothing" check passed before the fix too, because `disabled` blocked the click. It was proven by a mutant: with the `aria-disabled` guard removed from `onListClick`, it failed with `Sending to Sluice…`, and a third file arrived.
- Evidence is in `.claude/evidence/media-capture/step12/`:
  - `live-runs.md`: the runs table and both transcripts;
  - `window.png`: a failed row with its reason under "Failed", and the spaced kind labels;
  - the popup screenshots `t17-popup-sluice-closed.png` and `t17-popup-details.png`.

### Step 12 output

- `issues`: A12-1 to A12-6 above. A12-1 to A12-4 are fixed; A12-5 and A12-6 are minor and accepted.
- `compliance_level`: WCAG 2.1 AA for the media-capture UI after the fixes, as audited by code reading and the live checks. No screen-reader session was run; the two accepted minor items are listed.
- `approval_status`: approved.

## Step 13 — Refactoring (@refactor)

One change, drawn from the Step 10 rework. It changes no behaviour.

- **`crates/engine/src/media/hls.rs`.** `parse` turns the body into text once (`String::from_utf8_lossy`) and hands the same text to `keyed` and `nothing_dropped`, which now take `&str`. Before, each converted the body itself.
  - The two checks that read the lines themselves can no longer read different texts.
  - A body that is not UTF-8 is copied once, not twice, under the 16 MiB manifest cap.
  - Nothing else calls either function.
- **Considered and left as they are:**
  - The line count before parsing stays on bytes, because it must run before any conversion.
  - `browser-e2e.mjs` is long, but each section is one scenario, and splitting it would move the cleanup out of the `finally` that guards it.

**Verification:**
- The HLS unit tests were 13/13 before the change and 13/13 after it.
- `cargo fmt --check` was clean, and so was `cargo clippy --workspace --all-targets -- -D warnings`.
- `cargo test --workspace -- --include-ignored` gave 519 passed and 0 failed across 20 suites.
- No new mutants: the change moves a conversion and changes no rule. The Step 10 mutants of both checks still apply to the same lines.
- The release build of Step 12 came before this change. The installer build in the deployment flow builds from the current source.

### Step 13 output

- `files_modified`: `crates/engine/src/media/hls.rs`.
- `improvements`: one text conversion shared by `keyed` and `nothing_dropped`. That gives one source of truth for the line checks and one copy fewer for a non-UTF-8 body.

## Step 14 — Documentation (@docs)

- **`README.md`:**
  - The status line names media capture, and the plans line links all three plans.
  - Install step 1 adds FFmpeg (optional, `winget install --id Gyan.FFmpeg -e`): what it is for and what happens without it.
  - The new step 9, "Capture video and audio from a page", covers:
    - granting access, and what the badge counts (the C3 limits);
    - the popup and Download, and the window's stream rows;
    - the choice of the highest quality with the main audio (C6), and pause and resume;
    - what is refused: protected streams, live streams, and manifests over the limits;
    - the known limits R8-4 (a service worker's manifests are not listed) and R8-3 (a path over about 258 characters reports `ffmpeg_missing`).
  - The diagram gains the stream path, and the layout row names stream downloads.
  - "Not in this version" now says that live and protected streams are not recorded.
  - The commands table and a new paragraph cover `browser-e2e.mjs`: what it drives, its throwaway profile and temporary registration, the two Edge flags against occlusion, and the focus caveat from Step 10 (T10-3).
  - Privacy: the per-tab list lives in session storage, and probes log counts only.
- **`docs/Change-Log.md`:** entries 10 to 13. 10 is the scope add, 11 is C7 (refuse every encrypted and live stream), 12 is FFmpeg discovery and running, and 13 is the review rework. The summary counts are updated.
- **`.claude/specs/api/media-capture.md`:** updated in Step 11 (the "As built" notes and the names checked against the code).

Each claim in the new README text was checked against the code or the spec:
- the button text "Allow on all sites";
- `MIN_VIDEO_BYTES` and `MIN_AUDIO_BYTES`;
- C6;
- the output table and `ffmpeg_missing`;
- the 16 MiB, 400,000-line and 150,000-element limits;
- migration 3's columns;
- that the window listens to `downloads:changed` only, so "no live progress" still holds.

### Step 14 output

- `files_updated`: `README.md`, `docs/Change-Log.md`, and `.claude/specs/api/media-capture.md` (Step 11).
- `summary`: the README explains how to capture video and audio, what is refused and why, the FFmpeg dependency, the known limits and the browser check. The change log records the feature, its two policy decisions and the review rework.
