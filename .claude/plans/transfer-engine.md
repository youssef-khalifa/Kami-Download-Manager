# Transfer engine (backend-feature)

**Flow:** backend-feature · **Slug:** transfer-engine · **Started:** 2026-11-27

**Goal:** Sluice downloads real files over http and https, quickly and safely:

- several connections with dynamic splitting
- resume that survives pauses, restarts and power loss
- honest retries, a shared speed limit and the Main queue
- a finished file that is checked, never overwrites anything, and is marked as coming from the internet

**Inputs:**

- Onboarding plan [onboarding-sluice.md](onboarding-sluice.md): the security requirements R1-R7 and the Low follow-ups L1-L5 in Step 7.
- API spec [../specs/api/onboarding-sluice.md](../specs/api/onboarding-sluice.md): commands and events marked "later: download feature".
- DB spec [../specs/db/onboarding-sluice.md](../specs/db/onboarding-sluice.md): queries Q6, Q7, Q9-Q11 and the status meanings.
- Teardown [../specs/teardown/internet-download-manager-teardown.md](../specs/teardown/internet-download-manager-teardown.md): what IDM does (E1-E45, I1-I12) and its gaps (W1-W12). This is the clean-room input; no decompiled code is used.
- Spike [download-manager-successor-approach.md](download-manager-successor-approach.md): "Version 1 scope", item 1.

## Step 1 — Pre-plan clarification (2026-11-27)

No questions were put to the owner. They delegated every choice ("just dont ask me for anything else just do whatever is best"), so each decision below is the recommendation, recorded with its reason. They can still overturn any of them.

### Facts gathered first

- **Schema** (migration 1) already has:
  - `downloads.final_url`, `resumable`, `etag`, `last_modified`, `content_type`, `expected_sha256`, `attempts`, `error_code` and `error_message`
  - `segments (download_id, idx, start_offset, end_offset, received)`, whose rows are `[start, end)` with `received` contiguous bytes; a null end means the size is unknown
  - `queues.max_active` (default 3)

  Nothing in the transfer path uses them yet.
- **Statuses** (DB spec): `queued` waits for a slot. `active` covers connecting, transferring, checking and saving. `paused` means stopped by the user, the schedule or a restart. `failed` means retries are exhausted. Fine-grained phases are runtime state only.
- **Settings already present:**
  - `max_connections` (8, from 1 to 32)
  - `max_connections_per_host` (8)
  - `speed_limit_bps` (0 = off, otherwise at least 16 KiB/s)
  - `notify_on_complete`
- **API spec, "later: download feature":**
  - `start_download` and `pause_download` (take a `DownloadRef`, return a `DownloadView`, can fail with `not_found` or `conflict`)
  - `open_file`, `show_in_folder` and `probe_url`
  - the event `downloads:progress` (`[ProgressTick { id, received_bytes, total_bytes?, speed_bps, eta_secs? }]`, at most 4 per second)
  - the error codes `network` and `http_status`
- **HTTP client** (`crates/engine/src/http.rs`): reqwest 0.13 with rustls and the operating system's certificate verifier, HTTP/1.1 and HTTP/2, at most 10 redirects, 15 s connect timeout, 30 s read timeout. Nothing uses it yet.
- **What the teardown says IDM does:**
  - The connection limit is 8 by default, with a hard cap of 32 (E2, E3).
  - Connections ramp up by doubling (E4).
  - The segment with the most bytes missing is split in half (E6, E8).
  - Requests use open-ended ranges, without `If-Range` (E12, E13).
  - 429 and 503 are a generic error, and `Retry-After` is ignored (E22).
  - Each chunk goes to its own file, assembled at the end (E26, E28).
  - The limiter sleeps the thread (E30).
  - There is no Mark-of-the-Web and no checksum support (E43).
  - Prompts interrupt unattended downloads (E17).

### Decisions

