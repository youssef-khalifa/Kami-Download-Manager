//! SQLite storage: one connection behind a mutex (plan DP4); callers on the async runtime
//! reach it through `spawn_blocking`.

mod migrate;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::types::{Type, Value as SqlValue};
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use sluice_protocol::{
    BrowserKind, DownloadSource, DownloadStatus, ErrorBody, ErrorCode, Settings, StartMode,
    StreamKind, StreamMedia,
};
use tracing::warn;

use crate::error::EngineError;
use crate::model::{Download, DownloadId, FirstAnswer, SegmentRow, StreamRow};
use crate::now_ms;

pub use migrate::MIGRATION_COUNT;

/// Id of the Main queue, which cannot be deleted.
pub const MAIN_QUEUE_ID: i64 = 1;

const DOWNLOAD_COLUMNS: &str = "id, url, final_url, referrer, user_agent, file_name, save_dir, status, source, \
    browser, queue_id, queue_position, total_bytes, received_bytes, resumable, etag, last_modified, content_type, \
    expected_sha256, attempts, error_code, error_message, created_at, updated_at, completed_at, name_locked, \
    stream, stream_media, stream_quality, parts_total, parts_done, media_dir, media_plan";

/// Column limits of migration 1, in characters as SQLite's `length()` counts them.
const MAX_URL_CHARS: usize = 8192;
const MAX_ETAG_CHARS: usize = 1024;
const MAX_LAST_MODIFIED_CHARS: usize = 128;
const MAX_CONTENT_TYPE_CHARS: usize = 255;
const MAX_ERROR_MESSAGE_CHARS: usize = 2048;

/// Values for a new row; the engine has already validated and named it.
#[derive(Debug, Clone)]
pub struct NewRow {
    pub url: String,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    pub file_name: String,
    pub save_dir: String,
    pub start: StartMode,
    pub source: DownloadSource,
    pub browser: Option<BrowserKind>,
    pub total_bytes: Option<u64>,
    pub content_type: Option<String>,
    pub expected_sha256: Option<String>,
    /// A person or a browser chose `file_name` (database design, migration 2).
    pub name_locked: bool,
    /// `None`: a file download.
    pub stream: Option<StreamKind>,
}

/// What a stream's first start, or a start over, records (Q24).
#[derive(Debug, Clone, Copy)]
pub struct StreamPlanRow<'a> {
    /// The kind as read.
    pub kind: StreamKind,
    pub media: Option<StreamMedia>,
    pub quality: Option<&'a str>,
    pub parts_total: u32,
    /// What the work folder already holds: 0 on a first start.
    pub parts_done: u32,
    pub received_bytes: u64,
    pub media_dir: &'a str,
    pub plan_json: &'a str,
    /// The offered manifest's final address, after redirects.
    pub final_url: Option<&'a str>,
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

