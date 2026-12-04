# API design: media capture

| | |
| --- | --- |
| **Flow** | fullstack-feature, Step 5, slug `media-capture` |
| **Inputs** | [Plan](../../plans/media-capture.md) (decisions C1-C19 and D1-D4, tasks T1-T17), [onboarding contract](onboarding-sluice.md), [transfer-engine contract](transfer-engine.md), [database design](../db/media-capture.md) |
| **Extends** | The onboarding and transfer-engine contracts. Anything not named here is unchanged: envelopes, response and error conventions, access control, the pipe handshake, and the requests of file transfers |
| **Surfaces touched** | A. `DownloadView.stream`, part counts in `ProgressTick`, the `ffmpeg_path` setting, the `.m3u8` and `.mpd` rule · B. two `offer` fields, the `popup` source, new `probe_media` and `media_info`, four error codes · D. `--add` follows the same rule · E. engine API · F. the requests Sluice sends for streams · G. new: how Sluice runs FFmpeg · H. new: the extension's own contract (what it stores, popup and background) |
| **Versioning** | `PROTOCOL_VERSION` stays 1. Every new field is optional, and older readers ignore it (no `deny_unknown_fields`). The one new enum value, `"popup"` in `OfferSource`, is refused by an older app with `invalid_request`. The extension and the app are built and installed together (README, "Install, step by step") |

## Design decisions made here

The owner delegated these choices. Each one refines the plan and is recorded with its reason.

| # | Decision | Why |
| --- | --- | --- |
| E1 | A download view carries a nested `stream` object, absent for files, instead of a `kind` field on every view. One enum, `StreamKind` (`hls`, `dash`), serves offers, probes, views and rows | File downloads keep their exact JSON, and one value names a stream everywhere |
| E2 | A new `OfferSource` value, `popup`, follows the `context_menu` rules | A Download click in the popup is an explicit request. Sending `context_menu` would record a click that never happened |
| E3 | `media_info` links a variant to its master by its index in the request (`part_of`), not by listing the master's variant addresses | Replies stay small. A master may list 1,000 variants of up to 8,192 bytes each, which does not fit a 1 MiB frame |
| E4 | The app answers `probe_media` from its own task, so replies can arrive out of order (matched by `re`). A probe answers within 12 s | The pipe connection serves one request at a time today, and a probe must not hold up an offer. The extension's request timeout is 15 s |
| E5 | A stream is named once, at its first start, when Sluice knows the quality and the container. Later starts keep the name. The Matroska fallback changes only the extension | Before the manifest is read there is no quality to name. A name that changes again later would surprise the user |
| E6 | The row stores the work folder's name (`media_dir`) | The file name can change (the Matroska extension), and R3 needs to know which folder Sluice created |
| E7 | Refines C9: a track is appended whole into `video.tmp` (or `audio.tmp`), synced, and committed by a rename to `video.part`. Only then are its parts deleted | A crash in the middle stays safe without a journal of part sizes. When FFmpeg runs, the peak disk use is twice the stream either way, because FFmpeg reads the appended tracks while it writes the output |
| E8 | The output's size is stored (`total_bytes`) before the output moves to its final name | After a crash between the move and completion, the next start can see that the file in place is the output, as N7 and R8-9 do for files |
| E9 | FFmpeg runs inside the work folder on relative names, with an explicit input format, no console window, and a job object that ends it with Sluice. Its error output goes to the log only | No long paths or user folders on its command line. A hostile part cannot steer FFmpeg into a playlist or concat demuxer. There are no stray processes, and no paths in stored messages |
| E10 | A `200` answer to a ranged part request fails the download | Otherwise every part would download the whole file |
| E11 | The referrer stored for detected media is the frame that loaded it: Firefox's `documentUrl`, Chromium's `initiator` (an origin), else the tab's address | That is what the browser itself sent as `Referer`, which CDN checks expect. No extra permission is needed |
| E12 | Detection in private windows follows the existing `capture_private_windows` setting | Detection is automatic, like the takeover the setting already governs, and it is off by default |
| E13 | After a 401, 403 or 410 on a part, the manifest is fetched again at most once between two completed parts. Each refresh counts as a failure | Expired signed addresses are renewed, and an address that is really refused cannot loop |
| E14 | A stream that changed (other tracks or other counts) starts over. After 3 starts over it fails with `http_status` | The same rule as a changed file (B6) |
| E15 | At most 2 probes are in flight per pipe connection; a third gets `busy` | A popup that is opened again and again cannot pile up work |
| E16 | FFmpeg failing for both MP4 and Matroska gives `unsupported_stream`. FFmpeg that cannot start gives `ffmpeg_missing` | Each is an explicit error, with no output kept |
| E17 | A later start whose stored plan needs FFmpeg, when FFmpeg is gone, fails `ffmpeg_missing` before fetching more | The output's name was chosen for that plan |
| E18 | A stream's `total_bytes` stays absent until the output exists. `eta_secs` stays absent for streams | Neither HLS nor DASH says the size in advance |
| E19 | A stream download refuses `expected_sha256` | A remuxed file's hash cannot be known in advance |

## Error codes added

The four codes join:

- `ErrorCode` in `sluice-protocol`
- `ErrorCode` and `ERROR_CODES` in `extension/src/protocol.ts`
- `error_text` in `app/ui/src/i18n.rs`
- `error_<code>` in `extension/_locales/en/messages.json`

| `ErrorCode` | Meaning | Appears in | HTTP-style class |
| --- | --- | --- | --- |
| `protected` | The stream is encrypted. That is any HLS key whose method is not `NONE` (AES-128 included), or any DASH `ContentProtection`. Sluice never fetches a key and never decrypts | `DownloadView.error` of a failed stream; `MediaItemInfo.problem` | 451 |
| `live_stream` | The stream has not ended: an HLS media playlist without `#EXT-X-ENDLIST`, or a DASH `type="dynamic"` | the same | 422 |
| `unsupported_stream` | Sluice cannot read or produce this stream (the messages below) | the same | 415 |
| `ffmpeg_missing` | The stream needs FFmpeg to join its tracks, and FFmpeg was not found or did not start | the same | 424 |

Messages follow the existing rule: English, for logs and as a fallback, naming at most a host, never a path or a query.

| Situation | Code | Message |
| --- | --- | --- |
| An HLS key method other than `NONE`, in the master or a chosen playlist | `protected` | `This stream is encrypted. Sluice does not download protected streams` |
| `ContentProtection` in a chosen DASH set | `protected` | `This stream is protected by DRM. Sluice does not download protected streams` |
| No `#EXT-X-ENDLIST`, or `type="dynamic"` | `live_stream` | `This is a live stream. Sluice downloads only streams that have ended` |
| More than one DASH period | `unsupported_stream` | `The stream has 3 periods. Sluice reads only single-period DASH` |
| A `SegmentTimeline` entry with `r="-1"`, or no duration to count the parts | `unsupported_stream` | `The stream's timeline has no end` |
| More than 100,000 parts in a track | `unsupported_stream` | `A track has more than 100,000 parts` |
| A part address over 8,192 bytes | `unsupported_stream` | `A part's address is longer than 8,192 bytes` |
| A manifest over 16 MiB | `unsupported_stream` | `The playlist is larger than 16 MiB` |
| More than 1,000 variants or representations | `unsupported_stream` | `The playlist lists more than 1,000 variants` |
| The body is not an HLS playlist (no `#EXTM3U`) or not a DASH `MPD` | `unsupported_stream` | `The address did not return an HLS playlist` (or `a DASH manifest`) |
| More than 400,000 line breaks in a playlist, checked before it is parsed (Step 10, T10-1) | `unsupported_stream` | `The playlist has more than 400,000 lines` |
| More than 150,000 elements in a DASH manifest, checked before it is parsed (Step 10, T10-1) | `unsupported_stream` | `The manifest has more than 150,000 elements` |
| An `#EXT-X-BYTERANGE` line that the parser could not read and dropped (Step 10, T10-2) | `unsupported_stream` | `The playlist has a byte range Sluice cannot read` |
| An `#EXT-X-MAP` line that the parser could not read and dropped (Step 10, T10-2) | `unsupported_stream` | `The playlist has an init section Sluice cannot read` |
| A segment line that the parser dropped, such as an address that is not UTF-8 (Step 10, T10-2) | `unsupported_stream` | `The playlist has a line Sluice cannot read` |
| The parser itself failed (a panic, caught by the parsing gate) | `unsupported_stream` | `The manifest cannot be read` |
| No track that Sluice can download | `unsupported_stream` | `The playlist has nothing Sluice can download` |
| A `sidx` box that is missing, truncated or inconsistent | `unsupported_stream` | `The stream's index could not be read` |
| FFmpeg failed with MP4 and then with Matroska | `unsupported_stream` | `FFmpeg could not put this stream into MP4 or Matroska (exit code 1)` |
| Separate video and audio, and no FFmpeg | `ffmpeg_missing` | `This stream has separate video and audio. Joining them needs FFmpeg, which was not found` |
| A stored plan needs FFmpeg, and FFmpeg is gone (E17) | `ffmpeg_missing` | `This download needs FFmpeg, which was not found` |
| FFmpeg was found but did not start | `ffmpeg_missing` | `FFmpeg could not be started` |