| # | Question | Decision | Why |
| --- | --- | --- | --- |
| B1 | What is in this flow? | **In:** <br>• http(s) transfers end to end: the first request, one or many connections, resume after a pause and after a restart, retries, limits <br>• completion checks, the Main queue running <br>• the commands `start_download` and `pause_download`, the event `downloads:progress`, new error codes <br>• keeping the PC awake <br>**Out:** <br>• window controls (interface flow) <br>• schedules and extra queues (queue flow) <br>• taking over browser downloads and cookies (capture flow) <br>• `open_file`, `show_in_folder` and `probe_url`, which move to the interface flow that calls them <br>• FTP, HTTP authentication, custom proxies, media | This is the smallest slice that downloads real files correctly. The window already shows status and progress through `downloads:changed`, so nothing in the interface has to change |
| B2 | Does anything start a queued download before the queue flow exists? | Yes: the **Main queue always runs**, with `max_active` from its row (3). `now` starts at once, outside the slot count. `paused` waits for `start_download` | The DB spec defines `queued` as "waits for a slot". Start and stop times belong to the queue flow |
| B3 | HTTP/1.1 or HTTP/2 for transfers? | **HTTP/1.1 keep-alive connections, one per active segment**, from a pool. HTTP/2 is not used for transfers in version 1 | HTTP/2 carries every segment over one TCP connection, which cancels the speed-up from several connections. This deviates from the spike's "HTTP/1.1 and HTTP/2" |
| B4 | Which kind of ranges? | **Bounded ranges, requested piece by piece on the same connection.** <br>• The first request is `bytes=0-<piece-1>`. <br>• Piece size adapts to about 2 s of data, between 1 and 32 MiB. <br>• `Accept-Encoding: identity`. <br>• A 200 answer to the first ranged request means no range support: one connection streams the whole body | The server never sends bytes into a socket that is being closed (W1), and connections are reused. One round trip learns both the size and range support |
| B5 | How is a download split? | **Dynamic halving** (I2). <br>• Whenever a connection slot is free, the unfinished segment with the most bytes left is cut at the middle of what remains after its owner's piece in flight. <br>• New segments are at least 1 MiB. <br>• Budget = min(`max_connections`, free slots for the host, bytes left / 1 MiB). <br>• Ramp after the first 206: double every 500 ms. <br>• No racing duplicates in version 1 | IDM's rule works, resized for today's links; racing copies add complexity before there is evidence they are needed |
| B6 | How is resume checked? | **`If-Range` on every ranged request after the first**, with the strong ETag, else Last-Modified. <br>• A 200 to `If-Range`, or a changed size or validator in the first answer of a resume, means the file changed. <br>• Then the part file is discarded and the download restarts from byte 0 automatically, with a log line. <br>• Without validators, size and content type are compared | This closes W3, and needs no prompt (W10). The partial data of a changed file is useless |
| B7 | Which failures are retried, and how long? | **Retried per piece:** network errors, timeouts, 408, 429, 500, 502, 503 and 504. <br>• Exponential back-off with full jitter: 1 s base, 60 s cap. <br>• `Retry-After` is honoured, given in seconds or as a date, capped at 10 minutes. <br>• **Failure:** any other 4xx or 5xx (`http_status`), or 10 consecutive failures without a new byte. <br>• 416 on a resume restarts from 0 | W5. The teardown found no `Retry-After` support and no retry setting (E22, E45) |
| B8 | Which limits? | <br>• **Per host:** `max_connections_per_host` across all downloads, enforced with a semaphore per host. A 429 or 503 stops new connections to that host for that download. <br>• **Speed:** `speed_limit_bps` is one token bucket shared by all downloads (0 = off), applied as data is read. <br>• Per-download limits come later | W9. The settings already exist |
| B9 | How is the file written? | **One `<name>.sluice-part` per download.** <br>• It is marked sparse, sized to the total when the total is known, and written with positioned writes from the connection tasks. <br>• There is no assembly pass. <br>• Before starting, free space must cover the bytes still missing, otherwise `disk_full` | W6. Without the sparse flag, NTFS zero-fills every gap before a far write |
| B10 | How is progress made crash-safe? | **Checkpoint** every 5 s, and on pause, split and completion. <br>• Each checkpoint flushes the part file to disk (`sync_data`). <br>• Then it writes the segments' progress and `received_bytes` in one transaction, so recorded progress never runs ahead of flushed data | Resume survives a power loss. IDM can lose up to about 40 s of buffered data (I6) |
| B11 | What happens at completion? | <br>1. Final flush. <br>2. SHA-256 over the file when `expected_sha256` is set. A mismatch sets `failed` with `checksum_mismatch`, and the part file is kept. <br>3. Rename the part file to the target **without replacing**: if that name was taken meanwhile, use the next free one. <br>4. Save through `IAttachmentExecute`: antivirus scan plus Mark-of-the-Web (ZoneId 3, HostUrl and ReferrerUrl without credentials). If that API fails, write the zone stream directly. A file blocked or removed by the antivirus sets `failed` with `blocked`. <br>5. `completed` | R1, R3, W4 and W11 |
| B12 | Can the server's name replace the one chosen at add time? | Yes, when the name is not locked. <br>• Migration 2 adds `name_locked`, true when the user or the browser chose the name. <br>• If unlocked, the first answer renames before any byte is written: Content-Disposition (`filename*` first, then `filename`), else the last path segment of the final URL. <br>• Either name always goes through `filename::sanitize` and `unique_name` | R4. Context-menu offers send only the link, and `download.php?id=3` is a poor name |
| B13 | What does the app get? | <br>• **Commands:** `start_download` (starts at once, whatever the slots, from `queued`, `paused` or `failed`) and `pause_download` (from `queued` or `active`). <br>• **Event** `downloads:progress`: one batch for all active downloads, at most 4 per second. <br>• Row changes still go through `downloads:changed`: status at once, progress at each checkpoint. <br>• **New codes:** `network` and `http_status` (from the spec), plus `disk_full`, `checksum_mismatch` and `blocked` | As specified for the download feature. The existing window shows progress without changes |
| B14 | Keep the PC awake? | Yes. While any download is active, Windows is asked not to sleep (system required; the display may still turn off) | IDM baseline (E44): a sleeping PC drops every connection |
| B15 | What do requests carry? | <br>• The download's stored User-Agent (the browser's, for offers) or Sluice's, and its Referer. <br>• No cookies in this flow (capture flow, R7). <br>• The system proxy (reqwest `system-proxy`). <br>• TLS through rustls with the OS verifier, with no exceptions | Servers often check User-Agent and Referer. W7 |
| B16 | How is it tested? | <br>• **Engine integration tests** against an in-process test HTTP server (hyper) with switchable faults: no ranges, a drop mid-piece, 503 with `Retry-After`, a changed ETag, Content-Disposition, a redirect, slow and stalled answers. <br>• **The live check gains** a local file server and a real download through the app, which checks the file's hash and its `Zone.Identifier` stream | The tests are deterministic and run offline; the live check proves the whole path |
| B17 | Where does the code go? | <br>• The transfer machinery goes in `sluice-engine`, as new modules. <br>• The Windows calls (sparse flag, rename without replace, free space, `IAttachmentExecute`, keep-awake) go in one small engine module, the only place `unsafe` is allowed. <br>• The app wires the commands and events | ADR 0001: the engine has no interface dependency. `unsafe` stays fenced, as in `sluice-ipc::security` |