impl Store {
    /// Opens (or creates) the database, sets the pragmas and applies migrations.
    pub fn open(path: &Path) -> Result<Store, EngineError> {
        let mut conn = Connection::open(path)?;
        configure(&conn)?;
        migrate::run(&mut conn)?;
        Ok(Store {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves the connection itself usable.
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Q3 (and Q8 for queued downloads).
    pub fn insert_download(&self, row: &NewRow) -> Result<Download, EngineError> {
        let conn = self.conn();
        let now = now_ms();
        let (status, queued) = match row.start {
            StartMode::Queue => (DownloadStatus::Queued, true),
            StartMode::Now => (DownloadStatus::Queued, false),
            StartMode::Paused => (DownloadStatus::Paused, false),
        };
        let inserted = conn.execute(
            "INSERT INTO downloads (url, referrer, user_agent, file_name, save_dir, status, source, browser, \
                 queue_id, queue_position, total_bytes, content_type, expected_sha256, created_at, updated_at, \
                 name_locked, stream) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, \
                 CASE WHEN ?9 THEN ?10 END, \
                 CASE WHEN ?9 THEN (SELECT coalesce(max(queue_position) + 1, 0) FROM downloads WHERE queue_id = ?10) END, \
                 ?11, ?12, ?13, ?14, ?14, ?15, ?16)",
            params![
                row.url,
                row.referrer,
                row.user_agent,
                row.file_name,
                row.save_dir,
                status.as_str(),
                row.source.as_str(),
                row.browser.map(BrowserKind::as_str),
                queued,
                MAIN_QUEUE_ID,
                row.total_bytes.map(to_i64),
                row.content_type,
                row.expected_sha256,
                now,
                row.name_locked,
                row.stream.map(StreamKind::as_str),
            ],
        );
        match inserted {
            Ok(_) => {}
            Err(error) if is_unique_violation(&error) => {
                return Err(EngineError::TargetInUse(
                    PathBuf::from(&row.save_dir).join(&row.file_name),
                ));
            }
            Err(error) => return Err(error.into()),
        }
        let id = conn.last_insert_rowid();
        query_download(&conn, id)?.ok_or(EngineError::NotFound(DownloadId(id)))
    }

    /// Q1: newest first, keyset-paginated, optionally filtered by status.
    pub fn list_downloads(
        &self,
        statuses: &[DownloadStatus],
        before_id: Option<i64>,
        limit: u32,
    ) -> Result<Vec<Download>, EngineError> {
        let mut sql = format!("SELECT {DOWNLOAD_COLUMNS} FROM downloads WHERE id < ?1");
        let mut values = vec![SqlValue::Integer(before_id.unwrap_or(i64::MAX))];
        if !statuses.is_empty() {
            let marks: Vec<String> = (0..statuses.len()).map(|i| format!("?{}", i + 2)).collect();
            sql.push_str(&format!(" AND status IN ({})", marks.join(", ")));
            values.extend(
                statuses
                    .iter()
                    .map(|s| SqlValue::Text(s.as_str().to_owned())),
            );
        }
        sql.push_str(&format!(" ORDER BY id DESC LIMIT {limit}"));
        let conn = self.conn();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(values), download_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Q2.
    pub fn get_download(&self, id: i64) -> Result<Option<Download>, EngineError> {
        query_download(&self.conn(), id)
    }

    /// Q5: segments go with the row (cascade). Returns false when no such row existed.
    pub fn delete_download(&self, id: i64) -> Result<bool, EngineError> {
        let changed = self
            .conn()
            .execute("DELETE FROM downloads WHERE id = ?1", [id])?;
        Ok(changed > 0)
    }

    /// Q4: served by the partial unique index `downloads_unfinished_target`.
    pub fn unfinished_target_exists(
        &self,
        save_dir: &str,
        file_name: &str,
    ) -> Result<bool, EngineError> {
        let exists = self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM downloads \
             WHERE save_dir = ?1 COLLATE NOCASE AND file_name = ?2 COLLATE NOCASE AND status <> 'completed')",
            params![save_dir, file_name],
            |row| row.get(0),
        )?;
        Ok(exists)
    }

    /// Q12: settings and the warnings about entries that were skipped.
    pub fn load_settings(&self) -> Result<(Settings, Vec<String>), EngineError> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
        let entries = stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Settings::from_entries(entries))
    }

