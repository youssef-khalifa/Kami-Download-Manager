# API design: transfer engine

| | |
| --- | --- |
| **Flow** | backend-feature, Step 5, slug `transfer-engine` |
| **Inputs** | [Plan](../../plans/transfer-engine.md) (decisions B1-B17 and D1-D5, tasks T1-T14), [onboarding contract](onboarding-sluice.md), [database design](../db/transfer-engine.md) |
| **Extends** | The onboarding contract. Anything not named here is unchanged: envelopes, response and error conventions, access control, browser and pipe messages |
| **Surfaces touched** | A. two commands, one event, three commands that now do more · B. five error codes mirrored · D. `--add` and `--quit` now act on transfers · E. engine API · F. new: the HTTP requests Sluice sends |

## Error codes added

The five codes join:

- `ErrorCode` in `sluice-protocol`
- `ErrorCode` and `ERROR_CODES` in `extension/src/protocol.ts`
- `error_text` in `app/ui/src/i18n.rs`
- `error_<code>` in `extension/_locales/en/messages.json`

| `ErrorCode` | Meaning | Appears in | HTTP-style class |
| --- | --- | --- | --- |
| `network` | The server could not be reached, or the connection broke, stalled or failed TLS, 10 times in a row without a new byte | `DownloadView.error` of a failed download | 502 / 504 |
| `http_status` | The server answered with a status Sluice cannot use (403, 404, 410 and so on), redirected more than 10 times, or sent more bytes than it announced | `DownloadView.error` | as received |
| `disk_full` | The drive has less free space than the bytes still missing, or a write failed for lack of space | `DownloadView.error` | 507 |
| `checksum_mismatch` | The finished file's SHA-256 is not `expected_sha256`. The part file is kept | `DownloadView.error` | 422 |
| `blocked` | Windows security or the antivirus refused or removed the finished file | `DownloadView.error` | 451 |

Existing codes get new uses:

| Code | New use |
| --- | --- |
| `conflict` | `start_download` on a completed download; `pause_download` on a completed or failed one |
| `io` | A disk error while writing, other than a full disk (`DownloadView.error`) |
| `unsupported_scheme`, `invalid_request` | A redirect to a scheme other than http(s), or to an address with a user name or password (`DownloadView.error`, from `check_url` on that hop) |
| `app_unavailable` | `start` or `pause` after the engine has shut down (`EngineError::Stopped`) |

Messages keep the existing rule: English, for logs and as a fallback, with no internal detail. A message stored on a download names the host and the status, but never the path or query of an address, because those can hold tokens. Examples:

- `"The server answered 404 Not Found"`
- `"example.org could not be reached: connection reset (10 attempts)"`
- `"Not enough free space on D:\\: 1.2 GB needed, 300 MB free"`

## A. Tauri commands and events

### Commands added

| Command (operation id) | Request `req` | Success | Errors | Permission |
| --- | --- | --- | --- | --- |
| `start_download` | `DownloadRef` | `DownloadView` | `not_found`, `conflict`, `database`, `app_unavailable` | `allow-start-download` |
| `pause_download` | `DownloadRef` | `DownloadView` | `not_found`, `conflict`, `database`, `app_unavailable` | `allow-pause-download` |

Both are listed in `command::ALL`, so the build script generates their permissions. `capabilities/main.json` grants them to the `main` window only, like every other command.

| Command | Download's status | Result |
| --- | --- | --- |
| `start_download` | `queued`, `paused`, `failed` | `active` at once, however many queue slots are free (B13). A download in the Main queue keeps its place and counts toward the queue's `max_active` while it runs (D5). From `failed`, `error` and the failure count are cleared |
| | `active` | No change; the view is returned, so a second click is harmless |
| | `completed` | `conflict`: `"download 41 is completed"`, `field: "id"` |
| `pause_download` | `queued`, `active` | `paused`. For an active download the command returns once the transfer has stopped and its progress is saved, so the returned `received_bytes` is where a resume starts |
| | `paused` | No change |
| | `completed`, `failed` | `conflict` |

### Commands that now do more

