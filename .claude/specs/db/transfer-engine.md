# Database design: transfer engine

| | |
| --- | --- |
| **Flow** | backend-feature, Step 6, slug `transfer-engine` |
| **Engine** | SQLite, as in the [onboarding design](onboarding-sluice.md): one file, WAL, one connection behind a mutex |
| **Inputs** | [Plan](../../plans/transfer-engine.md), [API design](../api/transfer-engine.md) |
| **Change** | Migration 2 adds `downloads.name_locked`, and the store gains the transfer queries. No other table, column, index or relationship changes |
| **Existing data** | Version-1 databases hold rows added by the scaffold. None has received a byte, because nothing was transferred before this flow |

## Queries the transfer engine runs

Q6, Q7, Q9 and Q10 come from the onboarding list. Q11 (split) is folded into Q9. Q15 to Q22 are new.

| # | Query | Used by | Frequency |
| --- | --- | --- | --- |
| Q6 | Next queued of a queue: `WHERE queue_id = ?1 AND status = 'queued' ORDER BY queue_position, id LIMIT ?2` | scheduler, filling the Main queue | every scheduler event |
| Q7 | Active of a queue: `count(*) WHERE queue_id = ?1 AND status = 'active'` | scheduler | every scheduler event |
| Q9 | Checkpoint, in one transaction: replace the download's segment rows with the in-memory map, then set `received_bytes` (their sum), `attempts` and `updated_at` | transfer | every 5 s per active download, and at pause, split, completion and shutdown |
| Q10 | Segments of one download, by `idx` | transfer start (resume) | per start |
| Q11 | Split: covered by Q9. A split changes two rows of the in-memory map (one shrinks, one is new) and triggers a checkpoint at once | transfer | per split |
| Q15 | Queued outside the queues: `WHERE status = 'queued' AND queue_id IS NULL ORDER BY id` | scheduler, when the engine opens | once per start |
| Q16 | First answer, in one transaction: set `final_url`, `total_bytes`, `resumable`, `etag`, `last_modified` and `content_type`; insert the first segment rows | transfer | per start from byte 0 |
| Q17 | Rename, in two parts. (a) Is a name taken by another unfinished row: `EXISTS (... WHERE id <> ?1 AND save_dir = ?2 COLLATE NOCASE AND file_name = ?3 COLLATE NOCASE AND status <> 'completed')`. (b) Set `file_name` | transfer: the server's name (B12), and a clash at completion (B11) | at most twice per download |
| Q18 | Status change guarded by the current status: `UPDATE ... WHERE id = ?1 AND status IN (...)`. It reports whether a row changed | `start`, `pause`, failures, scheduler | per action |
| Q19 | Complete, in one transaction. Set `status = 'completed'`, the final `file_name`, `total_bytes = received_bytes` and `completed_at`; leave the queue; clear the error and `attempts`. Then delete the segment rows | transfer | once per download |
| Q20 | Reset to byte 0, in one transaction. Delete the segment rows; set `received_bytes` to 0; clear `total_bytes`, `resumable`, `etag`, `last_modified` and `final_url` | transfer, when the file changed (B6) or a resume answers 416 | rare |
| Q21 | Requeue at a clean quit: `UPDATE downloads SET status = 'queued' WHERE status = 'active'` | `shutdown` (D1) | once per quit |
| Q22 | Another row with the same target, any status: `EXISTS (... WHERE id <> ?1 AND save_dir = ?2 COLLATE NOCASE AND file_name = ?3 COLLATE NOCASE)` | `remove` with `delete_file` on a completed download (R5) | rare |

## Schema change: migration `0002_name_locked.sql`

```sql
-- Migration 2: who chose the file name (see .claude/specs/db/transfer-engine.md).

ALTER TABLE downloads
    ADD COLUMN name_locked INTEGER NOT NULL DEFAULT 0 CHECK (name_locked IN (0, 1));

-- Version 1 did not record who chose a name. Lock every existing row, so a name that a
-- person or a browser picked is never replaced by the server's.
UPDATE downloads SET name_locked = 1;
```

