# Database design: Sluice (onboarding)

| | |
| --- | --- |
| **Flow** | onboarding, Step 3, slug `onboarding-sluice` |
| **Engine** | SQLite (bundled with rusqlite 0.43), one file `<data>\sluice.db`, WAL |
| **Inputs** | [Architecture plan](../../plans/onboarding-sluice.md), spike version 1 scope |
| **Existing data** | None: new database, migration 1 creates everything |

## Queries the schema serves

Derived from the version 1 scope (plan Step 2): main window, add and remove, browser offers, engine resume and splitting, one scheduled queue, settings.

| # | Query | Used by | Frequency |
| --- | --- | --- | --- |
| Q1 | All downloads, newest first: `SELECT <columns> FROM downloads ORDER BY id DESC` | `list_downloads`, window open | every window open |
| Q2 | One download by id | details, every action, engine | frequent |
| Q3 | Insert a download | add form, offers, command line | per download |
| Q4 | Is an unfinished download already writing `save_dir` + `file_name`? | add, offer | per download |
| Q5 | Delete a download (its segments go with it) | `remove_download` | occasional |
| Q6 | Next queued downloads of a queue in order: `WHERE queue_id = ? AND status = 'queued' ORDER BY queue_position, id LIMIT ?` | scheduler | on every state change |
| Q7 | Active downloads of a queue: `count(*) WHERE queue_id = ? AND status = 'active'` | scheduler | on every state change |
| Q8 | Last position of a queue: `max(queue_position) WHERE queue_id = ?` | add to queue | per download |
| Q9 | Progress checkpoint: update `received_bytes` of one download, `received` of one segment | engine | every few seconds per active download |
| Q10 | Segments of one download in order | resume | per start |
| Q11 | Split a segment: shrink one row, insert one row | dynamic splitting | per split |
| Q12 | All settings at start; upsert one setting | settings | rare |
| Q13 | All queues; update one queue | scheduler, settings | rare |
| Q14 | At start, downloads left `active` by a crash or power loss become `paused` | engine start | once per start |

## Schema (migration `0001_init.sql`)

All tables are `STRICT` (column types enforced). Times are Unix milliseconds in `INTEGER` columns, except `last_started_on`, which is a local calendar date. Every column is listed with its type, whether it is required, its default and its check; there are no implicit columns besides `rowid` where noted.