| Command | Onboarding | Now |
| --- | --- | --- |
| `add_download` | Stored the download | Also runs it. `start: "queue"` waits for a free slot in the Main queue (3 at once, from the queue's `max_active`). `"now"` starts at once outside the queues. `"paused"` waits for `start_download`. The reply is the stored view, sent before the first request goes out, so its status is `queued` or `paused`; `downloads:changed` follows with `active` |
| `remove_download` | Deleted the row and the part file | Stops a running transfer first. Then it deletes the part file (unfinished downloads) or, with `delete_file`, the finished file, but only when no other download points at the same file (R5). Then the row |
| `update_settings` | Saved | `speed_limit_bps`, `max_connections` and `max_connections_per_host` reach running transfers at once. Lowering a connection limit closes no open connection; it only holds back new ones until the count is below the limit |

### Status changes

| From | Event | To | Notes |
| --- | --- | --- | --- |
| `queued`, in the Main queue | A slot frees up (fewer than `max_active` of the queue are active) | `active` | Lowest position first, then lowest id (Q6) |
| `queued`, outside the queues | Added with `now`, or found when the engine starts | `active` | At once |
| `queued`, `paused`, `failed` | `start_download` | `active` | |
| `queued`, `active` | `pause_download` | `paused` | |
| `active` | The file is complete and saved | `completed` | Leaves its queue |
| `active` | A fatal answer, 10 failures without progress, a full disk, a checksum mismatch, a blocked file | `failed` | `error` says why. It keeps its queue place and waits for `start_download` |
| `active` | The file changed on the server | `active` | Progress goes back to 0 and the download carries on (B6); the log records it |
| `active` | Clean quit (`--quit`, or Quit in the tray) | `queued` | The next start continues it: queue members in queue order, the others at once (D1) |
| `active` | Crash or power loss | `paused` | At the next start (Q14). Nothing restarts by itself after a crash |
| any | `remove_download` | (row gone) | |

The phases inside `active` (connecting, transferring, retrying, checking, saving) are runtime state and are not sent in version 1.

### Event added: `downloads:progress`

| Event | Payload | Sent when |
| --- | --- | --- |
| `downloads:progress` | `[ProgressTick]`, one entry per active download | Every 250 ms while at least one download is active. Never empty; nothing while idle |

`downloads:changed` keeps its shape. It now also carries:

- every status change, at once
- the new name after a rename
- `received_bytes` at each checkpoint (every 5 s while active)

So the window needs no change to show progress; `downloads:progress` adds live speed and time left. When the interface falls behind, progress ticks are dropped, because the next tick replaces them. Unlike `downloads:changed`, no resync is sent.

### DTOs (`sluice-protocol`)

```rust
pub mod command {
    pub const START_DOWNLOAD: &str = "start_download";   // added
    pub const PAUSE_DOWNLOAD: &str = "pause_download";   // added
    // ALL lists all 9 commands
}

pub mod event {
    pub const DOWNLOADS_PROGRESS: &str = "downloads:progress";   // added
}

/// One active download in a `downloads:progress` batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressTick {
    pub id: i64,
    pub received_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,   // absent while the size is unknown
    pub speed_bps: u64,             // bytes per second over the last 2 seconds
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_secs: Option<u64>,      // rounded up; absent when the size is unknown or speed_bps is 0
}
```

`start_download` and `pause_download` reuse `DownloadRef` and `DownloadView`.

### Examples

`start_download` with `{ "req": { "id": 44 } }` on a failed download returns:

```json
{ "id": 44, "url": "https://example.org/files/tool-2.1.zip", "file_name": "tool-2.1.zip",
  "save_dir": "C:\\Users\\me\\Downloads", "status": "active", "source": "manual", "queue_id": 1,
  "total_bytes": 10485760, "received_bytes": 4194304, "created_at": 1764240000000 }
```

A failed download, as `downloads:changed` reports it:

```json
{ "upserted": [ { "id": 45, "url": "https://example.org/files/old.zip", "file_name": "old.zip",
  "save_dir": "C:\\Users\\me\\Downloads", "status": "failed", "source": "browser", "browser": "edge",
  "queue_id": 1, "received_bytes": 0,
  "error": { "code": "http_status", "message": "The server answered 404 Not Found" },
  "created_at": 1764240100000 } ], "removed": [] }
```

`pause_download` with `{ "req": { "id": 41 } }` on a completed download rejects with:

```json
{ "code": "conflict", "message": "download 41 is completed", "field": "id" }
```

`downloads:progress`, with one download of unknown size:

```json
[
  { "id": 42, "received_bytes": 5242880, "total_bytes": 10485760, "speed_bps": 2097152, "eta_secs": 3 },
  { "id": 46, "received_bytes": 1048576, "speed_bps": 524288 }
]
```

## B. Browser protocol

No message changes. An accepted offer now downloads at once (`start: "now"`).

`ErrorBody` is part of surface B, so the extension mirrors the five new codes in `ErrorCode` and `ERROR_CODES` and has an `error_<code>` string for each. This flow never sends them to a browser.

## D. Command line

- `--add <url>` now downloads at once.
- `--quit` stops the transfers within 3 seconds, then exits. The transfers continue at the next start (D1).

## E. Engine API (Rust, `sluice-engine`)

```rust
pub struct EngineConfig {
    pub data_dir: PathBuf,
    pub default_download_dir: PathBuf,
    pub transfer: TransferConfig,          // added
    pub runtime: tokio::runtime::Handle,   // added: the scheduler and the transfers run here
}

/// Timings and sizes. `Default` gives the production values below; tests shrink them.
#[derive(Debug, Clone)]
pub struct TransferConfig {
    pub piece_min_bytes: u64,            // 1 MiB
    pub piece_max_bytes: u64,            // 32 MiB
    pub piece_target: Duration,          // 2 s: a piece is about this much data at the current speed
    pub min_segment_bytes: u64,          // 1 MiB: no split leaves less
    pub ramp_interval: Duration,         // 500 ms: connections double this often after the first 206
    pub checkpoint_interval: Duration,   // 5 s
    pub stall_window: Duration,          // 30 s
    pub stall_min_bytes: u64,            // 1 KiB: less than this in one window is a stall
    pub connect_timeout: Duration,       // 15 s
    pub backoff_base: Duration,          // 1 s
    pub backoff_cap: Duration,           // 60 s
    pub retry_after_cap: Duration,       // 10 min
    pub max_failures: u32,               // 10 in a row without a new byte
    pub max_redirects: u32,              // 10
    pub progress_interval: Duration,     // 250 ms
    pub speed_window: Duration,          // 2 s
}

impl Engine {
    /// As before, then spawns the scheduler on `config.runtime`. The scheduler starts the
    /// queued downloads outside the queues (Q15) and fills the Main queue (Q6, Q7).
    pub fn open(config: EngineConfig) -> Result<Engine, EngineError>;
    pub async fn start(&self, id: DownloadId) -> Result<Download, EngineError>;   // added
    pub async fn pause(&self, id: DownloadId) -> Result<Download, EngineError>;   // added
    /// Now stops a running transfer first, and keeps a completed file another row points at (R5).
    pub async fn remove(&self, id: DownloadId, delete_file: bool) -> Result<(), EngineError>;
    pub async fn shutdown(&self);                                                 // added
    // add, list, get, settings, update_settings, subscribe, data_dirs: as before.
    // add and update_settings now also tell the scheduler.
}

pub enum EngineEvent {
    Upserted(Arc<Download>),
    Removed(DownloadId),
    SettingsChanged(Arc<Settings>),
    Progress(Arc<Vec<ProgressTick>>),   // added: one batch per progress_interval while active
}

pub enum EngineError {
    // as before, plus:
    WrongStatus { id: DownloadId, status: DownloadStatus },   // conflict, field "id": "download {id} is {status}"
    Stopped,                                                  // app_unavailable: start or pause after shutdown
}

pub struct Download { /* as before, plus */ pub name_locked: bool }
```

`shutdown()` does four things, in order:

1. Stops the scheduler from starting anything new.
2. Cancels every transfer. Each one writes a final checkpoint: sync first, then the segment rows.
3. Returns every `active` row to `queued` (Q21, D1).
4. Releases the keep-awake request.

It is idempotent. Afterwards `start` and `pause` return `EngineError::Stopped`. `add`, `list`, `get`, `remove` and the settings keep working on the store; a download added then starts at the next open.

The app calls `shutdown` on `RunEvent::Exit` and waits at most 3 s. Anything not saved by then is covered by the last 5-second checkpoint, and Q14 pauses those rows at the next start.

While at least one transfer runs, the engine asks Windows not to sleep (`ES_CONTINUOUS | ES_SYSTEM_REQUIRED`, B14). The display may still turn off.

## F. Requests Sluice sends (new)

The HTTP requests of a transfer. The engine builds one transfer client (`http.rs`):

- reqwest, HTTP/1.1 only (B3), keep-alive pool
- rustls with the operating system's verifier, no exceptions
- the system proxy
- connect timeout 15 s
- automatic redirects and the automatic Referer turned off, because the engine handles both (below)

### Headers

| Header | Value | When |
| --- | --- | --- |
| `Range` | `bytes=<start>-<end>`, inclusive and bounded | Every request. The first is `bytes=0-<piece-1>` |
| `If-Range` | The stored strong ETag, else `Last-Modified` | Every ranged request after the download's first answer, including after a restart. Never a weak ETag (`W/"..."`) |
| `User-Agent` | The download's stored user agent (the browser's, for offers), else `Sluice/<version>` | Every request |
| `Referer` | The stored referrer in full on requests to its own origin; only its origin (`https://example.org/`) on other origins; nothing when that would go from https to http | Every request, when a referrer is stored |
| `Accept-Encoding` | `identity` | Every request, so byte offsets are file offsets |
| `Accept` | `*/*` | Every request |

