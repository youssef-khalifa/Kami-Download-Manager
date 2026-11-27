# API design: Sluice (onboarding)

| | |
| --- | --- |
| **Flow** | onboarding, Step 4, slug `onboarding-sluice` |
| **Inputs** | [Architecture plan](../../plans/onboarding-sluice.md), [database design](../db/onboarding-sluice.md) |
| **Surfaces** | A. Tauri commands and events (UI ↔ app) · B. Browser protocol version 1 (extension ↔ app, through the host) · C. Pipe-only messages (host ↔ app) · D. Command line · E. Engine API (Rust, app → engine) |
| **Day 1** | Rows marked **day 1** are built in the scaffold; rows marked **later** are specified now and built by the named flow |

## Conventions

### Shapes

- JSON in UTF-8. Field names are `snake_case` everywhere (plan DP13); enum values are `snake_case` strings.
- Optional fields are left out when empty, never sent as `null`, except where a row says otherwise.
- Unknown fields are ignored; known fields are validated (plan DP11).
- Ids are integers (`DownloadId`, plan DP12). Times are Unix milliseconds. Sizes are bytes. All are JSON numbers, safe in JavaScript up to 2^53.
- Rust types live in `sluice-protocol`; `extension/src/protocol.ts` mirrors surface B field for field.

### Response conventions

- **Tauri commands:** a success returns the value itself with no wrapper (`null` when there is nothing to return). Every command takes no argument or exactly one argument named `req`, so JavaScript and Rust argument casing never matters.
- **Browser and pipe protocol:** every message is an envelope `{ "v": 1, "id"?: u32, "re"?: u32, "type": "...", "body"?: {...} }`. A request carries `id` (chosen by the sender, unique per connection; the host uses `0` for its own requests). A reply carries `re` equal to the request's `id`. An event carries neither.
- **Events to the UI:** Tauri events named `<area>:<what>` with a JSON payload.

### Error conventions

One error shape for every surface:

```json
{ "code": "conflict", "message": "Another unfinished download already writes D:\\Downloads\\setup.exe", "field": "file_name" }
```

- `code` is an `ErrorCode` (below) and doubles as the UI's string key: the UI shows `error.<code>` from its string table, so `message` is English for logs and the fallback.
- `field` (optional) names the offending request field.
- Tauri commands reject their promise with this object; browser replies use `"type": "error"` with it as `body`.
- Internal details (SQL text, paths of other users, stack traces) never leave the app; they go to the log.

| `ErrorCode` | Meaning | HTTP-style class |
| --- | --- | --- |
| `invalid_request` | Malformed input, out-of-range value, control characters | 400 |
| `unsupported_scheme` | URL is not `http` or `https` | 400 |
| `too_large` | Message or field over its limit | 400 / 413 |
| `version_mismatch` | Envelope `v` is not 1 | 400 |
| `unknown_type` | Message `type` not known | 400 |
| `not_found` | No download with this id | 404 |
| `conflict` | Target already written by an unfinished download, or an action that does not fit the current status | 409 |
| `capture_disabled` | Capture is off in settings | policy |
| `private_window` | Offer from a private window while that is not allowed | policy |
| `busy` | Rate or connection limit reached | 429 |
| `app_unavailable` | The host could not reach or start the app | 503 |
| `io` | Disk error | 500 |
| `database` | Store error | 500 |
| `internal` | A bug; details only in the log | 500 |

`network` and `http_status` arrive with the download feature.

### Access control ("auth" and permission keys)

No accounts and no roles (plan D4, D6); each surface is guarded by who can reach it:

| Surface | Guard |
| --- | --- |
| A. Tauri commands | Allowed only for the window labelled `main`, which loads only the bundled UI. `tauri-build` generates one permission per app command, `allow-<command-name-in-kebab-case>` (for example `allow-list-downloads`), and `capabilities/main.json` grants exactly the day-1 list. No remote URL is ever given IPC access. |
| B. Browser protocol | The browser starts the host only for the extension ids in the host manifest (`allowed_origins` for Chrome and Edge, `allowed_extensions` for Firefox). The host reports the origin in `client_hello`, and the app logs it. |
| C. Pipe | DACL with a single entry for the current user's SID, remote clients rejected, first instance enforced (a squatted name makes the app refuse to start the pipe and log it), at most 8 connections, at most 20 messages per second per connection (burst 40), otherwise `busy`. |
| D. Command line | Same user only (single-instance channel of the Tauri plug-in); arguments are validated like any other input. |