**As built (2026-12-04):** both `protected` rows are one message in the code, for HLS and DASH alike: `The stream is protected. Sluice never fetches keys or decrypts`. C7 refuses every encryption, not only DRM, so "protected by DRM" is not used (plan, Step 7 refinement "C7 message, T6"). The design strings in the two `protected` rows do not appear in the code.

**As built (2026-12-04):** the message of `unsupported_stream` for a failed FFmpeg run carries `(exit code <n>)` only when FFmpeg gave a code, and `FFmpeg could not put this stream into MP4 or Matroska` alone otherwise (the E16 row shows the code case).

Text for the interface and the extension:

| Code | `error_text` and `error_<code>` |
| --- | --- |
| `protected` | `This stream is protected, so Sluice will not download it.` |
| `live_stream` | `Sluice does not record live streams.` |
| `unsupported_stream` | `Sluice cannot download this stream.` |
| `ffmpeg_missing` | `FFmpeg is needed to join this stream's video and audio.` |

Existing codes get new uses:

| Code | New use |
| --- | --- |
| `network`, `http_status` | A manifest or a part that cannot be fetched, under the file rules (F). For a probe item, why that item could not be read. `http_status` also covers a `200` to a ranged part (E10) and a stream that kept changing (E14): `The stream kept changing on {host} during the download` |
| `disk_full`, `io`, `blocked` | As for files: writing parts, appending, the output, the antivirus |
| `invalid_request` | `probe_media` with no items or more than 20 (`field: "items"`). A probe item whose address fails `check_url` (that item's `problem`). `expected_sha256` on a stream (`field: "expected_sha256"`, E19) |
| `busy` | A third `probe_media` in flight on one connection (E15) |
| `app_unavailable` | `probe_media` while the app is down, answered by the host. The host does not start the app for a probe (C4) |

## A. Tauri commands and events

No command or event is added, so no permission changes. Shapes change as follows.

### DTOs (`sluice-protocol`)

```rust
string_enum! {
    /// How a stream download is described.
    pub enum StreamKind {
        Hls => "hls",
        Dash => "dash",
    }
}

string_enum! {
    /// What a stream download holds, once its first start has chosen the tracks.
    pub enum StreamMedia {
        Video => "video",
        Audio => "audio",
    }
}

pub struct DownloadView {
    // as before, plus:
    /// Absent for a file download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamView {
    pub kind: StreamKind,
    /// Absent until the first start chose the tracks, and when a lone media playlist cannot tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<StreamMedia>,
    /// The quality label ("Quality label" below); absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    pub parts_done: u32,
    /// Absent until the first start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts_total: Option<u32>,
}

pub struct ProgressTick {
    // as before, plus (streams only):
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts_done: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts_total: Option<u32>,
}
```

For a stream:

- **`received_bytes`** counts the bytes of parts received so far. After completion it is the output file's size.
- **`total_bytes`** stays absent until the output exists, and then is its size (E18).
- **`ProgressTick.eta_secs`** stays absent.
- **The app's mapping:** `app/src-tauri/src/dto.rs` maps `Download.stream` to `DownloadView.stream`.

How the interface shows it (C13):

| `stream` | Label next to the name | Progress |
| --- | --- | --- |
| absent | none | bytes, as today |
| `media: "video"` | `Video stream` | `parts_done / parts_total` while `total_bytes` is absent, for example `96 of 571 parts` |
| `media: "audio"` | `Audio stream` | the same |
| no `media` | `Stream` | the same; no bar until `parts_total` is known |

**As built (2026-12-04):** "no bar until `parts_total` is known" means no determinate bar: a stream without a part count gets the bar of a file of unknown size, busy while `active` and empty while waiting (plan, Step 7 refinement "C13 ("no bar until `parts_total` is known"), T15"). A lone fMP4 media playlist cannot tell its media, so it shows `Stream` (Step 8, R8-5, accepted).

### Settings: `ffmpeg_path`

| Field | Type | Default | Rule |
| --- | --- | --- | --- |
| `ffmpeg_path` | string | `""` | Empty means: look for `ffmpeg.exe` on `PATH` (G). Otherwise, an absolute Windows path (the `check_dir` shape: `C:\...` or `\\server\share\...`), at most 1,024 bytes, no control characters, ending in `.exe` in any case. Whether the file exists is checked when a stream needs FFmpeg, not when the setting is saved |

`SettingsPatch` gains `ffmpeg_path: Option<String>`. A bad value makes `update_settings` fail with `invalid_request`, `field: "ffmpeg_path"`. A changed value reaches the next FFmpeg run; a running one is not affected. The settings page of the window is a later flow, so for now the value is set through `update_settings`.

### Commands that now do more

| Command | Now |
| --- | --- |
| `add_download` | An address whose path ends in `.m3u8` or `.mpd` (any case; the query and fragment are ignored) becomes a stream download (C13). A `file_name` hint keeps its base, and the output's extension replaces or extends it at the first start ("Name" below). `expected_sha256` with a stream is `invalid_request` (E19) |
| `start_download` | A stream runs `media::run` instead of a file transfer. The status rules are the same as for files |
| `pause_download` | Stops the part requests and kills FFmpeg if it runs. Complete parts stay in the work folder, so a resume fetches only the missing ones |
| `remove_download` | An unfinished stream: stops it, deletes the files Sluice writes in its work folder, then the empty folders (R3: anything else stays, and the log says so), then the row. A completed stream is removed like a file |

### Status changes added for streams

| From | Event | To | Notes |
| --- | --- | --- | --- |
| `active` | A refusal found when the manifests are read (`protected`, `live_stream`, `unsupported_stream`, `ffmpeg_missing`) | `failed` | Before any part is requested and before the work folder exists |
| `active` | The stream changed: other tracks, or other part counts, at a start or a refresh | `active` | Starts over from the first part (E14); the log records it |
| `active` | Starting over for a fourth time | `failed` | `http_status`: `The stream kept changing on {host} during the download` |

**As built (2026-12-04):** only a stream that changed on the server counts toward the 3 starts over. A work folder that the user deleted, an output that is gone and a stored plan that cannot be read start the stream over without counting (plan, Step 7 refinement "Write order, T10").

Clean quit, crash, pause and remove behave as for files (D1 of the transfer engine): a quit requeues, a crash pauses at the next start. Inside `active`, a stream reads its manifests, fetches parts, appends, joins and saves. These phases are runtime state and are not sent in version 1.

### Examples

An active stream in `downloads:changed`:

```json
{ "id": 57, "url": "https://cdn.example.net/talks/42/master.m3u8", "file_name": "Rust at scale (1080p).mp4",
  "save_dir": "C:\\Users\\me\\Downloads", "status": "active", "source": "browser", "browser": "edge",
  "received_bytes": 73400320, "created_at": 1764670000000,
  "stream": { "kind": "hls", "media": "video", "quality": "1080p", "parts_done": 96, "parts_total": 571 } }
```

A refused stream:

```json
{ "id": 58, "url": "https://drm.example.com/movie/manifest.mpd", "file_name": "Movie.mp4",
  "save_dir": "C:\\Users\\me\\Downloads", "status": "failed", "source": "browser", "browser": "chrome",
  "received_bytes": 0, "created_at": 1764670100000,
  "error": { "code": "protected", "message": "This stream is protected by DRM. Sluice does not download protected streams" },
  "stream": { "kind": "dash", "parts_done": 0 } }
```

`downloads:progress` with a file and a stream:

```json
[
  { "id": 42, "received_bytes": 5242880, "total_bytes": 10485760, "speed_bps": 2097152, "eta_secs": 3 },
  { "id": 57, "received_bytes": 73400320, "speed_bps": 3145728, "parts_done": 96, "parts_total": 571 }
]
```

## B. Browser protocol

### `offer` gains `stream` and `title`; `OfferSource` gains `popup`

```rust
pub struct Offer {
    // as before, plus:
    /// Absent: a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamKind>,
    /// The tab's title, which names a stream (C11). It never locks the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

string_enum! {
    pub enum OfferSource {
        ContextMenu => "context_menu",
        Download => "download",
        Popup => "popup",   // added: Download pressed in the toolbar popup
    }
}

pub const MAX_TITLE_BYTES: usize = 1024;   // in validate.rs
```

`Offer::checked` drops a `title` that is over 1,024 bytes or holds control characters, the way it drops unusable context addresses. A bad title never refuses the offer.

Offer decisions added (the table of the onboarding contract still holds):

| Situation | Answer |
| --- | --- |
| `source` is `popup` | As `context_menu`: both capture rules are skipped, because the click is an explicit request |
| `stream` present | Added as a stream of that kind with `start: "now"` (C19), named from `title` at its first start (C11). `accepted` means the row is stored. A refusal shows on the download in the window, not in `offer_result`; the popup has already shown it from the probe |
| `stream` present, the address path ends in `.m3u8` and `stream` says `dash` (or the reverse) | The offer's `stream` wins. A body that does not match fails at the first start with `unsupported_stream` |

Popup offer, app running:

```json
{ "v": 1, "id": 12, "type": "offer", "body": { "url": "https://cdn.example.net/talks/42/master.m3u8",
  "referrer": "https://video.example.org/", "tab_url": "https://video.example.org/talks/42",
  "title": "Rust at scale", "mime": "application/vnd.apple.mpegurl", "stream": "hls",
  "source": "popup", "start_app": true } }
{ "v": 1, "re": 12, "type": "offer_result", "body": { "decision": "accepted", "download_id": 57 } }
```

**As built (2026-12-04):** an offer carries `mime` and `total_bytes` for files only, so the example's `mime` on a stream offer is not sent by the extension (plan, Step 7 refinement "H offer table, T14"). The title the extension sends is made one Sluice accepts: control characters become spaces, a lone surrogate becomes U+FFFD, and it is cut to 1,024 bytes of UTF-8 at the end of a character (same row).

### New: `probe_media`, answered by `media_info`

| Type | Direction | Kind | Body | Reply |
| --- | --- | --- | --- | --- |
| `probe_media` | extension → app | request | `ProbeMedia` | `media_info` |
| `media_info` | app → extension | reply | `MediaInfo` | none |

The host relays both while the app runs. While the app is down, it answers `probe_media` with `error` `app_unavailable` and does not start the app (C4). The host already treats every type other than `hello`, `ping` and `offer` this way, so it needs no change.

```rust
pub mod kind {
    pub const PROBE_MEDIA: &str = "probe_media";   // added
    pub const MEDIA_INFO: &str = "media_info";     // added
}

pub const MAX_PROBE_ITEMS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeMedia {
    pub items: Vec<ProbeItem>,   // 1 to 20
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeItem {
    pub url: String,
    pub stream: StreamKind,
    /// Sent as `Referer`; dropped when not a usable http(s) address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub items: Vec<MediaItemInfo>,   // one per request item, in the same order
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaItemInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<StreamMedia>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Index, in this request, of a listed master that lists this playlist (E3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_of: Option<u32>,
    /// The refusal a download would meet, or why the probe could not read the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<ErrorBody>,
}
```

`ProbeMedia::checked`:

- An empty list, or more than 20 items, refuses the whole request with `invalid_request`, `field: "items"`.
- An item whose `url` fails `check_url` keeps its place and gets that error as its `problem`.
- An unusable `referrer` is dropped.

What a probe does:

- **Reads, never downloads.** Each item's manifest is fetched and parsed, the tracks are chosen (C6), and the refusals are checked (C7), exactly as a download's first start does. No part is fetched. Nothing is written to the store or the disk, and nothing starts.
- **Documents.** An item fetches at most 3 documents: the master, the chosen video playlist and the chosen audio playlist. DASH needs one. Within one probe, each address is fetched at most once, so a variant that is also a listed item is read once.
- **Time.** At most 6 fetches run at once per probe. Each fetch gets 10 s, and the whole probe answers within 12 s. An item not finished by then gets `problem` `network`: `No answer within 12 seconds`.
- **Requests.** It sends the browser's user agent (from `hello`) and the item's referrer, never cookies (F). It takes no host permit, so a running download cannot make it wait.

**As built (2026-12-04):** a probe reads no `SegmentBase` index: for the plan's checks, an indexed DASH representation counts as its init section and one part, because "DASH needs one" document (plan, Step 7 refinement "B "What a probe does", T11"). Within one probe, the first item to ask for an address reads it with its own referrer and the other items share the answer (plan, Step 7 refinement "B "Documents", T11"). A document past the 10 s fetch limit is `network`: `<host> could not be reached: no answer`. An item past the 12 s budget gets `No answer within <n> seconds`, with `second` when `n` is 1 (plan, Step 7 refinement "B "Time", T11"). A probe document is one attempt: a 429 or 503 is the item's `http_status` at once and `Retry-After` is not waited for, and the probe draws nothing from the speed limit (plan, Step 7 refinement "F "Probes", T11"). The probe request loop is built without host permits (`Requester::without_host_slots`).

**As built (2026-12-04):** `probe_media` logs the item count and the number of problems, never an address (plan, Step 7 refinement "Logs, T11"). Dropping a probe ends its requests, because each item is a task in a `JoinSet` the probe owns (plan, Step 7 refinement "E4, T11").

The answer per item:

| Field | Meaning |
| --- | --- |
| `media` | `video` when the chosen main track has video, `audio` when only audio was chosen, absent when a lone media playlist cannot tell |
| `quality` | The label of the chosen tracks ("Quality label" below) |
| `duration_ms` | HLS: the sum of the chosen playlist's `#EXTINF` durations. DASH: `mediaPresentationDuration`, else the period's `duration`. Absent for live streams |
| `part_of` | An HLS item whose address, without its fragment, equals a variant or audio rendition address of a listed master. The first such master in the request wins. DASH items never have it |
| `problem` | A refusal (`protected`, `live_stream`, `unsupported_stream`, `ffmpeg_missing`), with the other fields still filled where they are known. Or why the item could not be read (`network`, `http_status`, `invalid_request`, `unsupported_scheme`) |

**As built (2026-12-04):** `media` and `quality` come from the track choice. A refusal that happens before the choice (a protected master, a protected DASH set, a live DASH manifest) leaves them out, while the length stays whenever the manifest gave it. The DASH example's `"quality": "1080p"` on the protected stream is therefore not what the code answers: C7 refuses that set inside the choice (plan, Step 7 refinement "B answer table, T11").

In the app (`pipe.rs`), the connection keeps serving requests while a probe runs (E4). At most 2 probes are in flight per connection, and a third gets `error` `busy` (E15). The probe runs in its own task, and its reply goes through the connection's single writer. When the connection closes, its probes are dropped.

**As built (2026-12-04):** the connection's single writer is a task fed by a queue of 16 replies, and a full queue holds back that connection's reader (plan, Step 7 refinement "E4, T12"). The third probe's `busy` says `2 probes are already running; wait for one to finish` and carries the request's `re`; probes that already answered are counted out first (plan, Step 7 refinement "E15, T12"). The pipe only decodes the `probe_media` body: the 1 to 20 item check runs in `Engine::probe_media`, inside the probe's task, so its `invalid_request` comes back as that probe's reply (plan, Step 7 refinement "B, E4, T12").

Example. The page loaded a master, one of its variants, its audio rendition, a live DASH manifest and a protected one:

```json
{ "v": 1, "id": 13, "type": "probe_media", "body": { "items": [
  { "url": "https://cdn.example.net/talks/42/master.m3u8", "stream": "hls", "referrer": "https://video.example.org/" },
  { "url": "https://cdn.example.net/talks/42/v1080/index.m3u8", "stream": "hls", "referrer": "https://video.example.org/" },
  { "url": "https://cdn.example.net/talks/42/audio/en/index.m3u8", "stream": "hls", "referrer": "https://video.example.org/" },
  { "url": "https://media.example.com/live/channel.mpd", "stream": "dash" },
  { "url": "https://drm.example.com/movie/manifest.mpd", "stream": "dash" } ] } }
{ "v": 1, "re": 13, "type": "media_info", "body": { "items": [
  { "media": "video", "quality": "1080p", "duration_ms": 2843000 },
  { "duration_ms": 2843000, "part_of": 0 },
  { "duration_ms": 2843000, "part_of": 0 },
  { "media": "video", "quality": "720p",
    "problem": { "code": "live_stream", "message": "This is a live stream. Sluice downloads only streams that have ended" } },
  { "media": "video", "quality": "1080p", "duration_ms": 6120000,
    "problem": { "code": "protected", "message": "This stream is protected by DRM. Sluice does not download protected streams" } } ] } }
```

## D. Command line

`--add <url>` follows the `add_download` rule: a path ending in `.m3u8` or `.mpd` adds a stream.

## E. Engine API (Rust, `sluice-engine`)

```rust
pub struct EngineConfig {
    // as before, plus:
    pub media: MediaConfig,
}

/// Limits and timings of stream downloads and probes. `Default` gives the production values;
/// tests shrink them. Lives in `crates/engine/src/media/mod.rs`, next to the code that reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaConfig {
    pub max_manifest_bytes: u64,         // 16 MiB
    pub max_variants: usize,             // 1,000 per master or period
    pub max_parts_per_track: u32,        // 100,000, init sections included
    pub probe_fetch_timeout: Duration,   // 10 s per document
    pub probe_budget: Duration,          // 12 s per probe
    pub probe_parallel: usize,           // 6 documents at once per probe
    pub max_restarts: u32,               // 3: a stream that keeps changing then fails (E14)
    pub ffmpeg_log_bytes: usize,         // 8 KiB of FFmpeg's error output kept for the log
}

pub struct NewDownload {
    // as before, plus:
    pub stream: Option<StreamKind>,   // None: a file, unless the path rule below says otherwise
    pub title: Option<String>,        // names a stream; never locks the name
}

pub struct Download {
    // as before, plus:
    pub stream: Option<StreamRow>,    // None: a file download
}

/// The stream columns of a row (database design).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamRow {
    pub kind: StreamKind,
    pub media: Option<StreamMedia>,
    pub quality: Option<String>,
    pub parts_total: Option<u32>,
    pub parts_done: u32,
    /// The work folder's name inside `save_dir`, while it exists (E6).
    pub media_dir: Option<String>,
    /// The stored plan, as JSON (database design, "The plan document").
    pub plan: Option<String>,
}

impl Engine {
    /// Reads up to 20 manifests and says what a download of each would get, without fetching a
    /// part, writing to the store or the disk, or starting anything (C4). Fails only for a
    /// request with no items or more than 20; every other problem is per item.
    pub async fn probe_media(&self, request: ProbeMedia, user_agent: Option<String>)
        -> Result<MediaInfo, EngineError>;   // added
    // add, start, pause, remove, shutdown, list, get, settings, update_settings: as before,
    // with the stream rules below.
}

pub mod media {
    /// Same contract as `transfer::run`: takes an `active` stream download and ends it
    /// `Completed`, `Failed`, or `Stopped` (cancelled, progress saved, row still `active`).
    pub async fn run(shared: Arc<Shared>, download: Download, live: Arc<Live>,
        cancel: CancellationToken) -> Ended;
}
```

How `Engine::add` treats streams:

1. **Kind.** `stream` is `new.stream`, else the path rule: the address's path ends in `.m3u8` (`hls`) or `.mpd` (`dash`), in any case.
2. **Checks.** As for files, plus: `title` at most 1,024 bytes with no control characters (`too_large` or `invalid_request`, `field: "title"`), and `expected_sha256` refused (E19). `total_bytes_hint` and `mime_hint` describe the manifest, so they are not stored for a stream.
3. **Name until the first start.** A usable `file_name` hint gives a locked name, as for files. Otherwise the name is `<base>.mp4`, unlocked. The base is the sanitized `title`; else the manifest address's last path segment without its extension, percent-decoded; else `stream`. The name goes through `sanitize` and `unique_name`, as today.

**As built (2026-12-04):** `Engine::add` checks `title` (1,024 bytes, no control characters) for every download, not only for streams. A stream refuses `expected_sha256` (E19) and keeps neither `total_bytes_hint` nor `mime_hint` (plan, Step 7 refinement "E, T10").

Other changes:

- **The scheduler.** `Scheduler::launch` spawns `media::run` when `download.stream` is set, else `transfer::run`. Pause, remove and shutdown reach both through the same cancel token and `Ended`.
- **Progress.** `Live` gains the part counts, so `ProgressTick` can carry `parts_done` and `parts_total`.
- **`Shared`.** It gains the `MediaConfig` and the `ffmpeg_path` setting, and `apply` updates the setting.
- **Shutdown.** `shutdown`, `start` and `pause` are unchanged for streams, including `EngineError::Stopped`.
- **Probes.** `probe_media` keeps working after `shutdown`, like `add`, because it does not use the scheduler.
- **Removal.** An unfinished stream's work folder is removed with its row (`remove_download` above). The work folder is created and named by the first start (database design).

**As built (2026-12-04):** `MediaConfig` has one more field, `ffmpeg_search: Vec<PathBuf>`, the folders searched for `ffmpeg.exe`. The engine never reads environment variables, so the app fills it from `PATH` with `std::env::split_paths` at startup, and tests pass any list (plan, Step 7 refinement "G "Finding it", T8" and "G "Finding it", T10").

**As built (2026-12-04):** the work folder is created new and never reused: `WorkDir::create` fails with `AlreadyExists` when the folder is there, and the first start then takes the next free name (plan, Step 7 refinement "T7 plan text"). Opening a stored work folder fails with `NotADirectory`, a disk error, when the folder or a track folder (`v`, `a`) is a junction or link, so nothing outside the work folder is listed or deleted (Step 7 rework, V9-1).

**As built (2026-12-04):** E8 holds whether or not the work folder is there: a later start whose row has `total_bytes` and whose target holds exactly that many bytes completes without a second copy, even when the folder is gone (Step 7 rework, R8-1). A later start reads the manifests only when a part is missing; when every part is done or a track is committed it goes straight to the append and the output, so a server that is gone does not stop a stream whose parts all arrived (plan, Step 7 refinement "Later start, T10").

## Stream rules

These are the observable rules that `media/` implements. C6 and C7 in the plan decide the choices; this section fixes the details.

### What Sluice reads

| Format | Read | Ignored |
| --- | --- | --- |
| HLS master | `#EXT-X-STREAM-INF` (`BANDWIDTH`, `RESOLUTION`, `CODECS`, `AUDIO`); `#EXT-X-MEDIA` with `TYPE=AUDIO` (`GROUP-ID`, `NAME`, `LANGUAGE`, `DEFAULT`, `AUTOSELECT`, `URI`); `#EXT-X-SESSION-KEY` | `#EXT-X-I-FRAME-STREAM-INF`; subtitle and caption renditions |
| HLS media playlist | `#EXTINF`; `#EXT-X-BYTERANGE` (without an offset it continues after the previous range of the same address); `#EXT-X-MAP` (with its `BYTERANGE`); `#EXT-X-KEY`; `#EXT-X-ENDLIST`; `#EXT-X-PLAYLIST-TYPE` | Everything else; discontinuities are appended as they come |
| DASH MPD | `type`; one `Period`; `BaseURL` at the MPD, period, adaptation set and representation levels; `SegmentTemplate` (`media`, `initialization`, `startNumber`, `timescale`, `duration`, `SegmentTimeline` with `t`, `d` and `r`); `SegmentList` (`Initialization`, `SegmentURL` with `media` and `mediaRange`); `SegmentBase` (`Initialization` `range`, `indexRange` read through `sidx` versions 0 and 1, D1); `ContentProtection`; `Role` | Subtitle sets; `EventStream`; `xlink` |

Further rules:

- **Addresses.** Every address resolves against the document's final address. DASH `BaseURL`s resolve level by level.
- **Template identifiers.** `$RepresentationID$`, `$Number$`, `$Time$` and `$Bandwidth$`, each with an optional `%0<width>d`, and `$$`.
- **Counting parts.** A template without a timeline counts its parts as the period's duration divided by `duration / timescale`, rounded up.

**As built (2026-12-04):** an `indexRange` that is reversed, or longer than the manifest limit, is `The stream's index could not be read` (plan, Step 7 refinement "D1 `SegmentBase`, T10"). An HLS `#EXT-X-BYTERANGE`, `#EXT-X-MAP` or segment line that the parser dropped is refused rather than ignored, and the line and element counts are checked before parsing, with one manifest parsed at a time in the whole engine (Step 10, T10-1 and T10-2).

### Track choice

C6 applies. Ties keep the order in the document. In HLS, an audio group with no `URI` on the chosen rendition means the audio is inside the variant, so there is no separate audio track. A DASH set counts as video when its `contentType` or `mimeType` says video. The choice is stored in the plan (database design), and a later start must find the same tracks; otherwise the stream starts over (E14).

**As built (2026-12-04):** an HLS variant is audio only when every codec in its `CODECS` is an audio family (`mp4a`, `ac-3`, `ec-3`, `ac-4`, `opus`, `flac`, `alac`, `mp3`, `vorbis`, the `dts` family), compared without case. A variant without `CODECS`, or with any other codec, may carry video and is never skipped (plan, Step 7 refinement "C6, T6"). A later start matches the stored tracks only when a part is missing (plan, Step 7 refinement "Later start, T10").

### Refusals

C7 applies, checked on the master and on the chosen playlists or sets, before the work folder exists. That means no part request, no folder and no rename. An HLS key line whose method is not `NONE` refuses the stream wherever it appears, even on the last segment only.

### Parts

A part is one request: an init section (`#EXT-X-MAP` or a DASH `Initialization`) or a segment. In a track, each distinct init section counts once, before the first segment it applies to. Each track has at most 100,000 parts, so `parts_total` is at most 200,000 for two tracks.

### Quality label

| Chosen main track | Label | Example |
| --- | --- | --- |
| Video with a resolution | the smaller of width and height, then `p` | 1920×1080 and 1080×1920 both give `1080p` |
| Video without a resolution, with a bandwidth | bandwidth in kb/s, rounded | `2500 kb/s` |
| Audio only, with a bandwidth | the same | `128 kb/s` |
| Otherwise | none | |

### Name

The plan names a stream once, at its first start (E5). That is when `parts_total` is still null in its row: before any folder exists and before any part request.

- **Unlocked, with video or unknown media and a label:** `<base> (<label>).<ext>`, where `<base>` is the current name's stem. For example, `Rust at scale.mp4` becomes `Rust at scale (1080p).mp4`.
- **Unlocked, audio, or no label:** `<base>.<ext>`.
- **Locked** (a `file_name` hint): the name keeps its base. A trailing `.mp4`, `.m4a`, `.mkv`, `.mka`, `.ts`, `.webm`, `.aac`, `.mp3`, `.ac3` or `.ec3` is replaced by the output's extension; any other name gets that extension added.
- **Free name.** The new name goes through `sanitize` and `unique_name`. A candidate is taken when the target exists on disk, when `<candidate>.sluice-media` exists on disk, or when another row holds the name (Q17) or the folder (Q27).
- **Matroska fallback** (G): only the extension changes, through the same free-name loop (Q17).
- **Limit:** a name decided once can show an old label if the server's best variant changes and the stream starts over. This is accepted (E5).

**As built (2026-12-04):** a quality label in kb/s is written `kbps` in a name, as in `Talk (2500 kbps).mp4`, because Windows forbids `/` and `sanitize` would cut the name there; the window and the popup keep `2500 kb/s` (plan, Step 7 refinement ""Name", T6"). The base is cut first so that the label and the extension always fit in 255 UTF-16 units (plan, Step 7 refinement "T6"). The label is written once: a base that already ends in the label keeps it, so a start over never gives `Talk (1080p) (1080p).ts` (plan, Step 7 refinement ""Name", T6 and T10"). Whenever the output's extension differs from the name's, the name takes it through the free-name loop (Q17), not only after the Matroska fallback; that also happens after a start over whose new plan has another output (plan, Step 7 refinement ""Output" step 4, T10"). `finish::name_taken` serves files and streams alike: another unfinished row's target, then for a stream a `.sluice-media` folder on disk or another row's work folder (plan, Step 7 refinement "Q17, Q27, T10").

### Output

| Tracks | Parts are | With FFmpeg | Without FFmpeg |
| --- | --- | --- | --- |
| Video and separate audio | any | `.mp4` (MP4), else `.mkv` (Matroska) | refused `ffmpeg_missing`, before any part |
| Video, or audio inside it | MPEG-TS | `.mp4`, else `.mkv` | `.ts`, as appended |
| | ISO BMFF (fragmented MP4) | `.mp4`, else `.mkv` | `.mp4`, as appended |
| | WebM | `.mp4`, else `.mkv` | `.webm`, as appended |
| Audio only | MPEG-TS | `.m4a`, else `.mka` | `.ts` |
| | ISO BMFF | `.m4a`, else `.mka` | `.m4a` |
| | WebM | `.m4a`, else `.mka` | `.webm` |
| | HLS packed audio | `.m4a`, else `.mka` | `.aac`, `.mp3`, `.ac3` or `.ec3` |

What the parts are:

- **HLS:** ISO BMFF when there is an `#EXT-X-MAP`. Otherwise packed audio when the first part's path ends in `.aac`, `.mp3`, `.ac3` or `.ec3`. Otherwise MPEG-TS.
- **DASH:** from the set's `mimeType`: `*/mp4` is ISO BMFF, `*/webm` is WebM, `video/mp2t` is MPEG-TS.
- **Unknown media** (a lone media playlist) counts as video.

**As built (2026-12-04):** a lone HLS media playlist of packed audio (parts ending `.aac`, `.mp3`, `.ac3` or `.ec3`) is audio: no label in its name, and `.m4a` or its own extension. "Unknown media counts as video" applies only when the parts cannot tell (plan, Step 7 refinement ""Output", T6").

## F. Requests Sluice sends for streams

Stream requests use the transfer client of the transfer engine: HTTP/1.1, rustls with the system verifier, the system proxy, loopback addresses skipping every proxy, and a connect timeout of 15 s.

### Headers

| Header | Value | When |
| --- | --- | --- |
| `User-Agent` | The download's stored user agent (the browser's, for offers), else `Sluice/<version>`. For a probe, the one from `hello` | Every request |
| `Referer` | The stored referrer, under the file rules: in full on its own origin, only its origin elsewhere, nothing from https to http | Every request, when a referrer is known |
| `Range` | `bytes=<first>-<last>`, inclusive | Only for a byte-range part (`#EXT-X-BYTERANGE`, DASH `mediaRange`, `Initialization` `range`, `sidx` references) and the `indexRange` read |
| `Accept` | `*/*` | Every request |
| `Accept-Encoding` | `identity` | Every request |