Never sent in this flow: `Cookie` (the capture flow, R7), `Authorization`, or credentials of any kind. Credentials in addresses are refused at add time and on every redirect.

### Redirects (R2)

The engine follows 301, 302, 303, 307 and 308 with a `Location` itself:

- The target is resolved against the current address and checked with `check_url`: http or https, no user name or password, at most 8,192 bytes. A failure fails the download with that code.
- At most 10 hops (`max_redirects`). An eleventh fails the download with `http_status`.
- Every hop is a GET with the same `Range` and `If-Range`.
- Each hop counts against its own host's connection limit.
- The last address is stored as `final_url` and used for the rest of the session. After a restart, requests begin again at `url`, so signed redirects are fresh.

### Answers

| Answer | To | Meaning | What happens |
| --- | --- | --- | --- |
| 206 with `Content-Range: bytes <a>-<b>/<total>`, where `a` is the start asked for, `b` is at most the end asked for, and the total matches the known one (the first answer learns it) | any ranged request | piece accepted | Bytes `a` to `b` are written; at most `b - a + 1` bytes are taken (R6) |
| 206 whose start, end or total does not match | the first request | ranges cannot be trusted | `resumable` becomes false; the download continues on one connection, with a request without `Range` |
| | a later request | the file changed, or the answer is wrong | A different total: restart from 0 (B6). Otherwise a failed attempt, retried |
| 200 | the first request | no range support | `resumable` becomes false. This connection streams the whole body as one segment; no splits |
| 200 | a request with `If-Range` | the file changed | Restart from 0. The 200 body becomes the new first answer |
| 416 with `Content-Range: bytes */0` | the first request | the file is empty | Completes with 0 bytes |
| 416 | the first request, otherwise | ranges are not usable | One connection, without `Range` |
| 416 | a later request | the file shrank | Restart from 0 |
| 408, 429, 500, 502, 503, 504 | any | temporary | Retry the piece after `Retry-After` (seconds or a date, at most 10 minutes), otherwise after back-off. 429 and 503 also hold back new connections to that host for this download until the wait is over (B8) |
| 3xx without `Location`, 304, any other 4xx or 5xx | any | fatal | `failed` with `http_status` |
| Network error, TLS error, connect timeout, a stall (under 1 KiB in 30 s), a body cut short | any | temporary | Retry the piece |
| More bytes than `Content-Length`, the range or the known total | any | broken answer | `failed` with `http_status`. The excess is never written (R6) |

