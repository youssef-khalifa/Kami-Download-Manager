//! Store and schema behaviour, checked against a real database file.

use rusqlite::Connection;
use sluice_engine::store::{MAIN_QUEUE_ID, MIGRATION_COUNT, NewRow, Store};
use sluice_engine::{Download, DownloadId, EngineError, FirstAnswer, SegmentRow};
use sluice_protocol::{DownloadSource, DownloadStatus, ErrorBody, ErrorCode, StartMode};

const V1_SCHEMA: &str = include_str!("../src/store/sql/0001_init.sql");
const DIR: &str = r"C:\Downloads";

fn row(file_name: &str, start: StartMode) -> NewRow {
    NewRow {
        url: format!("https://example.org/{file_name}"),
        referrer: None,
        user_agent: None,
        file_name: file_name.to_owned(),
        save_dir: DIR.to_owned(),
        start,
        source: DownloadSource::Manual,
        browser: None,
        total_bytes: Some(1024),
        content_type: None,
        expected_sha256: None,
        name_locked: false,
    }
}

fn seg(idx: u32, start: u64, end: Option<u64>, received: u64) -> SegmentRow {
    SegmentRow {
        idx,
        start,
        end,
        received,
    }
}

fn answer(total: Option<u64>) -> FirstAnswer {
    FirstAnswer {
        final_url: Some("https://cdn.example.org/a.zip".into()),
        total_bytes: total,
        resumable: total.is_some(),
        etag: Some("\"v1\"".into()),
        last_modified: None,
        content_type: Some("application/zip".into()),
    }
}

fn ids(downloads: Vec<Download>) -> Vec<DownloadId> {
    downloads.iter().map(|d| d.id).collect()
}

/// A download that has had its first answer: one segment over 1,024 bytes.
fn started(store: &Store, file_name: &str, start: StartMode) -> i64 {
    let id = store.insert_download(&row(file_name, start)).unwrap().id.0;
    store
        .set_status(
            id,
            &[DownloadStatus::Queued, DownloadStatus::Paused],
            DownloadStatus::Active,
            None,
        )
        .unwrap()
        .expect("the new row is queued or paused");
    store
        .record_first_answer(id, &answer(Some(1024)), &[seg(0, 0, Some(1024), 0)])
        .unwrap();
    id
}

#[test]
fn migrations_apply_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sluice.db");
    Store::open(&path).unwrap();
    Store::open(&path).unwrap();
    let conn = Connection::open(&path).unwrap();
    let version: u32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, MIGRATION_COUNT);
    assert_eq!(MIGRATION_COUNT, 2);
    let mode: String = conn
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    let queues: i64 = conn
        .query_row("SELECT count(*) FROM queues", [], |r| r.get(0))
        .unwrap();
    assert_eq!(queues, 1, "the Main queue is seeded once");
}

#[test]
fn newer_database_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sluice.db");
    Store::open(&path).unwrap();
    Connection::open(&path)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();
    match Store::open(&path) {
        Err(EngineError::DatabaseTooNew { found: 99, known }) => assert_eq!(known, MIGRATION_COUNT),
        other => panic!("expected DatabaseTooNew, got {other:?}"),
    }
}

#[test]
fn queue_positions_follow_insertion_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let first = store
        .insert_download(&row("a.zip", StartMode::Queue))
        .unwrap();
    let second = store
        .insert_download(&row("b.zip", StartMode::Queue))
        .unwrap();
    let manual = store
        .insert_download(&row("c.zip", StartMode::Now))
        .unwrap();
    let paused = store
        .insert_download(&row("d.zip", StartMode::Paused))
        .unwrap();
    assert_eq!((first.queue_id, first.queue_position), (Some(1), Some(0)));
    assert_eq!((second.queue_id, second.queue_position), (Some(1), Some(1)));
    assert_eq!(
        (manual.queue_id, manual.status),
        (None, DownloadStatus::Queued)
    );
    assert_eq!(
        (paused.queue_id, paused.status),
        (None, DownloadStatus::Paused)
    );
    let listed: Vec<i64> = store
        .list_downloads(&[], None, 10)
        .unwrap()
        .iter()
        .map(|d| d.id.0)
        .collect();
    assert_eq!(
        listed,
        vec![paused.id.0, manual.id.0, second.id.0, first.id.0]
    );
    let only_paused = store
        .list_downloads(&[DownloadStatus::Paused], None, 10)
        .unwrap();
    assert_eq!(only_paused.len(), 1);
    let page = store.list_downloads(&[], Some(second.id.0), 10).unwrap();
    assert_eq!(page.len(), 1);
}

