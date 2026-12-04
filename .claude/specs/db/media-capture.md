# Database design: media capture

| | |
| --- | --- |
| **Flow** | fullstack-feature, Step 6, slug `media-capture` |
| **Engine** | SQLite, as in the [onboarding design](onboarding-sluice.md): one file, WAL, one connection behind a mutex |
| **Inputs** | [Plan](../../plans/media-capture.md), [API design](../api/media-capture.md) (decisions E1-E19) |
| **Change** | Migration 3 adds seven columns and one index to `downloads`. The store gains Q24-Q27 and changes Q3 and Q19. No new table and no new reference |
| **Existing data** | Every existing row becomes a file download (`stream` is NULL) through the column defaults. Nothing to backfill |

## Queries the stream downloads run

| # | Query | Used by | Frequency |
| --- | --- | --- | --- |
| Q3 (changed) | The insert also writes `stream` | `add` | per download |
| Q24 | **Record the plan**, in one transaction. It sets `stream` (the kind as read), `stream_media`, `stream_quality`, `parts_total`, `media_dir`, `media_plan` and `final_url` (the offered manifest's final address). It sets `parts_done` and `received_bytes` to what the work folder already holds (0 on a first start), clears `total_bytes`, and sets `updated_at`. The row must be `active` | media session: the first start, and every start over | per start over |
| Q25 | **Stream checkpoint**: `parts_done`, `received_bytes`, `attempts`, `updated_at` | media session | every 5 s while active, and at pause, stop and the end of fetching |
| Q26 | **Output ready**: `total_bytes = received_bytes = <output size>`, `parts_done = parts_total` (E8) | media session, before the output moves | once per download |
| Q27 | **A work folder taken by another row**: `EXISTS (SELECT 1 FROM downloads WHERE id <> ?1 AND save_dir = ?2 COLLATE NOCASE AND media_dir = ?3 COLLATE NOCASE)` | the first start, while choosing the name | per first start |
| Q19 (changed) | Complete also sets `media_dir` and `media_plan` to NULL | both kinds | once per download |
| Q17 (reused) | Rename | the first start names a stream; the Matroska fallback changes its extension | at most twice |

Q9, Q10, Q16 and Q20 serve files only, and the store refuses them for a stream row (`Inconsistent`). A stream's journal is its work folder, not the `segments` table (C9).

## Schema change: migration `0003_streams.sql`

```sql
-- Migration 3: stream downloads (see .claude/specs/db/media-capture.md).

ALTER TABLE downloads ADD COLUMN stream TEXT
    CHECK (stream IS NULL OR stream IN ('hls', 'dash'));

ALTER TABLE downloads ADD COLUMN stream_media TEXT
    CHECK (stream_media IS NULL OR (stream IS NOT NULL AND stream_media IN ('video', 'audio')));

ALTER TABLE downloads ADD COLUMN stream_quality TEXT
    CHECK (stream_quality IS NULL OR (stream IS NOT NULL AND length(stream_quality) BETWEEN 1 AND 64));

ALTER TABLE downloads ADD COLUMN parts_total INTEGER
    CHECK (parts_total IS NULL OR (stream IS NOT NULL AND parts_total BETWEEN 1 AND 200000));

ALTER TABLE downloads ADD COLUMN parts_done INTEGER NOT NULL DEFAULT 0
    CHECK (parts_done >= 0 AND parts_done <= coalesce(parts_total, 0));

ALTER TABLE downloads ADD COLUMN media_dir TEXT
    CHECK (media_dir IS NULL OR (parts_total IS NOT NULL AND status <> 'completed'
                                 AND length(media_dir) BETWEEN 1 AND 255));

ALTER TABLE downloads ADD COLUMN media_plan TEXT
    CHECK ((media_plan IS NULL) = (media_dir IS NULL)
           AND (media_plan IS NULL OR (length(media_plan) <= 16384 AND json_valid(media_plan))));

CREATE UNIQUE INDEX downloads_media_dir
    ON downloads (save_dir COLLATE NOCASE, media_dir COLLATE NOCASE)
    WHERE media_dir IS NOT NULL;
```

The migration runner applies it in one transaction that ends with `user_version = 3`; a failure rolls it all back. The column order matters, because each CHECK names only columns added before it.

**Checked on 2026-12-02**, in this step:

- **Setup.** The SQL above was applied after the repository's migrations 1 and 2, to a database holding a queued row and a completed one, on SQLite 3.50.4. That is the 3.50 line `libsqlite3-sys` 0.40 bundles.
- **Result.** 18 of 18 checks passed: the two old rows read back as files; every invalid combination listed below was refused; a plan, a checkpoint and a completion with the plan cleared were accepted.
- **Facts confirmed.** `ALTER TABLE ... ADD COLUMN` on a `STRICT` table accepts a column CHECK that names other columns. The partial unique index refuses a second claim on a folder in another letter case.

T3 repeats these checks as Rust tests.

### Field notes

| Column | Meaning and rule |
| --- | --- |
| `stream` | `hls` or `dash` for a stream download; NULL for a file. Set when the download is added; Q24 writes the kind as read |
| `stream_media` | `video` or `audio`, from the chosen tracks (Q24). NULL before that, and when a lone media playlist cannot tell |
| `stream_quality` | The quality label of the API design, 1 to 64 characters. NULL when unknown |
| `parts_total` | Parts of the chosen tracks, init sections included: 1 to 200,000. NULL until the first start records its plan. While it is NULL, the next start names the stream (E5) |
| `parts_done` | Complete parts, for display, checkpointed every 5 s (Q25). Never more than `parts_total`, and 0 while that is NULL. The folder is the truth: a start counts the `.seg` files |
| `media_dir` | The work folder's name inside `save_dir`, while the folder exists (E6). NULL for files, before the first start, and once completed |
| `media_plan` | The plan document (below), as JSON of at most 16,384 characters. Set and cleared together with `media_dir` |
| `total_bytes` (stream rows) | NULL until the output exists, then the output's size (Q26, E8). Completion keeps it |
| `received_bytes` (stream rows) | Bytes of complete parts. At Q26 it becomes the output's size |
| `final_url` (stream rows) | The offered manifest's final address, after redirects. It is the mark's `HostUrl` (C12) |
| `resumable`, `etag`, `last_modified`, `content_type` | Not used for streams. They stay 0 or NULL |
| `name_locked` | As for files: 1 when a person or a browser chose the name (a `file_name` hint). A title never locks it |

The CHECKs enforce these rules, and each was tested:

- A file row has no stream column set, and its `parts_done` is 0.
- `media_dir` and `media_plan` are set and cleared together, and only once `parts_total` is set.
- A completed row has no work folder.
- `parts_done` never exceeds `parts_total`.

### The plan document (`media_plan`)

```rust
/// What the first start chose, so a later start can pick the same tracks (C6, C9).
#[derive(Serialize, Deserialize)]
pub struct StoredPlan {
    pub version: u8,                 // 1
    pub main: TrackKey,              // the video track, or the only track
    pub audio: Option<TrackKey>,     // a separate audio track
    pub parts: Vec<u32>,             // parts per track, init sections included: [main] or [main, audio]
    pub formats: Vec<PartFormat>,    // per track: mpegts, iso_bmff, webm, aac, mp3, ac3, eac3
    pub output: OutputPlan,          // ffmpeg (MP4, then Matroska) or as_appended
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrackKey {
    /// The offered address is itself a media playlist: nothing to choose.
    HlsMedia,
    HlsVariant { bandwidth: u64, resolution: Option<[u32; 2]>, codecs: Option<String> },
    HlsRendition { group_id: String, name: String, language: Option<String> },
    Dash { representation_id: String, bandwidth: u64 },
}
```

```json
{ "version": 1,
  "main": { "type": "hls_variant", "bandwidth": 5000000, "resolution": [1920, 1080], "codecs": "avc1.640028" },
  "audio": { "type": "hls_rendition", "group_id": "aud", "name": "English", "language": "en" },
  "parts": [286, 285], "formats": ["iso_bmff", "iso_bmff"], "output": "ffmpeg" }
```

- **Matching at a later start.**
  - An HLS variant matches on the same bandwidth, resolution and codecs.
  - A rendition matches on the same group, name and language.
  - A DASH representation matches on the same id.
  - The first match in document order wins. No match, or other part counts, means the stream changed (E14).
- **No addresses are stored.** They come from fresh manifests, so signed addresses are new at every start (K6).
- **Size.** Each text value is at most 1,024 bytes; a longer one fails the plan with `unsupported_stream`. That keeps the document under its 16,384 characters.
- **FFmpeg gone.** `output: "ffmpeg"` with no FFmpeg at a later start fails `ffmpeg_missing` (E17).

## Indexes

| Index | Serves | Why this shape |
| --- | --- | --- |
| `downloads_media_dir` (new) `UNIQUE (save_dir NOCASE, media_dir NOCASE) WHERE media_dir IS NOT NULL` | Q27, and integrity | Two rows can never claim one folder, even after a rename changed a name (E6). Partial, because only streams in progress have a folder |
| `downloads` rowid | Q24, Q25, Q26, Q19 | updates by id |
| `downloads_unfinished_target`, unchanged | Q3's name check (Q4), Q17 (a) | as before |

No index on `stream`: no query filters by kind. The list shows every row, and the scheduler reads the kind from the row it already holds. Every new query has its index, and no index lacks a query.

## Relationships

No new reference between tables. The work folder is the row's child on disk:

| Owner | Child | Orphan rule |
| --- | --- | --- |
| A stream row with `media_dir` | `<save_dir>\<media_dir>\` | Deleted with the row (`remove`), and at completion (Finish, step 3 below). Only the files Sluice writes there are deleted, then the empty folders. Anything else stays with its folder, and the log says so (R3) |

## The work folder (the journal)

```text
<save_dir>\<media_dir>\
    v\000000.seg ...   complete parts of the main track (the video, or the only track)
    v\000001.tmp       a part being written
    a\000000.seg ...   complete parts of the separate audio track
    video.tmp          the main track being appended
    video.part         the main track, appended and synced (committed)
    audio.tmp          the audio track being appended
    audio.part         the audio track, committed
    out.tmp            FFmpeg's output while it runs
    out.<ext>          the finished output, before it moves to its final name
```

- **Numbering.** Parts are numbered per track in append order, init sections included, with six digits.
- **Trust.** A `.seg` file exists only when its part is complete: it is renamed from `.tmp` after its last byte and a sync. A `.tmp` file is never trusted, and the next start deletes it.

## Write order and crash safety

| Moment | Order | After a crash in between |
| --- | --- | --- |
| First start | 1. Read the manifests, choose the tracks, check the refusals. 2. Name the row (Q17) when unlocked. 3. Create the folder with `create_dir`. A folder that already exists is not Sluice's, so the next free name is tried (R3). 4. Q24 | Before 4, the row has no plan, so the next start is a first start again. The empty folder from step 3 stays behind, as P3 accepts for a part file |
| Part | 1. Write `NNNNNN.tmp`. 2. Sync. 3. Rename to `.seg`. Q25 runs every 5 s | A `.tmp` is deleted and its part fetched again. Q25 is for display only |
| Track | 1. Append every part in order into `video.tmp`. 2. Sync. 3. Rename to `video.part`. 4. Delete the track's `.seg` files (E7) | `video.tmp` is deleted, and the append is redone from the parts, which are all still there. Once `video.part` exists the track is done, and any `.seg` left over is deleted |
| Output | 1. FFmpeg writes `out.tmp` (without FFmpeg, `video.part` is renamed instead). 2. Rename to `out.<ext>`. 3. Delete `video.part` and `audio.part`. 4. Change the extension after a Matroska fallback (Q17). 5. Q26 | Before 2, `out.tmp` is deleted and FFmpeg runs again from the committed tracks. From 2 on, the output is complete |
| Finish | 1. Move `out.<ext>` to the target without replacing. `put_in_place` takes a source path; a clash takes the next free name (Q17). 2. The mark (Attachment Services). 3. Delete the files Sluice wrote in the folder, then the empty folders. 4. Q19 | The row is still `active`, so the next start pauses it (Q14). The table below finishes it |

A start of a stream row whose `media_dir` is set:

| Found | Then |
| --- | --- |
| `total_bytes` set, and `out.<ext>` in the folder | Finish from step 1 |
| `total_bytes` set, no output in the folder (or no folder), and the target holds exactly `total_bytes` bytes | The output is in place: mark it, clean up what is left, Q19. No second copy is made, as R8-9 does for files. This holds whether or not the folder is there, because Finish step 3 removes it before Q19 (Step 8, R8-1) |
| `total_bytes` set, no output in the folder, and the target is missing or another size | The output is lost, or the file at the target is someone else's. The stream starts over: Sluice's files leave the folder, then Q24 |
| `total_bytes` NULL | Read the manifests again and match the stored tracks and counts (else start over, E14). Check FFmpeg for the plan (E17). Count the `.seg` files and committed tracks, and fetch what is missing |
| The folder is gone, and the row above does not apply | Start over: create the folder again under the first-start rules, then Q24 |
| The folder, or a track folder `v` or `a` in it, is not a real folder (a link or a junction) | The start fails with a disk error, and nothing it leads to is touched (R3; Step 9, V9-1) |

## Store functions (Rust, `crates/engine/src/store/mod.rs`)

```rust
/// What Q24 writes.
pub struct StreamPlanRow<'a> {
    pub kind: StreamKind,
    pub media: Option<StreamMedia>,
    pub quality: Option<&'a str>,
    pub parts_total: u32,
    pub parts_done: u32,
    pub received_bytes: u64,
    pub media_dir: &'a str,
    pub plan_json: &'a str,
    pub final_url: Option<&'a str>,
}

