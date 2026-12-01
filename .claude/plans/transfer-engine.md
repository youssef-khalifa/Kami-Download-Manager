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

## Step 7 — Implementation (done 2026-11-28)

Cycle 3. T1-T11 are done; T12-T14 remain. This section becomes the Step 7 output (`files_modified`, `tests_added`, `summary`) when T14 ends. It exists so that a cut-off session loses nothing.

### State on 2026-11-28

- `cargo test -p sluice-engine`: lib 64, engine 7, server 17, store 18, transfer 20. All pass.
- `cargo clippy --workspace --exclude sluice-ui --all-targets -- -D warnings` and `cargo fmt --all --check` are clean.
- Not yet run in Cycle 3: `cargo test --workspace`, wasm clippy for the UI, `npm run check` and `npm test` in `extension/`.

### Deviations from the plan, with the reason

T1-T9:

- New test file `crates/protocol/tests/extension_mirror.rs`: it checks that the extension's `ErrorCode` list mirrors the Rust one.
- T2 also changed `error.rs` (`WrongStatus`, and `Inconsistent` for a rule between rows about to break) and `tests/engine.rs`.
- `SegmentRow` and `FirstAnswer` live in `model.rs`, where `Download` is.
- Q9 replaces the segment rows instead of upserting them, so a split never leaves a stale row.
- `check_segments` is `pub(crate)`: the store and the segment map share it.
- The test server is written by hand on Tokio TCP instead of hyper (D4). A correct server library refuses to send more bytes than it announced, and the R6 test needs exactly that. It also has its own pacing and `Resource::zeros` for huge sizes.
- `request.rs` has its own HTTP-date parser for `Retry-After` and `If-Range`, so no date crate is added.
- `MAX_NAME_CHARS` became `MAX_NAME_UNITS`, because names are counted in UTF-16 units (R4).
- `Asked.conditional` was dropped: whether `If-Range` goes out follows from the validator alone.
- An opening 206 whose Content-Range total is `*` counts as no range support.
- `platform.rs`:
  - Paths go through `canonicalize` into the `\?\` form.
  - A file that is gone after a clean scan counts as `Blocked`.
  - It has its own `io_error`, which turns HRESULTs back into OS codes and keeps no COM error object.
- Part file: the sparse call is injected, so the K2 fallback (no sparse files) has a test.

T10-T11:

- `TransferConfig` lives in `transfer/mod.rs`, not `engine.rs`, next to the code that reads it.
- T10 and T11 were built in one round, because the finish pipeline is the end of a transfer.
- A file that changed restarts with a fresh ranged opening request instead of reusing the 200 body. There is one path for fresh starts.
- The connection budget rounds down (`remaining / min_segment`) where the plan says "rounded up". So no connection is left with less than a minimum segment.
- The server's in-flight measure counts requests, not sockets. The hyper-util pool can open spare idle sockets.
- Loopback addresses bypass every proxy, as browsers do (two clients: `transfer_client(.., proxy)` and `is_loopback`).
- After a 429 or 503 the connection leaves. The ramp cap drops to the running count and does not grow while the host is held (B8).
- A download that cannot resume restarts from byte 0 after a failure (`Stop::Lost`). New bytes reset the failure count only for resumable downloads, so a non-resumable one cannot loop forever.
- A changed file restarts at most 3 times (`MAX_RESTARTS`), then fails with `kept_changing`.
- The final checkpoint comes before close, checksum and rename.
- The free-space check runs on a fresh start only.
- The wait for response headers is bounded by `stall_window`.
- `PartFile::close` takes `&self`.
- `blocking` is generic over the error type. `http::build_client` was replaced by `transfer_client` and `is_loopback`.
- Attachment Services runs on one long-lived STA thread (`platform::Service`) that saves files in turn. A new apartment per save, on threads that came and went, made SHELL32 end the test process with 0xC0000409 in 9 of 10 runs. With the single thread it was 0 of 12, and a probe confirmed that all 20 saves of the suite went through the service with no fallback. Saves of files that finish together now wait for each other's antivirus scan. This adds the `windows` features `Win32_Security` and `Win32_System_Threading`.

### Tests added so far

- protocol: the 5 new codes, `command::ALL` with 9 commands, `ProgressTick`, and `extension_mirror.rs`
- store (`tests/store.rs`): migration 2 and Q6-Q22, 18 tests in the file
- lib unit tests, 64 in all:
  - segments, request, disposition and limits: 32
  - platform: 9, including concurrent saves
  - part_file: 6
  - failure: 3
  - http: 2
- `tests/server.rs`: 17
- `tests/transfer.rs`: 20

T12 (done 2026-11-28; engine 19, store 19 and lib 69 tests passing; 8 repeated runs of the engine and transfer suites had no failure and no crash):

- The scheduler (`scheduler.rs`) is one actor task. Commands come in on a channel with one-shot replies, and the transfers run in a `JoinSet` inside it. Every status change outside a transfer happens there, in order.
- `remove` goes through the scheduler: stop first, then delete (R5). So a row being removed is never restarted. It works after `shutdown` too.
- `pause` of an active download replies once the transfer has stopped and the row is `paused`. Commands for a download whose transfer is stopping wait and then run in order. So pause, start, pause in quick succession ends paused.
- `start` is refused from the moment `shutdown` begins. `pause` is refused only once it has finished, so a pause asked while quitting stays `paused` rather than being requeued.
- At shutdown each stopped transfer's row is requeued on its own, with its event. Q21 then catches any row still `active`.
- New query Q23 `Store::queue_max_active`, served by the `queues` primary key. The DB design had no query for a queue's `max_active`.
- New `Engine::keeping_awake()`. B14 needs a test, and the system-wide power state also counts other processes. The interface can show it too.
- A transfer task that panics leaves its row `failed` with an internal error, not `active` for good.
- An engine dropped without `shutdown` stops its transfers. Their rows stay `active`, and Q14 pauses them at the next open, as after a crash.
- `remove_file_if_present` moved from `engine.rs` to `scheduler.rs`.
- No test reaches the internet any more:
  - The older engine tests use the local test server, or a paused start.
  - The pipe tests offer `http://127.0.0.1:9/...`, a closed port.
- `events.rs` already forwards `downloads:progress`. That is T13's, but the app does not compile without it.
- Tests added in `tests/engine.rs`:
  - the Main queue runs 3 at a time, and `now` starts beyond them
  - `start` runs a queued download at once and it keeps its queue place
  - start and pause refuse what the status does not allow; `start` from `failed` clears the error and attempts
  - pause saves the segments, and start resumes with `If-Range`
  - `remove` during a transfer
  - R5 on remove
  - shutdown requeues, start and pause are refused afterwards, and the next open continues (D1)
  - progress ticks while active and stops when idle
  - the speed limit, the connection limit and the per-host limit reach a running transfer
  - keep-awake (B14)
- Other tests added: the `progress.rs` unit tests (5), and in `tests/store.rs` "a queue says how many of its downloads may run".
- Mutation checks all turned red: settings not applied, queue limit raised by 10, keep-awake never released, the R5 check off, shutdown pausing instead of requeueing.

T13 (done 2026-11-28; app 14 tests passing, clippy clean; `cargo tauri build --no-bundle` runs in T14 with the release build):

- `start_download` and `pause_download` in `commands.rs`, registered in `generate_handler!`, and granted in `capabilities/main.json`.
- New test: every command in `command::ALL` is granted to the main window. It was red for `allow-start-download` before the grant.
- `events.rs`: the mapping from engine event to interface event is now a pure function, `interface_event`, so `downloads:progress` has a test. A lagged receiver still sends `resync`, because a lag can drop `downloads:changed` events too.
- New test: `WrongStatus` and `Stopped` reach the interface as `conflict` (with `field: "id"`) and `app_unavailable`.
- On `RunEvent::Exit`, `stop_transfers` calls `engine.shutdown()` with a 3 s budget (`block_on` plus `timeout`). It does nothing when `setup` ended before managing the state.

T14 (done 2026-11-28; `run.ps1 -Build release` exit 0, every check passing):

- `SLUICE_DOWNLOAD_DIR` is read in `main()` and passed through `Startup`. The pure `default_download_dir(chosen, data_dir)` treats an empty value as unset. Two app tests were added. The chosen-folder test was red against a stub that ignored the value. The empty-value mutant (filter removed) failed `an_empty_choice_is_no_choice`.
- `scripts/live/file-server.mjs` (new) serves three generated files on 127.0.0.1 only: two 64 MiB (browser offer, window form) and one 256 KiB with the U+202E name.
  - It honours one byte range and `If-Range` (ETag or date); a stale validator gets 200 and the whole file. It answers 416 with `bytes */size`, and ignores an invalid range.
  - One token bucket caps the total rate (16 MiB/s by default), so `--quit` in the browser check interrupts a running transfer. Slots may fall 50 ms behind the clock. Without that, Windows' coarse timers cut the rate to a fifth: 5.2 s instead of 1.0 s for 64 MiB.
  - It writes a manifest (address, saved name, size, SHA-256, how it is added, referrer) and serves `/stats`.
  - A scratch test (not committed) passed 15 of 15: whole file, HEAD, ranges, If-Range by ETag and date, stale If-Range, suffix, 416, an invalid range, 404, two halves joined to the SHA-256, the cap across connections, and the stats.
- Deviation: `ZoneId` is compared with the zone Windows gives the server's address (`[System.Security.Policy.Zone]::CreateFromUrl`), not a fixed 3. On this machine 127.0.0.1 is Internet (3); `localhost` is Intranet (1), so the server uses 127.0.0.1. On a machine with other zone settings the check still matches what Attachment Services must write. `HostUrl`, and `ReferrerUrl` for the offer with a referrer, are checked too.
- `browser-sim.mjs` and `ui-check.mjs` take the manifest; no address in the live scripts points outside the machine any more. `ui-check.mjs` waits until every file shows `completed` (timeout: 60 s plus four times the transfer time at the cap). It also checks that the form's download was seen `active` first.
- `run.ps1` checks, in order:
  - the file server starts;
  - the browser path, then the window;
  - `--quit` closes the app;
  - each file's size and SHA-256, and its Mark of the Web;
  - the download folder holds exactly the three files, with no `.sluice-part`;
  - the user's Downloads folder got none of the check's names (before and after, only those names are looked up);
  - the server's counts (INFO);
  - the logs, whose leak pattern now includes `127.0.0.1:`.