#[test]
fn two_unfinished_downloads_cannot_share_a_target() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    store
        .insert_download(&row("same.iso", StartMode::Queue))
        .unwrap();
    assert!(
        store
            .unfinished_target_exists(r"c:\downloads", "SAME.ISO")
            .unwrap()
    );
    match store.insert_download(&row("same.iso", StartMode::Now)) {
        Err(EngineError::TargetInUse(path)) => assert!(path.ends_with("same.iso")),
        other => panic!("expected TargetInUse, got {other:?}"),
    }
}

#[test]
fn schema_rules_hold() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sluice.db");
    let store = Store::open(&path).unwrap();
    let queued = store
        .insert_download(&row("q.zip", StartMode::Queue))
        .unwrap();
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();

    let delete_main = conn.execute("DELETE FROM queues WHERE id = 1", []);
    assert!(delete_main.unwrap_err().to_string().contains("main queue"));

    let complete_in_queue = conn.execute(
        "UPDATE downloads SET status = 'completed', completed_at = 1 WHERE id = ?1",
        [queued.id.0],
    );
    assert!(
        complete_in_queue.is_err(),
        "a completed download must leave its queue"
    );

    conn.execute(
        "INSERT INTO segments (download_id, idx, start_offset, end_offset, received) VALUES (?1, 0, 0, 100, 10)",
        [queued.id.0],
    )
    .unwrap();
    let overfull = conn.execute(
        "INSERT INTO segments (download_id, idx, start_offset, end_offset, received) VALUES (?1, 1, 100, 200, 101)",
        [queued.id.0],
    );
    assert!(
        overfull.is_err(),
        "a segment cannot hold more than its range"
    );

    assert!(store.delete_download(queued.id.0).unwrap());
    let segments: i64 = conn
        .query_row("SELECT count(*) FROM segments", [], |r| r.get(0))
        .unwrap();
    assert_eq!(segments, 0, "segments are deleted with their download");
    assert!(!store.delete_download(queued.id.0).unwrap());
}

#[test]
fn interrupted_downloads_become_paused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sluice.db");
    let store = Store::open(&path).unwrap();
    let download = store
        .insert_download(&row("big.iso", StartMode::Now))
        .unwrap();
    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE downloads SET status = 'active' WHERE id = ?1",
            [download.id.0],
        )
        .unwrap();
    assert_eq!(store.pause_interrupted().unwrap(), 1);
    let reloaded = store.get_download(download.id.0).unwrap().unwrap();
    assert_eq!(reloaded.status, DownloadStatus::Paused);
    assert_eq!(store.get_download(DownloadId(9999).0).unwrap(), None);
}

#[test]
fn version_1_rows_get_locked_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sluice.db");
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(V1_SCHEMA).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        conn.execute(
            "INSERT INTO downloads (url, file_name, save_dir, source, created_at, updated_at) \
             VALUES ('https://example.org/a.zip', 'a.zip', 'C:\\Downloads', 'manual', 1, 1)",
            [],
        )
        .unwrap();
    }
    let store = Store::open(&path).unwrap();
    let old = store.list_downloads(&[], None, 10).unwrap();
    assert_eq!(old.len(), 1);
    assert!(
        old[0].name_locked,
        "version 1 did not record who chose the name"
    );
    let new = store
        .insert_download(&row("b.zip", StartMode::Queue))
        .unwrap();
    assert!(!new.name_locked);
    let mut chosen = row("c.zip", StartMode::Queue);
    chosen.name_locked = true;
    assert!(store.insert_download(&chosen).unwrap().name_locked);
}

#[test]
fn the_queue_hands_out_downloads_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sluice.db");
    let store = Store::open(&path).unwrap();
    let a = store
        .insert_download(&row("a.zip", StartMode::Queue))
        .unwrap();
    let b = store
        .insert_download(&row("b.zip", StartMode::Queue))
        .unwrap();
    let c = store
        .insert_download(&row("c.zip", StartMode::Queue))
        .unwrap();
    let outside = store
        .insert_download(&row("now.zip", StartMode::Now))
        .unwrap();
    // The same position as `a`: ties fall back to the id.
    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE downloads SET queue_position = 0 WHERE id = ?1",
            [c.id.0],
        )
        .unwrap();
    assert_eq!(
        ids(store.next_queued(MAIN_QUEUE_ID, 10).unwrap()),
        vec![a.id, c.id, b.id]
    );
    assert_eq!(
        ids(store.next_queued(MAIN_QUEUE_ID, 1).unwrap()),
        vec![a.id]
    );

    for id in [a.id.0, outside.id.0] {
        store
            .set_status(id, &[DownloadStatus::Queued], DownloadStatus::Active, None)
            .unwrap()
            .unwrap();
    }
    assert_eq!(
        ids(store.next_queued(MAIN_QUEUE_ID, 10).unwrap()),
        vec![c.id, b.id]
    );
    assert_eq!(
        store.count_active(MAIN_QUEUE_ID).unwrap(),
        1,
        "the download outside the queue does not count"
    );
}