Never sent: `Cookie` (C1), `Authorization`, `Origin`, `If-Range`, or credentials of any kind.

### Redirects

Redirects follow R2 of the transfer engine: at most 10 hops, each target checked with `check_url`. A manifest's final address is the base for the addresses inside it. The offered manifest's final address is stored as `final_url`, and it becomes the mark's `HostUrl` (C12).

### Answers

| Answer | To | What happens |
| --- | --- | --- |
| 200 | a manifest | Read up to 16 MiB. More is `unsupported_stream` |
| 200, `Content-Length` matching the body when present | a part without `Range` | The part is complete |
| 206 with `Content-Range: bytes <first>-<last>/<any>` equal to the range asked | a ranged part | The part is complete |
| 200 | a ranged part | `failed`, `http_status`: `The server ignores byte ranges, which this stream needs` (E10) |
| 206 with another range | a ranged part | A failed attempt, retried |
| 401, 403, 410 | a part | The address may have expired. The manifests are fetched again and the same tracks chosen; the part's new address is used (C8). This happens at most once between two completed parts, and each counts as a failure (E13). Other tracks or counts mean the stream changed (E14). Without a refresh left, the code is `http_status` |
| 408, 429, 500, 502, 503, 504; network or TLS errors; a stall (under 1 KiB in 30 s); a body cut short | any | Temporary. Retried after `Retry-After` (at most 10 minutes) or back-off; a part is fetched again from its start (W32) |
| More bytes than `Content-Length` or the range | any | `failed`, `http_status`. The excess is never written (R6) |
| 3xx without `Location`, 304, any other 4xx or 5xx | any | `failed`, `http_status` |