Step 1 output:

- `questions_asked` false: the owner delegated.
- `answers_received` true: the standing delegation.
- `ambiguities_resolved` true: B1-B17.

## Step 2 — Plan

### How it works

The engine gains seven parts. Each part is a unit with one job, and the first two have no I/O at all.

1. **Segment map** (`transfer/segments.rs`, pure)
   - Holds a download's ranges `[start, end)` and the bytes received in each.
   - Applies the split rule (B5) and computes the connection budget.
   - Says when the download is complete.
   - No I/O, so every rule is unit-tested directly.
2. **Request policy** (`transfer/request.rs`, pure)
   - Builds each request's headers: Range, If-Range, User-Agent, Referer, `Accept-Encoding: identity`.
   - Classifies each answer:
     - piece accepted (206 with a matching Content-Range)
     - no range support (200)
     - file changed
     - retry after a delay (from `Retry-After` or back-off with jitter)
     - fatal (`http_status`)
   - Parses Content-Disposition (`disposition.rs`, R4).
3. **Shared limits** (`limits.rs`)
   - One token bucket for `speed_limit_bps`.
   - One semaphore per host for `max_connections_per_host` (B8).
   - Both are shared by every transfer and updated when the settings change.
4. **Part file** (`transfer/part_file.rs`)
   - Opens `<name>.sluice-part`, sets it sparse, and sets its length when the total is known.
   - Writes are positioned writes.
   - `sync_data` on request.
   - Writes run on one writer thread per transfer, fed by a bounded channel (D3), so the async connections never block on the disk.
5. **Transfer** (`transfer/mod.rs`, one task per active download)
   - **First request** `bytes=0-<piece-1>`. It learns the size, range support and validators.
   - **Rename**, if the name is unlocked (B12).
   - **Free-space check.**
   - **Ramp up** connections (`transfer/worker.rs`).
   - **Checkpoint** every 5 s (B10).
   - **On cancel** (pause, remove, shutdown): checkpoint and stop.
   - **At the end**, run the finish pipeline (`transfer/finish.rs`: SHA-256, rename without replace, `IAttachmentExecute` or the zone stream).
6. **Worker** (one per connection)
   - Loops over pieces of its segment on one keep-alive HTTP/1.1 connection: waits for tokens, writes through the part file, retries with back-off.
   - When its segment is done, it asks the transfer for a split, or ends.
7. **Scheduler** (`scheduler.rs`, one actor task)
   - Decides what runs:
     - every `queued` download outside a queue (`now`), at once
     - the Main queue in order, up to `max_active` (Q6, Q7)
     - whatever `start_download` names
   - Reacts to add, start, pause, remove, settings changes, transfer endings and shutdown.
   - Holds the keep-awake guard while anything is active (B14).
   - Feeds the 250 ms progress ticker (`transfer/progress.rs`: speed over a 2 s window, ETA).