- README: the status line no longer says nothing is transferred; the live check paragraph; `SLUICE_DOWNLOAD_DIR` in the variables table.
- `ui-check.mjs` fix: the first live run failed one check, "the window title is Sluice", because the window opens on `about:blank` before it loads the interface in the same target. The script read the title from the first target it listed. It now waits for a target that is not `about:blank` and reads `document.title` once the interface has rendered. Every other check of that run passed, and the second run passed all of them.
- Live results of the passing run (release build):
  - browser path 10 of 10; window 14 of 14; `--quit` exit 0 twice;
  - three files with the served size and SHA-256, each marked `ZoneId=3` with `HostUrl`, and `ReferrerUrl` for the offer;
  - no part file left; the user's Downloads folder untouched; no address or file name in the logs.
  - The quit in the browser path stopped download 1 after 1 MiB (first run's log: `transfer stopped id=1 received=1048576`). The next start resumed it: 36 of the server's 37 requests asked for a range, 32 of them with If-Range.
- Release builds: `cargo tauri build --no-bundle` (T13's last criterion) and `cargo build --release -p sluice-host`, both exit 0.

### Step 7 close (2026-11-28)

- `cargo test --workspace`: exit 0, 215 tests:
  - app 16, engine lib 69, engine 19, server 17, store 19, transfer 20;
  - host 8, ipc 5 + 4, protocol 31 + 2, ui 5.
- `cargo clippy --workspace --exclude sluice-ui --all-targets -- -D warnings`, `cargo clippy -p sluice-ui --target wasm32-unknown-unknown -- -D warnings` and `cargo fmt --all --check`: exit 0.
- `extension`: `npm run check` exit 0, `npm test` 13 of 13.

### Step 7 output

**files_modified** (on disk, T1-T14):

- protocol and its mirrors (T1):
  - `crates/protocol/src/error.rs`, `crates/protocol/src/ui.rs`
  - `crates/protocol/tests/extension_mirror.rs` (new)
  - `app/ui/src/i18n.rs`
  - `extension/_locales/en/messages.json`, `extension/src/protocol.ts`
- store (T2):
  - `crates/engine/src/store/sql/0002_name_locked.sql` (new)
  - `crates/engine/src/store/migrate.rs`, `crates/engine/src/store/mod.rs`, `crates/engine/src/model.rs`
- engine:
  - `crates/engine/src/engine.rs`, `crates/engine/src/error.rs`, `crates/engine/src/lib.rs`
  - `crates/engine/src/filename.rs`, `crates/engine/src/http.rs`
  - new: `crates/engine/src/disposition.rs`, `crates/engine/src/limits.rs`, `crates/engine/src/platform.rs`, `crates/engine/src/scheduler.rs`
  - `crates/engine/Cargo.toml`, `Cargo.toml`
- transfer, all new: `crates/engine/src/transfer/` `mod.rs`, `segments.rs`, `request.rs`, `part_file.rs`, `worker.rs`, `fetch.rs`, `session.rs`, `failure.rs`, `finish.rs`, `progress.rs`
- engine tests:
  - new: `crates/engine/tests/support/mod.rs`, `crates/engine/tests/server.rs`, `crates/engine/tests/transfer.rs`
  - `crates/engine/tests/engine.rs`, `crates/engine/tests/store.rs`
- app:
  - `app/src-tauri/src/main.rs`, `app/src-tauri/src/commands.rs`, `app/src-tauri/src/events.rs`, `app/src-tauri/src/dto.rs`, `app/src-tauri/src/pipe.rs`
  - `app/src-tauri/capabilities/main.json`
- live check and docs:
  - `scripts/live/file-server.mjs` (new)
  - `scripts/live/browser-sim.mjs`, `scripts/live/ui-check.mjs`, `scripts/live/run.ps1`
  - `README.md`

**tests_added:**

- protocol: the 5 new error codes, `command::ALL` with 9 commands, `ProgressTick`, and `extension_mirror.rs` (2)
- store: migration 2 and Q6-Q23; `tests/store.rs` has 19 tests
- engine library unit tests, 69 in all:
  - segments, request, disposition and limits: 32
  - platform: 9, including 48 concurrent saves
  - part_file: 6
  - failure: 3
  - http: 2
  - progress: 5
- `tests/server.rs`: 17, the test server itself
- `tests/transfer.rs`: 20 (T10, T11)
- `tests/engine.rs`: 19, among them the 12 scheduler tests of T12
- app:
  - `every_command_is_granted_to_the_main_window`
  - `start_and_pause_refusals_keep_their_codes`
  - `a_progress_batch_goes_out_as_downloads_progress`
  - `a_removal_goes_out_as_downloads_changed`
  - `a_chosen_download_folder_wins_over_the_users_downloads`
  - `an_empty_choice_is_no_choice`
- live: the release live check, with real downloads from `file-server.mjs`

**summary:**

Sluice now transfers files, and the release build passes the live check end to end:

- Segmented HTTP/1.1 transfers resume with `If-Range`. A segment map is checkpointed to SQLite, and the bytes go to a sparse part file.
- The finish step runs the checksum, renames the file, and saves it through Attachment Services, which writes the Mark of the Web.
- A scheduler actor runs the Main queue three at a time and handles start, pause, remove (R5) and shutdown (D1). It sends progress ticks, applies setting changes live, and keeps Windows awake while transfers run.
- The app has two new commands and the progress event, and stops its transfers on exit.
- Deviations are recorded per task above. The most consequential: Attachment Services moved to a single long-lived STA thread, which ended a SHELL32 crash in 9 of 10 test runs.

## Cycle 4 — Quality (started 2026-11-28)

Owner's decisions at the start of Cycle 4:

- Step 8 runs without a pattern file. For this run the owner said "no pattern file", so the review judges against this plan, the API and DB specs, and Rust conventions.
- The public GitHub repository keeps `.claude/specs/teardown/`, by the owner's choice.

### Step 9 — Security Audit (@security), 2026-11-28

Scope: the Step 7 change. Its new attack surface is what a hostile or broken server controls: response headers, bodies, names and redirects. It also adds two new commands, and browser offers now start real transfers.

**approval_status:** approved. The only findings are Low, which never block.

**auth_coverage_confirmed:** true. Each chain was read in the code:

- Tauri:
  - `capabilities/main.json` grants the app commands to the `main` window only, with no `remote` URLs.
  - `generate_handler!` in `main.rs` registers exactly `command::ALL`, which a test checks.
  - The CSP is `script-src 'self' 'wasm-unsafe-eval'`, `connect-src 'self' ipc:`, `object-src 'none'` and `base-uri 'none'`.
  - `commands.rs` takes typed requests only (`DownloadRef { id }`) and maps every error through `CommandError`.
  - The app is single-user, so a download id cannot reach another user's data (no IDOR surface).
- Browser pipe: Step 7 changed `pipe.rs` only inside its test module (from line 323 on), so its caller check is the one audited at onboarding. What changed is the effect: an accepted offer now downloads. The offer's address and referrer are validated in `Engine::add` (`check_url` and `check_optional_url`, `engine.rs:168`).

**Requirements R1-R7, set by the onboarding audit, each checked in the code and by a test:**

| Requirement | Where it holds | Evidence |
| --- | --- | --- |
| R1 Mark of the Web through IAttachmentExecute | `finish.rs:74-90`, `platform.rs` (`attachment_save`, with `write_zone_identifier` as the fallback) | `a_finished_file_is_marked_and_leaves_its_queue`; the live check read `ZoneId=3`, `HostUrl` and `ReferrerUrl` |
| R2 a check on every redirect hop | each hop goes through `check_url` | `redirects_that_break_the_rules_fail_the_download` |
| R3 part files created with `create_new` | `part_file.rs:46` | `a_part_file_already_on_disk_is_left_alone` |
| R4 server names sanitised | `disposition.rs` `server_name`, `filename.rs` `sanitize` | the disposition and filename unit tests; `encoded_separators_and_controls_cannot_escape_the_folder` (new); the live check's U+202E name |
| R5 safe deletes | the scheduler stops a transfer before `remove_now` | `removing_a_finished_file_keeps_it_while_another_download_points_at_it`; `remove_stops_a_running_transfer...` |
| R6 a cap on bytes received | the writer refuses bytes past the announced end | `more_bytes_than_announced_fail_and_never_reach_the_disk` |
| R7 cookies only to their origin | stricter than asked: the engine sends no cookie at all | `requests_carry_the_user_agent_and_referer_and_never_a_cookie` |

**Also checked and found sound:**

- `platform::wide` NUL-terminates every string passed to Windows (`platform.rs:314-316`).
- reqwest is built without decompression features and requests send `Accept-Encoding: identity` (`fetch.rs:146`). No compression bomb can occur, and byte counts mean bytes on disk.
- Header values built from server data use `HeaderValue::from_str(..).ok()` (`fetch.rs:45`, `:173`). A hostile validator cannot panic a transfer.
- An address or referrer carrying a user name or password is refused (`validate.rs:52`, test `refuses_credentials_and_garbage`). Credentials can therefore never reach `Zone.Identifier`, the logs, or a Referer header, which `referer_for` also strips.
- Logs carry the host only. The live check's scan of the logs found no address or file name.
- Errors shown in the interface hide internal details (`command_errors_are_plain_error_bodies`).
- A huge announced size fails before any byte is written (`too_little_free_space_fails_before_any_byte_is_written`).
- Redirects stop after `max_redirects` (10), and stalled connections after `stall_window`.

**vulnerabilities:**

1. **Low.** `crates/engine/src/transfer/session.rs:469`: the free-space check runs only when the size is known.
   - Attack: a server answers without `Content-Length` and never ends its body. The download fills the drive until a write fails with `disk_full`, and the part file holds that space until the download is removed. Browsers behave the same way.
   - Fix: while an unknown-size transfer runs, check `platform::free_space` at each checkpoint, and stop with `disk_full` once free space falls below a reserve (for example 1 GiB).
2. **Low (process).** Dependency advisories were not checked: installing `cargo-audit` was declined, so no CVE scan of the locked crates exists.
   - Fix: run `cargo audit` (or `cargo deny check advisories`) once the tool is allowed.
3. **Carried over, not in this diff.** Onboarding's L4: `check_dir` accepts `\.\` and `\?\` download folders. Downloads now write there, but only the local user can set the folder. It stays owned by the settings flow.

### Step 10 — Testing (@tester), 2026-11-28 (live run pending until the Step 8 fixes are in)

The aim was to break the code, not to confirm it. The suites already covered:

- servers: empty files, lying `Content-Range`, too many bytes, stalls, 503 with `Retry-After`, redirects, cookies, changed files, checksums, name clashes
- the scheduler, one command at a time

The gaps were commands that arrive together, queue places freed by pause or remove, and numbers at the `u64` limit. Eight tests were added; all pass.

**unit_tests_added:**

- `transfer::request::tests::numbers_at_the_u64_limit_never_overflow`: a `Content-Range` at `u64::MAX - 1` parses; values past `u64::MAX` are refused; a range ending at `u64::MAX` is retried, not overflowed.
- `disposition::tests::encoded_separators_and_controls_cannot_escape_the_folder`:
  - `filename*=UTF-8''..%2F..%2Fwindows%5Csystem32%5Cevil.dll` gives `evil.dll`
  - encoded `..\..\` alone falls back to the address name
  - `%00` becomes `_`, so a NUL cannot cut the name short

**integration_tests_added** (`crates/engine/tests/engine.rs`: real scheduler, store and local server):

- `pauses_and_starts_sent_together_take_effect_in_order`: pause, start, pause, start are sent before the first is answered. The answers are paused, active, paused, active, and the file completes with every byte right.
- `a_pause_sent_with_shutdown_is_kept_and_starts_nothing_new`: three transfers run and a fourth waits. A pause sent with shutdown stays a pause at the next open (D1), and the waiting download does not start while the app is quitting.
- `a_remove_sent_with_a_pause_still_removes_the_download`
- `commands_sent_right_after_a_remove_find_nothing`: start, pause and a second remove sent with a remove all get `not_found`. No request follows, and no part file comes back.
- `pausing_or_removing_a_running_download_frees_its_queue_place`: a pause and a remove each start the next queued download; the paused one does not take its place back.
- `two_starts_sent_together_run_one_transfer`: with one connection allowed, the server never sees two requests in flight.

**error_paths_covered:** `not_found` for start, pause and remove after a remove; a `Content-Range` that overflows or ends at `u64::MAX`; percent-encoded path separators and NUL in server names; a pause racing shutdown; a remove racing a pause.

**Mutation checks** (each mutant applied and run, then restored; all 6 killed):

| Mutant | Killed by | How it failed |
| --- | --- | --- |
| M1: waiting commands run backwards | `pauses_and_starts_..._in_order` | the download ended `paused` instead of completing |
| M2: `fill` ignores shutdown | `a_pause_sent_with_shutdown_...` | the waiting download started, and completed, while quitting |
| M3: `last + 1` instead of `checked_add` | `numbers_at_the_u64_limit_never_overflow` | overflow panic at `request.rs:185` |
| M4: `start` launches even when running | `two_starts_sent_together_...` | a second transfer on the same row: `one (1).bin` and an `io` failure |
| M5a: no refill when a transfer ends | the existing `the_main_queue_runs_three_at_a_time...` | the 4th never started after a completion |
| M5b: no refill after pause or remove at all | `pausing_or_removing_..._frees_its_queue_place` | `d` stayed `queued` |

The first version of the ordering test sent pause, start, pause. That is a palindrome, so a reversed order gives the same result. It was rewritten as pause, start, pause, start, which M1 then killed. Removing only one of the refills (`ended()`, or the one in `handle()`) correctly changes nothing, because both refill the queue.

**openapi_spec_validated:** false, because there is no HTTP API (see Step 11). The API spec's names were checked against the code instead: all 9 commands and 19 error codes, 28 of 28.

**coverage_pct:** not measured. No coverage tool is installed. Installing `llvm-tools-preview` and `cargo-llvm-cov` was declined by the permission check, and no number is invented. To measure: `rustup component add llvm-tools-preview`, `cargo install cargo-llvm-cov`, then `cargo llvm-cov --workspace --exclude sluice-ui`.

### Step 11 — Swagger API Documentation (@swagger, delegated to kamis-scribe), 2026-11-28

Sluice has no HTTP API. Its surfaces are Tauri commands and events, native messaging, and the engine's Rust API, so OpenAPI, Swagger UI and Postman do not apply. The step maps to the API spec: `.claude/specs/api/transfer-engine.md` now records the code as built.

- "As built (2026-11-28)" notes were added in 8 sections: error codes, commands, status changes, the progress event, the engine API, requests, answers, and connections per download. Each note gives its reason from Step 7.
- A new section, "Names checked against the code (2026-11-28)", tables every command, event, error code and `Engine` method with its location in the code.
- The scribe's done-check was re-run in this session: every name in `command::ALL` and every `ErrorCode` wire string appears in the spec (28 of 28).
- One transcribed claim was spot-checked: the "kept changing" failure is `http_status` with the stated message (`failure.rs:128-136`).
- The only deletion was one line that was rewritten with its design text kept and the note appended.

**Fields:**

- `openapi_spec_created`: false (no HTTP API)
- `all_endpoints_documented`: true (all 9 commands in the spec, checked by grep)
- `spec_is_valid_openapi3`: false (not applicable)
- `postman_generated_from_spec`: false (not applicable)
- `swagger_ui_wired`: false (not applicable)
- `validation_passed`: true for the mapped check (names against the code, 28 of 28). No OpenAPI validator applies.

### Step 10, continued — the first live run (2026-11-28)

**live_verification:** passed (2026-11-28, release build, through `verify-live` and the `run` skill). No project skill covers launching Sluice, so the driver is the project's own `scripts\live\run.ps1 -Build release -Evidence .claude\evidence\transfer-engine`:

- Exercised: three real downloads. Two came through the browser path (native messaging to `sluice-host.exe`, which started the app), with `--quit` arriving while they were downloading. The third was added through the window's form.
- Read back from the system, not from the replies:
  - the files' SHA-256 and sizes on disk, against the server's manifest;
  - each file's `Zone.Identifier` stream: `ZoneId=3`, `HostUrl`, and `ReferrerUrl` for the offer;
  - the download folder's listing: exactly the three files, no `.sluice-part`;
  - the user's Downloads folder: untouched;
  - the window's rows as the engine's events left them: `active` then `completed`;
  - the logs: no address or file name.
- Failure paths: `ftp://` refused, both in the browser path (`unsupported_scheme`) and in the window (the error shown next to the field, which is marked `aria-invalid`). The quit interrupted the transfers, and the next start resumed them: 38 of the server's 39 requests asked for a range, 34 with If-Range.
- Clean-up: the script stopped the file server it started (by process id), quit the app, and deleted its throwaway folder. Afterwards no live-check process or folder was left.

**live_evidence:**

- `.claude/evidence/transfer-engine/live-check-release.txt`: the full transcript (exit 0, every check passing), with the user profile path written as `%USERPROFILE%`
- `.claude/evidence/transfer-engine/window.png`: the window once all three downloads were complete
  - `ui-check.zip` and `live-check.zip` at 64.0 MB and `invoice_fdp.exe` at 256.0 KB, all Complete
  - the refused `ftp://` address with its error
  - the version footer

Test-tooling change for the evidence: `ui-check.mjs` takes an optional third argument, a PNG path for a window capture through CDP `Page.captureScreenshot`. `run.ps1` gained `-Evidence <folder>` to pass it.

**Stability:** `cargo test -p sluice-engine --test engine` ran 3 times in a row: 25 of 25 each time. `cargo clippy -p sluice-engine --all-targets -- -D warnings` and `cargo fmt --all --check` exit 0.

### Step 8 — Code Review (@reviewer), 2026-11-28

Run without a pattern file, by the owner's choice. A general-purpose subagent did the review. It read the Step 7 code against B1-B17, D1-D5, T1-T14, the Step 7 deviations and both specs, and edited nothing. Each finding below was checked in this session by opening the cited lines; all 9 hold. The numbering is frozen.

**approval_status:** changes_required. R8-1 is critical, and R8-2 and R8-3 are major. Each finding is fixed test-first under "Step 8 fixes" below, and the status is set again once the fixes pass.

**issues:**

| # | Severity | Where | Finding (verified) | Decision |
| --- | --- | --- | --- | --- |
| R8-1 | critical | `request.rs:21-29` (`Answer`), `:168-196` (`piece`); `session.rs:570-574`; `worker.rs:123-128` | B6 is half built. A later 206 is checked only against the total; ETag, Last-Modified and Content-Type are never compared. Two ways to get a mixed file marked `completed`: a server with only a weak ETag (no `If-Range` goes out) that replaces the file with one of the same size; or a server that ignores `If-Range` | Fix. Every later 206 is compared with what the first answer said: ETag (weak comparison) and Last-Modified when both sides have them; Content-Type (media type only) when neither validator can be compared. A difference is `Changed`. Checking every piece, not only the first answer of a resume, also catches a file changed mid-session on a server that ignores `If-Range` |
| R8-2 | major | `finish.rs:79-85`, `platform.rs:100-112`, `:257-263` | When `Save` fails with an unexpected error, the zone-stream fallback writes `<target>:Zone.Identifier`. On NTFS that creates a missing target as an empty file, which is then marked `completed` | Fix. The fallback never creates the file (`NotFound` instead). A target that is gone counts as `blocked`. `ERROR_VIRUS_INFECTED` and `ERROR_VIRUS_DELETED` count as `blocked` |
| R8-3 | major | `session.rs:787-790`, `worker.rs:97-101` | B10 and Q11 require a checkpoint on every split; none is made. No bytes are lost, but a crash re-downloads ranges split off since the last checkpoint | Fix. A split asks for a checkpoint, and the session's loop runs it on its next turn; splits that come together share one checkpoint |
| R8-4 | minor | `session.rs:236-243` | A changed file restarts without the log line that B6 and the API status table promise | Fix: an `info!` line with the id and the restart count |
| R8-5 | minor | `session.rs:467`, `:485`; `finish.rs:62` | `TargetInUse` from `set_file_name` (an add that took the same name between the check and the update) fails the download, at the final rename after the whole file has arrived. The DB spec says the caller picks the next free name | Fix: a shared helper picks the next free name again (bounded) |
| R8-6 | minor | `part_file.rs:45-49` | `PartFile::create` leaves the new file behind when sizing it fails (a 5 GiB file on FAT32). Each later start then takes the next name, `(1)`, `(2)` and so on | Fix: delete the file when `prepare` or `spawn` fails |
| R8-7 | minor | `scheduler.rs:207-216`, `:305-308` | A `start` that arrives after the transfer stored `failed` or `completed`, but before the scheduler joined its task, gets `Ok` with that row: no restart, and no `conflict` for a completed one | Fix: when the stored row is no longer `active`, the start waits in `running.waiting` and runs once the task is joined |
| R8-8 | minor | `session.rs:531-549`, `finish.rs:22-35` | A resumable download that failed `checksum_mismatch` stores every byte as received, so `start` checks the same bytes again and fails at once, every time | Fix: `start` of a download that failed `checksum_mismatch` first resets it (Q20) and deletes the part file, so it downloads again from byte 0 |
| R8-9 | minor | `session.rs:513-516`, `:688-706` | A quit during the antivirus scan (after the rename, before Q19) leaves the row `active`. The next start finds no part file, starts over, and saves a second copy as `name (1).ext`. The DB spec's "milliseconds" window includes the scan | Fix: when the part file is gone, every stored segment is complete, and the target holds exactly the stored size, the transfer finishes with the mark and Q19 instead of downloading again. The DB spec's completion row is corrected |

### Step 7 rework — the Step 8 fixes (@coder), 2026-11-29

The owner asked for this work to go through the flow ("run it though the flow"). Fixing review findings is implementation, so it runs as Step 7 again. Steps 8 to 11 then run again on the changed code. Each fix is test-first: the test is written, seen failing for the stated reason, then the fix makes it pass.

| # | Regression test (seen failing first) | Fix | State |
| --- | --- | --- | --- |
| R8-1 | `request::tests::a_later_206_with_another_validator_is_a_changed_file`, `without_validators_the_media_type_decides`; `transfer.rs` `a_changed_file_is_never_mixed_with_the_old_one` (failed with "a server that ignores If-Range: the file is not the new one") | `Known` and `Identity` in `request.rs`; `Asked.known` replaces `known_total`; `Answer` carries ETag, Last-Modified and Content-Type; `piece()` returns `Changed` when `Known::contradicted_by` | done |
| R8-2 | `platform::tests::the_zone_stream_fallback_never_brings_back_a_missing_file` (failed: the fallback created the file, which settles the reviewer's open question), `the_antivirus_answers_count_as_blocked`; `finish::tests::a_file_gone_before_its_mark_is_blocked` (failed: `Ok(())`) | `write_zone_identifier` holds the file open first (`NotFound` when it is gone); `blocked_by` adds `ERROR_VIRUS_INFECTED` and `ERROR_VIRUS_DELETED`; `mark()` counts a missing target as `blocked` | done |
| R8-3 | `segments::tests::a_split_is_reported_once`; `transfer.rs` `a_split_is_checkpointed_at_once`. Its first version passed falsely: 8 connections finished the file in 1.5 s, and the final checkpoint's rows met the condition. It now has a global speed limit and requires fewer bytes stored than the file holds. It then failed for the right reason | `SegmentMap::take_split`; `Session::want_checkpoint` (a `Notify`, so splits close together share one checkpoint); the session loop checkpoints when asked | done |
| R8-4 | `transfer.rs` `a_restart_from_byte_0_is_logged` (captures the log through `tracing-subscriber`, a new dev-dependency already in the workspace) | `info!` with the id and the restart count | done |
| R8-5 | `filename::tests::a_name_taken_meanwhile_gives_way_to_the_next_free_one` (failed: the first lost race failed the call) | `filename::store_free_name`, at most 5 tries, used by the server-name rename and the part-file clash in `session.rs` and by `finish::put_in_place` | done |
| R8-6 | `part_file::tests::a_part_file_that_cannot_be_sized_is_not_left_behind` (`set_len(u64::MAX)`; failed: the file stayed) | `PartFile::create` removes the file it created when `prepare` or `spawn` fails | done |
| R8-7 | `engine.rs` `a_start_right_after_a_failure_restarts_the_download`: 16 rounds on the single-threaded runtime, where the start and the task's end reach the scheduler together. It failed in round 1 with `Ok(failed)` | `Actor::ending`: a start waits in `running.waiting` while the transfer is cancelled, or once its row is stored as no longer `active` | done |
| R8-8 | `engine.rs` `starting_a_checksum_mismatch_downloads_the_file_again` (a broken mirror, then the right bytes; failed: the start failed again at once, with no request) | `Actor::forget_bad_bytes`: before a start, a row that failed `checksum_mismatch` goes back to byte 0 (Q20) and loses its part file, with an event and a log line | done |
| R8-9 | `transfer.rs` `a_file_renamed_before_a_quit_is_finished_not_downloaded_again` (failed: `a (1).bin`). Its second half checks that a target of another size is left alone and the download takes the next name | `Transfer::placed` and `finish_placed`: with the part file gone, every byte stored and the target holding exactly that many bytes, the transfer runs only the mark and Q19 | done |

#### Step 9 again — security re-check of the rework (@security), 2026-11-29

Scope: the rework diff only. The first audit (above) covers everything else.

- **auth_coverage_confirmed:** true. The rework changed no file under `app/src-tauri/src`, `app/src-tauri/capabilities`, `crates/protocol/src` or `crates/ipc/src`; a listing of files written on 2026-11-29 shows only `crates/engine`. The command, capability and pipe chain read on 2026-11-28 therefore stands as it was.
- Server input traced to its sinks:
  - R8-1: ETag, Last-Modified and Content-Type values are only compared. `opaque_tag` and `media_type` slice nothing, and `same_date` uses the existing bounded date parser. A hostile server that changes its validators on every answer forces at most `MAX_RESTARTS` (3) restarts, then `http_status`. A 200 to `If-Range` already allowed that, so this is no new denial of service.
  - R8-2: the fallback now opens the same target read-only before writing the stream; no new path is formed.
- File deletions added:
  - R8-6 removes only a part file that this call has just created with `create_new`.
  - R8-8 removes the row's own `.sluice-part`; the unique index on unfinished targets keeps it from being another row's.
- Logs: the new lines carry the id, the restart count, or an OS error. No address or file name, so the live check's log scan still applies.
- **vulnerabilities:**
  1. **V9-1, Low (integrity):** `session.rs` `finish_placed` completes a file in place without checking `expected_sha256` again. The bytes were checked before the rename. But an antivirus that rewrote the file in place during the interrupted scan, keeping its size, would leave a different file marked `completed`. Fix: when `expected_sha256` is set, hash the target before the mark, and fail `checksum_mismatch` on a difference. This goes into the next Step 7 pass.
- **approval_status:** approved. The one finding is Low, and Lows never block.

#### Step 7 rework output

- **files_modified:**
  - `crates/engine/src/transfer/request.rs`, `fetch.rs`, `worker.rs`, `session.rs`, `segments.rs`, `finish.rs`, `part_file.rs`
  - `crates/engine/src/scheduler.rs`, `filename.rs`, `platform.rs`
  - `crates/engine/Cargo.toml` (dev-dependency `tracing-subscriber`)
  - `crates/engine/tests/support/mod.rs`: `content_type`, `ignoring_if_range`, `without_length`, `changing`, `Fault::Silent`, `Fault::WrongRange`. The last four are for Step 10
  - `crates/engine/tests/transfer.rs` (`Harness::build`), `crates/engine/tests/engine.rs`
- **tests_added:** the 15 regression tests in the table above.
- **summary:** all 9 review findings are fixed test-first, and each test was seen failing for the stated reason. Verified 2026-11-29:
  - `cargo test --workspace`: exit 0, 237 passed, 0 failed
  - `cargo clippy --workspace --all-targets -- -D warnings`: exit 0
  - `cargo fmt --all --check`: exit 0
- **Deviation from the review's suggestion (R8-1):** validators are compared on every later 206, not only the first answer of a resume. That also catches a file replaced during a session on a server that ignores `If-Range`.
- **Cost (R8-3):** a checkpoint now follows each split. A `Notify` keeps it to one queued at a time, so a burst of splits near the end costs at most two in a row.

Found correct by the review: the scheduler's ordering and replies (no path runs two tasks for one download), shutdown and keep-awake, the checkpoint and finish write order, offset arithmetic, R6, edge bodies, retries and limits, redirects, `platform.rs` COM threading, Q6-Q23, and the error codes.

### Step 10, continued — every scenario (owner: "make sure u test all scenarios"), 2026-11-28

A kamis-survey subagent mapped every scenario in the plan and both specs to the tests that cover it: 16 groups, about 130 rows. Its cited names were checked against `fn` listings. Every PARTIAL or UNCOVERED row gets a test now, unless it cannot run offline in-process; those are listed with the reason. A bug a new test exposes is fixed test-first and noted here.

Work list (ids from the survey; ticked when the test is in and passing):

- Review fixes, test-first: R8-1 to R8-9.
- Status: ST-07 pause from queued; ST-13 remove keeps a completed file without `delete_file`, and remove of a failed row; ST-16 a failed download keeps its queue place; ST-20/ST-22/SD-06 an engine dropped mid-transfer, then reopened, pauses the row and starts nothing; ST-21 a panicking transfer leaves the row `failed`; ST-25 a start sent with shutdown is refused; ST-26 add, list, get and remove work after shutdown, and an add then starts at the next open; ST-27 the reply and events for `start: now`.
- HTTP: H-03 a later 206 with another total restarts, and a one-off wrong range is retried with progress kept; H-07 an opening 416 without `*/0` goes to one connection; H-08 a later 416 restarts; H-09 408, 429, 500, 502 and 504 end to end; H-12 403, 404, 410, a 3xx without `Location` and 304 fail with `http_status`, and a 404 on a later piece keeps the progress; H-14 a TLS failure is retried as `network`; H-15 headers that never come are retried after `stall_window`; H-17 a body without `Content-Length`, complete and cut short.
- Redirects and headers: RD-01 301, 303, 307 and 308; RD-03 a `Location` over 8,192 bytes; RD-04 every hop carries `Range` and `If-Range`; RD-06 after a restart, requests start again at `url`.
- Retries: RL-02 the last failure's code (`http_status`); RL-03 a download without ranges restarts from byte 0 after a drop, and gives up after `max_failures`; RL-04 `MAX_RESTARTS`; RL-10 the per-host cap counts across downloads.
- Resume and names: RV-02 Last-Modified only; RV-03 no validators (Content-Type compared); RV-05 an oversized ETag used in memory but not stored; NM-07 a server name that another unfinished download holds; NM-08 no rename on a resume.
- Disk, store, events: CS-05 `disk_full` and `io` from a write error; CS-08 Q19 clears the error and attempts; CS-09 (now R8-9); SD-02 each requeued row gets its event at shutdown; PE-04 the events for active and for a rename; SQ-04 a failure frees its queue place; SQ-05 a started queue member holds a slot.
- App: AC-02 `generate_handler!` against `command::ALL`; AC-03 `Inconsistent` gives `internal`; AC-07 `--add` starts at once; PE-05 a lagged receiver sends `resync`.
- Live: SD-03 the quit takes under 5 s; SD-04 the next start resumed with `If-Range` (from INFO to a check); AC-04/AC-06 start, pause, update_settings and remove through the window's own IPC.

Not testable here, with the reason: a connect timeout (needs an address that drops packets, which means the network); a power loss (needs the machine; a dropped engine is the in-process stand-in); the system proxy on non-loopback hosts (needs a proxy); `max_active` changed at run time (no command changes it in this flow); RD-05 per-hop host slots across two hosts (covered by reading `fetch.rs:70-78`, which takes the slot per hop); RL-06 the ramp's doubling (timing only; the budget rules have unit tests); H-17 a body without `Content-Length` cut short (a close-delimited body that ends early looks the same as a complete one, RFC 9112 section 6.3, so it completes with what arrived; inherent to HTTP/1.1).

### Step 10 results — every scenario (@tester), 2026-11-29

Every row of the work list above has a test now, or a reason under "Not testable here". The sweep found no new engine bug. The bugs found meanwhile are the re-review's (next section).

**unit_tests_added:**

- `scheduler::tests::a_transfer_that_panics_leaves_its_row_failed` (ST-21): the panicked task is joined, its row is `failed` with `internal`, and an event is sent.
- `transfer::failure::tests::a_full_disk_is_disk_full_and_other_write_errors_are_io` (CS-05)
- `error::tests::an_inconsistent_state_is_internal_and_keeps_its_details_out_of_the_answer` (AC-03)
- `dto::tests::every_command_has_a_handler_and_every_handler_a_command` (AC-02, app crate): the `generate_handler!` list in `main.rs` against `command::ALL`

**integration_tests_added:**

- `tests/transfer.rs`, 28 tests:
  - H-03: `a_later_206_with_another_total_starts_again_from_byte_0`, `a_one_off_wrong_range_is_asked_for_again_and_the_progress_kept`
  - H-07: `an_opening_416_that_is_not_an_empty_file_goes_to_one_connection`
  - H-08: `a_later_416_starts_again_from_byte_0`
  - H-09: `temporary_statuses_are_retried_on_the_opening_and_a_later_request`
  - H-12: `final_statuses_fail_at_once_with_http_status`, `a_404_on_a_later_piece_fails_keeps_the_progress_and_resumes_from_it`
  - H-14: `a_tls_failure_is_retried_as_a_network_failure`
  - H-15: `headers_that_never_come_are_retried_after_the_stall_window`
  - H-17: `a_body_without_a_length_is_complete_when_the_connection_closes`, `a_paused_download_without_ranges_or_a_size_starts_again_from_byte_0`
  - RD-01: `every_redirect_status_is_followed`; RD-03: `a_redirect_to_an_overlong_address_fails_without_following_it`
  - RD-04, RD-06: `a_resume_begins_at_the_added_address_and_every_hop_carries_range_and_if_range`, `a_restart_from_byte_0_begins_again_at_the_added_address`
  - RL-02: `running_out_of_attempts_fails_with_the_last_failures_code`
  - RL-03: `without_ranges_a_drop_starts_again_from_byte_0`, `without_ranges_drops_that_never_end_run_out_of_attempts`
  - RL-04: `a_file_that_keeps_changing_fails_after_three_restarts`
  - N5 (re-review): `a_later_206_of_another_version_is_caught_within_the_session`
  - RL-10: `the_per_host_limit_counts_across_downloads`
  - RV-02: `with_only_a_date_the_date_validates_the_resume`; RV-03: `without_validators_the_same_size_and_type_continue`; RV-05: `an_etag_too_long_to_store_guards_the_session_and_the_date_a_resume`
  - NM-07: `a_server_name_held_by_another_unfinished_download_gives_way`; NM-08: `a_resume_keeps_the_name_the_first_answer_gave`
  - CS-05: `a_download_folder_that_is_gone_fails_with_io`; CS-08: `completing_clears_the_attempts_counted_on_the_way`
- `tests/engine.rs`, 11 tests:
  - ST-07: `a_queued_download_paused_before_it_starts_is_passed_by`
  - SQ-05: `a_queue_member_started_by_hand_holds_a_queue_slot`
  - ST-16, SQ-04: `a_failed_queue_member_keeps_its_place_and_frees_its_slot`
  - ST-13: `removing_a_finished_download_without_delete_file_keeps_the_file`, `removing_a_failed_download_deletes_its_row_and_part_file`
  - ST-20, ST-22, SD-06: `after_an_engine_is_dropped_the_next_open_pauses_its_downloads`
  - ST-25: `a_start_sent_with_shutdown_is_refused`
  - ST-26: `after_shutdown_the_store_answers_and_a_new_download_waits_for_the_next_open`
  - ST-27: `start_now_replies_queued_and_sends_active_after`
  - SD-02: `shutdown_sends_an_event_for_each_requeued_download`
  - PE-04: `events_follow_a_download_to_active_and_to_the_servers_name`
- `tests/logging.rs`: `a_restart_from_byte_0_is_logged` (R8-4), moved out of `transfer.rs`. It passed alone but failed in the full run. A thread-local `tracing` subscriber misses events when other tests in the same binary race it on the callsite interest cache. In a binary of its own, nothing races it.
- Live check (`scripts/live`):
  - SD-03: the quit took 46 ms with a download running (limit 5 s).
  - SD-04, now a check: `live-check.zip` was opened once and resumed with If-Range; no stale If-Range was sent.
  - AC-04, AC-06, through the window's own IPC:
    - list, pause, start
    - a start of an unknown id gives `not_found`
    - `update_settings`, read back and restored
    - add, then remove
  - AC-07: `--add` from a second launch downloads `cli-check.zip`, and the file is marked.

**Mutation checks** (each mutant applied, run, then restored; all 4 killed). Numbering continues M1-M5b:

| Mutant | Killed by | How it failed |
| --- | --- | --- |
| M6: the worker checks later 206s against `Known::default()` | `a_later_206_of_another_version_is_caught_within_the_session` | the test failed: the other version went unnoticed |
| M7: a later 416 is retried instead of restarting | `a_later_416_starts_again_from_byte_0` | after the 416, the same range was asked for again |
| M8: `MAX_RESTARTS` is 4 | `a_file_that_keeps_changing_fails_after_three_restarts` | "the first try and 3 restarts" |
| M9: a resume starts at the stored final address | `a_resume_begins_at_the_added_address_and_every_hop_carries_range_and_if_range`, `a_restart_from_byte_0_begins_again_at_the_added_address` | requests began at `/files/a.bin`, not at `/go` |

With M7 to M9 in place, the other 47 transfer tests passed, so each mutant was caught only by its own test.

**Fields:**

- `unit_tests_added`: the 4 above.
- `integration_tests_added`: 28 in `transfer.rs`, 11 in `engine.rs`, 1 in `logging.rs`, plus the live checks above.
- `error_paths_covered`:
  - `http_status`: 403, 404, 410, a 3xx without `Location`, 304
  - a later 404 keeps the progress
  - `network` retries: TLS failures and stalls
  - out of attempts: the last failure's code
  - kept changing: after 3 restarts
  - `too_large`: an overlong redirect
  - `io`: a folder that is gone
  - `disk_full`: a full disk
  - `internal`: a panicking transfer, and `Inconsistent`
  - `app_unavailable`: a start sent with shutdown
  - `not_found`: through the IPC
- `openapi_spec_validated`: false. There is no HTTP API (Step 11).
- `coverage_pct`: not measured. Installing the coverage tools was declined (first Step 10 record).
- `all_tests_passing`: true. `cargo test --workspace` on 2026-11-29: exit 0, 279 passed, 0 failed. After the mutation checks, the 3 touched lines were compared with the originals, and the engine's unit and transfer tests were run again (handoff note of 2026-11-29).
- `live_verification`: passed. `scripts\live\run.ps1 -Build release -Evidence .claude\evidence\transfer-engine` exited 0 with every check PASS.
- `live_evidence`:
  - `.claude/evidence/transfer-engine/live-check-release-2026-11-29.txt`: the transcript, with the user profile written as `%USERPROFILE%`
  - `window.png`: re-captured and looked at
  - The 2026-11-28 transcript is kept.

**Follow-ups outside this feature:**

- Download ids are reused. The table's `id INTEGER PRIMARY KEY` has no `AUTOINCREMENT`, so a removed download's id goes to the next add (seen in the live run). A reply or event that outlives a remove could name the wrong download. Fixing it needs a table rebuild, which belongs to a `db-migration` flow.
- R8-3's sync per split has not been measured on a hard disk (@performance note).

### Step 8 again — re-review of the rework (@reviewer), 2026-11-29

A general-purpose subagent reviewed the rework diff (R8-1 to R8-9 and the Step 10 tests) against the plan and both specs, without a pattern file, and edited nothing. Every finding below was checked in this session by opening the cited lines. The numbering is frozen.

R8-1 to R8-9 are resolved, except R8-7, which is only partly resolved (N2).

**approval_status:** changes_required.

**issues:**

| # | Where | Finding (verified) | Decision |
| --- | --- | --- | --- |
| N1 | `request.rs:63-64` | `contradicted_by` compares dates even when the ETags are equal. Some servers stamp Last-Modified with the time of each answer, which is common for generated files. On those, every later 206 counts as `Changed`, so the download restarts 3 times and fails as "kept changing" | This narrows R8-1. When both answers carry a strong ETag (what If-Range carries), the ETag alone decides. Otherwise a weak-ETag difference or a date difference means `Changed`; with neither, the media type decides |
| N2 | `scheduler.rs:207` with `:317-318` | `ending()` reads the row, then `start()` reads it again. If the transfer stores `failed` or `completed` between the two reads, the start gets `Ok(stale row)`: R8-7's bug in a smaller window | One read decides. While the transfer runs and is not cancelled, a row still `active` is the answer; otherwise the start waits in `running.waiting`. The second read goes. The window is microseconds, so the RED is shown by widening it with a temporary sleep between the two reads |
| N3a | `finish.rs:88-101`, `platform.rs:108` | In the fallback, `File::open` can fail with `ERROR_VIRUS_INFECTED` (225) or `ERROR_VIRUS_DELETED` (226) while the file still exists. That counts as "could not be marked", and the download completes | `mark()` maps OS errors 225 and 226 to `Scan::Blocked` |
| N3b | `platform.rs:108` | The guard's `File::open` uses std's default share mode, which includes `FILE_SHARE_DELETE`. A POSIX-style delete can remove the name while it is held, and the stream write then creates an empty file | Open with `share_mode(FILE_SHARE_READ \| FILE_SHARE_WRITE)`, in a helper that opens and holds the file. Its test asserts that `remove_file` fails while the file is held |
| N4a | `session.rs:300` | A zero-byte download has no segment rows and 0 bytes received, so `begin()` never asks `placed()`. A quit during its scan gives a second empty file, `name (1).ext` | Also ask `placed()` when `total_bytes == Some(0)` |
| N4b | `session.rs:319-321` | A download of unknown size has no `total_bytes` until Q19, so `placed()` is always false for it, and in R8-9's case it downloads again | Also accept one open-ended row from byte 0 whose received count equals `received_bytes` (more than 0), when the part file is gone and the target holds exactly that many bytes. Correct the DB spec's line that calls the window closed (line 93, per the review) |
| N5 | the worker's B6 check | No test caught a later 206 of another version within one session | Done in Step 10 (`a_later_206_of_another_version_is_caught_within_the_session`), mutation-checked as M6 |
| N6 | `scheduler.rs:352-353` | In `forget_bad_bytes`, when deleting the part file fails after Q20, the reset row's event is lost. The window then shows stale progress | Keep the reset row with the delete's result, send its event, then return the error |

**Found in code that predates the diff (verified):**

| # | Where | Finding | Decision |
| --- | --- | --- | --- |
| P1 | `session.rs:114`, `:685`; the workers' later pieces | Later pieces go to the final address after redirects. A signed address that expires during a long download answers 401, 403 or 410, and those are fatal | Fix. When the session's address is not `download.url`, a 401, 403 or 410 on a later piece ends the session with a new `Stop::Refresh`: checkpoint and close, then resume without a reset. The resume starts at `url`, so the redirect is a fresh one. Each refresh counts against `max_failures` |
| P2 | `finish.rs` `put_in_place` | The rename order leaves a window of microseconds | A known limitation: recorded, not fixed |
| P3 | `session.rs:473-476` | When Q16 fails, `fresh()` keeps its new part file. The next start takes it for someone else's file and moves to `name (1).ext`, which leaves an orphan | Fix: delete the part file after closing it |
| P4 | `session.rs:304-310` | A download without ranges that has every byte stored and its part file present is downloaded again from byte 0. That happens when the app quits between the last checkpoint and the rename | Fix: `begin()` also resumes when every byte is stored and the size is known. The resume then has nothing to fetch, and it finishes |
| P5 | `segments.rs:286` | Only tests use `SegmentMap::close_open_ended` (line 335) | Remove it, unless the plan or a spec names a use |

Also carried into the next Step 7:

- V9-1 (Step 9 again): `finish_placed` checks `expected_sha256` again before the mark.
- PE-05 (a lagged event receiver sends `resync`) needs a seam. The loop in `app/src-tauri/src/events.rs` becomes a pure `on_received(Result<EngineEvent, RecvError>) -> Option<(&'static str, Value)>`, tested with an overfilled `broadcast::channel(1)`.

Notes routed to other agents:

- @performance: R8-3's sync per split is accepted, not measured.
- @security: N3, and R8-9 completing a file because its size matches (also the subject of V9-1).

### Step 7 again — the second rework (@coder), 2026-11-30

Each fix was test-first: the test was written and seen failing for its stated reason, then the fix made it pass.

| # | Regression test | Seen failing first | Fix |
| --- | --- | --- | --- |
| N1 | `request::tests::two_strong_etags_decide_without_the_date`; `transfer.rs` `a_strong_etag_outweighs_a_date_stamped_on_every_answer` (test server option `restamped`: a new Last-Modified on every answer) | unit: `Changed` for the same strong ETag with another date. The integration test passed with the fix and, with the fix disabled for a run, failed "The file kept changing on 127.0.0.1 during the download" | `Known::contradicted_by`: two strong ETags decide alone |
| N2 | `engine.rs` `a_start_sent_while_the_transfer_fails_is_never_answered_with_the_failed_row` (8 rounds, a 404 on each first request) | with a 300 ms sleep put between the two reads for the run: round 0 answered the start with the `failed` row | `Actor::start_running`: one read decides, and `ending()` and `start()`'s second read are gone |
| N3b | `platform::tests::a_held_file_cannot_be_deleted` | "deleted while held": std's `File::open` shares delete | `platform::hold` opens with `FILE_SHARE_READ \| FILE_SHARE_WRITE` only |
| N3a | `platform::tests::an_open_the_antivirus_refuses_counts_as_blocked` | `Err(Os { code: 225, .. })` passed on as an error | `platform::verdict`: OS errors 225 and 226 are `Scan::Blocked`. `write_zone_identifier` returns `io::Result<Scan>`, and `mark()` takes its verdict |
| N4a | `transfer.rs` `an_empty_file_renamed_before_a_quit_is_finished_not_downloaded_again` | a second copy, `empty (1).txt` | `begin()` also asks `placed()` for an empty file whose first answer is stored (`total_bytes == Some(0)` and `final_url` set) |
| N4b | `transfer.rs` `a_file_of_unknown_size_renamed_before_a_quit_is_finished_not_downloaded_again` | a second copy, `a (1).bin` | `placed()` accepts one open-ended row from byte 0 holding every byte received, when the target holds exactly that many |
| N6 | `engine.rs` `a_part_file_that_cannot_be_deleted_still_sends_the_reset_row` (the part file held without delete sharing) | "no event for the reset row" after 5 s | `forget_bad_bytes` keeps the reset row with the delete's result, sends the event, then returns the error |
| P1 | `transfer.rs` `an_expired_redirect_target_is_asked_for_again_through_the_added_address` | the download failed "The server answered 403 Forbidden" after 65,536 bytes | `Stop::Refresh`. `fetch` returns final statuses to its callers, and `fresh()` and `resume()` still fail on them at once. A worker whose session address came from a redirect turns 401, 403 or 410 into a counted failure and `Refresh`. `attempt()` checkpoints, and `Transfer::run` resumes without a reset. The test's second half: a refused fresh redirect fails after one refresh |
| P3 | `transfer.rs` `a_first_answer_that_cannot_be_stored_leaves_no_part_file` (the row removed while the first request hangs) | "the part file was left behind" | `fresh()` deletes the part file after closing it when Q16 fails |
| P4 | `transfer.rs` `a_download_without_ranges_stored_whole_is_finished_from_its_part_file` | "nothing downloaded again": the whole file was fetched again | `begin()` resumes when every byte of a known size is stored (`every_byte_stored`, shared with `placed()`) |
| P5 | `segments::tests::an_unknown_size_gives_one_open_segment` (kept, now asserting the open row a checkpoint stores) | a removal, so no RED: the unit test stayed green | `SegmentMap::close_open_ended` removed. No plan or spec names a use; Q19 sets the size (H-17) |
| V9-1 | `transfer.rs` `a_file_in_place_that_fails_its_checksum_is_not_completed` | the rewritten bytes were completed | `finish::verify` takes the path to hash. `finish_placed` checks the target and, on a mismatch, still marks it (the file sits under its final name, R1) and then fails `checksum_mismatch` |
| PE-05 | `app/src-tauri/src/events.rs` `a_lagged_receiver_asks_the_window_to_reload` (an overfilled `broadcast::channel(1)`) | a seam for existing behaviour, so the test passed at once. The mutant `resync: false` was then caught (`Null`, not `true`) and the line restored | `on_received` is a pure function, and `forward` loops over it |

**files_modified:**

- `crates/engine/src/transfer/request.rs`, `fetch.rs`, `worker.rs`, `session.rs`, `finish.rs`, `failure.rs`, `segments.rs`
- `crates/engine/src/scheduler.rs`, `platform.rs`
- `app/src-tauri/src/events.rs`
- `crates/engine/tests/support/mod.rs` (`Resource::restamped`), `crates/engine/tests/transfer.rs`, `crates/engine/tests/engine.rs`
- `cargo fmt --all` also re-wrapped three test lines from the Step 10 sweep (`scheduler.rs`, `failure.rs`, `engine.rs`), with no other change.

**tests_added:** 13. In the library: `two_strong_etags_decide_without_the_date`, `a_held_file_cannot_be_deleted`, `an_open_the_antivirus_refuses_counts_as_blocked`. In `transfer.rs`: N1, N4a, N4b, P1, P3, P4, V9-1. In `engine.rs`: N2, N6. In the app: PE-05. One unit test changed for P5.

**summary:** N1-N4, N6, P1, P3, P4, P5, V9-1 and PE-05 are fixed (N5 was done in Step 10). P2 stays a recorded limitation. Decisions kept, with three choices made while coding:

- N3a's Windows codes stay in `platform.rs`: the fallback returns the verdict rather than `mark()` reading OS codes.
- V9-1 marks the file even when the checksum fails. Otherwise a file that came from the internet would sit under its final name without the mark (R1).
- P1 refreshes only when the session's address came from a redirect. Without one, a fresh request would meet the same refusal.

Not seen RED, with the reason:

- V9-1's mark-on-mismatch half compares the file's mark with what Windows writes for a control file from the same address. Windows now writes no mark at all on this machine (next paragraph), so both sides are empty with or without the fix.

**Verified 2026-11-30:**

- `cargo fmt --all --check`: exit 0
- `cargo clippy --workspace --all-targets -- -D warnings`: exit 0
- `cargo test --workspace --no-fail-fast`: 293 tests, 288 passed, 5 failed. Every binary ran, and no mutant marker is left in the source.

The 5 failures are the tests that read `Zone.Identifier`:

- `platform`: `attachment_services_mark_the_file_as_from_the_internet`, `the_zone_stream_fallback_writes_what_windows_writes`, `many_files_can_be_saved_at_the_same_time`
- `transfer.rs`: `a_finished_file_is_marked_and_leaves_its_queue`, `a_file_renamed_before_a_quit_is_finished_not_downloaded_again`

Windows now maps every address to the Local intranet zone. `[System.Security.Policy.Zone]::CreateFromUrl` gives Intranet for `https://example.org`, `http://127.0.0.1` and `https://www.microsoft.com`; on 2026-11-29, 127.0.0.1 was Internet. Attachment Services writes no mark for an Intranet source: `attachment_save` returns `Clean` and no stream exists.

This diff did not cause it. `attachment_save` is unchanged, and its own test fails the same way. Something in the machine's setup changed, for example a VPN or proxy tool whose sites all bypass the proxy, or the Local intranet zone's settings. The user's registry was not read (standing rule), and their settings were not changed. Until it is undone, no download on this machine gets the Mark of the Web, from any app. The zone tests stay as they are, because weakening them would hide that.

Then Steps 8 to 11 run again on the new diff, then Step 12, then the end of the flow.

### Steps 8-11 on the second rework, 2026-11-30

#### Step 9 — security re-check of the second rework (@security)

Scope: the second rework only. The first audit (2026-11-28) and the re-check of 2026-11-29 cover the rest.

- **auth_coverage_confirmed:** true. Files written since the last session:
  - nine under `crates/engine/src`
  - `app/src-tauri/src/events.rs`, which only forwards engine events to the window

  Nothing changed under `app/src-tauri/capabilities`, `crates/protocol/src`, `crates/ipc/src` or `crates/host/src`, and no command changed. The command, capability and pipe chain read on 2026-11-28 stands.

- **Server input traced to its sinks:**
  - **N1:** validators are still only compared. A server that lies about a strong ETag could serve any bytes anyway, so trusting the tag opens nothing new. B6 guards against accidental changes, not hostile servers.
  - **P1, what a refusal does:** a 401, 403 or 410 from a redirect target only ends the session (`worker.rs:148-156`). The next session starts at the added address, and `check_url` checks every hop again (`fetch.rs:109`).
  - **P1, how far it can go:**
    - A refresh counts as a failure (`session.rs:79-85`).
    - The count resets only on new bytes of a resumable session (`session.rs:164-168`).
    - So a server that keeps refusing gets at most 10 refreshes in a row, and any further refresh needs real progress.
    - A resume that meets a final status fails at once.
  - **Final statuses from `fetch`:** `fetch` now returns them to its callers.
    - `fresh()` fails on them through its wildcard arm (`session.rs:476`), before any part file exists.
    - `resume()` and `piece()` have explicit `Fatal` arms.
    - The body of a final answer is never written.

- **File operations added:**
  - **P3** deletes `self.download.part_path()`. `prepare()` has just set it (`session.rs:611`) to the file it created with `create_new` (`:596`), so only Sluice's own new file is deleted.
  - **N3b:** `hold` (`platform.rs:125-130`) keeps the file from being deleted or renamed while its zone stream is written. The fallback therefore cannot create a file.
  - **N4a and N4b** extend R8-9's in-place completion to empty files and to files of unknown size. The accepted risk is unchanged: a file at the target with exactly the received size, and no part file, is taken as the download. When `expected_sha256` is set, V9-1 now checks that file.
  - **V9-1 is fixed.** `finish_placed` hashes the target before Q19 (`session.rs:379`), marks it, and fails with `checksum_mismatch` on a difference.

- **Logs:** the new lines carry the id, a count or an OS error. `EngineError::Io` prints only the OS message, so no address or file name appears.

- **vulnerabilities:**
  1. **V9-2, Low: marking fails open in one more case.**
     - **The cause:** since N3b, `hold` opens the file without `FILE_SHARE_DELETE`.
     - **What happens:** if another program has the finished file open with delete access at that moment, the open fails with `ERROR_SHARING_VIOLATION` (32). `mark()` then logs "the file could not be marked as downloaded" and completes the file without a mark. Before N3b, that open shared delete and succeeded.
     - **How rare:** it happens only in the fallback, after Attachment Services failed, and only while another program holds the file with delete access. Any other error at that point already completed the file unmarked, by design.
     - **Fix, if wanted:** retry `hold` a few times over about a second on error 32.
     - **Decision:** carry it into the next Step 7 pass if Step 8 requires one. Otherwise record it as a known limitation next to P2.

- **approval_status:** approved. The one finding is Low, and Lows never block.

#### Step 11 — spec notes for the second rework (@swagger, delegated to kamis-scribe)

- **API spec, "Answers":** a new block, "As built (2026-11-30), after the second review (N1, P1)" (lines 362-367):
  - Strong ETags decide alone.
  - A 401, 403 or 410 to a later piece at a redirected address refreshes through the added address, and the refresh counts as a failure.
  - A first request that meets a final status still fails at once.
- **API spec, "Redirects (R2)":** line 322 notes the refresh on the `final_url` bullet.
- **DB spec, "Write order and crash safety":**
  - The paragraph at line 93 is corrected for N4a and N4b. It now names three cases, where it used to call the window closed for every download.
  - A new "As built (2026-11-30)" list covers V9-1, P4 and P3 (lines 103-107).
- **Checked here:**
  - Each "Done when" search finds its text at the lines above.
  - The old sentence "It is closed: when the part file is gone" is gone.
  - The new blocks were read against the Step 7 table.
- **Names check, run again** (a script compared the code with the spec):
  - 9 commands. `command::ALL`, `generate_handler!` and the `allow-*` grants in `capabilities/main.json` hold the same 9, and every one is in the spec.
  - 4 events, all in the spec.
  - 19 `ErrorCode` wire strings, all in the spec.
  - 13 public `Engine` methods, all in the spec.
- **Fields:**
  - `openapi_spec_created`: false. There is no HTTP API.
  - `all_endpoints_documented`: true. The 9 commands and 4 events are in the spec, checked by the script.
  - `spec_is_valid_openapi3`: false (not applicable).
  - `postman_generated_from_spec`: false (not applicable).
  - `swagger_ui_wired`: false (not applicable).
  - `validation_passed`: true, for the names check above. No OpenAPI validator applies.

#### Step 8 — third review (@reviewer)

A general-purpose subagent reviewed the second rework against the plan and both specs, without a pattern file, and edited nothing. It answered a 10-item checklist with the lines it read. Every finding below was checked in this session by opening the cited lines. The numbering is frozen.

Checked and holding:

- every caller of `fetch` handles `Fatal`
- every match on `Stop` handles `Refresh`
- P1 is bounded
- P4 sends no request
- `start_running` replies exactly once
- `forget_bad_bytes` sends its event first
- `fresh()` deletes only its own part file

**approval_status:** changes_required.

**issues:**

| # | Where | Finding (verified) | Decision |
| --- | --- | --- | --- |
| N7, major | `session.rs:336-341`; `store/mod.rs:562-570`; `segments.rs:163-165` | For a file of unknown size, every checkpoint stores the same shape: one open-ended row from byte 0 holding every byte received. A pause, a quit or a crash all store it, and the store accepts nothing else while the size is unknown. So `placed()` cannot tell a finished body from a paused one. Suppose someone renames a paused download's part file to the final name, to preview a partial video. The next start (after a quit, D1 starts it alone) then marks the prefix and stores it `completed` | Fix it at the source. When the body ends, `finish()` closes the open segment (`SegmentMap::close_open_ended`, back from P5 with a use). The final checkpoint stores the size and the closed row in one transaction: `Store::checkpoint` takes the size learnt at the end, sets it where the stored size is unknown, and refuses a different one. `placed()` loses its unknown-size branch, and `every_byte_stored` covers every download. N4b's case still completes in place, because the size is stored before the rename. Reverting N4b instead would bring back the second copy |
| N8, minor | `session.rs:377-386`; `scheduler.rs:367-368`; `finish.rs:53-64` | On a V9-1 mismatch the bad file stays under its final name. `forget_bad_bytes` deletes only the part file, so the next start downloads to `a (1).bin` and orphans `a.bin`. B11 keeps mismatched bytes only as the part file | After the mark, move the target back to the part path without replacing, so the state is B11's. If the move fails, log it and leave the file |

**Found in code that predates the diff (verified):**

| # | Where | Finding | Decision |
| --- | --- | --- | --- |
| P6, minor | `session.rs:660-670`, `:830-834` | The "every byte is there already" resume builds its session with the added address, and `finish()` marks with the session's address. A download added at an intranet address that redirected to an internet host gets a weaker zone. P4 now sends every complete download without ranges through this branch | Fix: that session takes the stored `final_url` when there is one |
| P7, minor | `session.rs:349` | `Path::exists()` is false when the metadata cannot be read, so a part file that is present but unreadable counts as gone | Fix: only `try_exists() == Ok(false)` counts as gone |
| P8, minor (spec) | API spec line 50 | `start_download` can fail with `io` since R8-8, which N6 kept. The error list does not name it | Step 11: add `io` with the reason |

Test notes from the review:

- N3a's test exercises only `verdict`, so it would pass if `write_zone_identifier` stopped calling it. The V9-2 seam below pins that wiring.
- The N4b test asserts the rule that N7 shows is too broad, so it changes with N7.
- The second half of the P1 test would pass with an uncounted refresh. Accepted: between two refreshes, the resume's first piece always brings bytes, so the count is defense in depth.

Routed to @security: N7, N8, P6, and V9-2 (from Step 9, decided into this pass).

#### Step 10 — testing of the second rework (@tester)

- **New tests:** the adversarial pass over P1 found two gaps that no test pinned:
  - `a_401_or_410_from_an_expired_redirect_target_is_refreshed_too`. Only 403 was tested before.
  - `a_later_piece_refused_at_the_added_address_fails_without_a_refresh`, for 401, 403 and 410. Nothing pinned the "only after a redirect" condition.
- **Mutation checks**, each caught with the failure it should have:
  - M10a, 410 dropped: the 410 case failed with "The server answered 410 Gone".
  - M10b, 401 dropped: the 401 case failed with "401 Unauthorized".
  - M11, the redirect condition dropped: the download that was never redirected completed.
- **A flaky test, root-caused and fixed:**
  - **What happened:** `headers_that_never_come_are_retried_after_the_stall_window` failed once under the full run. The server saw a 299.4 ms gap against a 300 ms bound.
  - **Evidence:**
    - The engine's timer is `timeout(stall_window, send)` (`fetch.rs:79-81`). It starts before connecting, and it never fires early.
    - A probe over 30 runs found the gap at least 15.56 ms over the window (the Windows timer tick) in all 60 measurements.
    - So in that run, the first request reached the server at least about 16 ms late, which points to the test thread being preempted under load.
  - **Fix:** the bound allows 50 ms of delivery, with the reason in a comment. A retry that skipped the window would come after the back-off alone, at most 100 ms.
  - **Not affected:** the Retry-After test's bound is safe. There the engine's wait starts after the server's timestamp.
- **A tooling mistake, caught:**
  - **The cause:** the mutation script restored `worker.rs` by copying a backup. The copy kept the old modification time, so cargo did not rebuild, and the `-p sluice-engine` test binary kept mutant M11.
  - **How it showed:** the new no-refresh test then failed, with exactly M11's behaviour.
  - **The fix:** after touching the file, the transfer tests ran on the real code: 58 passed, and 2 failed, both zone tests.
  - **Not affected:**
    - The release build for the live run came before the mutation checks.
    - The `--workspace` runs use a separately built artifact.
  - **Rule from now on:** restore a mutant by writing the file, never by copying a backup, and rebuild before trusting a run.
- **fmt:** two of the new `assert!` lines needed wrapping. `cargo fmt --all` fixed them, and the check exits 0.
- **Live run** (`scripts\live\run.ps1 -Build release -Evidence .claude\evidence\transfer-engine`, on a fresh release build of the app; the host was up to date):
  - **Exit 1, with 5 checks failing.** All five are the Mark of the Web: the `--add` check waits for the mark as its "finished" signal, and each file's check expects `ZoneId=1` from Windows' own mapping.
  - **The cause:** Windows put `http://127.0.0.1:12870` in zone 1 (Intranet), and Attachment Services write no stream for that zone.
  - **Sluice did what Windows does.** The logs show no warning at all, so the fallback (which would write `ZoneId=3`) never ran.
  - **Everything else passed:**
    - the browser path and the window
    - every command through the IPC
    - all four files, with their size and SHA-256 (`cli-check.zip` included: it finished 0.3 s after `--add`)
    - no part files left
    - the quit that cut `live-check.zip` short, and its resume with `If-Range`: one opening and 42 ranged requests, none stale
    - the log scan
  - **Cleanup:** the throwaway data folder was deleted afterwards.
- **Fields:**
  - `unit_tests_added` (this pass, Step 7):
    - `two_strong_etags_decide_without_the_date`
    - `a_held_file_cannot_be_deleted`
    - `an_open_the_antivirus_refuses_counts_as_blocked`
    - `a_lagged_receiver_asks_the_window_to_reload`
  - `integration_tests_added`: the 9 from Step 7, and the 2 above.
  - `error_paths_covered`:
    - 401, 403 and 410 at a redirect target, then a refresh
    - a refused fresh redirect, which fails at once
    - 401, 403 and 410 without a redirect, which fail at once and keep the bytes
    - Q16 failing, which leaves no part file
    - a checksum mismatch in place, which gives `checksum_mismatch`
    - a part file that cannot be deleted, which still sends the reset row and returns `io`
    - OS errors 225 and 226, which count as `blocked`
  - `openapi_spec_validated`: false. There is no HTTP API (Step 11).
  - `coverage_pct`: not measured. Installing the coverage tools was declined.
  - `all_tests_passing`: false. The 5 `Zone.Identifier` tests fail, for the machine's zone mapping (Step 7 section above). Every other test passes. Full run: 289 passed and 6 failed, the sixth being the stall flake, now fixed. The transfer binary on the real code, after the touch: 58 passed, the 2 zone tests failed.
  - `live_verification`: failed. The 5 Mark-of-the-Web checks fail for that same reason, and every other check passed.
  - `live_evidence`:
    - `.claude/evidence/transfer-engine/live-check-release-2026-11-30.txt`, the transcript with the profile path written as `%USERPROFILE%`
    - `window.png`, re-captured and looked at: three downloads complete, the bad-address error under the field, and the status line

### Step 7 again — the third rework (@coder), 2026-11-30

Each fix was made test-first. Where a test could not fail before its fix, the table says how its guard was shown instead.

| Finding | Regression test | Seen failing | Fix |
|---|---|---|---|
| N7, major | transfer `a_paused_part_file_of_unknown_size_renamed_to_the_final_name_is_not_completed` | "the whole file": the renamed prefix completed as the download | `SegmentMap::close_open_ended` at the end of the body. `Store::checkpoint` takes the size and stores it with the closed segment. `placed()` loses its unknown-size branch |
| N7 | store `the_last_checkpoint_of_an_unknown_size_stores_the_size_with_the_closed_segment` | `Inconsistent`: the store refused the closed segment | as above |
| N7 | transfer `the_size_learnt_at_the_end_of_the_body_is_stored_before_the_rename`; segments `the_end_of_a_body_of_unknown_size_closes_its_segment` | mutants M12 (no close in `finish()`) and M13 (no size in the close) | as above |
| N7 | transfer `a_file_of_unknown_size_renamed_before_a_quit_is_finished_not_downloaded_again` | updated: the row holds the size stored at the last checkpoint | none |
| N8, minor | transfer `a_file_in_place_that_fails_its_checksum_is_not_completed`, extended | "the bytes that failed their checksum kept the final name" | `finish_placed` moves the target back to the part path without replacing (`unplace`), after the mark, on `checksum_mismatch` only |
| N8 | engine `a_start_after_a_file_in_place_failed_its_checksum_downloads_it_under_its_name` | `"a (1).bin"`: the next start took the next free name and left `a.bin` behind | as above |
| N8 | logging `a_file_that_failed_its_checksum_and_cannot_move_back_is_logged` | its outcome matches the old code, so mutant M14 (no warning) shows the guard | a move that fails is logged, and the file stays |
| N8 | transfer `a_file_in_place_that_cannot_be_read_stays_in_place` | mutant M16 (move on any failure): the file left its final name | only `checksum_mismatch` moves the file. An `io` failure leaves it for the next start |
| P6, minor | transfer `a_download_finished_from_its_part_file_is_marked_with_its_final_address` (strict) | not observable here: Windows writes no mark on this machine, so the test fails before and after the fix, on reading the mark. A probe printed the address handed to the mark: `/latest` before the fix, `/files/a.bin` after | the every-byte resume builds its session with the stored `final_url` |
| P7, minor | none (below) | none | `placed()` counts the part file as gone only on `try_exists() == Ok(false)` |
| V9-2, Low | platform `the_fallback_waits_for_a_program_that_holds_the_file_with_delete_access` | `Err(Os { code: 32 })` at once | `hold_patiently`: `hold` is tried again 10 times, 100 ms apart, on error 32 |
| V9-2 | platform `the_fallback_gives_up_on_a_file_held_for_good` | gave up after 181.6 µs | as above. Mutants M19 (100 tries, 10.09 s) and M20 (1 try, 101 ms) fail it |
| N3a wiring | platform `the_fallback_reports_an_open_the_antivirus_refuses_as_blocked` | mutant M17 (the seam skips `verdict`) | `write_zone_identifier` opens through `write_zone_with(.., open)`. Production passes `hold_patiently` |

- **P7 has no test.** For `placed()` to meet a part file it cannot look at, `fs::metadata` must fail on that file while it works on the target. That needs deny entries on the part file and its folder, an access-control change this suite does not make. On Windows, `try_exists` reports an access-denied file as present, which is the outcome P7 wants.
- **Mutants M12-M20:** each one failed its test. Each file was restored by writing its original text: the hashes matched, the modification times were new, and no `MUTANT` or `PROBE` marker is left.
- **Deviation:** `tests/logging.rs` now holds two log-reading tests. They take turns behind a lock taken before each subscriber exists, and share the `capture`, `shared` and `active` helpers.

**Step 7 output (the third rework):**

- **files_modified:**
  - `crates/engine/src/store/mod.rs`
  - `crates/engine/src/transfer/segments.rs`
  - `crates/engine/src/transfer/session.rs`
  - `crates/engine/src/platform.rs`
  - `crates/engine/tests/store.rs`
  - `crates/engine/tests/transfer.rs`
  - `crates/engine/tests/engine.rs`
  - `crates/engine/tests/logging.rs`
- **tests_added:** the 11 new tests in the table, plus the extended V9-1 test and the updated N4b test.
- **summary:** N7, N8, P6, P7 and V9-2 are fixed, and N3a's wiring is pinned. P8 is a spec change, for Step 11.
- **Verification, 2026-11-30:**
  - `cargo fmt --all --check`: exit 0, after `cargo fmt --all` rewrapped the new tests.
  - `cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
  - `cargo test --workspace --no-fail-fast`: 306 tests, 300 passed, 6 failed. All six fail on reading a `Zone.Identifier` that Windows did not write (`NotFound`): the 5 known ones and the new strict P6 test.

Next: Steps 8-11 again on this diff, then Step 12 and the end of the flow. Step 11 adds P8, plus the DB spec's notes for N7 and N8.

### Steps 8-11 on the third rework, 2026-11-30

#### Step 9 — security re-check of the third rework (@security)

- **Surface:** the diff adds or changes no command, event, capability or native-messaging handler. `commands.rs` and `capabilities/main.json` are unchanged since 2026-11-28, and the rework touched only the engine files in its Step 7 output.
- **Checked:**
  - **N7:** the size stored at the last checkpoint is the count of bytes received, and a size other than a stored one is refused. A renamed prefix of a paused download can no longer be completed and marked as the whole file.
  - **N8:** the mark is written before the move back, and the `Zone.Identifier` stream moves with the bytes, so bytes that failed their checksum stay marked until Q20 deletes them. The move never replaces a file (R5). Its warning carries the id and the OS message only.
  - **P6:** the mark names the stored final address, which passed `check_url` at every redirect hop. A value that does not parse falls back to the added address.
  - **P7:** a part file whose presence cannot be read is never taken as gone, so no file is completed on an uncertain state.
  - **V9-2:** `hold_patiently` sleeps on a blocking-pool thread (`finish.rs:80`, inside `blocking`), for about a second at most. The seam `write_zone_with` is private.
- **vulnerabilities:**
  1. **V9-3, Low: P6 falls back to the added address when no final address is stored.**
     - **The cause:** Q16 does not store a final address over 8,192 characters.
     - **What happens:** a download added at an intranet or trusted address that redirected to such a long internet address is marked with the added address's zone. This happens only after a quit between the last checkpoint and the rename, or on P4's finish from the part file.
     - **How rare:** all of those must hold at once. Before P6, every download that took this path was marked this way.
     - **Fix, if wanted:** store the final address's origin when the whole address is too long, and mark with it.
     - **Decision:** a known limitation next to P2, unless Step 8 requires another Step 7 pass.
- **auth_coverage_confirmed:** true. Nothing in the command, capability or native-messaging surface changed in this diff, so the chains read in the first Step 9 stand.
- **approval_status:** approved. The one finding is Low.

#### Step 11 — spec notes for the third rework (@swagger, delegated to kamis-scribe)

- **API spec:**
  - Line 50: `start_download` lists `io` (P8).
  - Line 32: the `io` code names that use.
- **DB spec:**
  - Line 19 (Q9): the last checkpoint of a download of unknown size stores its size (N7).
  - Line 89 (Completion): the order as built, with the last checkpoint first.
  - Lines 93-100: two cases instead of three, the N7 sentence, and "known to be gone" (P7).
  - Lines 104-105: N8 on the V9-1 bullet, and P6 on the P4 bullet.
  - Lines 130-131: `checkpoint` takes `size: Option<u64>`.
- **Checked by the main session:**
  - The greps were rerun: `size: Option<u64>`, `two cases`, `N8`, `P6` and `P7` match lines 93, 100, 104, 105, 108 and 130. "three cases" is gone, and line 50 names `io`.
  - The changed lines were read against the code.
- **Fields:**
  - `openapi_spec_created`, `spec_is_valid_openapi3`, `postman_generated_from_spec` and `swagger_ui_wired`: false. There is no HTTP API: the surfaces are Tauri commands and events, native messaging and the engine API, all in the Markdown spec.
  - `all_endpoints_documented`: true.
  - `validation_passed`: true for the checks above. They are not an OpenAPI validation.

#### Step 10 — testing of the third rework (@tester), 2026-11-30 to 2026-12-01

- **Gaps found and closed:**
  - **The V9-2 retry waits only out a sharing violation:** unit `platform::tests::the_fallback_reports_a_missing_file_at_once`. Mutant M21, which retries every OS error, fails it after 1.007 s.
  - **N7 at its edge, an empty body of unknown size:** integration `an_empty_file_of_unknown_size_completes_with_0_bytes`. Mutant M22, which keeps the open segment, fails it with `internal`: the store refuses an open segment once the size is known.
- **The environment came back:** on 2026-12-01, Windows maps 127.0.0.1 and example.org to the Internet zone again (`[System.Security.Policy.Zone]::CreateFromUrl`). Nothing here changed it. The six zone tests pass again.
  - P6's RED is now observed. Mutant M23, with the fix reverted, fails the strict test at `transfer.rs:991` on `HostUrl`, and the restored code passes it.
- **Suite, 2026-12-01:**
  - `cargo fmt --all --check`: exit 0.
  - `cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
  - `cargo test --workspace --no-fail-fast`: exit 0, with 308 passed and 0 failed.
- **Live:** `scripts\live\run.ps1 -Build release -Evidence .claude\evidence\transfer-engine` ran on the release build of 2026-11-30 18:07. `sluice.exe` was rebuilt then; `sluice-host.exe` was already current, since it does not use the engine.
  - Exit 0, and all 55 checks passed. These include the four Mark-of-the-Web checks (ZoneId=3 with the addresses) and `--add`.
  - No temp folder was left, and the user's Downloads folder got nothing.
- **Fields:**
  - `unit_tests_added`:
    - `segments::tests::the_end_of_a_body_of_unknown_size_closes_its_segment`
    - `platform::tests::the_fallback_reports_an_open_the_antivirus_refuses_as_blocked`
    - `platform::tests::the_fallback_waits_for_a_program_that_holds_the_file_with_delete_access`
    - `platform::tests::the_fallback_gives_up_on_a_file_held_for_good`
    - `platform::tests::the_fallback_reports_a_missing_file_at_once`
  - `integration_tests_added`:
    - store `the_last_checkpoint_of_an_unknown_size_stores_the_size_with_the_closed_segment`
    - transfer:
      - `a_paused_part_file_of_unknown_size_renamed_to_the_final_name_is_not_completed`
      - `the_size_learnt_at_the_end_of_the_body_is_stored_before_the_rename`
      - `a_file_in_place_that_cannot_be_read_stays_in_place`
      - `a_download_finished_from_its_part_file_is_marked_with_its_final_address`
      - `an_empty_file_of_unknown_size_completes_with_0_bytes`
      - `a_file_in_place_that_fails_its_checksum_is_not_completed` (extended)
    - engine `a_start_after_a_file_in_place_failed_its_checksum_downloads_it_under_its_name`
    - logging `a_file_that_failed_its_checksum_and_cannot_move_back_is_logged`
  - `error_paths_covered`:
    - a size other than the stored one is refused, and so is a closed segment without a size
    - a renamed prefix of a paused download of unknown size is downloaded again
    - bytes in place that fail their checksum go back to the part file, and the next start downloads them under the same name
    - a move back that fails is logged, and the file stays
    - a file in place that cannot be read fails `io`, stays, and completes on the next start
    - a sharing violation is waited out for about a second, then reported as error 32
    - a missing file is reported at once
    - the antivirus refusing the open (225, 226) is `blocked`
    - an empty body of unknown size completes with 0 bytes
  - `openapi_spec_validated`: false. There is no OpenAPI document, and Step 11 checked the Markdown specs.
  - `coverage_pct`: not measured. Installing the coverage tools (llvm-tools-preview, cargo-llvm-cov) was declined.
  - `all_tests_passing`: true. `cargo test --workspace --no-fail-fast` exited 0 with 308 passed, on 2026-12-01.
  - `live_verification`: passed.
  - `live_evidence`:
    - `.claude/evidence/transfer-engine/live-check-release-2026-12-01.txt`: every check, plus the app and host logs, with the profile path redacted to `%USERPROFILE%`.
    - `.claude/evidence/transfer-engine/window.png`: the window after the checks. It shows three complete downloads, the engine's error under the field for an `ftp://` address, and the status line.
- P7 still has no test, for the reason in its Step 7 row.

#### Step 8 — review of the third rework (@reviewer, a subagent; findings verified here), 2026-12-01

- **approval_status:** approved. There is no Critical or Major finding. Each finding below was confirmed at its cited line.
- **Process note:** the reviewer saw `// MUTANT M21` at `platform.rs:159` while Step 10's mutation run was going. Line 159 holds the original condition again, and no `MUTANT` or `PROBE` marker is left.
- **The reviewer's checks that held:**
  - **N7:** `close_open_ended` runs after every connection has joined. The size and the closed row are stored in one transaction. The engine cannot produce a size mismatch.
  - **N8:** a crash between the move and `fail()` ends in B11's state.
  - **P6:** the stored final address passed `check_url`, and the every-byte session sends no request.
  - **P7:** matches std's `try_exists`.
  - **V9-2:** sleeps only inside `blocking`.
  - **Tests:** each new test fails without its fix.
- **issues:**

| Finding | Where | Problem | Decision |
|---|---|---|---|
| N9, minor, routed to @security | `session.rs:379-383`; `scheduler.rs:368` and `:419` | B11 checks the bytes before the rename (`session.rs:858`), so a mismatch in place proves the file under the final name is no longer what Sluice wrote. An antivirus may have changed it, or the user (a tag editor rewriting at the same size), or it is another file of that size. N8 moves it into the part path, where the next start (Q20) or a `remove` deletes it. That breaks R3 (never use a file Sluice may not own), and turns V9-1's check, the guard on R8-9's accepted risk, into a delete | **@security: fix.** Leave the file in place, as V9-1 did, and let the next start take the next free name. A leftover file the user can see is better than a delete they cannot undo. Step 7 again removes `unplace` |
| N10, minor | `platform.rs:101-104` | `write_zone_identifier` is public and can now wait about a second. Its doc does not say so | Fix in the same pass: the doc says it may wait about a second, so callers keep it off the async threads |
| P9, minor (spec) | DB spec line 56 | `total_bytes` is "written from the first answer (Q16)", but Q9 now writes it too, for a download of unknown size (N7). The other lines P9 names (19, 97, 103 and 129) were corrected by Step 11 after the review read them | Step 11 |

- **Routed to @security:** N9, decided above. V9-2's remaining gap (after about a second, the file still completes without a mark) is as V9-2 decided: a sharing violation that lasts longer is like any other error at that point.

### Step 7 again — the fourth rework (@coder), 2026-12-01: N9 and N10

| Finding | Test | Seen failing | Fix |
|---|---|---|---|
| N9 | engine `a_start_after_a_file_in_place_failed_its_checksum_leaves_that_file_alone`, which replaces the N8 engine test. A start after a mismatch in place leaves `a.bin` with its bytes and completes the download as `a (1).bin`, with nothing else left | "the file that failed its checksum was moved, changed or deleted" | `finish_placed` no longer moves the file. `unplace` is removed, and the V9-1 comment says why (N9) |
| N9 | transfer `a_file_in_place_that_fails_its_checksum_is_not_completed`: back to "the file stays where it is, still marked" | the same message | as above |
| N10 | none (a doc line) | none | the doc of `write_zone_identifier` says it may wait about a second, so callers keep it off the async threads |

- **Removed:** the log test of a failed move (`a_file_that_failed_its_checksum_and_cannot_move_back_is_logged`), since the move no longer exists. `tests/logging.rs` is back to its single R8-4 test.
- **Kept:** `a_file_in_place_that_cannot_be_read_stays_in_place`, with its doc updated.

**Step 7 output (the fourth rework):**

- **files_modified:**
  - `crates/engine/src/transfer/session.rs`
  - `crates/engine/src/platform.rs`
  - `crates/engine/tests/engine.rs`
  - `crates/engine/tests/transfer.rs`
  - `crates/engine/tests/logging.rs`
- **tests_added:** engine `a_start_after_a_file_in_place_failed_its_checksum_leaves_that_file_alone`, and the changed V9-1 transfer test.
- **summary:** a file in place that fails its checksum stays where it is, marked, and the next start takes the next free name (N9). The doc names V9-2's wait (N10).
- **Verification, 2026-12-01:**
  - `cargo fmt --all --check`: exit 0.
  - `cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
  - `cargo test --workspace --no-fail-fast`: exit 0, with 307 passed and 0 failed.

Next: Steps 8-11 on this diff (Step 11: P9 and the N9 sentence in the DB spec), then Step 12 and the end of the flow.

### Steps 8-11 on the fourth rework, 2026-12-01

#### Step 8 — review of the fourth rework (@reviewer, in the main session)

The diff removes 25 lines and changes tests, so it was reviewed here rather than by a subagent.

- **N9:** a mismatch in place leaves the file there, marked, and the download fails `checksum_mismatch`. The next start resets to byte 0 (Q20) and takes the next free name. `remove_now` deletes the target only for a completed download (`scheduler.rs:408-420`), so a remove keeps the file too.
- **A crash between the mark and the failure write:** the next start finds the same file, checks it, marks it again and fails again.
- **N10:** the doc is accurate.
- **Tests:** both N9 tests were seen RED against the N8 code, which is exactly the move being removed. `tests/logging.rs` is back to its reviewed single test. clippy confirms that no import is left unused.
- **approval_status:** approved.
- **issues:** none.

#### Step 9 — security re-check of the fourth rework (@security)

- The diff removes the one path that moved a file Sluice may not own into its part path, where Q20 or `remove` would delete it. The file keeps the mark that V9-1 writes before the failure.
- No command, capability or native-messaging handler changed.
- **vulnerabilities:** none new. V9-3 (Low) stands as a known limitation.
- **auth_coverage_confirmed:** true, on the same basis as the third rework's check.
- **approval_status:** approved.

#### Step 11 — spec notes for the fourth rework (@swagger, delegated to kamis-scribe)

- **DB spec line 56:** `total_bytes` is also written by the last checkpoint of a download of unknown size (N7). This is P9.
- **DB spec line 104:** the V9-1 bullet now says the file stays where it is (N9, which replaced N8's move), with the reason and R3.
- **DB spec line 108:** the reason now names the fourth review's N9.
- **Checked by the main session:**
  - The three lines were read against the code, and R3 is defined at line 88.
  - The brief's own check that "N8" appears nowhere conflicted with the sentence it asked for, which names N8's move on purpose.
- **Fields:**
  - The four OpenAPI fields are false, as in the third rework's Step 11: there is no HTTP API.
  - `all_endpoints_documented`: true.
  - `validation_passed`: true for these checks only. They are not an OpenAPI validation.

#### Step 10 — testing of the fourth rework (@tester), 2026-12-02

- **Gap found and closed:** `remove` is N9's other route to a delete, and no test held it. The new engine test `removing_a_download_whose_file_in_place_failed_its_checksum_keeps_that_file` covers it: after a mismatch in place, `remove(id, delete_file: true)` deletes the row and leaves the file in place. Mutant M24, in which `remove_now` deletes the target of an unfinished download, fails it.
- **Suite, 2026-12-02:**
  - `cargo fmt --all --check`: exit 0.
  - `cargo clippy --workspace --all-targets -- -D warnings`: exit 0.
  - `cargo test --workspace --no-fail-fast`: exit 0, with 308 passed and 0 failed.
- **Live:** `scripts\live\run.ps1 -Build release -Evidence .claude\evidence\transfer-engine` ran on the release build of 2026-12-02 00:02.
  - Windows' zone for 127.0.0.1 was Internet.
  - Exit 0, with all 55 checks passed, the four Mark-of-the-Web checks among them.
  - No temp folder was left.
- **Fields:**
  - `unit_tests_added`: none in this pass, since the change removes code. This rework's area is covered by the unit tests in the third rework's Step 10 list, namely `platform::tests` (V9-2) and `segments::tests` (N7).
  - `integration_tests_added`:
    - engine `removing_a_download_whose_file_in_place_failed_its_checksum_keeps_that_file` (Step 10)
    - engine `a_start_after_a_file_in_place_failed_its_checksum_leaves_that_file_alone` (Step 7)
    - the changed V9-1 transfer test
  - `error_paths_covered`:
    - a mismatch in place leaves the file, and the next start takes the next free name
    - removing that failed download, even with `delete_file`, keeps the file
    - a file in place that cannot be read fails `io` and completes later, as before
  - `openapi_spec_validated`: false, because there is no OpenAPI document.
  - `coverage_pct`: not measured. The coverage tools were declined.
  - `all_tests_passing`: true. 308 passed with exit 0, on 2026-12-02.
  - `live_verification`: passed.
  - `live_evidence`:
    - `.claude/evidence/transfer-engine/live-check-release-2026-12-02.txt`, redacted
    - `.claude/evidence/transfer-engine/window.png`, captured 2026-12-02 00:03: three complete downloads, the engine's error under the field for an `ftp://` address, and the status line.

Steps 8, 9, 10 and 11 on the fourth rework are done, and all approve. Next: Step 12, then the end of the flow.

## Step 12 — Documentation (@docs), 2026-12-02

Written from the code as built and the specs' "As built" notes, not from the Step 2 plan where the two differ. For example, the finish step leaves a file in place that fails its checksum (N9), and the connection budget rounds down.

- **`README.md`:**
  - New section "How a download runs":
    - the queue, connections, writing, resuming, failures, limits and names
    - the finish step, a file already in place (R8-9, N4, N7, P7, N9), quitting (D1) and staying awake
    - what is not in this version
  - Each choice comes with its reason (HTTP/1.1 only, flush before the progress write, no prompt on a changed file, never touching a file Sluice may not own). The section links the API and DB specs rather than repeating them. There is no Swagger to link, because there is no HTTP API.
  - The diagram shows the transfer path.
  - The layout table describes the engine as built and adds rows for `docs` and `.claude`.
  - The live-check row names `-Evidence`.
  - A new paragraph explains the Mark-of-the-Web tests' need for the Internet zone, how to check it, and why the tests stay strict. On 2026-11-29 and 30, this zone mapping made those tests fail on this machine.
  - Privacy now names redirect targets and Attachment Services.
- **`docs/Change-Log.md`** (new, from the `05_change_log` template): 8 rows.
  - Decisions: B3, B6, D1, the name lock of migration 2, and the single Attachment Services thread.
  - The change N9.
  - The four review rounds, as a bug-fix row.
  - The feature, as a scope addition.
  - "Approved By" says "Owner (delegated)", which the file defines.
- **Checked before writing:**
  - The tray item is "Quit Sluice" (`app/src-tauri/src/strings.rs:15`).
  - `sanitize` prefixes reserved device names (`filename.rs:19-53`).
  - `-Evidence` saves `window.png` (`run.ps1:121-123`).
  - The workspace version is 0.1.0.
  - The migration file dates from 27/11/2026.
- **Verified again on 2026-12-02, before the docs** (fresh run, not Step 10's record):
  - The zone for 127.0.0.1 is Internet.
  - `cargo fmt --all --check`: exit 0.
  - Native clippy and wasm clippy with `-D warnings`: exit 0.
  - `cargo test --workspace --no-fail-fast`: exit 0, with 308 passed and 0 failed across 16 result lines.

Step 12 output:

- **files_updated:** `README.md`, `docs/Change-Log.md`
- **summary:**
  - The README now explains how a download runs as built, with the reason for each choice, and links the API and DB specs for the contract.
  - `docs/Change-Log.md` starts the project's change log with this flow's decisions, the N9 change, the review rounds and the feature.

## End of flow, 2026-12-02

1. **Handoff:** `.claude/plans/transfer-engine.cycle-handoff.md` is deleted, and no handoff is left in `.claude/plans`.
2. **Enhancements:** `docs/Enhancements.md` is new, from the `08_enhancements` template. It holds one entry for the review-driven rework:
   - before and after for the main changes: R8-1/R8-4/N1, P1, R8-9/N4/V9-1/P6/P7, N7, V9-2 and N9
   - why, and the measured impact
   - the known limits P2 and V9-3
3. **Doc versions:** not applicable. There is no `docs/PRD.md` or `docs/Technical-Spec.md`.
4. **Pattern changes:** not applicable. There is no project `pattern.md`; the reviews ran without one, by the owner's decision.
5. **ADR:** `docs/adr/0002-migration-2-locks-existing-names.md`.
   - **Why this decision qualifies:** the name lock of migration 2 is the one decision of this flow that passes all three tests.
     - Hard to reverse: after it, no row says who chose its name.
     - Surprising: `UPDATE downloads SET name_locked = 1` runs on every row.
     - A real trade-off: a wrong lock costs a less useful name, and a wrong unlock replaces a chosen one.
   - It was written rather than offered, under the standing delegation. The owner may delete it.
   - **Not ADRs:**
     - N9 and the single Attachment Services thread are surprising and traded off, but easy to reverse in code.
     - HTTP/1.1 only (B3) is just as easy to reverse.
6. **Retro:** one line appended to `.claude/retro.md`.
7. **Memory:** `sluice-build-status` is updated.

A script checked the relative links in `README.md`, `docs/Change-Log.md`, `docs/Enhancements.md` and ADR 0002, and every one resolves.

The flow is complete. Nothing is committed: the whole flow is in the working tree, on top of `fb45f7a`.