Part bodies stream to `NNNNNN.tmp` in the work folder and are never held whole in memory. The speed limit is drawn as the bytes arrive.

### Retries and limits

- **Parts in flight:** up to min(`max_connections`, parts left) per download, one pool for both tracks (D2). Every request takes a permit for its host (`max_connections_per_host`, across all downloads).
- **Back-off:** as for files. Full jitter, a random wait up to min(60 s, 1 s × 2ⁿ).
- **Failure:** 10 failures in a row across the download, with no part completed, fail it. The code is the last failure's (`network` or `http_status`). A refresh counts as one failure.
- **Manifests of a running download:** fetched under the same retry rule.
- **Probes:** one attempt per document. No host permit (a probe must not wait behind a download), at most 6 fetches at once, 10 s per fetch, and 12 s per probe.

**As built (2026-12-04):** a 429 or 503 on a probe document is the item's `http_status` at once, without waiting for `Retry-After`, and a probe draws nothing from the speed limit (plan, Step 7 refinement "F "Probes", T11").

## G. FFmpeg (new)

### Finding it

1. **The setting.** When `ffmpeg_path` is set, that file, if it exists, is FFmpeg. Nothing else is tried.
2. **`PATH`.** Otherwise, the first `ffmpeg.exe` that exists in an absolute `PATH` entry, in order. Relative and empty entries are skipped. Sluice resolves the path itself, so the current folder and the system's search rules never pick the program.
3. **Missing.** When none is found, a single track is kept as appended. A stream that needs joining fails `ffmpeg_missing` before any part (C7), and so does a stored plan that needs FFmpeg (E17).