#[test]
fn a_queue_says_how_many_of_its_downloads_may_run() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sluice.db");
    let store = Store::open(&path).unwrap();
    assert_eq!(store.queue_max_active(MAIN_QUEUE_ID).unwrap(), 3);
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE queues SET max_active = 5 WHERE id = 1", [])
        .unwrap();
    assert_eq!(store.queue_max_active(MAIN_QUEUE_ID).unwrap(), 5);
    assert!(store.queue_max_active(42).is_err(), "no such queue");
}

#[test]
fn downloads_outside_the_queues_wait_in_id_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let first = store
        .insert_download(&row("n1.zip", StartMode::Now))
        .unwrap();
    store
        .insert_download(&row("q.zip", StartMode::Queue))
        .unwrap();
    store
        .insert_download(&row("p.zip", StartMode::Paused))
        .unwrap();
    let second = store
        .insert_download(&row("n2.zip", StartMode::Now))
        .unwrap();
    assert_eq!(
        ids(store.queued_outside_queues().unwrap()),
        vec![first.id, second.id]
    );
}

#[test]
fn the_first_answer_and_checkpoints_store_the_map_and_its_sum() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let id = store
        .insert_download(&row("a.zip", StartMode::Now))
        .unwrap()
        .id
        .0;
    let first = store
        .record_first_answer(id, &answer(Some(1024)), &[seg(0, 0, Some(1024), 0)])
        .unwrap();
    assert_eq!(
        first.final_url.as_deref(),
        Some("https://cdn.example.org/a.zip")
    );
    assert_eq!(
        (first.total_bytes, first.resumable, first.received_bytes),
        (Some(1024), true, 0)
    );
    assert_eq!(first.etag.as_deref(), Some("\"v1\""));
    assert_eq!(first.content_type.as_deref(), Some("application/zip"));

    // A split: segment 0 keeps [0, 512), segment 1 takes [512, 1024).
    let split = [seg(0, 0, Some(512), 300), seg(1, 512, Some(1024), 100)];
    let after = store.checkpoint(id, &split, 2, None).unwrap();
    assert_eq!((after.received_bytes, after.attempts), (400, 2));
    assert_eq!(store.segments(id).unwrap(), split.to_vec());

    // Unknown size: one open-ended segment, and no split.
    let open = store
        .insert_download(&row("stream.bin", StartMode::Now))
        .unwrap()
        .id
        .0;
    let unknown = store
        .record_first_answer(open, &answer(None), &[seg(0, 0, None, 0)])
        .unwrap();
    assert_eq!((unknown.total_bytes, unknown.resumable), (None, false));
    assert_eq!(
        store
            .checkpoint(open, &[seg(0, 0, None, 5000)], 0, None)
            .unwrap()
            .received_bytes,
        5000
    );
    assert!(
        store
            .checkpoint(
                open,
                &[seg(0, 0, Some(10), 0), seg(1, 10, None, 0)],
                0,
                None
            )
            .is_err()
    );
}

/// Step 8, third review N7: the last checkpoint of a download of unknown size stores the size
/// learnt at the end of the body, with its segment closed there, before the file is renamed.
/// A closed segment without that size is refused, and so is a size other than the stored one.
#[test]
fn the_last_checkpoint_of_an_unknown_size_stores_the_size_with_the_closed_segment() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let id = store
        .insert_download(&row("stream.bin", StartMode::Now))
        .unwrap()
        .id
        .0;
    store
        .record_first_answer(id, &answer(None), &[seg(0, 0, None, 0)])
        .unwrap();
    store
        .checkpoint(id, &[seg(0, 0, None, 5000)], 0, None)
        .unwrap();
    let closed = [seg(0, 0, Some(5000), 5000)];
    assert!(
        store.checkpoint(id, &closed, 0, None).is_err(),
        "a closed segment needs the size"
    );
    let ended = store.checkpoint(id, &closed, 0, Some(5000)).unwrap();
    assert_eq!(
        (ended.total_bytes, ended.received_bytes),
        (Some(5000), 5000)
    );
    assert_eq!(store.segments(id).unwrap(), closed);
    let other = [seg(0, 0, Some(4000), 4000)];
    assert!(
        store.checkpoint(id, &other, 0, Some(4000)).is_err(),
        "another size is refused"
    );
    assert_eq!(store.segments(id).unwrap(), closed);
}