    /// Q12: upserts every field in one transaction.
    pub fn save_settings(&self, settings: &Settings) -> Result<(), EngineError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) \
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            )?;
            for (key, value) in settings.to_entries() {
                stmt.execute(params![key, value])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Q14: downloads left `active` by a crash or power loss become `paused`.
    pub fn pause_interrupted(&self) -> Result<usize, EngineError> {
        let changed = self.conn().execute(
            "UPDATE downloads SET status = 'paused', updated_at = ?1 WHERE status = 'active'",
            [now_ms()],
        )?;
        Ok(changed)
    }

    /// Q6: queued downloads of a queue, in queue order (ties by id).
    pub fn next_queued(&self, queue_id: i64, limit: u32) -> Result<Vec<Download>, EngineError> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {DOWNLOAD_COLUMNS} FROM downloads WHERE queue_id = ?1 AND status = 'queued' \
             ORDER BY queue_position, id LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![queue_id, limit], download_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Q7: how many downloads of a queue are active.
    pub fn count_active(&self, queue_id: i64) -> Result<u32, EngineError> {
        let count: i64 = self.conn().query_row(
            "SELECT count(*) FROM downloads WHERE queue_id = ?1 AND status = 'active'",
            [queue_id],
            |row| row.get(0),
        )?;
        Ok(u32::try_from(count).unwrap_or(u32::MAX))
    }

    /// Q23: how many downloads of a queue may run at once (served by the primary key).
    pub fn queue_max_active(&self, queue_id: i64) -> Result<u32, EngineError> {
        let max: i64 = self.conn().query_row(
            "SELECT max_active FROM queues WHERE id = ?1",
            [queue_id],
            |row| row.get(0),
        )?;
        Ok(u32::try_from(max).unwrap_or(1))
    }

    /// Q9: replaces the download's segment rows with `segments`, then sets `received_bytes`
    /// (their sum) and `attempts`, in one transaction. `size` is the size of the file: for a
    /// download of unknown size, the size learnt when its body ended, stored with the closed
    /// segment before the file is renamed (N7). A size other than the stored one, and a map
    /// that does not cover the file exactly, are refused before anything is written.
    pub fn checkpoint(
        &self,
        id: i64,
        segments: &[SegmentRow],
        attempts: u32,
        size: Option<u64>,
    ) -> Result<Download, EngineError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let stored: Option<(Option<i64>, String, bool)> = tx
            .query_row(
                "SELECT total_bytes, status, stream IS NOT NULL FROM downloads WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((stored_total, status, is_stream)) = stored else {
            return Err(EngineError::NotFound(DownloadId(id)));
        };
        if is_stream {
            return Err(a_stream(id));
        }
        if status == DownloadStatus::Completed.as_str() {
            return Err(not_changed(&tx, id)?);
        }
        let total = match (stored_total.map(to_u64), size) {
            (Some(known), Some(size)) if known != size => {
                return Err(EngineError::Inconsistent(format!(
                    "a size of {size} bytes does not match the stored {known}"
                )));
            }
            (known, size) => known.or(size),
        };
        check_segments(segments, total)?;
        replace_segments(&tx, id, segments)?;
        tx.execute(
            "UPDATE downloads SET received_bytes = ?2, attempts = ?3, updated_at = ?4, \
             total_bytes = ?5 WHERE id = ?1",
            params![
                id,
                to_i64(received_sum(segments)),
                attempts,
                now_ms(),
                total.map(to_i64)
            ],
        )?;
        let download = query_download(&tx, id)?.ok_or(EngineError::NotFound(DownloadId(id)))?;
        tx.commit()?;
        Ok(download)
    }

    /// Q10: the download's segment rows by `idx`.
    pub fn segments(&self, id: i64) -> Result<Vec<SegmentRow>, EngineError> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT idx, start_offset, end_offset, received FROM segments \
             WHERE download_id = ?1 ORDER BY idx",
        )?;
        let rows = stmt.query_map([id], |row| {
            Ok(SegmentRow {
                idx: row.get(0)?,
                start: to_u64(row.get(1)?),
                end: row.get::<_, Option<i64>>(2)?.map(to_u64),
                received: to_u64(row.get(3)?),
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Q15: queued downloads outside the queues, oldest first (read once when the engine opens).
    pub fn queued_outside_queues(&self) -> Result<Vec<Download>, EngineError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {DOWNLOAD_COLUMNS} FROM downloads \
             WHERE status = 'queued' AND queue_id IS NULL ORDER BY id"
        ))?;
        let rows = stmt.query_map([], download_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Q16: what the first answer taught, and the first segment rows, in one transaction.
    /// A value longer than its column allows is not stored.
    pub fn record_first_answer(
        &self,
        id: i64,
        answer: &FirstAnswer,
        segments: &[SegmentRow],
    ) -> Result<Download, EngineError> {
        check_segments(segments, answer.total_bytes)?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE downloads SET final_url = ?2, total_bytes = ?3, resumable = ?4, etag = ?5, \
                 last_modified = ?6, content_type = ?7, received_bytes = ?8, updated_at = ?9 \
             WHERE id = ?1 AND status <> 'completed' AND stream IS NULL",
            params![
                id,
                fitting(answer.final_url.as_deref(), MAX_URL_CHARS),
                answer.total_bytes.map(to_i64),
                answer.resumable,
                fitting(answer.etag.as_deref(), MAX_ETAG_CHARS),
                fitting(answer.last_modified.as_deref(), MAX_LAST_MODIFIED_CHARS),
                fitting(answer.content_type.as_deref(), MAX_CONTENT_TYPE_CHARS),
                to_i64(received_sum(segments)),
                now_ms(),
            ],
        )?;
        if changed == 0 {
            return Err(not_changed(&tx, id)?);
        }
        replace_segments(&tx, id, segments)?;
        let download = query_download(&tx, id)?.ok_or(EngineError::NotFound(DownloadId(id)))?;
        tx.commit()?;
        Ok(download)
    }

    /// Q17 (a): is `file_name` in `save_dir` the target of another unfinished download?
    pub fn target_taken_by_other(
        &self,
        id: i64,
        save_dir: &str,
        file_name: &str,
    ) -> Result<bool, EngineError> {
        let taken = self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM downloads WHERE id <> ?1 AND save_dir = ?2 COLLATE NOCASE \
             AND file_name = ?3 COLLATE NOCASE AND status <> 'completed')",
            params![id, save_dir, file_name],
            |row| row.get(0),
        )?;
        Ok(taken)
    }

    /// Q17 (b). A clash with another unfinished download is `TargetInUse`.
    pub fn set_file_name(&self, id: i64, file_name: &str) -> Result<Download, EngineError> {
        let conn = self.conn();
        let updated = conn.execute(
            "UPDATE downloads SET file_name = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, file_name, now_ms()],
        );
        match updated {
            Ok(0) => Err(EngineError::NotFound(DownloadId(id))),
            Ok(_) => query_download(&conn, id)?.ok_or(EngineError::NotFound(DownloadId(id))),
            Err(error) if is_unique_violation(&error) => {
                let save_dir: String = conn.query_row(
                    "SELECT save_dir FROM downloads WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )?;
                Err(EngineError::TargetInUse(
                    PathBuf::from(save_dir).join(file_name),
                ))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Q18: moves the download to `to` only from one of the `from` statuses; `Ok(None)` when
    /// it was in none of them. To `active` clears the error, and `attempts` when the download
    /// had failed. To `failed` stores `error`, which is then required.
    pub fn set_status(
        &self,
        id: i64,
        from: &[DownloadStatus],
        to: DownloadStatus,
        error: Option<&ErrorBody>,
    ) -> Result<Option<Download>, EngineError> {
        let (code, message) = match (to, error) {
            (DownloadStatus::Completed, _) => {
                return Err(EngineError::Inconsistent(
                    "a download completes through complete(), not set_status()".into(),
                ));
            }
            (DownloadStatus::Failed, None) => {
                return Err(EngineError::Inconsistent(
                    "a failure needs its error".into(),
                ));
            }
            (DownloadStatus::Failed, Some(error)) => (
                SqlValue::Text(error.code.as_str().to_owned()),
                SqlValue::Text(
                    error
                        .message
                        .chars()
                        .take(MAX_ERROR_MESSAGE_CHARS)
                        .collect(),
                ),
            ),
            _ => (SqlValue::Null, SqlValue::Null),
        };
        if from.is_empty() {
            return Ok(None);
        }
        let marks: Vec<String> = (0..from.len()).map(|i| format!("?{}", i + 6)).collect();
        let sql = format!(
            "UPDATE downloads SET \
                 error_code = CASE ?2 WHEN 'failed' THEN ?3 WHEN 'active' THEN NULL ELSE error_code END, \
                 error_message = CASE ?2 WHEN 'failed' THEN ?4 WHEN 'active' THEN NULL ELSE error_message END, \
                 attempts = CASE WHEN ?2 = 'active' AND status = 'failed' THEN 0 ELSE attempts END, \
                 status = ?2, updated_at = ?5 \
             WHERE id = ?1 AND status IN ({})",
            marks.join(", ")
        );
        let mut values = vec![
            SqlValue::Integer(id),
            SqlValue::Text(to.as_str().to_owned()),
            code,
            message,
            SqlValue::Integer(now_ms()),
        ];
        values.extend(
            from.iter()
                .map(|status| SqlValue::Text(status.as_str().to_owned())),
        );
        let conn = self.conn();
        let changed = conn.execute(&sql, params_from_iter(values))?;
        match query_download(&conn, id)? {
            None => Err(EngineError::NotFound(DownloadId(id))),
            Some(download) if changed > 0 => Ok(Some(download)),
            Some(_) => Ok(None),
        }
    }

    /// Q19: an active download whose bytes have all arrived becomes `completed` under its
    /// final name, leaves its queue and loses its segment rows, in one transaction. A stream
    /// also forgets its work folder and plan.
    pub fn complete(
        &self,
        id: i64,
        file_name: &str,
        completed_at: i64,
    ) -> Result<Download, EngineError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let download = query_download(&tx, id)?.ok_or(EngineError::NotFound(DownloadId(id)))?;
        if download.status != DownloadStatus::Active {
            return Err(EngineError::WrongStatus {
                id: download.id,
                status: download.status,
            });
        }
        if download
            .total_bytes
            .is_some_and(|total| total != download.received_bytes)
        {
            return Err(EngineError::Inconsistent(format!(
                "download {id} has {} of {:?} bytes and cannot complete",
                download.received_bytes, download.total_bytes
            )));
        }
        tx.execute(
            "UPDATE downloads SET status = 'completed', file_name = ?2, total_bytes = received_bytes, \
                 completed_at = ?3, updated_at = ?3, queue_id = NULL, queue_position = NULL, \
                 attempts = 0, error_code = NULL, error_message = NULL, media_dir = NULL, media_plan = NULL \
             WHERE id = ?1",
            params![id, file_name, completed_at],
        )?;
        tx.execute("DELETE FROM segments WHERE download_id = ?1", [id])?;
        let download = query_download(&tx, id)?.ok_or(EngineError::NotFound(DownloadId(id)))?;
        tx.commit()?;
        Ok(download)
    }

    /// Q20: back to byte 0 when the file changed on the server; the next first answer fills
    /// in the size and validators again.
    pub fn reset_progress(&self, id: i64) -> Result<Download, EngineError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE downloads SET received_bytes = 0, total_bytes = NULL, resumable = 0, etag = NULL, \
                 last_modified = NULL, final_url = NULL, updated_at = ?2 \
             WHERE id = ?1 AND status <> 'completed' AND stream IS NULL",
            params![id, now_ms()],
        )?;
        if changed == 0 {
            return Err(not_changed(&tx, id)?);
        }
        tx.execute("DELETE FROM segments WHERE download_id = ?1", [id])?;
        let download = query_download(&tx, id)?.ok_or(EngineError::NotFound(DownloadId(id)))?;
        tx.commit()?;
        Ok(download)
    }

    /// Q21: at a clean quit, active downloads wait to continue at the next start (D1).
    pub fn requeue_active(&self) -> Result<usize, EngineError> {
        let changed = self.conn().execute(
            "UPDATE downloads SET status = 'queued', updated_at = ?1 WHERE status = 'active'",
            [now_ms()],
        )?;
        Ok(changed)
    }

    /// Q22: does any other download, whatever its status, point at this file (R5)?
    pub fn other_rows_with_target(
        &self,
        id: i64,
        save_dir: &str,
        file_name: &str,
    ) -> Result<bool, EngineError> {
        let found = self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM downloads WHERE id <> ?1 AND save_dir = ?2 COLLATE NOCASE \
             AND file_name = ?3 COLLATE NOCASE)",
            params![id, save_dir, file_name],
            |row| row.get(0),
        )?;
        Ok(found)
    }

    /// Q24: what a stream's first start, or a start over, chose. The row must be an active
    /// stream. The output's size is forgotten until the output exists again (Q26). A work
    /// folder that another row holds is `TargetInUse`, and the caller tries the next name.
    pub fn record_stream_plan(
        &self,
        id: i64,
        plan: &StreamPlanRow<'_>,
    ) -> Result<Download, EngineError> {
        let conn = self.conn();
        let updated = conn.execute(
            "UPDATE downloads SET stream = ?2, stream_media = ?3, stream_quality = ?4, \
                 parts_total = ?5, parts_done = ?6, received_bytes = ?7, total_bytes = NULL, \
                 media_dir = ?8, media_plan = ?9, final_url = ?10, updated_at = ?11 \
             WHERE id = ?1 AND status = 'active' AND stream IS NOT NULL",
            params![
                id,
                plan.kind.as_str(),
                plan.media.map(StreamMedia::as_str),
                plan.quality,
                plan.parts_total,
                plan.parts_done,
                to_i64(plan.received_bytes),
                plan.media_dir,
                plan.plan_json,
                fitting(plan.final_url, MAX_URL_CHARS),
                now_ms(),
            ],
        );
        match updated {
            Ok(0) => Err(stream_not_changed(&conn, id, DownloadStatus::Active)?),
            Ok(_) => query_download(&conn, id)?.ok_or(EngineError::NotFound(DownloadId(id))),
            Err(error) if is_unique_violation(&error) => {
                let save_dir: String = conn.query_row(
                    "SELECT save_dir FROM downloads WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )?;
                Err(EngineError::TargetInUse(
                    PathBuf::from(save_dir).join(plan.media_dir),
                ))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Q25: the parts complete so far, their bytes and the failures, for display. The work
    /// folder is the truth; a start counts its parts again.
    pub fn stream_checkpoint(
        &self,
        id: i64,
        parts_done: u32,
        received_bytes: u64,
        attempts: u32,
    ) -> Result<Download, EngineError> {
        let conn = self.conn();
        let changed = conn.execute(
            "UPDATE downloads SET parts_done = ?2, received_bytes = ?3, attempts = ?4, updated_at = ?5 \
             WHERE id = ?1 AND status <> 'completed' AND media_dir IS NOT NULL AND parts_total >= ?2",
            params![id, parts_done, to_i64(received_bytes), attempts, now_ms()],
        )?;
        if changed == 0 {
            return Err(stream_not_changed(&conn, id, DownloadStatus::Completed)?);
        }
        query_download(&conn, id)?.ok_or(EngineError::NotFound(DownloadId(id)))
    }

    /// Q26: the output exists in the work folder, so its size is stored before it moves to its
    /// final name (E8). Every part is in it.
    pub fn stream_output_ready(&self, id: i64, size: u64) -> Result<Download, EngineError> {
        let conn = self.conn();
        let changed = conn.execute(
            "UPDATE downloads SET total_bytes = ?2, received_bytes = ?2, parts_done = parts_total, \
                 updated_at = ?3 \
             WHERE id = ?1 AND status <> 'completed' AND media_dir IS NOT NULL",
            params![id, to_i64(size), now_ms()],
        )?;
        if changed == 0 {
            return Err(stream_not_changed(&conn, id, DownloadStatus::Completed)?);
        }
        query_download(&conn, id)?.ok_or(EngineError::NotFound(DownloadId(id)))
    }

    /// Q27: does another row hold this work folder? Served by `downloads_media_dir`.
    pub fn media_dir_taken_by_other(
        &self,
        id: i64,
        save_dir: &str,
        media_dir: &str,
    ) -> Result<bool, EngineError> {
        let taken = self.conn().query_row(
            "SELECT EXISTS (SELECT 1 FROM downloads WHERE id <> ?1 AND save_dir = ?2 COLLATE NOCASE \
             AND media_dir = ?3 COLLATE NOCASE)",
            params![id, save_dir, media_dir],
            |row| row.get(0),
        )?;
        Ok(taken)
    }
}

/// A file-only query was asked about a stream, whose journal is its work folder.
fn a_stream(id: i64) -> EngineError {
    EngineError::Inconsistent(format!(
        "download {id} is a stream, which keeps no segment rows"
    ))
}

/// Why an update of a stream row changed nothing. `status` is the one status the update
/// needs (`Active` for Q24) or, for `Completed`, the one it refuses.
fn stream_not_changed(
    conn: &Connection,
    id: i64,
    status: DownloadStatus,
) -> Result<EngineError, EngineError> {
    let Some(download) = query_download(conn, id)? else {
        return Ok(EngineError::NotFound(DownloadId(id)));
    };
    let wrong_status = match status {
        DownloadStatus::Completed => download.status == DownloadStatus::Completed,
        needed => download.status != needed,
    };
    Ok(match &download.stream {
        None => EngineError::Inconsistent(format!("download {id} is a file, not a stream")),
        Some(_) if wrong_status => EngineError::WrongStatus {
            id: download.id,
            status: download.status,
        },
        Some(stream) => EngineError::Inconsistent(format!(
            "stream {id} has no work folder, or fewer than the parts given (it has {:?})",
            stream.parts_total
        )),
    })
}

/// Refuses a segment map that does not cover the file exactly, before anything is written.
///
/// With a known size, the rows sorted by start run from 0 to the size with no gap and no
/// overlap; an empty file has no rows. With an unknown size there is one open-ended row from
/// 0. No row holds more than its range, and no `idx` appears twice.
pub(crate) fn check_segments(
    segments: &[SegmentRow],
    total: Option<u64>,
) -> Result<(), EngineError> {
    let refuse = |reason: String| Err(EngineError::Inconsistent(reason));
    let mut idxs: Vec<u32> = segments.iter().map(|s| s.idx).collect();
    idxs.sort_unstable();
    idxs.dedup();
    if idxs.len() != segments.len() {
        return refuse("a segment idx appears twice".into());
    }
    match total {
        Some(0) if segments.is_empty() => Ok(()),
        None => match segments {
            [
                SegmentRow {
                    start: 0,
                    end: None,
                    ..
                },
            ] => Ok(()),
            _ => refuse("a download of unknown size has one open-ended segment from 0".into()),
        },
        Some(total) => {
            if segments.is_empty() {
                return refuse("no segments".into());
            }
            let mut sorted: Vec<&SegmentRow> = segments.iter().collect();
            sorted.sort_by_key(|s| s.start);
            let mut next = 0;
            for segment in sorted {
                let Some(end) = segment.end else {
                    return refuse(format!(
                        "segment {} is open-ended but the size is known",
                        segment.idx
                    ));
                };
                if segment.start != next {
                    return refuse(format!(
                        "segment {} starts at {} instead of {next}",
                        segment.idx, segment.start
                    ));
                }
                if end <= segment.start {
                    return refuse(format!("segment {} is empty", segment.idx));
                }
                if segment.received > end - segment.start {
                    return refuse(format!("segment {} holds more than its range", segment.idx));
                }
                next = end;
            }
            if next == total {
                Ok(())
            } else {
                refuse(format!(
                    "the segments end at {next}, not at the size {total}"
                ))
            }
        }
    }
}

fn replace_segments(
    conn: &Connection,
    id: i64,
    segments: &[SegmentRow],
) -> Result<(), EngineError> {
    conn.execute("DELETE FROM segments WHERE download_id = ?1", [id])?;
    let mut stmt = conn.prepare_cached(
        "INSERT INTO segments (download_id, idx, start_offset, end_offset, received) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for segment in segments {
        stmt.execute(params![
            id,
            segment.idx,
            to_i64(segment.start),
            segment.end.map(to_i64),
            to_i64(segment.received),
        ])?;
    }
    Ok(())
}

fn received_sum(segments: &[SegmentRow]) -> u64 {
    segments.iter().map(|s| s.received).sum()
}

/// The value when it fits its column; otherwise nothing is stored (API design, limits).
fn fitting(value: Option<&str>, max_chars: usize) -> Option<&str> {
    value.filter(|text| text.chars().count() <= max_chars)
}

/// Why an update of a file row, guarded by the status, changed nothing.
fn not_changed(conn: &Connection, id: i64) -> Result<EngineError, EngineError> {
    Ok(match query_download(conn, id)? {
        Some(download) if download.stream.is_some() => a_stream(id),
        Some(download) => EngineError::WrongStatus {
            id: download.id,
            status: download.status,
        },
        None => EngineError::NotFound(DownloadId(id)),
    })
}

fn configure(conn: &Connection) -> Result<(), EngineError> {
    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        warn!(mode, "SQLite did not switch to WAL mode");
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(())
}

fn query_download(conn: &Connection, id: i64) -> Result<Option<Download>, EngineError> {
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT {DOWNLOAD_COLUMNS} FROM downloads WHERE id = ?1"
    ))?;
    Ok(stmt.query_row([id], download_from_row).optional()?)
}

fn download_from_row(row: &Row<'_>) -> rusqlite::Result<Download> {
    let status: String = row.get(7)?;
    let source: String = row.get(8)?;
    let browser: Option<String> = row.get(9)?;
    let error_code: Option<String> = row.get(20)?;
    let error_message: Option<String> = row.get(21)?;
    let stream = match row.get::<_, Option<String>>(26)? {
        None => None,
        Some(kind) => Some(StreamRow {
            kind: parse_text(26, &kind, StreamKind::parse)?,
            media: row
                .get::<_, Option<String>>(27)?
                .map(|media| parse_text(27, &media, StreamMedia::parse))
                .transpose()?,
            quality: row.get(28)?,
            parts_total: row.get(29)?,
            parts_done: row.get(30)?,
            media_dir: row.get(31)?,
            plan: row.get(32)?,
        }),
    };
    Ok(Download {
        id: DownloadId(row.get(0)?),
        url: row.get(1)?,
        final_url: row.get(2)?,
        referrer: row.get(3)?,
        user_agent: row.get(4)?,
        file_name: row.get(5)?,
        save_dir: row.get(6)?,
        status: parse_text(7, &status, DownloadStatus::parse)?,
        source: parse_text(8, &source, DownloadSource::parse)?,
        browser: browser
            .map(|b| parse_text(9, &b, BrowserKind::parse))
            .transpose()?,
        queue_id: row.get(10)?,
        queue_position: row.get(11)?,
        total_bytes: row.get::<_, Option<i64>>(12)?.map(to_u64),
        received_bytes: to_u64(row.get(13)?),
        resumable: row.get(14)?,
        etag: row.get(15)?,
        last_modified: row.get(16)?,
        content_type: row.get(17)?,
        expected_sha256: row.get(18)?,
        attempts: row.get(19)?,
        error: error_code.map(|code| {
            ErrorBody::new(
                ErrorCode::parse(&code).unwrap_or(ErrorCode::Internal),
                error_message.unwrap_or_default(),
            )
        }),
        created_at: row.get(22)?,
        updated_at: row.get(23)?,
        completed_at: row.get(24)?,
        name_locked: row.get(25)?,
        stream,
    })
}

fn parse_text<T>(index: usize, text: &str, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    parse(text).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            Type::Text,
            format!("unknown value {text:?}").into(),
        )
    })
}

fn is_unique_violation(error: &rusqlite::Error) -> bool {
    matches!(error, rusqlite::Error::SqliteFailure(e, _) if e.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

/// Sizes never come near `i64::MAX`; saturate rather than fail.
fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// The schema's checks keep these columns non-negative.
fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}