Every message from B, C and D is untrusted input: the app re-validates it even though the host checked the envelope.

### Limits (`sluice_protocol::validate`)

| Item | Limit |
| --- | --- |
| One frame or message | 1 MiB (Chrome itself caps host → browser at 1 MB) |
| `url`, `final_url`, `referrer`, `tab_url` | 8,192 bytes; absolute `http` or `https`; no user name or password inside the URL |
| `file_name` hint | 1,024 bytes before sanitising. After (`filename::sanitize`): the last path component only; Windows-forbidden, control and hidden characters (Unicode format characters such as U+202E, the line and paragraph separators, noncharacters) become `_`; reserved device names get a `_` prefix; at most 200 characters, leaving room for a clash suffix such as `(9999)` and for `.sluice-part` within NTFS's 255 |
| `save_dir` | Absolute path, 1,024 bytes |
| `user_agent`, `mime` | 1,024 and 255 bytes |
| `cookies` (later) | 16,384 bytes; memory only, never logged or stored |
| Any text field | No control characters (U+0000 to U+001F, U+007F to U+009F) |
| `list_downloads.limit` | 1 to 1,000, default 200 |

## A. Tauri commands and events

| Command (operation id) | Request `req` | Success | Errors | When |
| --- | --- | --- | --- | --- |
| `list_downloads` | `ListDownloads` | `DownloadPage` | `invalid_request`, `database` | day 1 |
| `get_download` | `DownloadRef` | `DownloadView` | `not_found`, `database` | day 1 |
| `add_download` | `AddDownload` | `DownloadView` | `invalid_request`, `unsupported_scheme`, `too_large`, `conflict`, `io`, `database` | day 1 (stores; running starts with the download feature) |
| `remove_download` | `RemoveDownload` | `null` | `not_found`, `io`, `database` | day 1 |
| `get_settings` | none | `Settings` | `database` | day 1 |
| `update_settings` | `SettingsPatch` | `Settings` | `invalid_request`, `database` | day 1 |
| `app_info` | none | `AppInfo` | none | day 1 |
| `start_download`, `pause_download` | `DownloadRef` | `DownloadView` | `not_found`, `conflict` | later: download feature |
| `open_file`, `show_in_folder` | `DownloadRef` | `null` | `not_found`, `conflict` (not completed), `io` | later: download feature |
| `probe_url` | `ProbeUrl { url }` | `ProbeResult { file_name, total_bytes?, resumable, content_type? }` | `invalid_request`, `unsupported_scheme`, `network` | later: download feature |
| `get_queue`, `update_queue` | `QueueRef`, `QueuePatch` | `QueueView` | `not_found`, `invalid_request` | later: queue feature |

| Event | Payload | Sent when | When |
| --- | --- | --- | --- |
| `downloads:changed` | `DownloadsChanged { upserted: [DownloadView], removed: [DownloadId] }` | A download is added, removed or changes status | day 1 |
| `settings:changed` | `Settings` | Settings saved from any source | day 1 |
| `browsers:changed` | `{ "browsers_connected": u32 }` | A host connects or disconnects | day 1 |
| `downloads:progress` | `[ProgressTick { id, received_bytes, total_bytes?, speed_bps, eta_secs? }]`, at most 4 per second | While downloads are active | later: download feature |

### DTOs