A test can make FFmpeg absent by setting `ffmpeg_path` to a missing file, without touching `PATH`.

**As built (2026-12-04):** a relative `ffmpeg_path` is never looked up, even though the settings check already refuses one, so the current folder never picks the program (plan, Step 7 refinement "G "Finding it", T8"). The search list comes from `MediaConfig.ffmpeg_search` (see E, "Removal"). A stored plan that needs FFmpeg is checked for it before the work folder is scanned and before any request (E17; plan, Step 7 refinement "E17, T10").

### Running it

- **Program and command line.** The resolved absolute path, as an argument list: no shell and no string concatenation.
- **Working folder.** The work folder, with relative file names (`video.part`, `out.tmp`). Neither long paths nor the user's folders appear on the command line (E9).
- **Windows process.** Started with `CREATE_NO_WINDOW`. Stdin and stdout are null. Stderr is piped, and its last 8 KiB go to the log only; a stored message never quotes it.
- **Success.** Exit code 0 and an `out.tmp` larger than 0 bytes.
- **Cancel.** Pause, remove and quit kill the process and wait for it, then delete `out.tmp`.
- **Crash.** The process belongs to a job object that ends it when Sluice ends (`platform.rs`, the only module with `unsafe`).
- **Leftovers.** An `out.tmp` left by an earlier run is Sluice's own file inside its own folder; it is deleted before FFmpeg starts.