impl Store {
    pub fn record_stream_plan(&self, id: i64, plan: &StreamPlanRow) -> Result<Download, EngineError>;     // Q24
    pub fn stream_checkpoint(&self, id: i64, parts_done: u32, received_bytes: u64, attempts: u32)
        -> Result<Download, EngineError>;                                                                  // Q25
    pub fn stream_output_ready(&self, id: i64, size: u64) -> Result<Download, EngineError>;              // Q26
    pub fn media_dir_taken_by_other(&self, id: i64, save_dir: &str, media_dir: &str)
        -> Result<bool, EngineError>;                                                                      // Q27
}
```

- **Rows.** `NewRow` gains `stream: Option<StreamKind>`. `DOWNLOAD_COLUMNS` lists the seven new columns last. `Download.stream` is `Some(StreamRow)` exactly when `stream` is not NULL.
- **Completion.** `complete` (Q19) also clears `media_dir` and `media_plan`.
- **File-only queries.** `checkpoint` (Q9), `record_first_answer` (Q16) and `reset_progress` (Q20) refuse a stream row with `EngineError::Inconsistent`.
- **A folder clash.** A unique violation on `downloads_media_dir` maps to `EngineError::TargetInUse`, and the caller tries the next free name.
- **Disk.** The store does no disk I/O; the work folder belongs to `media::workdir`.

T3's tests:

- Migration 3 on a version-2 database keeps every row a file.
- Each new query has a test.
- The store refuses a half-recorded plan, stream fields on a file row, `parts_done` over `parts_total`, and a completion while a folder is still named.

## Validation fields

- `schema`: migration 3 above. `downloads` gains `stream`, `stream_media`, `stream_quality`, `parts_total`, `parts_done`, `media_dir` and `media_plan`, with CHECKs across columns. Everything else is as migration 2 left it.
- `migrations`: [`0003_streams.sql`]
- `indexes`:
  - [`downloads_media_dir`], unique and partial, for Q27
  - Q24, Q25, Q26 and the changed Q19 use the rowid
  - Q3 and Q17 use their indexes as before