```rust
pub struct ListDownloads {            // all fields optional in JSON
    pub statuses: Vec<DownloadStatus>, // default empty = every status
    pub before_id: Option<i64>,        // keyset cursor: ids lower than this, newest first
    pub limit: Option<u32>,            // default 200, 1..=1000
}
pub struct DownloadPage { pub items: Vec<DownloadView>, pub next_before_id: Option<i64> }
pub struct DownloadRef { pub id: i64 }
pub struct AddDownload {
    pub url: String,
    pub file_name: Option<String>,      // hint; sanitised; default from the URL
    pub save_dir: Option<String>,       // absolute; default Settings.download_dir
    pub start: StartMode,               // default "queue"
    pub expected_sha256: Option<String>,// 64 hex characters, any case, stored lowercase
}
pub enum StartMode { Queue, Now, Paused }   // "queue": end of the Main queue; "now": outside queues, starts at once; "paused": outside queues, waits
pub struct RemoveDownload { pub id: i64, pub delete_file: bool }   // delete_file default false
pub struct DownloadView {
    pub id: i64, pub url: String, pub file_name: String, pub save_dir: String,
    pub status: DownloadStatus, pub source: DownloadSource, pub browser: Option<BrowserKind>,
    pub queue_id: Option<i64>, pub total_bytes: Option<u64>, pub received_bytes: u64,
    pub error: Option<ErrorBody>, pub created_at: i64, pub completed_at: Option<i64>,
}
pub struct AppInfo { pub version: String, pub data_dir: String, pub pipe_name: String, pub browsers_connected: u32 }
pub enum DownloadStatus { Queued, Active, Paused, Completed, Failed }
pub enum DownloadSource { Manual, Browser, CommandLine }
pub enum BrowserKind { Chrome, Edge, Firefox, Other }
```

`Settings` (stored one key per field, plan database notes; ranges checked by `Settings::validate`):

| Field | Type | Default | Rule |
| --- | --- | --- | --- |
| `download_dir` | string | Windows Downloads folder | absolute path |
| `max_connections` | u8 | 8 | 1..=32, per download |
| `max_connections_per_host` | u8 | 8 | 1..=32 |
| `speed_limit_bps` | u64 | 0 | 0 = unlimited, otherwise at least 16,384 |
| `capture_enabled` | bool | true | |
| `capture_extensions` | [string] | 46 common types: archives (`7z bz2 cab gz iso lz lzma rar tar tgz xz zip zst`), programs (`apk appx appxbundle deb dmg exe msi msix msixbundle pkg rpm`), media (`aac avi flac flv m4a m4v mkv mov mp3 mp4 mpeg mpg ogg opus wav webm wma wmv`), documents (`epub pdf`), disk images (`bin img`) | each 1-16 of `[a-z0-9]`, at most 200 |
| `capture_min_bytes` | u64 | 0 | |
| `capture_private_windows` | bool | false | |
| `start_app_on_capture` | bool | true | |
| `notify_on_complete` | bool | true | |
| `start_with_windows` | bool | false | |

`SettingsPatch` has the same fields, each optional; only the fields present change, and the whole result is validated before it is saved.

### Examples (day 1)

`list_downloads` with `{ "req": { "limit": 2 } }` returns:

```json
{
  "items": [
    { "id": 42, "url": "https://example.org/files/tool-2.1.zip", "file_name": "tool-2.1.zip",
      "save_dir": "C:\\Users\\me\\Downloads", "status": "queued", "source": "browser", "browser": "firefox",
      "queue_id": 1, "total_bytes": 10485760, "received_bytes": 0, "created_at": 1764240000000 },
    { "id": 41, "url": "https://example.org/a.iso", "file_name": "a.iso", "save_dir": "C:\\Users\\me\\Downloads",
      "status": "completed", "source": "manual", "total_bytes": 734003200, "received_bytes": 734003200,
      "created_at": 1764230000000, "completed_at": 1764231000000 }
  ],
  "next_before_id": 41
}
```

`add_download` with `{ "req": { "url": "ftp://example.org/x" } }` rejects with:

```json
{ "code": "unsupported_scheme", "message": "Only http and https addresses can be downloaded", "field": "url" }
```

`add_download` with `{ "req": { "url": "https://example.org/setup.exe", "start": "queue" } }` while an unfinished download already writes `setup.exe` in the same folder, or the file already exists: the engine picks `setup (1).exe` (then `(2)`, and so on), as browsers do, whether the name came from the URL, the browser or the user. `conflict` is kept for status clashes and for the rare race where the unique index still rejects the insert.

## B. Browser protocol, version 1