#[test]
fn a_bad_segment_map_is_refused_before_anything_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let id = started(&store, "a.zip", StartMode::Now);
    let good = vec![seg(0, 0, Some(1024), 10)];
    store.checkpoint(id, &good, 0, None).unwrap();
    let bad_maps = [
        vec![seg(0, 0, Some(600), 0), seg(1, 500, Some(1024), 0)], // overlap
        vec![seg(0, 0, Some(512), 0), seg(1, 600, Some(1024), 0)], // gap
        vec![seg(0, 0, Some(2048), 0)],                            // past the end
        vec![seg(0, 0, Some(512), 600), seg(1, 512, Some(1024), 0)], // more than its range
        vec![seg(0, 0, None, 0)],                                  // open-ended, size known
        vec![seg(0, 0, Some(512), 0), seg(0, 512, Some(1024), 0)], // the same idx twice
        vec![],                                                    // nothing at all
    ];
    for bad in bad_maps {
        assert!(store.checkpoint(id, &bad, 0, None).is_err(), "{bad:?}");
        assert_eq!(store.segments(id).unwrap(), good);
        assert_eq!(store.get_download(id).unwrap().unwrap().received_bytes, 10);
    }
}

#[test]
fn a_failed_checkpoint_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sluice.db");
    let store = Store::open(&path).unwrap();
    let id = started(&store, "a.zip", StartMode::Now);
    store
        .checkpoint(id, &[seg(0, 0, Some(1024), 10)], 0, None)
        .unwrap();
    // The segment rows are written first; make the statement after them fail.
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail_on_777 BEFORE UPDATE OF received_bytes ON downloads \
             WHEN new.received_bytes = 777 BEGIN SELECT RAISE(ABORT, 'injected failure'); END;",
        )
        .unwrap();
    let error = store
        .checkpoint(id, &[seg(0, 0, Some(1024), 777)], 0, None)
        .unwrap_err();
    assert!(matches!(error, EngineError::Database(_)), "{error:?}");
    assert_eq!(store.segments(id).unwrap(), vec![seg(0, 0, Some(1024), 10)]);
    assert_eq!(store.get_download(id).unwrap().unwrap().received_bytes, 10);
}

#[test]
fn status_changes_are_guarded() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let id = store
        .insert_download(&row("a.zip", StartMode::Queue))
        .unwrap()
        .id
        .0;
    assert_eq!(
        store
            .set_status(id, &[DownloadStatus::Paused], DownloadStatus::Active, None)
            .unwrap(),
        None,
        "a queued row is not changed from a list that leaves out queued"
    );
    store
        .set_status(id, &[DownloadStatus::Queued], DownloadStatus::Active, None)
        .unwrap()
        .unwrap();
    store
        .record_first_answer(id, &answer(Some(1024)), &[seg(0, 0, Some(1024), 0)])
        .unwrap();
    store
        .checkpoint(id, &[seg(0, 0, Some(1024), 0)], 7, None)
        .unwrap();

    assert!(
        store
            .set_status(id, &[DownloadStatus::Active], DownloadStatus::Failed, None)
            .is_err(),
        "a failure needs its error"
    );
    let error = ErrorBody::new(ErrorCode::Network, "example.org could not be reached");
    let failed = store
        .set_status(
            id,
            &[DownloadStatus::Active],
            DownloadStatus::Failed,
            Some(&error),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        (failed.status, failed.error.as_ref(), failed.attempts),
        (DownloadStatus::Failed, Some(&error), 7)
    );
    let again = store
        .set_status(id, &[DownloadStatus::Failed], DownloadStatus::Active, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        (again.status, again.error, again.attempts),
        (DownloadStatus::Active, None, 0)
    );
    assert!(matches!(
        store.set_status(
            9999,
            &[DownloadStatus::Queued],
            DownloadStatus::Active,
            None
        ),
        Err(EngineError::NotFound(_))
    ));
}