**Windows calls** live in `platform.rs`, the only module with `#[allow(unsafe_code)]`. Each call has a SAFETY comment and a test:

- the sparse flag (`FSCTL_SET_SPARSE`)
- rename without replace (`MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`)
- free space (`GetDiskFreeSpaceExW`)
- `IAttachmentExecute::Save` on its own single-threaded COM apartment, with the zone-stream fallback
- keep-awake (`SetThreadExecutionState` on a dedicated thread)

**Engine API additions:**

- `start(id)` and `pause(id)` return the updated `Download`.
- `remove` stops a running transfer before deleting.
- `shutdown()` checkpoints everything and returns active downloads to `queued` (D1).
- `subscribe` also carries `EngineEvent::Progress(Vec<ProgressTick>)`.
- `EngineConfig` gains `TransferConfig`: timings and sizes with production defaults, which tests shrink.

**App:**

- the commands `start_download` and `pause_download`, plus their capability permissions
- the `downloads:progress` event
- the engine is shut down (3 s budget) when the app exits

**Interface and extension:** strings for the 5 new error codes only.

### Phases

| Phase | Cycle | One line | Ends when |
| --- | --- | --- | --- |
| P1 Discovery | 1 | Decisions, plan and task breakdown | This file holds Steps 1-4 |
| P2 Design | 2 | Contracts: commands, event, engine API, error codes; migration 2 and the new queries | `.claude/specs/api/transfer-engine.md` and `.claude/specs/db/transfer-engine.md` written |
| P3 Build | 3 | The seven parts, `platform.rs`, the app wiring and the test server, test-first, in the task order of Step 4 | `cargo test --workspace` and both clippy runs pass, and the app downloads a real file |
| P4 Quality | 4 | Review, security audit, tests at the edges, documentation, and the live check with a real download | Every check run fresh and recorded; handoff deleted |

### Files affected

Existing (verified):

- `Cargo.toml`: workspace dependencies `sha2`, `tokio-util` and `windows` (in the tree already), plus `hyper` with the server feature (tests only).
- `crates/engine/Cargo.toml`
- `crates/engine/src/lib.rs`
- `crates/engine/src/engine.rs`
- `crates/engine/src/error.rs`
- `crates/engine/src/http.rs`
- `crates/engine/src/model.rs`
- `crates/engine/src/filename.rs`
- `crates/engine/src/store/mod.rs`
- `crates/engine/src/store/migrate.rs`
- `crates/protocol/src/error.rs`
- `crates/protocol/src/ui.rs`
- `app/src-tauri/src/commands.rs`
- `app/src-tauri/src/main.rs`
- `app/src-tauri/src/events.rs`
- `app/src-tauri/src/dto.rs`
- `app/src-tauri/capabilities/main.json`
- `app/ui/src/i18n.rs`
- `extension/_locales/en/messages.json`
- `extension/src/protocol.ts`
- `scripts/live/browser-sim.mjs`
- `scripts/live/run.ps1`
- `README.md`

New:

- `crates/engine/src/store/sql/0002_name_locked.sql`
- `crates/engine/src/scheduler.rs`
- `crates/engine/src/limits.rs`
- `crates/engine/src/disposition.rs`
- `crates/engine/src/platform.rs`
- `crates/engine/src/transfer/mod.rs`
- `crates/engine/src/transfer/segments.rs`
- `crates/engine/src/transfer/request.rs`
- `crates/engine/src/transfer/worker.rs`
- `crates/engine/src/transfer/part_file.rs`
- `crates/engine/src/transfer/finish.rs`
- `crates/engine/src/transfer/progress.rs`
- `crates/engine/tests/support/mod.rs` (the test HTTP server)
- `crates/engine/tests/transfer.rs`
- `scripts/live/file-server.mjs`
- `.claude/specs/api/transfer-engine.md`
- `.claude/specs/db/transfer-engine.md`

No breaking change: every existing command, event and message keeps its shape. `DownloadView` gains nothing in this flow.

### Decision points (for Step 3)