Carried over native messaging (extension ↔ host: 4-byte length in native byte order, little-endian on x64, then UTF-8 JSON) and over the pipe (host ↔ app: same framing). The host relays B messages unchanged after checking the envelope and the size; it answers locally only when the app is not running.

| Type | Direction | Kind | Body | Reply | When |
| --- | --- | --- | --- | --- | --- |
| `hello` | extension → app | request | `{ extension_version, browser: BrowserKind, user_agent }` | `welcome` | day 1 |
| `welcome` | app (or host) → extension | reply | `{ app_version?, app_running: bool, capture?: CaptureSettings }` | none | day 1 |
| `offer` | extension → app | request | `Offer` (below) | `offer_result` | day 1 (context menu); download takeover later |
| `offer_result` | app (or host) → extension | reply | `{ decision: "accepted" \| "declined", download_id?: i64, reason?: ErrorBody }` | none | day 1 |
| `ping` | extension → app | request | none | `pong` | day 1 |
| `pong` | app (or host) → extension | reply | none | none | day 1 |
| `app_state` | host → extension | event | `{ app_running: bool }` | none | day 1 |
| `capture_settings` | app → extension | event | `CaptureSettings` | none | later: capture flow |
| `error` | any → sender | reply | `ErrorBody` | none | day 1 |

```rust
pub struct Offer {
    pub url: String,
    pub final_url: Option<String>,
    pub referrer: Option<String>,
    pub file_name: Option<String>,           // the browser's suggested name
    pub mime: Option<String>,
    pub total_bytes: Option<u64>,
    pub tab_url: Option<String>,
    pub private_window: bool,                // default false
    pub source: OfferSource,                 // "context_menu" | "download"
    pub browser_download_id: Option<u32>,    // for the takeover flow
    pub start_app: bool,                     // default true; the host launches the app only when true
    pub cookies: Option<String>,             // later: Cookie header, memory only
}
pub struct CaptureSettings {
    pub enabled: bool, pub extensions: Vec<String>, pub min_bytes: u64,
    pub private_windows: bool, pub start_app: bool,
}
```

Offer decisions:

| Situation | Answer |
| --- | --- |
| Valid offer, capture on (or `source` is `context_menu`) | `offer_result` accepted with `download_id`; the download is added with `source: "browser"`, `start: "now"`, the original `url` (the engine follows redirects itself; `final_url` is not stored in version 1) |
| `capture_enabled` false and `source` is `download` | `offer_result` declined, `reason.code = "capture_disabled"` |
| `private_window` true, `capture_private_windows` false and `source` is `download` | declined, `private_window` |
| `source` is `context_menu` | Both capture rules above are skipped: the click is an explicit request (plan S3, S10) |
| App closed and `start_app` false, or the app did not answer within 10 seconds of being started | declined (by the host), `app_unavailable` |
| Malformed body | `error` with `invalid_request` or `unsupported_scheme` |
| Storing failed (`conflict`, `io`, `database`) | `offer_result` declined with that reason |

Example exchange (context-menu click, app running):

```json
{ "v": 1, "id": 7, "type": "offer", "body": { "url": "https://example.org/files/tool-2.1.zip", "referrer": "https://example.org/downloads", "source": "context_menu", "start_app": true } }
{ "v": 1, "re": 7, "type": "offer_result", "body": { "decision": "accepted", "download_id": 42 } }
```

The takeover rule for browser downloads (capture flow): ask first, cancel the browser's download only after `accepted`, otherwise resume it; never both.

## C. Pipe-only messages (host ↔ app)

| Type | Direction | Kind | Body | When |
| --- | --- | --- | --- | --- |
| `client_hello` | host → app | request, `id` 0, first message on every connection | `{ host_version, family: "chromium" \| "firefox", origin }` where `origin` is `chrome-extension://<id>/` or the Firefox add-on id | day 1 |
| `server_hello` | app → host | reply | `{ app_version }` | day 1 |

Host behaviour (day 1):