The migration runner applies it in one transaction, which ends by setting `user_version = 2`. A failure rolls the whole migration back (onboarding design). The default fills the existing rows before the `CHECK` is tested, so the statement cannot fail on old data.

**Why lock every old row** rather than leave them at 0: version 1 cannot tell a name typed by the owner from one made from the address. A wrong lock costs a less useful name (`download.php`). A wrong unlock silently replaces a name someone chose. New rows record the truth (below).

### Field notes

| Column | Meaning and rule |
| --- | --- |
| `downloads.name_locked` | 1 when a person or a browser chose the name: the add request carried a name hint that `sanitize` accepted (the window form with a name, browser offers that carry the browser's name). 0 when Sluice made the name from the address (context-menu offers, `--add`, the form without a name). Only an unlocked download takes the server's name (Q17), and only before its first byte |
| `downloads.attempts` | Now used: failures in a row across the download's connections without a new byte. It returns to 0 when bytes arrive, is written at each checkpoint, and is cleared by `start` from `failed`. At 10 the download fails |
| `downloads.final_url`, `resumable`, `etag`, `last_modified`, `content_type`, `total_bytes` | Written from the first answer (Q16) and cleared by a reset (Q20). A value longer than its column allows is not stored and the column stays null (the API design's limits) |
| `downloads.error_code`, `error_message` | Can now hold `network`, `http_status`, `disk_full`, `checksum_mismatch` and `blocked`. No `CHECK` lists the codes, so a code written by a newer build reads back as `internal` |
| `segments.*` | Written only by Q16 and Q9. Deleted by Q19 (they mean nothing after completion) and Q20 (reset). Before writing, the store refuses a segment list whose rows overlap, leave the file's bounds, or break `start_offset + received <= end_offset` |

## Indexes

No index is added.

| Query | Served by | Why that is enough |
| --- | --- | --- |
| Q6, Q7 | `downloads_queue_order (queue_id, queue_position) WHERE queue_id IS NOT NULL` | A queue holds only pending work, because completed rows leave it. The status is checked on those rows |
| Q9, Q10, Q16 (segments), Q19 and Q20 (segment deletes) | `segments` primary key `(download_id, idx)` | `WITHOUT ROWID`: the table is the index |
| Q16, Q17 (b), Q18, Q19, Q20 (updates by id) | `downloads` rowid | |
| Q17 (a) | `downloads_unfinished_target`, unique and partial | The same index refuses a clash if two renames ever race |
| Q15, Q21 | none, by choice | Once per start or per quit. A scan of 100,000 rows takes milliseconds, and an index on `status` would cost every status write |
| Q22 | none, by choice | Runs only when removing a completed download together with its file. The partial unique index cannot answer it, because completed rows count too |

Every new query is listed with its index or with the reason it has none, and no index exists without a query.

## Relationships

Unchanged:

- `downloads.queue_id` → `queues.id`: set null
- `segments.download_id` → `downloads.id`: cascade
- queue 1: protected by its trigger

## Write order and crash safety

| Moment | Order | After a crash in between |
| --- | --- | --- |
| Checkpoint (Q9) | 1. `sync_data` on the part file. 2. The transaction | The rows never claim bytes that are not on disk. A resume downloads at most 5 s of data again |
| First answer | 1. Rename the row (Q17) if unlocked. 2. Create the part file with `create_new`. 3. Q16 | There are no segment rows yet, so the next start is a fresh start. If its part file is already on disk, the transfer takes the next free name rather than reuse a file it may not own (R3) |
| Completion | 1. Final sync and checksum. 2. Rename the part file to the target without replacing. 3. `IAttachmentExecute`. 4. Q19 | The row is still `active`, then `paused` at the next start (Q14), while the file is finished. Starting it again finds no part file and downloads a second copy as `name (1).ext`. The window is milliseconds wide; accepted |
| Reset (Q20) | 1. Q20. 2. Delete the part file. 3. Create a fresh one | The rows say byte 0 first, so a leftover part file is never trusted |
| Clean quit | 1. Every transfer checkpoints. 2. Q21 | If the 3 s budget runs out first, the rows stay `active` and Q14 pauses them at the next start |

## Store functions (Rust, `crates/engine/src/store/mod.rs`)

```rust
/// One row of `segments`: `[start, end)` with `received` contiguous bytes from `start`.
/// `end` is None for the single open-ended segment of a download of unknown size.
pub struct SegmentRow { pub idx: u32, pub start: u64, pub end: Option<u64>, pub received: u64 }

/// What the first answer taught (Q16).
pub struct FirstAnswer {
    pub final_url: Option<String>,
    pub total_bytes: Option<u64>,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_type: Option<String>,
}

impl Store {
    pub fn next_queued(&self, queue_id: i64, limit: u32) -> Result<Vec<Download>, EngineError>;            // Q6
    pub fn count_active(&self, queue_id: i64) -> Result<u32, EngineError>;                                  // Q7
    pub fn checkpoint(&self, id: i64, segments: &[SegmentRow], attempts: u32) -> Result<Download, EngineError>; // Q9
    pub fn segments(&self, id: i64) -> Result<Vec<SegmentRow>, EngineError>;                                // Q10
    pub fn queued_outside_queues(&self) -> Result<Vec<Download>, EngineError>;                              // Q15
    pub fn record_first_answer(&self, id: i64, answer: &FirstAnswer, segments: &[SegmentRow])
        -> Result<Download, EngineError>;                                                                   // Q16
    pub fn target_taken_by_other(&self, id: i64, save_dir: &str, file_name: &str) -> Result<bool, EngineError>; // Q17 (a)
    pub fn set_file_name(&self, id: i64, file_name: &str) -> Result<Download, EngineError>;                 // Q17 (b)
    /// Q18. `None` when the row exists but is in none of the `from` statuses.
    pub fn set_status(&self, id: i64, from: &[DownloadStatus], to: DownloadStatus, error: Option<&ErrorBody>)
        -> Result<Option<Download>, EngineError>;
    pub fn complete(&self, id: i64, file_name: &str, completed_at: i64) -> Result<Download, EngineError>;   // Q19
    pub fn reset_progress(&self, id: i64) -> Result<Download, EngineError>;                                 // Q20
    pub fn requeue_active(&self) -> Result<usize, EngineError>;                                             // Q21
    pub fn other_rows_with_target(&self, id: i64, save_dir: &str, file_name: &str) -> Result<bool, EngineError>; // Q22
}
```

- `NewRow` and `Download` gain `name_locked: bool`. `DOWNLOAD_COLUMNS` lists it last.
- `set_status` to `active` clears `error_code` and `error_message`, and clears `attempts` when the row was `failed`. `set_status` to `failed` requires an error.
- `set_file_name` maps a unique violation (a race with an add) to `EngineError::TargetInUse`; the caller then picks the next free name.
- The store does no disk I/O. Free names are chosen by `filename::unique_name` in the engine, with Q17 (a) as its `taken` check, as `add` does with Q4.

## Validation fields

- `schema`: migration 2 above, `downloads.name_locked INTEGER NOT NULL DEFAULT 0 CHECK (name_locked IN (0, 1))` with every existing row locked. Everything else is as migration 1 left it.
- `migrations`: [`0002_name_locked.sql`]
- `indexes`: none added.
  - Q6 and Q7 use `downloads_queue_order`.
  - Q9, Q10, Q16, Q19 and Q20 use the `segments` primary key.
  - Q17 (a) uses `downloads_unfinished_target`.
  - Q15, Q21 and Q22 scan, by choice.