A 200 body with neither a length nor chunked encoding ends when the connection closes (the HTTP/1.0 rule).

### Retries and limits

- **Back-off:** full jitter, a random wait between 0 and min(60 s, 1 s × 2ⁿ), where n counts this piece's failures.
- **Failure:** 10 failures in a row across the download's connections, without a new byte, fail the download. The code is the last failure's (`network` or `http_status`).
- **Connections per download:** at most `max_connections`, and at most one per MiB still missing (rounded up).
- **Connections per host:** at most `max_connections_per_host`, across all downloads (B8).
- **Speed:** one token bucket for all downloads, `speed_limit_bps` (0 = off), drawn as data is read.
- **Pieces:** about 2 s of data at the connection's current speed, from 1 to 32 MiB (B4).
- **Splits:** when a connection is free, the unfinished segment with the most bytes left is cut at the middle of what remains after its owner's piece in flight. No segment is left under 1 MiB (B5).
- **Ramp:** after the first 206, the connections double every 500 ms up to the budget.

### Names from the server (B12, R4)

When `name_locked` is false and the transfer starts from byte 0, the first answer can rename the download before any byte is written. The new name is taken from:

1. `Content-Disposition`: `filename*` (RFC 8187, UTF-8 or ISO-8859-1), else `filename` (quoted or a token, taken as it is)
2. else the last path segment of the final address, percent-decoded

The result goes through `filename::sanitize` and `unique_name`, so a clash gives `download (1).zip`. An unusable value keeps the current name. A locked name is never replaced.

## Limits changed

| Item | Onboarding | Now |
| --- | --- | --- |
| `file_name` after sanitising | at most 200 characters | At most 200 UTF-16 code units (R4), the unit NTFS counts. A character is never split |
| Server values stored on a download | none | A value longer than its column allows is used in memory for the session and not stored: an ETag over 1,024 characters, Last-Modified over 128, Content-Type over 255, a final address over 8,192 |

## Validation fields

- `endpoints`:
  - commands `start_download` and `pause_download`
  - event `downloads:progress`
  - changed behaviour of `add_download`, `remove_download` and `update_settings`
  - engine `start`, `pause`, `shutdown` and the new `remove` behaviour
  - outgoing HTTP GET with ranges (surface F)
- `schemas`:
  - `ProgressTick`
  - `DownloadRef` and `DownloadView`, reused
  - `TransferConfig` and the new `EngineConfig` fields
  - `EngineEvent::Progress`
  - `EngineError::WrongStatus` and `Stopped`
  - `Download.name_locked`
- `error_handling`:
  - the codes `network`, `http_status`, `disk_full`, `checksum_mismatch` and `blocked`
  - new uses of `conflict`, `io`, `unsupported_scheme` and `app_unavailable`
  - the command error table
  - the answer table and the retry policy