| # | Options | Recommendation |
| --- | --- | --- |
| D1 | What a clean quit does to active downloads: **a** return them to `queued`, so the next start continues them in order (a crash still leaves them `paused` through Q14) · **b** `paused`, so the user restarts each one | **a.** Quitting and reopening, or a reboot with "start with Windows", should not strand half-done downloads. After a crash nothing restarts by itself, which prevents a crash loop |
| D2 | Windows API crate for the engine: **a** `windows` 0.62 (already compiled for Tauri; has COM) · **b** `windows-sys` plus a hand-written `IAttachmentExecute` vtable | **a.** It is safe COM with no new compile, and plain functions come from the same crate |
| D3 | Where disk writes run: **a** one writer thread per transfer, fed by a bounded channel · **b** `spawn_blocking` per write | **a.** Ordered flushes for checkpoints, and back-pressure when the disk is slow, without starving the shared blocking pool |
| D4 | Test HTTP server: **a** hyper in-process, written for the tests · **b** `wiremock` or `axum` | **a.** Byte-level faults (drop after N bytes, stall, lying Content-Range) need direct control; hyper is already in the tree |
| D5 | `start_download` on a download in the Main queue: **a** starts at once and keeps its place in the queue (it occupies one of the queue's slots) · **b** moves it to the front of the queue | **a.** It is an explicit user action; a queue position matters only while waiting |

### Risks

| # | Risk | Early check |
| --- | --- | --- |
| K1 | `IAttachmentExecute` needs a COM apartment and may be slow (antivirus scan) | A `platform.rs` test saves a temp file and reads back its `Zone.Identifier`, before the finish pipeline is built |
| K2 | Sparse files are refused on FAT32 and exFAT (USB drives) | `set_sparse` failure is logged, and the transfer goes on without it (slower gaps); a test covers the fallback branch |
| K3 | reqwest's read timeout is per read on a streaming body; a slow drip never trips it | The worker has its own stall timer (no byte for 30 s) and a test server that drips |
| K4 | A server answers 206 with a Content-Range that does not match the request | Every 206 is checked (start, end, total). A mismatch is treated as no range support, with a restart on one connection. Covered by a server fault |
| K5 | Timing-dependent tests (ramp, back-off, checkpoints) turn flaky | Policies are pure functions of time and are unit-tested; integration tests shrink `TransferConfig` timings instead of sleeping long |
| K6 | Coverage tools (`cargo-llvm-cov`) may be declined, like `cargo-audit` was | Step 10 reports `coverage_pct` only if a tool ran, and says so otherwise |
| K7 | One SQLite connection behind a mutex serves many checkpoints | Checkpoints are one short transaction per download every 5 s. The Q9 cost is measured in a test with 8 transfers |

### Out of scope

Everything listed under "Out" in B1, plus:

- racing duplicate requests (E8)
- per-download speed limits and quotas (E32)
- HTTP/2 multiplexing for transfers
- the link-refresh ladder (E19)
- fixing an extension from the MIME type
- setting file times from Last-Modified (K6)
- completion notifications

### Plan summary

Sluice gets a transfer engine: a pure segment map and request policy, shared limits, a sparse part file written in place, and a transfer task with one keep-alive HTTP/1.1 worker per connection. It is driven by a scheduler that runs `now` downloads and the Main queue, checkpoints crash-safely, and finishes each file with a SHA-256 check, a rename that never overwrites, and an antivirus scan plus Mark-of-the-Web. The app gains `start_download`, `pause_download` and `downloads:progress`; nothing else changes shape.

Step 2 output:

- `plan`: the summary above.
- `phases`: P1-P4.
- `files_affected`: 23 existing files and 17 new ones (lists above).

## Step 3 — Post-plan clarification (2026-11-27)

The owner delegated these decisions ("just dont ask me for anything else just do whatever is best", and "continue" on 2026-11-27). Every decision point is settled as recommended and is final for Cycles 2-4:

- **D1 a:** a clean quit returns active downloads to `queued`. After a crash, Q14 still leaves them `paused`.
- **D2 a:** the `windows` 0.62 crate for every Windows call in the engine.
- **D3 a:** one writer thread per transfer, fed by a bounded channel.
- **D4 a:** an in-process hyper test server with byte-level faults.
- **D5 a:** `start_download` starts a queued download at once, and it keeps its queue place.

Nothing in B1-B17 changed; no objection is carried forward.

Step 3 output:

- `questions_asked` false: delegated.
- `answers_received` true: the delegation, reaffirmed by "continue".
- `ambiguities_resolved` true: D1-D5.

## Step 4 — Task breakdown

Every task is test-first:

1. Write the named tests and watch them fail for the stated reason.
2. Write the smallest code that passes.
3. Run the task's command.
4. Run `cargo clippy --workspace --exclude sluice-ui --all-targets -- -D warnings` (from PowerShell, with `$env:USERPROFILE\.cargo\bin` on PATH).

Timings and sizes come from `TransferConfig`, never from literals in the code: piece size 1-32 MiB, minimum segment 1 MiB, checkpoint every 5 s, ramp every 500 ms, stall after 30 s, back-off 1 s base and 60 s cap, `Retry-After` cap 10 minutes, 10 failures, progress every 250 ms. Tests shrink these values.

**Do not run `scripts/live/run.ps1` between T10 and T14.** Its offers point at example.org and the user's Downloads folder until T14 moves them to a local server and a throwaway folder.

| Task | What | Files | Depends on | Complexity |
| --- | --- | --- | --- | --- |
| T1 | Contracts: error codes `network`, `http_status`, `disk_full`, `checksum_mismatch`, `blocked`; commands `start_download` and `pause_download` in `command::ALL`; event `downloads:progress`; `ProgressTick`; strings for the new codes | `crates/protocol/src/error.rs`, `crates/protocol/src/ui.rs`, `app/ui/src/i18n.rs`, `extension/_locales/en/messages.json`, `extension/src/protocol.ts` | none | low |
| T2 | Migration 2 (`name_locked`) and the store queries of the DB design: Q6, Q7, Q9 (a checkpoint, which also records splits), Q10 and Q15-Q22 | `crates/engine/src/store/sql/0002_name_locked.sql` (new), `crates/engine/src/store/migrate.rs`, `crates/engine/src/store/mod.rs`, `crates/engine/src/model.rs`, `crates/engine/src/engine.rs`, `crates/engine/tests/store.rs` | T1 | medium |
| T3 | Segment map: split rule, budget, completion, conversion to and from stored rows | `crates/engine/src/transfer/segments.rs` (new), `crates/engine/src/transfer/mod.rs` (new, module list only) | none | medium |
| T4 | Request policy: headers, answer classification, Content-Range check, `Retry-After`, back-off with jitter, piece size | `crates/engine/src/transfer/request.rs` (new) | none | medium |
| T5 | Content-Disposition (`filename*` per RFC 8187, then `filename`), the server-name rule (B12), and name limits counted in UTF-16 units (R4: `sanitize` counts `char`s today, so a 200-emoji name is 400 units, past NTFS's 255) | `crates/engine/src/disposition.rs` (new), `crates/engine/src/filename.rs` | none | medium |
| T6 | Shared limits: token bucket (0 = off, rate changes live) and per-host semaphores (resized live) | `crates/engine/src/limits.rs` (new) | none | medium |
| T7 | `platform.rs`: sparse flag, rename without replace, free space, `IAttachmentExecute::Save` on its own STA thread with the zone-stream fallback, keep-awake guard | `crates/engine/src/platform.rs` (new), `crates/engine/Cargo.toml`, `Cargo.toml` | none | high: unsafe FFI and COM threading; mistakes corrupt memory rather than fail a test |
| T8 | Part file: `create_new` for a fresh file and open for a resume, sparse, sized, one writer thread with a bounded channel, positioned writes, sync with acknowledgement, errors surfaced | `crates/engine/src/transfer/part_file.rs` (new) | T7 | medium |
| T9 | Test HTTP server: hyper on 127.0.0.1:0, a deterministic body, single ranges, ETag, Last-Modified, Content-Disposition, a request log, and switchable faults (no ranges, drop after N bytes, 503 with `Retry-After`, changed ETag, redirect, drip, stall, lying Content-Range) | `crates/engine/tests/support/mod.rs` (new), `crates/engine/Cargo.toml` (dev-dependencies), `Cargo.toml` | none | medium |
| T10 | Transfer and worker: first request, rename, free-space check, ramp, pieces, splits, checkpoints, cancel, change detection with restart, retries and failure, the redirect policy (R2), the byte cap (R6), the HTTP/1.1 transfer client | `crates/engine/src/transfer/mod.rs`, `crates/engine/src/transfer/worker.rs` (new), `crates/engine/src/http.rs`, `crates/engine/src/error.rs`, `crates/engine/src/engine.rs` (`TransferConfig`), `crates/engine/tests/transfer.rs` (new) | T2, T3, T4, T5, T6, T8, T9 | high: concurrent workers, splits, cancellation and checkpoints meet here |
| T11 | Finish pipeline: final sync, SHA-256 when expected, rename without replace (next free name), `IAttachmentExecute` or the zone stream, `completed`, or `failed` with `checksum_mismatch` or `blocked` | `crates/engine/src/transfer/finish.rs` (new), `crates/engine/tests/transfer.rs` | T7, T10 | medium |
| T12 | Scheduler and engine API: `now` at once, the Main queue up to `max_active`, `start`, `pause`, `remove` (stop first, then R5), `shutdown` (D1), settings to the limits, keep-awake, progress ticker with `EngineEvent::Progress`; `EngineConfig` gains `transfer` and `runtime`; `EngineError` gains `WrongStatus` and `Stopped` | `crates/engine/src/scheduler.rs` (new), `crates/engine/src/transfer/progress.rs` (new), `crates/engine/src/engine.rs`, `crates/engine/src/error.rs`, `crates/engine/src/lib.rs`, `crates/engine/tests/engine.rs`, and the `EngineConfig` call sites in `app/src-tauri/src/main.rs` and `app/src-tauri/src/pipe.rs` (test) | T6, T10, T11 | high: one state machine across concurrent transfers and stored statuses |
| T13 | App wiring: the two commands and their permissions, `downloads:progress`, engine shutdown on exit (3 s) | `app/src-tauri/src/commands.rs`, `app/src-tauri/src/main.rs`, `app/src-tauri/src/events.rs`, `app/src-tauri/src/dto.rs`, `app/src-tauri/capabilities/main.json` | T1, T12 | medium |
| T14 | Live check with a real download: `SLUICE_DOWNLOAD_DIR` (app only, default download folder for a fresh data folder); a local range-capable file server; every offer points at it; `run.ps1` waits for completion, compares SHA-256, reads `Zone.Identifier` and checks no `.sluice-part` is left | `scripts/live/file-server.mjs` (new), `scripts/live/browser-sim.mjs`, `scripts/live/ui-check.mjs`, `scripts/live/run.ps1`, `app/src-tauri/src/main.rs`, `README.md` | T13 | medium |

### Done when (the tests each task writes first)

#### T1. Contracts

- `ErrorCode` spelling round-trip includes the 5 new codes.
- `command::ALL` lists 9 commands.
- `ProgressTick` serialises as specified (`total_bytes` and `eta_secs` omitted when unknown).
- `error_text` covers every code (the UI crate's exhaustive match compiles).
- `npm run check` passes with the new `ErrorCode` union.

#### T2. Migration 2 and store queries

- `migrations_apply_once` sees version 2.
- A version-1 database upgrades with `name_locked = 1` on every existing row.
- An added download is locked exactly when a usable name hint was given.
- `next_queued` follows queue position, then id.
- `count_active` counts only `active` rows of that queue.
- `checkpoint` writes segments and `received_bytes` in one transaction, and a failed write leaves both unchanged.
- A checkpoint after a split shrinks one row and inserts one. A segment list that overlaps, or leaves the file's bounds, is refused before anything is written.
- `reset_progress` deletes the segments and zeroes the counters.
- `requeue_active` turns `active` into `queued`.
- `queued_outside_queues` returns only queued rows with no queue, oldest first.
- `set_status` changes a row only from the listed statuses. To `active`, it clears the error, and clears `attempts` when coming from `failed`.
- `complete` deletes the segments, leaves the queue and sets `total_bytes` to `received_bytes`.
- `target_taken_by_other` ignores the row itself and completed rows.
- `other_rows_with_target` ignores the row itself.

#### T3. Segment map

- An unknown size gives one open segment.
- A split takes the segment with the most bytes left, and cuts after its owner's piece in flight.
- No split leaves a segment under the minimum.
- Budget = min(max connections, free host slots, remaining / minimum segment).
- Completion requires full coverage.
- Stored rows load back, and overlapping or out-of-bounds rows are refused.

#### T4. Request policy

- Ranges are bounded and inclusive.
- `If-Range` uses a strong ETag, else Last-Modified, and is never sent with a weak ETag.
- 206 with a matching Content-Range is accepted.
- A mismatched start, end or total is refused (K4).
- 200 means no range support.
- 408, 429, 500, 502, 503 and 504 are retryable; other 4xx and 5xx are fatal.
- 416 on a resume means restart. On the first request it means an empty file (`bytes */0`), or else no range support.
- The Referer is sent whole to its own origin, as its origin only to other origins, and never from https to http.
- `Retry-After` is parsed as seconds and as a date, and capped.
- Back-off with full jitter stays within [0, min(cap, base·2^n)] for a seeded generator.
- Piece size follows speed within its bounds.

#### T5. Content-Disposition

- The RFC 6266 examples parse.
- `filename*` (UTF-8 and ISO-8859-1) beats `filename`.
- Quoted strings with escapes and semicolons parse.
- Path components and U+202E are removed through `sanitize`.
- An unusable value falls back to the final URL's name, and a locked name is never replaced.
- 200 emoji plus `.txt` keep 98 emoji and `.txt` (196 + 4 = 200 UTF-16 units).
- `a` plus 200 emoji with no extension keeps 99 emoji (199 units) rather than splitting the 100th.
- The extension limit (16) counts UTF-16 units too.

#### T6. Shared limits

These tests run on paused tokio time.

- An unlimited bucket never waits.
- A bucket set to 1 MiB/s delivers about 1 MiB per second to two consumers together.
- A rate change applies to the next acquire.
- The host cap blocks the ninth connection, and frees a slot on drop.
- Lowering the cap does not cut connections already open.

#### T7. platform.rs

- `set_sparse` sets `FILE_ATTRIBUTE_SPARSE_FILE`.
- `rename_no_replace` fails with "already exists" and leaves both files untouched.
- `free_space` is above 0 for the temp folder.
- `attachment_save` leaves a `Zone.Identifier` with `ZoneId=3` and the host URL.
- The zone-stream fallback writes the same content.
- The keep-awake guard can be taken and released twice.

#### T8. Part file

- Out-of-order positioned writes give the expected bytes.
- `sync` returns only after earlier writes.
- A fresh part file refuses to overwrite an existing one (`create_new`).
- A resume opens the existing file.
- A write error comes back as an `io` error, not a panic.

#### T9. Test HTTP server

- Its own tests: a full body; a range; a 416 past the end; and each fault doing what it says.
- The request log records method, Range, If-Range, User-Agent and Referer.

#### T10. Transfer and worker

All of these run against the T9 server.

- A no-range server is downloaded on one connection.
- A sized file on 8 connections has identical bytes, and the server saw at most 8 at once.
- A pause halfway, then a start, ends with identical bytes; later requests carry `If-Range` and begin at the checkpoint.
- A drop mid-piece is retried.
- A 503 with `Retry-After: 1` waits at least that long.
- A changed ETag on resume restarts from 0 and completes with the new content.
- Content-Disposition renames an unlocked download and leaves a locked one alone.
- A redirect is followed and stored as `final_url`.
- A redirect to `ftp:`, or to an address with credentials, fails (R2).
- An eleventh redirect fails (R2).
- Requests carry the stored User-Agent and Referer, and never a Cookie header (B15, R7).
- After a 429 or 503, no new connection opens to that host until the wait is over (B8).
- A stalled connection is abandoned after the stall time and retried.
- A lying Content-Range falls back to one connection.
- More bytes than announced fail with `http_status` and never reach the disk (R6).
- Too little free space fails with `disk_full` before any byte is written.
- An empty file (416 with `bytes */0`) completes with 0 bytes.
- A part file already on disk at a fresh start is left alone, and the download takes the next free name (R3).

#### T11. Finish pipeline

- A matching SHA-256 completes; a mismatch fails with `checksum_mismatch` and keeps the part file.
- A target created meanwhile gives `name (1).ext`, and the existing file is untouched.
- The finished file has `Zone.Identifier` with `ZoneId=3`.
- `completed_at` is set, and the row leaves its queue.

#### T12. Scheduler and engine API

- 4 queued downloads with `max_active` 3: 3 run, and the 4th starts when one completes.
- `now` starts beyond the 3.
- `pause` gives `paused` with segments saved.
- `start` works from `paused`, `failed` (error and attempts cleared) and `queued`.
- `start` on an active download returns it unchanged. `start` on a completed one, and `pause` on a completed or failed one, fail with `conflict`.
- After `shutdown`, `start` and `pause` fail with `app_unavailable`.
- `remove` during a transfer stops it, then deletes the part file and the row.
- `remove` with `delete_file` keeps a completed file that another row also points at (R5).
- `shutdown` leaves no `active` rows, and the next open continues them (D1).
- Progress events arrive at most 4 per second while active, and stop when idle.
- A settings change of `speed_limit_bps` or of the connection caps reaches running transfers.
- The keep-awake guard is held while any transfer runs and released when none does (B14).

#### T13. App wiring

- The commands map engine errors through `CommandError`.
- `downloads:progress` carries the ticks.
- The capability lists `allow-start-download` and `allow-pause-download`.
- `cargo test -p sluice` passes.
- `cargo tauri build --no-bundle` succeeds.

#### T14. Live check with a real download

- `run.ps1 -Build release` downloads a 64 MiB file from the local server through the browser path, and a second one through the window form.
- SHA-256 matches the server's.
- `Zone.Identifier` holds `ZoneId=3`.
- No `.sluice-part` is left.
- The user's Downloads folder is never touched (the path is printed and checked).
- Every earlier check still passes.

### Dependencies

`T1: []`, `T2: [T1]`, `T3: []`, `T4: []`, `T5: []`, `T6: []`, `T7: []`, `T8: [T7]`, `T9: []`, `T10: [T2, T3, T4, T5, T6, T8, T9]`, `T11: [T7, T10]`, `T12: [T6, T10, T11]`, `T13: [T1, T12]`, `T14: [T13]`.

### Parallel groups

- **G1:** T1, T3, T4, T5, T6, T7, T9. No mutual dependency; pure logic or isolated modules.
- **G2:** T2 (after T1) and T8 (after T7).
- **G3 onwards, in order:** T10, T11, T12, T13, T14.

### Complexity estimates

- `low`: T1.
- `medium`: T2, T3, T4, T5, T6, T8, T9, T11, T13, T14.
- `high`, with the reasons in the table: T7, T10, T12.

Step 4 output:

- `tasks`: T1-T14.
- `dependencies`: the map above.
- `complexity_estimates`: the list above.
- `parallel_tasks`: G1 and G2.