### Arguments

The main track and a separate audio track:

```text
-hide_banner -nostdin -nostats -loglevel error -n
-protocol_whitelist file -f <format of video.part> -i video.part
-protocol_whitelist file -f <format of audio.part> -i audio.part
-map 0:v -map 1:a -c copy -movflags +faststart -f mp4 out.tmp
```

One track, remuxed (C10):

```text
-hide_banner -nostdin -nostats -loglevel error -n
-protocol_whitelist file -f <format of video.part> -i video.part
-map 0:v? -map 0:a? -c copy -movflags +faststart -f mp4 out.tmp
```

- **Input formats.** `-f` names the demuxer for each input: `mpegts`, `mov` for ISO BMFF, `matroska` for WebM, or `aac`, `mp3`, `ac3` or `eac3`. This stops FFmpeg from guessing, so a hostile part cannot steer it into a playlist or concat demuxer. With `-protocol_whitelist file`, FFmpeg cannot reach the network. The `mov` demuxer keeps external references off (its default, `enable_drefs 0`).
- **Maps.** Only video and audio are mapped. Data streams (such as ID3 in MPEG-TS) and subtitles are left out. In a join, the video's own audio, if any, gives way to the chosen audio track.
- **Matroska fallback.** When the MP4 run exits non-zero, `out.tmp` is deleted and the same command runs with `-f matroska` and without `-movflags`. When that fails too, the download fails with `unsupported_stream` (E16).
- **ADTS audio from MPEG-TS** needs no option: the MP4 muxer inserts `aac_adtstoasc` itself. K5's test checks this.

## H. The extension's own contract (new)

This contract is internal to the extension. It joins `media.ts`, `background.ts` and `popup.ts`, and the native protocol is not involved.

### Manifest changes

```json
"permissions": ["contextMenus", "nativeMessaging", "storage", "webRequest"],
"optional_host_permissions": ["http://*/*", "https://*/*"],
"action": { "default_title": "__MSG_action_title__", "default_popup": "popup.html", "default_icon": { } }
```

`optional_host_permissions` is supported by Chrome, Edge and Firefox 128 or later; the manifest already requires Firefox 140. The install prompt therefore asks for no site access. The popup asks for it with one button (C2).

### Detection

- **The listener.** `webRequest.onResponseStarted` with `urls: ["http://*/*", "https://*/*"]`, `types: ["main_frame", "sub_frame", "media", "xmlhttprequest", "object", "other"]` and `["responseHeaders"]`. It observes only.
- **Registration.** It is registered at the top level of the service worker, and registered again on `permissions.onAdded` (K3). Until host access is granted, no event arrives and nothing is stored.
- **Classification.** `classify(details)` in `media.ts` applies C3 and is pure.
- **Clearing.** A `main_frame` response clears its tab's list before it is classified itself. `tabs.onRemoved` deletes the tab's list.

**As built (2026-12-04):** `classify` takes a manifest once it was served (2xx or 304), and its type wins over its path when they disagree, so a `.m3u8` answered with 404 is no stream (plan, Step 7 refinement "C3, T13"). `tabs.onReplaced` forgets the replaced tab's list too, because Chrome can swap a prerendered page in under a new tab id (plan, Step 7 refinement "H "Detection", T13").