```sql
CREATE TABLE queues (
    id               INTEGER PRIMARY KEY,
    name             TEXT    NOT NULL UNIQUE CHECK (length(name) BETWEEN 1 AND 64),
    max_active       INTEGER NOT NULL DEFAULT 3 CHECK (max_active BETWEEN 1 AND 16),
    schedule_enabled INTEGER NOT NULL DEFAULT 0 CHECK (schedule_enabled IN (0, 1)),
    start_minute     INTEGER CHECK (start_minute IS NULL OR start_minute BETWEEN 0 AND 1439),
    stop_minute      INTEGER CHECK (stop_minute IS NULL OR stop_minute BETWEEN 0 AND 1439),
    days_mask        INTEGER NOT NULL DEFAULT 127 CHECK (days_mask BETWEEN 1 AND 127),
    last_started_on  TEXT    CHECK (last_started_on IS NULL
                                    OR last_started_on GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    CHECK (schedule_enabled = 0 OR start_minute IS NOT NULL)
) STRICT;

INSERT INTO queues (id, name, created_at, updated_at)
VALUES (1, 'Main', CAST(strftime('%s', 'now') AS INTEGER) * 1000, CAST(strftime('%s', 'now') AS INTEGER) * 1000);

CREATE TRIGGER queues_keep_main BEFORE DELETE ON queues
WHEN old.id = 1
BEGIN
    SELECT RAISE(ABORT, 'the main queue cannot be deleted');
END;

CREATE TABLE downloads (
    id              INTEGER PRIMARY KEY,
    url             TEXT    NOT NULL CHECK (length(url) BETWEEN 1 AND 8192),
    final_url       TEXT    CHECK (final_url IS NULL OR length(final_url) <= 8192),
    referrer        TEXT    CHECK (referrer IS NULL OR length(referrer) <= 8192),
    user_agent      TEXT    CHECK (user_agent IS NULL OR length(user_agent) <= 1024),
    file_name       TEXT    NOT NULL CHECK (length(file_name) BETWEEN 1 AND 255),
    save_dir        TEXT    NOT NULL CHECK (length(save_dir) BETWEEN 3 AND 1024),
    status          TEXT    NOT NULL DEFAULT 'queued'
                    CHECK (status IN ('queued', 'active', 'paused', 'completed', 'failed')),
    source          TEXT    NOT NULL CHECK (source IN ('manual', 'browser', 'command_line')),
    browser         TEXT    CHECK (browser IS NULL OR browser IN ('chrome', 'edge', 'firefox', 'other')),
    queue_id        INTEGER REFERENCES queues (id) ON DELETE SET NULL,
    queue_position  INTEGER CHECK (queue_position IS NULL OR queue_position >= 0),
    total_bytes     INTEGER CHECK (total_bytes IS NULL OR total_bytes >= 0),
    received_bytes  INTEGER NOT NULL DEFAULT 0 CHECK (received_bytes >= 0),
    resumable       INTEGER NOT NULL DEFAULT 0 CHECK (resumable IN (0, 1)),
    etag            TEXT    CHECK (etag IS NULL OR length(etag) <= 1024),
    last_modified   TEXT    CHECK (last_modified IS NULL OR length(last_modified) <= 128),
    content_type    TEXT    CHECK (content_type IS NULL OR length(content_type) <= 255),
    expected_sha256 TEXT    CHECK (expected_sha256 IS NULL
                                   OR (length(expected_sha256) = 64 AND expected_sha256 NOT GLOB '*[^0-9a-f]*')),
    attempts        INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    error_code      TEXT    CHECK (error_code IS NULL OR length(error_code) <= 64),
    error_message   TEXT    CHECK (error_message IS NULL OR length(error_message) <= 2048),
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    completed_at    INTEGER,
    CHECK ((queue_id IS NULL) = (queue_position IS NULL)),
    CHECK (status <> 'completed' OR (completed_at IS NOT NULL AND queue_id IS NULL)),
    CHECK (total_bytes IS NULL OR received_bytes <= total_bytes)
) STRICT;

CREATE INDEX downloads_queue_order
    ON downloads (queue_id, queue_position)
    WHERE queue_id IS NOT NULL;

CREATE UNIQUE INDEX downloads_unfinished_target
    ON downloads (save_dir COLLATE NOCASE, file_name COLLATE NOCASE)
    WHERE status <> 'completed';

CREATE TABLE segments (
    download_id  INTEGER NOT NULL REFERENCES downloads (id) ON DELETE CASCADE,
    idx          INTEGER NOT NULL CHECK (idx >= 0),
    start_offset INTEGER NOT NULL CHECK (start_offset >= 0),
    end_offset   INTEGER CHECK (end_offset IS NULL OR end_offset > start_offset),
    received     INTEGER NOT NULL DEFAULT 0 CHECK (received >= 0),
    PRIMARY KEY (download_id, idx),
    CHECK (end_offset IS NULL OR start_offset + received <= end_offset)
) STRICT, WITHOUT ROWID;

CREATE TABLE settings (
    key   TEXT NOT NULL PRIMARY KEY CHECK (length(key) BETWEEN 1 AND 64),
    value TEXT NOT NULL CHECK (json_valid(value))
) STRICT, WITHOUT ROWID;
```

### Field notes

| Table.column | Meaning and rule |
| --- | --- |
| `downloads.id` | Row id. It grows with every insert, so `ORDER BY id DESC` is newest first without an index (Q1) |
| `downloads.url` | Address as given (manual, offer, command line). Only `http` and `https` are accepted (checked in `sluice_protocol::validate` before insert) |
| `downloads.final_url` | Address after redirects, used for range requests within one session; a resume after restart starts again from `url` so signed redirects are fresh |
| `downloads.referrer`, `user_agent` | Sent again on every request so servers see what the browser sent. **Cookies are never stored**: they stay in memory (plan DP8) |
| `downloads.file_name`, `save_dir` | Final target. `file_name` is already sanitised for Windows (`sluice_engine::filename`); `save_dir` is absolute. The partial file is `<save_dir>\<file_name>.sluice-part` and is renamed on completion |
| `downloads.status` | `queued` (waits for a slot), `active` (connecting, transferring, checking or saving), `paused` (stopped by the user, the schedule or a restart), `completed`, `failed` (retries exhausted; `error_code` and `error_message` say why). Fine-grained phases are runtime state only |
| `downloads.source`, `browser` | Where the download came from. `browser` lets a later resume ask the same browser for fresh cookies |
| `downloads.queue_id`, `queue_position` | Both null = not in a queue (started by hand, outside queue limits). Positions order a queue; ties fall back to `id`. A completed download always leaves its queue (check constraint), so queues hold only pending work |
| `downloads.total_bytes`, `received_bytes` | Null total = size unknown. `received_bytes` is the sum of the segments' `received`, kept on the row so the list never reads segments |
| `downloads.resumable`, `etag`, `last_modified` | Range support and the validators sent in `If-Range`; a changed validator restarts the download instead of corrupting it (teardown W5) |
| `downloads.expected_sha256` | Lowercase hex, compared after completion when given |
| `downloads.attempts` | Retries since the last success, for jittered back-off |
| `segments.*` | One row per range: `[start_offset, end_offset)`, `received` contiguous bytes from `start_offset`. Null `end_offset` = one open-ended segment (size unknown). Splitting shrinks the largest remaining segment and inserts a new row (Q11) |
| `queues.*` | Version 1 has one queue (id 1, "Main"), which cannot be deleted (trigger). `start_minute` and `stop_minute` are local minutes after midnight; `stop_minute` smaller than `start_minute` means the window crosses midnight. `days_mask` bit 0 is Monday. `last_started_on` (local date) makes catch-up start a missed window once per day |
| `settings.*` | One JSON value per key. Missing keys use `Settings::default()` from `sluice-protocol`; unknown keys are kept and ignored; a value of the wrong type falls back to the default with a warning in the log |