1. Start: read the origin from the command line. Chrome and Edge pass `chrome-extension://<id>/` (and `--parent-window=<n>`); Firefox passes the manifest path and the add-on id.
2. Try the pipe once. If the app is running, send `client_hello`; then relay both ways.
3. App not running: answer `hello` with `welcome { app_running: false }` and `ping` with `pong`. On `offer` with `start_app` true, start `sluice.exe --background` from the host's own folder, wait up to 10 seconds for the pipe, then deliver the offer; otherwise decline with `app_unavailable`.
4. While disconnected, try the pipe every 2 seconds; on connect, send `client_hello`, then the event `app_state { app_running: true }`; on loss, `app_state { app_running: false }`.
5. End when the browser closes stdin. Nothing but frames is ever written to stdout; logs go to `<data>\logs\host-*.log`.

## D. Command line

```text
sluice.exe [--background] [--add <url>]... [--quit]
```

| Arguments | Effect |
| --- | --- |
| none | Open the main window, or focus it when the app already runs |
| `--background` | Start in the tray without a window (used by the host and by start with Windows) |
| `--add <url>` (repeatable) | Add each address with `source: "command_line"`, `start: "now"`; invalid addresses are logged and skipped |
| `--quit` | Ask the running instance to exit |

A second launch forwards its arguments to the running instance (single-instance plug-in), which applies them as above. Unknown arguments: usage text in the log, exit code 2 when it is the first instance.

## E. Engine API (Rust, `sluice-engine`)

```rust
pub struct EngineConfig { pub data_dir: PathBuf, pub default_download_dir: PathBuf }

impl Engine {
    pub fn open(config: EngineConfig) -> Result<Engine, EngineError>;          // opens the store, migrates, pauses interrupted downloads
    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<EngineEvent>;
    pub async fn add(&self, new: NewDownload) -> Result<Download, EngineError>;
    pub async fn list(&self, query: ListQuery) -> Result<Page<Download>, EngineError>;
    pub async fn get(&self, id: DownloadId) -> Result<Download, EngineError>;
    pub async fn remove(&self, id: DownloadId, delete_file: bool) -> Result<(), EngineError>;
    pub fn settings(&self) -> Settings;
    pub async fn update_settings(&self, patch: SettingsPatch) -> Result<Settings, EngineError>;
}

// Arc: the broadcast channel clones every event for each subscriber.
pub enum EngineEvent { Upserted(Arc<Download>), Removed(DownloadId), SettingsChanged(Arc<Settings>) }

pub struct NewDownload {
    pub url: String, pub file_name: Option<String>, pub save_dir: Option<String>,
    pub start: StartMode, pub source: DownloadSource, pub browser: Option<BrowserKind>,
    pub referrer: Option<String>, pub user_agent: Option<String>,
    pub expected_sha256: Option<String>, pub total_bytes_hint: Option<u64>, pub mime_hint: Option<String>,
}

pub enum EngineError {   // thiserror; code() maps each variant to an ErrorCode; to_body() is the wire form
    Invalid(ErrorBody),                                 // invalid_request / unsupported_scheme / too_large, with field
    NotFound(DownloadId),                               // not_found
    TargetInUse(PathBuf),                               // conflict
    DatabaseTooNew { found: u32, known: u32 },          // database
    Database(rusqlite::Error),                          // database (generic message on the wire)
    Io(std::io::Error),                                 // io
    Http(reqwest::Error),                               // internal (download feature)
    Task(String),                                       // internal: a blocking task failed
}
```

The engine validates `NewDownload` itself (the same `validate` helpers), so every entry point (UI, offer, command line) gets the same checks.

## Validation fields

- `endpoints`: A: `list_downloads`, `get_download`, `add_download`, `remove_download`, `get_settings`, `update_settings`, `app_info` (day 1) plus 7 later; events `downloads:changed`, `settings:changed`, `browsers:changed` (day 1) plus `downloads:progress`; B: `hello`, `welcome`, `offer`, `offer_result`, `ping`, `pong`, `app_state`, `error` (day 1) plus `capture_settings`; C: `client_hello`, `server_hello`; D: command line.
- `response_conventions`: value-only command results with a single `req` argument; envelopes with `id`, `re` and events; snake_case JSON; ignored unknown fields.
- `error_conventions`: one `ErrorBody { code, message, field? }` on every surface; `code` doubles as the UI string key; table of 14 codes.