### Stored state (`storage.session`)

`storage.session` lives in memory and is gone when the browser closes.

| Key | Value |
| --- | --- |
| `media:<tabId>` | `MediaEntry[]`, at most 50, oldest dropped first, one per address without its fragment |
| `media:problem` | The `ErrorBody` of the last failed context-menu or popup offer, until an offer is accepted (the badge) |

```ts
interface MediaEntry {
  url: string;                       // without the #fragment
  kind: "file" | "hls" | "dash";
  media?: "video" | "audio";         // files: from the type
  mime?: string;                     // Content-Type without parameters
  size?: number;                     // files: Content-Length, or the total of a 206 from byte 0
  referrer?: string;                 // E11
  seen_at: number;                   // Unix milliseconds
  info?: MediaItemInfo;              // streams: the last probe answer
}
```

**As built (2026-12-04):** `MediaEntry` also has `master?: string`, the address of the listed master that lists a variant, taken from the probe's `part_of`; `part_of` itself is not stored, because it is an index into one probe's request. Only the documented shape of a probe answer is stored: `media`, a non-empty `quality`, a safe non-negative `duration_ms` and a checked `problem` (plan, Step 7 refinement "H "Stored state", T13" and "H, T14"). An address seen again keeps its place, its facts and its probe answer, and the list is not written again. A list emptied by a page load stays stored as `[]` until its tab closes, so the problem repaint reaches every tab that ever had a badge (same refinement, T13).

### Referrer (E11)

- **Firefox:** `details.documentUrl`, the frame that made the request.
- **Chrome and Edge:** `details.initiator`, an origin, stored as `<origin>/`. That is what the browser itself sends across origins under its default policy (`strict-origin-when-cross-origin`).
- **Otherwise,** when neither is an http(s) address, the tab's address.

### Popup and background

The popup reads `media:<tabId>` from `storage.session` itself and draws it again on `storage.onChanged`. It sends two messages (`runtime.sendMessage`):

| Message | Reply | What the background does |
| --- | --- | --- |
| `{ type: "media_probe", tab_id }` | `{ ok: true }`, or `{ ok: false, problem: ErrorBody }` (for example `app_unavailable`) | Probes up to 20 of the tab's stream entries, newest first: those without `info`, and those whose `info.problem` is `network` or `http_status`. It stores the answers in the entries. One probe at a time per browser |
| `{ type: "media_download", tab_id, url }` | `OfferResult` | Builds the offer below, sends it, and updates `media:problem` |

The popup asks for host access itself, from its button's click, with `permissions.request({ origins: ["http://*/*", "https://*/*"] })`, because only a user gesture may ask.

**As built (2026-12-04):** `popup.ts` is the pure view model and the page's wiring is `src/popup-page.ts`, the build entry for `dist/popup.js`; the probe and offer helpers live in `media.ts`, and `protocol.ts` gains `MAX_TITLE_BYTES`, pinned with `MAX_PROBE_ITEMS` by the mirror test (plan, Step 7 refinement "C15, T14"). `runtime.onMessage` takes messages from the extension's own pages only (`sender.id`). A `media_download` for an address the tab no longer lists answers `declined` with reason `not_found` and sends nothing, because the background builds the offer from what it stored (plan, Step 7 refinement "H, T14").

**As built (2026-12-04):** `media_probe` asks about the streams that need a probe, newest first, and also about a stream whose answer was `ffmpeg_missing`, as for `network` and `http_status`, since FFmpeg may have been installed since (plan, Step 7 refinement "H "Popup and background", T14"). After them, the answered HLS entries that are no variant go along, within the 20, and a variant keeps its master unless that master was asked again and did not list it (plan, Step 7 refinement "H, E3, T14"). The open popup also probes a stream that appears while it is open, once per address (plan, Step 7 refinement "H, C17, T14").

**As built (2026-12-04):** variants folded under a master have no Download; the master's Download takes the best tracks (plan, Step 7 refinement "C4, T14"). The four refusals (`protected`, `live_stream`, `unsupported_stream`, `ffmpeg_missing`) have no Download, while a failed lookup (`network`, `http_status` and the rest) keeps it, and Sluice's own words follow the text only when the text gives no reason (plan, Step 7 refinement "C4, C7, T14"). Once Sluice took a download its button stays disabled while the popup is open; after a refusal it can be pressed again (plan, Step 7 refinement "T14"). An entry is labelled by its last path segment, and while two labels are the same the folders before it are added, with the host last (plan, Step 7 refinement "C4, T14").

The offer the background builds for a popup download:

| Field | Value |
| --- | --- |
| `url` | the entry's address |
| `stream` | `hls` or `dash` for a stream, absent for a file |
| `title` | the tab's title, for a stream |
| `referrer` | the entry's referrer |
| `tab_url` | the tab's address |
| `mime`, `total_bytes` | a file's, from the entry |
| `private_window` | the tab's `incognito` flag |
| `source` | `popup` |
| `start_app` | `true` |

**As built (2026-12-04):** `mime` and `total_bytes` go with files only, and the title is made one Sluice accepts (control characters to spaces, a lone surrogate to U+FFFD, cut to 1,024 bytes at the end of a character) (plan, Step 7 refinement "H offer table, T14").

### Badge

- **Count.** Each tab's badge shows its entry count in white on `#1d4ed8`.
- **Problem.** While `media:problem` is set, every tab shows the existing red `!` (`#b42318`) instead, with the reason in the title. It clears at the next accepted offer.

### Privacy (C17)

- **Before access.** Nothing is recorded until host access is granted.
- **Private windows.** Media in a private window is recorded only when the last `welcome` carried `capture.private_windows: true`. Unknown counts as false (E12).
- **Storage.** Entries stay in `storage.session`, cleared on navigation and when the tab closes.
- **Leaving the browser.** Nothing leaves the browser before a click. Opening the popup probes the listed manifests, and Download sends one offer. Sluice fetches without cookies.

## Limits added

| Item | Limit | On overflow |
| --- | --- | --- |
| Probe items | 1 to 20 | `invalid_request`, `field: "items"` |
| Probes in flight per pipe connection | 2 | `busy` |
| Probe time | 10 s per fetch, 12 s per probe, 6 fetches at once | the item's `problem` is `network` |
| `title` | 1,024 bytes, no control characters | dropped by `Offer::checked`; `too_large` or `invalid_request` from `Engine::add` |
| Manifest | 16 MiB | `unsupported_stream` |
| HLS playlist lines (`hls::MAX_LINES`), counted before parsing (Step 10, T10-1) | 400,000 line breaks | `unsupported_stream` |
| DASH manifest elements (`dash::MAX_ELEMENTS`), counted before parsing (Step 10, T10-1) | 150,000 element starts (end tags, comments and declarations do not count) | `unsupported_stream` |
| Manifests parsed at once, in the whole engine (Step 10, T10-1) | 1, on a blocking thread (`media::gated`) | the next waits its turn |
| Variants or representations | 1,000 | `unsupported_stream` |
| Parts per track | 100,000, init sections included | `unsupported_stream` |
| Part address | 8,192 bytes | `unsupported_stream` |
| `ffmpeg_path` | 1,024 bytes, absolute, `.exe` | `invalid_request` |
| FFmpeg error output kept | the last 8 KiB, log only | older lines dropped |
| Entries per tab (extension) | 50 | oldest dropped |
| Starts over of a changed stream | 3 | `http_status` |

## Names the code uses

Step 7 must use these names, and Step 8 checks them.