## Indexes

| Index | Serves | Why this shape |
| --- | --- | --- |
| `downloads` primary key (`id`, the rowid) | Q1 (backwards scan), Q2, Q5, Q9 | Insertion order is creation order |
| `downloads_queue_order (queue_id, queue_position) WHERE queue_id IS NOT NULL` | Q6, Q7, Q8 | Filter by queue, then walk in order; the rowid is implicitly the last column, which breaks ties. Partial, because most rows (manual and completed) are in no queue. Not unique: shifting positions would collide row by row in SQLite |
| `downloads_unfinished_target UNIQUE (save_dir NOCASE, file_name NOCASE) WHERE status <> 'completed'` | Q4, and integrity | Two unfinished downloads can never write the same file. `NOCASE` folds ASCII only; the engine also checks the disk, where NTFS folds the rest |
| `segments` primary key `(download_id, idx)` | Q9, Q10, Q11 | `WITHOUT ROWID`: the table is the index |
| `settings` primary key `key` | Q12 | `WITHOUT ROWID` |
| `queues` primary key, `UNIQUE (name)` | Q13, queue identity | |
| None for Q14 | Q14 | Runs once per start; a scan of even 100,000 rows takes milliseconds, so a `status` index would cost every write for nothing |

No query is left without an index except Q14, by choice, and no index exists without a query.

## Relationships

| Reference | Orphan rule | Why |
| --- | --- | --- |
| `downloads.queue_id` → `queues.id` | `ON DELETE SET NULL` (nullify) | Deleting a queue keeps its downloads, now unqueued; the check constraint clears `queue_position` with it (the app nulls both in one statement) |
| `segments.download_id` → `downloads.id` | `ON DELETE CASCADE` | Segments mean nothing without their download |
| Queue 1 | Deletion refused by trigger `queues_keep_main` | The scheduler always has a queue |

`PRAGMA foreign_keys = ON` is set on every connection, because SQLite does not enforce references without it.

## Deletion strategy

No soft delete (plan DP9). Removing a download deletes its row and its segments. Files go first, then the row:

- **Unfinished** (queued, active, paused, failed): the partial file `<name>.sluice-part` is always deleted, because it cannot be resumed once its row is gone.
- **Completed**: the finished file is deleted only when the request says `delete_file: true`.

History is the list itself.

## Connection and migrations

- Open with `journal_mode=WAL`, `synchronous=NORMAL`, `foreign_keys=ON`, `busy_timeout=5000`.
- `PRAGMA user_version` counts applied migrations. Each migration runs in one transaction that ends by setting `user_version`; a failure rolls back the whole migration.
- A database whose `user_version` is higher than the number of migrations the app knows is refused with `EngineError::DatabaseTooNew` (no silent downgrade).
- Later schema changes: `ALTER TABLE ... ADD COLUMN` for additions; SQLite's documented table-rebuild procedure (new table, copy, drop, rename, inside one transaction with foreign keys off) for changed constraints.
- Rust mapping: explicit column lists (never `SELECT *`); `DownloadStatus`, `DownloadSource` and `BrowserKind` from `sluice-protocol` convert to and from their `TEXT` values in the engine.

## Day-1 store functions (scaffold)

| Function | Query |
| --- | --- |
| `Store::open(path) -> Result<Store>` | pragmas + migrations |
| `insert_download(&NewDownloadRow) -> Result<Download>` | Q3 (and Q8 when queued) |
| `list_downloads(statuses, before_id, limit) -> Result<Vec<Download>>` | Q1 (keyset page, plan S5) |
| `get_download(id) -> Result<Option<Download>>` | Q2 |
| `delete_download(id) -> Result<bool>` | Q5 |
| `unfinished_target_exists(save_dir, file_name) -> Result<bool>` | Q4 |
| `load_settings() -> Result<Settings>`, `save_settings(&Settings) -> Result<()>` | Q12 |
| `pause_interrupted() -> Result<usize>` | Q14 |

Q6, Q7, Q9, Q10, Q11 and Q13 arrive with the download and queue feature flows.

## Validation fields

- `schema_definition`: the SQL above.
- `indexes`: `downloads_queue_order`, `downloads_unfinished_target`, primary keys of `downloads`, `segments`, `settings`, `queues`; `UNIQUE (queues.name)`.
- `relationships`: `downloads.queue_id → queues.id` (set null), `segments.download_id → downloads.id` (cascade), queue 1 protected by trigger.