#[test]
fn completing_leaves_the_queue_and_drops_the_segments() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let id = started(&store, "a.zip", StartMode::Queue);
    store
        .checkpoint(id, &[seg(0, 0, Some(1024), 1024)], 0, None)
        .unwrap();
    let done = store.complete(id, "a (1).zip", 5000).unwrap();
    assert_eq!(done.status, DownloadStatus::Completed);
    assert_eq!(done.file_name, "a (1).zip");
    assert_eq!((done.queue_id, done.queue_position), (None, None));
    assert_eq!(
        (done.total_bytes, done.received_bytes, done.completed_at),
        (Some(1024), 1024, Some(5000))
    );
    assert!(store.segments(id).unwrap().is_empty());

    // Unknown size: the size is what arrived.
    let open = store
        .insert_download(&row("stream.bin", StartMode::Now))
        .unwrap()
        .id
        .0;
    store
        .set_status(
            open,
            &[DownloadStatus::Queued],
            DownloadStatus::Active,
            None,
        )
        .unwrap()
        .unwrap();
    store
        .record_first_answer(open, &answer(None), &[seg(0, 0, None, 0)])
        .unwrap();
    store
        .checkpoint(open, &[seg(0, 0, None, 4321)], 0, None)
        .unwrap();
    assert_eq!(
        store
            .complete(open, "stream.bin", 6000)
            .unwrap()
            .total_bytes,
        Some(4321)
    );

    let waiting = store
        .insert_download(&row("b.zip", StartMode::Queue))
        .unwrap();
    assert!(matches!(
        store.complete(waiting.id.0, "b.zip", 1),
        Err(EngineError::WrongStatus { .. })
    ));
}

#[test]
fn a_reset_starts_again_from_byte_0() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let id = started(&store, "a.zip", StartMode::Now);
    store
        .checkpoint(id, &[seg(0, 0, Some(1024), 500)], 3, None)
        .unwrap();
    let reset = store.reset_progress(id).unwrap();
    assert_eq!(
        (reset.received_bytes, reset.total_bytes, reset.resumable),
        (0, None, false)
    );
    assert_eq!((reset.etag, reset.final_url), (None, None));
    assert!(store.segments(id).unwrap().is_empty());
}

#[test]
fn a_clean_quit_requeues_active_downloads() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let in_queue = started(&store, "a.zip", StartMode::Queue);
    let outside = started(&store, "b.zip", StartMode::Now);
    let paused = store
        .insert_download(&row("c.zip", StartMode::Paused))
        .unwrap()
        .id
        .0;
    assert_eq!(store.requeue_active().unwrap(), 2);
    let get = |id| store.get_download(id).unwrap().unwrap();
    assert_eq!(
        (get(in_queue).status, get(in_queue).queue_position),
        (DownloadStatus::Queued, Some(0))
    );
    assert_eq!(
        (get(outside).status, get(outside).queue_id),
        (DownloadStatus::Queued, None)
    );
    assert_eq!(get(paused).status, DownloadStatus::Paused);
}

#[test]
fn names_taken_by_other_rows() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let a = started(&store, "a.zip", StartMode::Queue);
    let b = started(&store, "b.zip", StartMode::Queue);
    assert!(
        !store.target_taken_by_other(a, DIR, "A.ZIP").unwrap(),
        "the row itself does not count"
    );
    assert!(
        store
            .target_taken_by_other(a, r"c:\downloads", "b.zip")
            .unwrap()
    );

    store
        .checkpoint(b, &[seg(0, 0, Some(1024), 1024)], 0, None)
        .unwrap();
    store.complete(b, "b.zip", 1).unwrap();
    assert!(
        !store.target_taken_by_other(a, DIR, "b.zip").unwrap(),
        "a completed row does not hold its name; its file on disk does"
    );
    assert!(
        store.other_rows_with_target(a, DIR, "B.zip").unwrap(),
        "but it counts before a file is deleted (R5)"
    );
    assert!(!store.other_rows_with_target(b, DIR, "b.zip").unwrap());

    store
        .insert_download(&row("c.zip", StartMode::Queue))
        .unwrap();
    assert!(matches!(
        store.set_file_name(a, "C.zip"),
        Err(EngineError::TargetInUse(_))
    ));
    assert_eq!(
        store.set_file_name(a, "renamed.zip").unwrap().file_name,
        "renamed.zip"
    );
}

#[test]
fn oversized_server_values_are_not_stored() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("sluice.db")).unwrap();
    let id = store
        .insert_download(&row("a.zip", StartMode::Now))
        .unwrap()
        .id
        .0;
    let oversized = FirstAnswer {
        etag: Some(format!("\"{}\"", "x".repeat(1024))),
        last_modified: Some("y".repeat(129)),
        content_type: Some("z".repeat(256)),
        final_url: Some(format!("https://example.org/{}", "p".repeat(8200))),
        ..answer(Some(1024))
    };
    let stored = store
        .record_first_answer(id, &oversized, &[seg(0, 0, Some(1024), 0)])
        .unwrap();
    assert_eq!(
        (
            stored.etag,
            stored.last_modified,
            stored.content_type,
            stored.final_url
        ),
        (None, None, None, None)
    );
    assert_eq!(stored.total_bytes, Some(1024));
}