| Where | Names |
| --- | --- |
| `sluice-protocol` | `StreamKind`, `StreamMedia`, `StreamView`, `DownloadView.stream`, `ProgressTick.parts_done`, `ProgressTick.parts_total`, `Offer.stream`, `Offer.title`, `OfferSource::Popup`, `kind::PROBE_MEDIA`, `kind::MEDIA_INFO`, `ProbeMedia`, `ProbeItem`, `MediaInfo`, `MediaItemInfo`, `MAX_PROBE_ITEMS`, `MAX_TITLE_BYTES`, `ErrorCode::{Protected, LiveStream, UnsupportedStream, FfmpegMissing}`, `Settings.ffmpeg_path`, `SettingsPatch.ffmpeg_path` |
| `sluice-engine` | `media::{run, MediaConfig}`, `EngineConfig.media`, `Engine::probe_media`, `NewDownload.stream`, `NewDownload.title`, `Download.stream`, `StreamRow` |
| Extension | `protocol.ts`: `Kind.probeMedia`, `Kind.mediaInfo`, the types above; `media.ts`: `classify`, the per-tab list functions, `fold`; storage keys `media:<tabId>` and `media:problem`; messages `media_probe` and `media_download` |
| App | `pipe.rs` answers `probe_media`; `dto.rs` maps `stream` |

## Validation fields

- `endpoints`:
  - browser protocol: the new request `probe_media` with its reply `media_info`; `offer` with `stream`, `title` and `source: "popup"`
  - interface: `DownloadView.stream` and the part counts in `downloads:progress`, with no new command or event
  - changed behaviour of `add_download`, `start_download`, `pause_download` and `remove_download` for streams, and of `--add`
  - engine: `Engine::probe_media`, `media::run`, the stream rules of `Engine::add`
  - outgoing requests: manifest and part GETs (surface F)
  - FFmpeg runs (surface G)
  - the extension's internal messages `media_probe` and `media_download` (surface H)
- `schemas`:
  - `StreamKind`, `StreamMedia`, `StreamView`, `ProbeMedia`, `ProbeItem`, `MediaInfo`, `MediaItemInfo`
  - the new fields of `Offer`, `DownloadView`, `ProgressTick`, `Settings` and `SettingsPatch`
  - `MediaConfig`, `NewDownload`, `Download.stream` and `StreamRow`
  - the extension's `MediaEntry` and its storage keys
- `error_handling`:
  - the codes `protected`, `live_stream`, `unsupported_stream` and `ffmpeg_missing`, with a message per situation and strings for both interfaces
  - new uses of `network`, `http_status`, `invalid_request`, `busy` and `app_unavailable`
  - the answer table for manifests and parts, the refresh rule, retries and limits, and the FFmpeg fallback

## Names checked against the code (2026-12-04)

Each name of "Names the code uses", with where the code defines it. Paths are relative to the repo root.

| Where | Name | Defined at |
| --- | --- | --- |
| `sluice-protocol` | `StreamKind` | `crates/protocol/src/types.rs:47` |
| `sluice-protocol` | `StreamMedia` | `crates/protocol/src/types.rs:55` |
| `sluice-protocol` | `StreamView` | `crates/protocol/src/ui.rs:137` |
| `sluice-protocol` | `DownloadView.stream` | `crates/protocol/src/ui.rs:131` |
| `sluice-protocol` | `ProgressTick.parts_done` | `crates/protocol/src/ui.rs:185` |
| `sluice-protocol` | `ProgressTick.parts_total` | `crates/protocol/src/ui.rs:188` |
| `sluice-protocol` | `Offer.stream` | `crates/protocol/src/browser.rs:138` |
| `sluice-protocol` | `Offer.title` | `crates/protocol/src/browser.rs:141` |
| `sluice-protocol` | `OfferSource::Popup` | `crates/protocol/src/browser.rs:84` |
| `sluice-protocol` | `kind::PROBE_MEDIA` | `crates/protocol/src/browser.rs:25` |
| `sluice-protocol` | `kind::MEDIA_INFO` | `crates/protocol/src/browser.rs:26` |
| `sluice-protocol` | `ProbeMedia` | `crates/protocol/src/browser.rs:191` |
| `sluice-protocol` | `ProbeItem` | `crates/protocol/src/browser.rs:210` |
| `sluice-protocol` | `MediaInfo` | `crates/protocol/src/browser.rs:235` |
| `sluice-protocol` | `MediaItemInfo` | `crates/protocol/src/browser.rs:240` |
| `sluice-protocol` | `MAX_PROBE_ITEMS` | `crates/protocol/src/browser.rs:187` |
| `sluice-protocol` | `MAX_TITLE_BYTES` | `crates/protocol/src/validate.rs:19` |
| `sluice-protocol` | `ErrorCode::Protected` | `crates/protocol/src/error.rs:31` |
| `sluice-protocol` | `ErrorCode::LiveStream` | `crates/protocol/src/error.rs:33` |
| `sluice-protocol` | `ErrorCode::UnsupportedStream` | `crates/protocol/src/error.rs:35` |
| `sluice-protocol` | `ErrorCode::FfmpegMissing` | `crates/protocol/src/error.rs:37` |
| `sluice-protocol` | `Settings.ffmpeg_path` | `crates/protocol/src/settings.rs:91` |
| `sluice-protocol` | `SettingsPatch.ffmpeg_path` | `crates/protocol/src/settings.rs:143` |
| `sluice-engine` | `media::run` | `crates/engine/src/media/session.rs:86` (re-exported at `crates/engine/src/media/mod.rs:16`) |
| `sluice-engine` | `media::MediaConfig` | `crates/engine/src/media/mod.rs:31` (re-exported at `crates/engine/src/lib.rs:25`) |
| `sluice-engine` | `EngineConfig.media` | `crates/engine/src/engine.rs:38` |
| `sluice-engine` | `Engine::probe_media` | `crates/engine/src/engine.rs:316` |
| `sluice-engine` | `NewDownload.stream` | `crates/engine/src/model.rs:122` |
| `sluice-engine` | `NewDownload.title` | `crates/engine/src/model.rs:124` |
| `sluice-engine` | `Download.stream` | `crates/engine/src/model.rs:51` |
| `sluice-engine` | `StreamRow` | `crates/engine/src/model.rs:56` |
| Extension | `Kind.probeMedia` | `extension/src/protocol.ts:19` |
| Extension | `Kind.mediaInfo` | `extension/src/protocol.ts:20` |
| Extension | "the types above", as mirrored in `protocol.ts`: `StreamKind` (86), `StreamMedia` (89), `OfferSource` with `"popup"` (92), `Offer.stream` (110), `Offer.title` (112), `MAX_PROBE_ITEMS` (116), `MAX_TITLE_BYTES` (119), `ProbeMedia` (122), `ProbeItem` (126), `MediaInfo` (133), `MediaItemInfo` (137), the four `ErrorCode` values (43-46) and `ERROR_CODES` (158, 178-181) | `extension/src/protocol.ts` at the lines shown. `StreamView`, `DownloadView.stream`, `ProgressTick.parts_*`, `Settings.ffmpeg_path` and `SettingsPatch.ffmpeg_path` are not found in `protocol.ts`: they are interface types, not browser messages |
| Extension | `classify` | `extension/src/media.ts:78` |
| Extension | the per-tab list functions | `addEntry` `extension/src/media.ts:183`, `afterResponse` `extension/src/media.ts:193`, `mediaKey` `extension/src/media.ts:200`, `tabIdFromKey` `extension/src/media.ts:205` |
| Extension | `fold` | `extension/src/media.ts:221` |
| Extension | storage key `media:<tabId>` | `extension/src/media.ts:200` (`mediaKey`) |
| Extension | storage key `media:problem` | `extension/src/media.ts:21` (`PROBLEM_KEY`) |
| Extension | message `media_probe` | `extension/src/media.ts:252` (type), handled at `extension/src/background.ts:259` |
| Extension | message `media_download` | `extension/src/media.ts:252` (type), handled at `extension/src/background.ts:259` |
| App | `pipe.rs` answers `probe_media` | `app/src-tauri/src/pipe.rs:240` (decoded), `app/src-tauri/src/pipe.rs:179` (run and answered with `media_info`) |
| App | `dto.rs` maps `stream` | `app/src-tauri/src/dto.rs:24` (`stream_view` at line 29) |
