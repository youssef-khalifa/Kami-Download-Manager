//! The engine facade, as the app uses it, and the scheduler behind it (plan T12): the Main
//! queue, `start`, `pause`, `remove`, `shutdown`, progress, settings and keep-awake, against
//! the local test server.

mod support;

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use sluice_engine::store::Store;
use sluice_engine::{
    Download, DownloadId, Engine, EngineConfig, EngineError, EngineEvent, ListQuery, MediaConfig,
    NewDownload, TransferConfig,
};
use sluice_protocol::{DownloadSource, DownloadStatus, ErrorCode, SettingsPatch, StartMode};
use tempfile::TempDir;

use support::{Fault, Resource, Server, pattern};

const KIB: usize = 1024;
const MIB: usize = 1024 * 1024;

/// Production rules at test speed and size.
fn fast() -> TransferConfig {
    TransferConfig {
        piece_min_bytes: 64 * 1024,
        piece_max_bytes: 256 * 1024,
        piece_target: Duration::from_millis(200),
        min_segment_bytes: 64 * 1024,
        ramp_interval: Duration::from_millis(20),
        checkpoint_interval: Duration::from_millis(100),
        stall_window: Duration::from_secs(1),
        stall_min_bytes: 1024,
        connect_timeout: Duration::from_secs(5),
        backoff_base: Duration::from_millis(10),
        backoff_cap: Duration::from_millis(100),
        retry_after_cap: Duration::from_secs(10),
        max_failures: 4,
        max_redirects: 10,
        progress_interval: Duration::from_millis(50),
        speed_window: Duration::from_millis(500),
    }
}

fn open(data: &Path, downloads: &Path) -> Engine {
    Engine::open(EngineConfig {
        data_dir: data.to_path_buf(),
        default_download_dir: downloads.to_path_buf(),
        transfer: fast(),
        media: MediaConfig::default(),
        runtime: tokio::runtime::Handle::current(),
    })
    .expect("engine opens")
}

fn all() -> ListQuery {
    ListQuery {
        statuses: Vec::new(),
        before_id: None,
        limit: 100,
    }
}

/// A download that waits for `start`, so these tests send no request anywhere.
fn paused(url: &str, source: DownloadSource) -> NewDownload {
    let mut new = NewDownload::new(url, source);
    new.start = StartMode::Paused;
    new
}

async fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Polls the stored download until `ready` holds.
async fn wait_for(
    engine: &Engine,
    id: DownloadId,
    what: &str,
    ready: impl Fn(&Download) -> bool,
) -> Download {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let download = engine.get(id).await.unwrap();
        if ready(&download) {
            return download;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {download:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_status(engine: &Engine, id: DownloadId, status: DownloadStatus) -> Download {
    wait_for(engine, id, status.as_str(), |download| {
        download.status == status
    })
    .await
}

/// An engine on temporary folders, and the test server its downloads come from. The engine
/// comes first, so it closes before the folders go.
struct Setup {
    engine: Engine,
    server: Server,
    _data: TempDir,
    _downloads: TempDir,
}

impl Setup {
    async fn new() -> Setup {
        Self::with(SettingsPatch::default()).await
    }

    async fn with(settings: SettingsPatch) -> Setup {
        let data = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let engine = open(data.path(), downloads.path());
        engine.update_settings(settings).await.unwrap();
        Setup {
            engine,
            server: Server::start().await,
            _data: data,
            _downloads: downloads,
        }
    }

    async fn add(&self, path: &str, start: StartMode) -> Download {
        let mut new = NewDownload::new(self.server.url(path), DownloadSource::Manual);
        new.start = start;
        self.engine.add(new).await.unwrap()
    }

    async fn status(&self, id: DownloadId) -> DownloadStatus {
        self.engine.get(id).await.unwrap().status
    }
}

fn one_connection() -> SettingsPatch {
    SettingsPatch {
        max_connections: Some(1),
        ..Default::default()
    }
}

#[tokio::test]
async fn adds_and_lists_newest_first() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    // Nothing is served, so each transfer ends at once with a 404.
    let server = Server::start().await;
    let engine = open(data.path(), downloads.path());

    let first = engine
        .add(NewDownload::new(
            server.url("/files/tool-2.1.zip?token=x"),
            DownloadSource::Manual,
        ))
        .await
        .unwrap();
    let mut second = NewDownload::new(server.url("/get"), DownloadSource::Browser);
    second.file_name = Some("Report: Q4?.pdf".into());
    second.start = StartMode::Now;
    let second = engine.add(second).await.unwrap();

    assert_eq!(first.file_name, "tool-2.1.zip");
    assert_eq!(first.save_dir, downloads.path().to_str().unwrap());
    assert_eq!(
        (first.status, first.queue_id),
        (DownloadStatus::Queued, Some(1))
    );
    assert_eq!(second.file_name, "Report_ Q4_.pdf");
    assert_eq!(second.queue_id, None);

    let page = engine.list(all()).await.unwrap();
    let ids: Vec<DownloadId> = page.items.iter().map(|d| d.id).collect();
    assert_eq!(ids, vec![second.id, first.id]);
    assert_eq!(page.next_before_id, None);

    let small = engine.list(ListQuery { limit: 1, ..all() }).await.unwrap();
    assert_eq!(small.items.len(), 1);
    assert_eq!(small.next_before_id, Some(second.id));
}

#[tokio::test]
async fn refuses_bad_input_with_the_right_code() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let engine = open(data.path(), downloads.path());

    let cases = [
        ("ftp://example.org/a.zip", ErrorCode::UnsupportedScheme),
        (
            "https://user:pw@example.org/a.zip",
            ErrorCode::InvalidRequest,
        ),
        ("nonsense", ErrorCode::InvalidRequest),
    ];
    for (url, code) in cases {
        let error = engine
            .add(NewDownload::new(url, DownloadSource::Manual))
            .await
            .unwrap_err();
        assert_eq!(error.code(), code, "{url}");
        assert_eq!(error.to_body().field.as_deref(), Some("url"));
    }
    let mut relative = NewDownload::new("https://example.org/a.zip", DownloadSource::Manual);
    relative.save_dir = Some("Downloads".into());
    assert_eq!(
        engine.add(relative).await.unwrap_err().code(),
        ErrorCode::InvalidRequest
    );
    let mut bad_hash = NewDownload::new("https://example.org/a.zip", DownloadSource::Manual);
    bad_hash.expected_sha256 = Some("1234".into());
    assert_eq!(
        engine.add(bad_hash).await.unwrap_err().code(),
        ErrorCode::InvalidRequest
    );
}

#[tokio::test]
async fn clashing_names_are_renamed() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    fs::write(downloads.path().join("setup.exe"), b"old").unwrap();
    let server = Server::start().await;
    let engine = open(data.path(), downloads.path());

    let url = server.url("/setup.exe");
    let a = engine
        .add(NewDownload::new(url.as_str(), DownloadSource::Manual))
        .await
        .unwrap();
    let b = engine
        .add(NewDownload::new(url.as_str(), DownloadSource::Manual))
        .await
        .unwrap();
    assert_eq!(a.file_name, "setup (1).exe", "the file on disk is kept");
    assert_eq!(
        b.file_name, "setup (2).exe",
        "the unfinished download is respected"
    );
}

#[tokio::test]
async fn remove_deletes_the_row_and_the_partial_file() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let engine = open(data.path(), downloads.path());
    let mut events = engine.subscribe();

    let download = engine
        .add(paused(
            "https://example.org/big.iso",
            DownloadSource::CommandLine,
        ))
        .await
        .unwrap();
    fs::write(download.part_path(), b"partial").unwrap();
    engine.remove(download.id, false).await.unwrap();

    assert!(!download.part_path().exists());
    assert!(matches!(
        engine.get(download.id).await,
        Err(EngineError::NotFound(_))
    ));
    assert!(matches!(
        engine.remove(download.id, false).await,
        Err(EngineError::NotFound(_))
    ));
    assert!(
        matches!(events.recv().await.unwrap(), EngineEvent::Upserted(d) if d.id == download.id)
    );
    assert_eq!(
        events.recv().await.unwrap(),
        EngineEvent::Removed(download.id)
    );
}

#[tokio::test]
async fn settings_are_validated_saved_and_reloaded() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    {
        let engine = open(data.path(), downloads.path());
        assert_eq!(
            engine.settings().download_dir,
            downloads.path().to_str().unwrap()
        );
        let bad = SettingsPatch {
            max_connections: Some(0),
            ..Default::default()
        };
        assert_eq!(
            engine.update_settings(bad).await.unwrap_err().code(),
            ErrorCode::InvalidRequest
        );
        let good = SettingsPatch {
            max_connections: Some(16),
            capture_enabled: Some(false),
            ..Default::default()
        };
        let saved = engine.update_settings(good).await.unwrap();
        assert_eq!(saved.max_connections, 16);
    }
    let reopened = open(data.path(), downloads.path());
    let settings = reopened.settings();
    assert_eq!(settings.max_connections, 16);
    assert!(!settings.capture_enabled);
}

#[tokio::test]
async fn a_name_is_locked_only_when_someone_chose_it() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let engine = open(data.path(), downloads.path());
    let add = |url: &str, hint: Option<&str>| {
        let mut new = paused(url, DownloadSource::Browser);
        new.file_name = hint.map(str::to_owned);
        engine.add(new)
    };
    let from_url = add("https://example.org/get.php?id=3", None).await.unwrap();
    let chosen = add("https://example.org/get.php?id=4", Some("report.pdf"))
        .await
        .unwrap();
    let unusable = add("https://example.org/get.php?id=5", Some("..."))
        .await
        .unwrap();
    assert!(!from_url.name_locked);
    assert!(chosen.name_locked);
    assert!(
        !unusable.name_locked,
        "a hint that sanitises to nothing chose nothing"
    );
}

#[tokio::test]
async fn downloads_survive_a_restart() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let id = {
        let engine = open(data.path(), downloads.path());
        engine
            .add(paused(
                "https://example.org/keep.zip",
                DownloadSource::Manual,
            ))
            .await
            .unwrap()
            .id
    };
    let engine = open(data.path(), downloads.path());
    assert_eq!(engine.get(id).await.unwrap().file_name, "keep.zip");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_main_queue_runs_three_at_a_time_and_now_starts_beyond_them() {
    let setup = Setup::with(one_connection()).await;
    setup.server.serve(
        "/short.bin",
        Resource::new(pattern(512 * KIB, 1)).rate(256 * 1024),
    );
    for path in ["/long-a.bin", "/long-b.bin", "/long-c.bin", "/now.bin"] {
        setup
            .server
            .serve(path, Resource::new(pattern(4 * MIB, 2)).rate(128 * 1024));
    }
    let short = setup.add("/short.bin", StartMode::Queue).await;
    let a = setup.add("/long-a.bin", StartMode::Queue).await;
    let b = setup.add("/long-b.bin", StartMode::Queue).await;
    let fourth = setup.add("/long-c.bin", StartMode::Queue).await;
    for download in [&short, &a, &b] {
        wait_status(&setup.engine, download.id, DownloadStatus::Active).await;
    }
    assert_eq!(
        setup.status(fourth.id).await,
        DownloadStatus::Queued,
        "3 at a time"
    );

    let now = setup.add("/now.bin", StartMode::Now).await;
    wait_status(&setup.engine, now.id, DownloadStatus::Active).await;
    assert_eq!(
        setup.status(fourth.id).await,
        DownloadStatus::Queued,
        "a download outside the queue takes no queue slot"
    );

    wait_status(&setup.engine, fourth.id, DownloadStatus::Active).await;
    assert_eq!(
        setup.status(short.id).await,
        DownloadStatus::Completed,
        "the 4th starts when one completes"
    );
    for download in [&a, &b] {
        assert_eq!(setup.status(download.id).await, DownloadStatus::Active);
    }
    setup.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_runs_a_queued_download_at_once_and_keeps_its_queue_place() {
    let setup = Setup::with(one_connection()).await;
    let paths = ["/a.bin", "/b.bin", "/c.bin", "/d.bin"];
    for path in paths {
        setup
            .server
            .serve(path, Resource::new(pattern(4 * MIB, 3)).rate(128 * 1024));
    }
    let mut added = Vec::new();
    for path in paths {
        added.push(setup.add(path, StartMode::Queue).await);
    }
    for download in &added[..3] {
        wait_status(&setup.engine, download.id, DownloadStatus::Active).await;
    }
    assert_eq!(setup.status(added[3].id).await, DownloadStatus::Queued);

    let started = setup.engine.start(added[3].id).await.unwrap();
    assert_eq!(started.status, DownloadStatus::Active);
    assert_eq!(started.queue_id, Some(1), "it keeps its queue place");
    let again = setup.engine.start(added[3].id).await.unwrap();
    assert_eq!(
        (again.id, again.status),
        (started.id, DownloadStatus::Active),
        "starting an active download changes nothing"
    );
    setup.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_and_pause_refuse_what_the_status_does_not_allow() {
    let setup = Setup::new().await;
    setup
        .server
        .serve("/done.bin", Resource::new(pattern(64 * KIB, 4)));
    let done = setup.add("/done.bin", StartMode::Now).await;
    wait_status(&setup.engine, done.id, DownloadStatus::Completed).await;

    // The opening piece arrives, then every connection is cut before its first byte: four
    // failures in a row fail the download.
    let body = pattern(MIB, 5);
    setup
        .server
        .serve("/flaky.bin", Resource::new(body.clone()));
    for n in 2..=12 {
        setup.server.fault_nth("/flaky.bin", n, Fault::DropAfter(0));
    }
    let flaky = setup.add("/flaky.bin", StartMode::Now).await;
    let failed = wait_status(&setup.engine, flaky.id, DownloadStatus::Failed).await;
    assert_eq!(
        failed.error.as_ref().map(|error| error.code),
        Some(ErrorCode::Network)
    );
    assert!(failed.attempts > 0, "{failed:?}");

    for (result, id, status) in [
        (setup.engine.start(done.id).await, done.id, "completed"),
        (setup.engine.pause(done.id).await, done.id, "completed"),
        (setup.engine.pause(flaky.id).await, flaky.id, "failed"),
    ] {
        let body = result.unwrap_err().to_body();
        assert_eq!(body.code, ErrorCode::Conflict);
        assert_eq!(body.message, format!("download {id} is {status}"));
        assert_eq!(body.field.as_deref(), Some("id"));
    }
    assert!(matches!(
        setup.engine.start(DownloadId(999)).await,
        Err(EngineError::NotFound(_))
    ));

    // Served again without faults, the failed download starts over with a clean slate.
    setup
        .server
        .serve("/flaky.bin", Resource::new(body.clone()));
    let restarted = setup.engine.start(flaky.id).await.unwrap();
    assert_eq!(restarted.status, DownloadStatus::Active);
    assert_eq!((restarted.error, restarted.attempts), (None, 0));
    let completed = wait_status(&setup.engine, flaky.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(completed.target_path()).unwrap(), body);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_saves_the_progress_and_start_resumes_from_it() {
    let setup = Setup::with(SettingsPatch {
        max_connections: Some(2),
        ..Default::default()
    })
    .await;
    let body = pattern(2 * MIB, 6);
    setup
        .server
        .serve("/big.bin", Resource::new(body.clone()).rate(128 * 1024));
    let added = setup.add("/big.bin", StartMode::Paused).await;
    assert_eq!(added.status, DownloadStatus::Paused);
    let started = setup.engine.start(added.id).await.unwrap();
    assert_eq!(started.status, DownloadStatus::Active);
    wait_for(&setup.engine, added.id, "some bytes", |download| {
        download.received_bytes >= 128 * 1024
    })
    .await;

    let paused = setup.engine.pause(added.id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);
    assert!(paused.received_bytes > 0 && paused.received_bytes < body.len() as u64);
    {
        // What the row says is what its segment rows say.
        let store = Store::open(&setup.engine.data_dirs().database()).unwrap();
        let segments = store.segments(added.id.0).unwrap();
        assert!(!segments.is_empty());
        let saved: u64 = segments.iter().map(|segment| segment.received).sum();
        assert_eq!(saved, paused.received_bytes);
    }
    let again = setup.engine.pause(added.id).await.unwrap();
    assert_eq!(
        (again.status, again.received_bytes),
        (DownloadStatus::Paused, paused.received_bytes),
        "pausing a paused download changes nothing"
    );

    let before = setup.server.requests_to("/big.bin").len();
    setup.server.set_rate("/big.bin", None);
    setup.engine.start(added.id).await.unwrap();
    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let resumed = &setup.server.requests_to("/big.bin")[before..];
    assert!(!resumed.is_empty());
    assert!(
        resumed.iter().all(|request| request.if_range.is_some()),
        "the resume asks only for what is missing, if the file is unchanged"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_stops_a_running_transfer_then_deletes_its_part_file_and_row() {
    let setup = Setup::new().await;
    setup.server.serve(
        "/big.bin",
        Resource::new(pattern(4 * MIB, 7)).rate(128 * 1024),
    );
    let mut events = setup.engine.subscribe();
    let download = setup.add("/big.bin", StartMode::Now).await;
    wait_for(&setup.engine, download.id, "some bytes", |download| {
        download.received_bytes > 0
    })
    .await;
    assert!(download.part_path().exists());

    setup.engine.remove(download.id, false).await.unwrap();
    assert!(!download.part_path().exists());
    assert!(matches!(
        setup.engine.get(download.id).await,
        Err(EngineError::NotFound(_))
    ));
    let requests = setup.server.requests_to("/big.bin").len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        setup.server.requests_to("/big.bin").len(),
        requests,
        "no request after the removal"
    );
    assert!(!download.part_path().exists(), "nothing writes it again");
    let mut last = None;
    while let Ok(event) = events.try_recv() {
        match event {
            EngineEvent::Upserted(changed) if changed.id == download.id => {
                last = Some(EngineEvent::Upserted(changed));
            }
            EngineEvent::Removed(id) if id == download.id => last = Some(EngineEvent::Removed(id)),
            _ => {}
        }
    }
    assert_eq!(last, Some(EngineEvent::Removed(download.id)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_finished_file_keeps_it_while_another_download_points_at_it() {
    let setup = Setup::new().await;
    setup
        .server
        .serve("/a.bin", Resource::new(pattern(64 * KIB, 8)));
    let first = setup.add("/a.bin", StartMode::Now).await;
    let first = wait_status(&setup.engine, first.id, DownloadStatus::Completed).await;
    // Gone from disk, the name is free again, so the same address gets it a second time.
    fs::remove_file(first.target_path()).unwrap();
    let second = setup.add("/a.bin", StartMode::Now).await;
    let second = wait_status(&setup.engine, second.id, DownloadStatus::Completed).await;
    assert_eq!(second.target_path(), first.target_path());

    setup.engine.remove(first.id, true).await.unwrap();
    assert!(
        second.target_path().exists(),
        "another download points at the file (R5)"
    );
    setup.engine.remove(second.id, true).await.unwrap();
    assert!(!second.target_path().exists(), "the last one deletes it");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_saves_and_requeues_and_the_next_open_continues() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let body = pattern(2 * MIB, 9);
    server.serve("/big.bin", Resource::new(body.clone()).rate(128 * 1024));
    let id = {
        let engine = open(data.path(), downloads.path());
        let mut new = NewDownload::new(server.url("/big.bin"), DownloadSource::Manual);
        new.start = StartMode::Now;
        let download = engine.add(new).await.unwrap();
        wait_for(&engine, download.id, "some bytes", |download| {
            download.received_bytes > 0
        })
        .await;

        engine.shutdown().await;
        engine.shutdown().await;
        let stopped = engine.get(download.id).await.unwrap();
        assert_eq!(stopped.status, DownloadStatus::Queued);
        assert!(stopped.received_bytes > 0);
        let active = engine
            .list(ListQuery {
                statuses: vec![DownloadStatus::Active],
                ..all()
            })
            .await
            .unwrap();
        assert!(active.items.is_empty(), "no active rows after shutdown");
        for result in [
            engine.start(download.id).await,
            engine.pause(download.id).await,
        ] {
            assert_eq!(result.unwrap_err().code(), ErrorCode::AppUnavailable);
        }
        download.id
    };

    server.set_rate("/big.bin", None);
    let before = server.requests_to("/big.bin").len();
    let engine = open(data.path(), downloads.path());
    let done = wait_status(&engine, id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(
        server.requests_to("/big.bin")[before..]
            .iter()
            .all(|request| request.if_range.is_some()),
        "it continued where it stopped"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn progress_ticks_while_active_and_stops_when_idle() {
    let setup = Setup::with(one_connection()).await;
    let len = 512 * KIB;
    setup
        .server
        .serve("/a.bin", Resource::new(pattern(len, 10)).rate(512 * 1024));
    let mut events = setup.engine.subscribe();
    let started = Instant::now();
    let download = setup.add("/a.bin", StartMode::Now).await;
    let mut batches = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(20), events.recv())
            .await
            .expect("the download ends")
            .unwrap();
        match event {
            EngineEvent::Progress(batch) => batches.push(batch),
            EngineEvent::Upserted(changed)
                if changed.id == download.id && changed.status == DownloadStatus::Completed =>
            {
                break;
            }
            _ => {}
        }
    }
    let elapsed = started.elapsed();
    let interval = fast().progress_interval;
    assert!(!batches.is_empty());
    assert!(
        batches
            .iter()
            .all(|batch| !batch.is_empty() && batch.iter().all(|tick| tick.id == download.id.0))
    );
    let most = elapsed.as_millis() / interval.as_millis() + 2;
    assert!(
        batches.len() as u128 <= most,
        "{} batches in {elapsed:?}",
        batches.len()
    );
    assert!(
        batches.iter().flat_map(|batch| batch.iter()).any(|tick| {
            tick.speed_bps > 0 && tick.total_bytes == Some(len as u64) && tick.eta_secs.is_some()
        }),
        "speed, size and time left"
    );

    // Once the transfer is gone, nothing more is sent.
    wait_until("the transfer to end", || !setup.engine.keeping_awake()).await;
    while events.try_recv().is_ok() {}
    tokio::time::sleep(interval * 4).await;
    while let Ok(event) = events.try_recv() {
        assert!(
            !matches!(event, EngineEvent::Progress(_)),
            "a progress batch while idle"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_speed_limit_reaches_a_running_transfer() {
    let setup = Setup::with(SettingsPatch {
        speed_limit_bps: Some(64 * 1024),
        ..Default::default()
    })
    .await;
    let body = pattern(MIB, 11);
    setup.server.serve("/a.bin", Resource::new(body.clone()));
    let download = setup.add("/a.bin", StartMode::Now).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let slow = setup.engine.get(download.id).await.unwrap();
    assert!(
        slow.received_bytes < 512 * 1024,
        "limited: {}",
        slow.received_bytes
    );

    let lifted = Instant::now();
    setup
        .engine
        .update_settings(SettingsPatch {
            speed_limit_bps: Some(0),
            ..Default::default()
        })
        .await
        .unwrap();
    let done = wait_status(&setup.engine, download.id, DownloadStatus::Completed).await;
    // At 64 KiB/s the rest would take more than 7 s.
    assert!(
        lifted.elapsed() < Duration::from_secs(5),
        "{:?}",
        lifted.elapsed()
    );
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
}

/// Raises one connection limit while a download runs and waits until the server answers more
/// than one of its requests at once.
async fn a_raised_limit_opens_more_connections(start: SettingsPatch, raise: SettingsPatch) {
    let setup = Setup::with(start).await;
    setup.server.serve(
        "/a.bin",
        Resource::new(pattern(4 * MIB, 12)).rate(256 * 1024),
    );
    let download = setup.add("/a.bin", StartMode::Now).await;
    wait_for(&setup.engine, download.id, "some bytes", |download| {
        download.received_bytes > 0
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        setup.server.max_in_flight(),
        1,
        "one at a time while limited"
    );

    let raised = Instant::now();
    setup.engine.update_settings(raise).await.unwrap();
    wait_until("a second connection", || {
        setup.server.most_in_flight(raised..Instant::now()) >= 2
    })
    .await;
    setup.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_higher_connection_limit_reaches_a_running_transfer() {
    a_raised_limit_opens_more_connections(
        one_connection(),
        SettingsPatch {
            max_connections: Some(4),
            ..Default::default()
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_higher_per_host_limit_reaches_a_running_transfer() {
    a_raised_limit_opens_more_connections(
        SettingsPatch {
            max_connections_per_host: Some(1),
            ..Default::default()
        },
        SettingsPatch {
            max_connections_per_host: Some(4),
            ..Default::default()
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn windows_is_kept_awake_only_while_transfers_run() {
    let setup = Setup::new().await;
    assert!(!setup.engine.keeping_awake());
    setup.server.serve(
        "/a.bin",
        Resource::new(pattern(2 * MIB, 13)).rate(128 * 1024),
    );
    let download = setup.add("/a.bin", StartMode::Now).await;
    wait_until("the keep-awake request", || setup.engine.keeping_awake()).await;
    setup.engine.pause(download.id).await.unwrap();
    assert!(
        !setup.engine.keeping_awake(),
        "released once nothing runs (B14)"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pauses_and_starts_sent_together_take_effect_in_order() {
    let setup = Setup::new().await;
    let body = pattern(4 * MIB, 21);
    setup
        .server
        .serve("/big.bin", Resource::new(body.clone()).rate(128 * 1024));
    let download = setup.add("/big.bin", StartMode::Now).await;
    wait_for(&setup.engine, download.id, "some bytes", |row| {
        row.received_bytes > 0
    })
    .await;

    // All four are sent before the first is answered, in this order. Run backwards, they
    // would leave the download paused.
    let (first, second, third, fourth) = tokio::join!(
        setup.engine.pause(download.id),
        setup.engine.start(download.id),
        setup.engine.pause(download.id),
        setup.engine.start(download.id),
    );
    let statuses = [first, second, third, fourth].map(|answer| answer.unwrap().status);
    assert_eq!(
        statuses,
        [
            DownloadStatus::Paused,
            DownloadStatus::Active,
            DownloadStatus::Paused,
            DownloadStatus::Active
        ]
    );

    setup.server.set_rate("/big.bin", None);
    let done = wait_status(&setup.engine, download.id, DownloadStatus::Completed).await;
    assert_eq!(
        fs::read(done.target_path()).unwrap(),
        body,
        "no byte lost or written twice across the stops"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pause_sent_with_shutdown_is_kept_and_starts_nothing_new() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let paths = ["/a.bin", "/b.bin", "/c.bin", "/waiting.bin"];
    for path in paths {
        server.serve(path, Resource::new(pattern(4 * MIB, 22)).rate(128 * 1024));
    }
    let ids = {
        let engine = open(data.path(), downloads.path());
        engine.update_settings(one_connection()).await.unwrap();
        let mut ids = Vec::new();
        for path in paths {
            let mut new = NewDownload::new(server.url(path), DownloadSource::Manual);
            new.start = StartMode::Queue;
            ids.push(engine.add(new).await.unwrap().id);
        }
        for id in &ids[..3] {
            wait_for(&engine, *id, "some bytes", |row| row.received_bytes > 0).await;
        }
        assert_eq!(
            engine.get(ids[3]).await.unwrap().status,
            DownloadStatus::Queued
        );

        // The pause frees a place in the queue while the transfers are stopping.
        let (paused, ()) = tokio::join!(engine.pause(ids[0]), engine.shutdown());
        assert_eq!(paused.unwrap().status, DownloadStatus::Paused);
        assert_eq!(
            engine.get(ids[3]).await.unwrap().status,
            DownloadStatus::Queued,
            "nothing starts while quitting"
        );
        assert!(server.requests_to("/waiting.bin").is_empty());
        ids
    };

    let engine = open(data.path(), downloads.path());
    assert_eq!(
        engine.get(ids[0]).await.unwrap().status,
        DownloadStatus::Paused,
        "a pause asked while quitting stays a pause (D1)"
    );
    for id in &ids[1..] {
        wait_status(&engine, *id, DownloadStatus::Active).await;
    }
    assert_eq!(
        engine.get(ids[0]).await.unwrap().status,
        DownloadStatus::Paused
    );
    engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remove_sent_with_a_pause_still_removes_the_download() {
    let setup = Setup::new().await;
    setup.server.serve(
        "/big.bin",
        Resource::new(pattern(4 * MIB, 23)).rate(128 * 1024),
    );
    let download = setup.add("/big.bin", StartMode::Now).await;
    wait_for(&setup.engine, download.id, "some bytes", |row| {
        row.received_bytes > 0
    })
    .await;

    let (paused, removed) = tokio::join!(
        setup.engine.pause(download.id),
        setup.engine.remove(download.id, false),
    );
    assert_eq!(paused.unwrap().status, DownloadStatus::Paused);
    removed.unwrap();
    assert!(matches!(
        setup.engine.get(download.id).await,
        Err(EngineError::NotFound(_))
    ));
    assert!(
        !download.part_path().exists(),
        "the part file goes with the row"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn commands_sent_right_after_a_remove_find_nothing() {
    let setup = Setup::new().await;
    setup.server.serve(
        "/big.bin",
        Resource::new(pattern(4 * MIB, 24)).rate(128 * 1024),
    );
    let download = setup.add("/big.bin", StartMode::Now).await;
    wait_for(&setup.engine, download.id, "some bytes", |row| {
        row.received_bytes > 0
    })
    .await;

    let (removed, started, paused, removed_again) = tokio::join!(
        setup.engine.remove(download.id, false),
        setup.engine.start(download.id),
        setup.engine.pause(download.id),
        setup.engine.remove(download.id, false),
    );
    removed.unwrap();
    assert!(
        matches!(started, Err(EngineError::NotFound(_))),
        "start: {started:?}"
    );
    assert!(
        matches!(paused, Err(EngineError::NotFound(_))),
        "pause: {paused:?}"
    );
    assert!(
        matches!(removed_again, Err(EngineError::NotFound(_))),
        "remove: {removed_again:?}"
    );
    let requests = setup.server.requests_to("/big.bin").len();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        setup.server.requests_to("/big.bin").len(),
        requests,
        "a removed download never comes back"
    );
    assert!(!download.part_path().exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pausing_or_removing_a_running_download_frees_its_queue_place() {
    let setup = Setup::with(one_connection()).await;
    let paths = ["/a.bin", "/b.bin", "/c.bin", "/d.bin", "/e.bin"];
    for path in paths {
        setup
            .server
            .serve(path, Resource::new(pattern(4 * MIB, 25)).rate(64 * 1024));
    }
    let mut added = Vec::new();
    for path in paths {
        added.push(setup.add(path, StartMode::Queue).await.id);
    }
    let [a, b, c, d, e] = [added[0], added[1], added[2], added[3], added[4]];
    for id in [a, b, c] {
        wait_status(&setup.engine, id, DownloadStatus::Active).await;
    }
    assert_eq!(setup.status(d).await, DownloadStatus::Queued, "3 at a time");

    setup.engine.pause(a).await.unwrap();
    wait_status(&setup.engine, d, DownloadStatus::Active).await;
    assert_eq!(
        setup.status(e).await,
        DownloadStatus::Queued,
        "one place freed, one download started"
    );

    setup.engine.remove(b, false).await.unwrap();
    wait_status(&setup.engine, e, DownloadStatus::Active).await;
    assert_eq!(
        setup.status(a).await,
        DownloadStatus::Paused,
        "a paused download does not take its place back"
    );
    assert_eq!(setup.status(c).await, DownloadStatus::Active);
    setup.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_starts_sent_together_run_one_transfer() {
    let setup = Setup::with(one_connection()).await;
    let body = pattern(MIB, 26);
    setup
        .server
        .serve("/one.bin", Resource::new(body.clone()).rate(256 * 1024));
    let download = setup.add("/one.bin", StartMode::Paused).await;

    let (first, second) = tokio::join!(
        setup.engine.start(download.id),
        setup.engine.start(download.id),
    );
    assert_eq!(first.unwrap().status, DownloadStatus::Active);
    assert_eq!(second.unwrap().status, DownloadStatus::Active);
    let done = wait_status(&setup.engine, download.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert_eq!(
        setup.server.max_in_flight(),
        1,
        "one connection is allowed, so a second transfer would show as a second request"
    );
}

/// R8-7: a start that arrives after a transfer stored `failed`, but before the scheduler has
/// joined its task, restarts the download as any start of a failed one does. On this
/// single-threaded runtime the start and the task's end reach the scheduler together, and it
/// takes either first; enough rounds meet both orders.
#[tokio::test]
async fn a_start_right_after_a_failure_restarts_the_download() {
    let setup = Setup::new().await;
    setup
        .server
        .serve("/a.bin", Resource::new(pattern(64 * KIB, 40)));
    for round in 0..16 {
        // The first request fails for good; the next one gets the file.
        setup.server.fault(
            "/a.bin",
            Fault::Status {
                status: 404,
                retry_after: None,
            },
        );
        let mut events = setup.engine.subscribe();
        let download = setup.add("/a.bin", StartMode::Paused).await;
        setup.engine.start(download.id).await.unwrap();
        loop {
            if let EngineEvent::Upserted(row) = events.recv().await.unwrap()
                && row.id == download.id
                && row.status == DownloadStatus::Failed
            {
                break;
            }
        }
        let restarted = setup.engine.start(download.id).await.unwrap();
        assert_eq!(
            restarted.status,
            DownloadStatus::Active,
            "round {round}: the start did nothing"
        );
        wait_status(&setup.engine, download.id, DownloadStatus::Completed).await;
    }
}

/// Step 8 re-review N2: one read of the row decides a start that arrives while the transfer is
/// failing. Either the row is still `active`, and that is the answer, or the transfer has
/// stored `failed`, and the start waits for the task and restarts the download. The row used to
/// be read twice, so a failure stored between the two reads answered the start with the failed
/// row and restarted nothing. That window is microseconds wide, so its RED was shown by
/// putting a sleep between the two reads for the run.
#[tokio::test]
async fn a_start_sent_while_the_transfer_fails_is_never_answered_with_the_failed_row() {
    let setup = Setup::new().await;
    for round in 0..8 {
        let path = format!("/n2-{round}.bin");
        setup
            .server
            .serve(&path, Resource::new(pattern(64 * KIB, 62)));
        // The first request fails for good; a restart gets the file.
        setup.server.fault(
            &path,
            Fault::Status {
                status: 404,
                retry_after: None,
            },
        );
        let mut events = setup.engine.subscribe();
        let download = setup.add(&path, StartMode::Paused).await;
        setup.engine.start(download.id).await.unwrap();
        // Sent at once, while the transfer's first request is failing.
        let again = setup.engine.start(download.id).await.unwrap();
        assert_eq!(
            again.status,
            DownloadStatus::Active,
            "round {round}: {again:?}"
        );
        loop {
            if let EngineEvent::Upserted(row) = events.recv().await.unwrap()
                && row.id == download.id
                && matches!(
                    row.status,
                    DownloadStatus::Failed | DownloadStatus::Completed
                )
            {
                break;
            }
        }
    }
}

/// R8-8: a download that failed its checksum keeps every byte as received, so a start that
/// resumed it would check the same bytes again and fail at once. It downloads again instead.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn starting_a_checksum_mismatch_downloads_the_file_again() {
    use sha2::{Digest, Sha256};
    let setup = Setup::new().await;
    let good = pattern(300 * KIB, 41);
    // A broken mirror first: other bytes than the checksum describes.
    setup
        .server
        .serve("/a.bin", Resource::new(pattern(300 * KIB, 42)));
    let mut new = NewDownload::new(setup.server.url("/a.bin"), DownloadSource::Manual);
    new.expected_sha256 = Some(format!("{:x}", Sha256::digest(&good)));
    let download = setup.engine.add(new).await.unwrap();
    let failed = wait_status(&setup.engine, download.id, DownloadStatus::Failed).await;
    assert_eq!(failed.error.unwrap().code, ErrorCode::ChecksumMismatch);

    setup.server.serve("/a.bin", Resource::new(good.clone()));
    let before = setup.server.requests_to("/a.bin").len();
    setup.engine.start(download.id).await.unwrap();
    let done = wait_status(&setup.engine, download.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), good);
    let again = setup.server.requests_to("/a.bin").split_off(before);
    assert_eq!(
        again.first().and_then(|request| request.range.as_deref()),
        Some("bytes=0-65535"),
        "the download starts again from byte 0"
    );
}

/// Step 8 re-review N6: when the part file of a checksum mismatch cannot be deleted, the start
/// fails, but the row has already gone back to byte 0 (Q20). Its event still goes out, so the
/// window never shows bytes the store has forgotten. Once the file can go, a start downloads
/// again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_part_file_that_cannot_be_deleted_still_sends_the_reset_row() {
    use sha2::{Digest, Sha256};
    use std::os::windows::fs::OpenOptionsExt;
    let setup = Setup::new().await;
    let good = pattern(300 * KIB, 64);
    setup
        .server
        .serve("/a.bin", Resource::new(pattern(300 * KIB, 65)));
    let mut new = NewDownload::new(setup.server.url("/a.bin"), DownloadSource::Manual);
    new.expected_sha256 = Some(format!("{:x}", Sha256::digest(&good)));
    let download = setup.engine.add(new).await.unwrap();
    let failed = wait_status(&setup.engine, download.id, DownloadStatus::Failed).await;
    assert_eq!(failed.received_bytes, 300 * 1024);
    // Held without delete sharing (FILE_SHARE_READ | FILE_SHARE_WRITE), as another program
    // might hold it.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1 | 2)
        .open(failed.part_path())
        .unwrap();

    let mut events = setup.engine.subscribe();
    let refused = setup.engine.start(download.id).await;
    assert!(refused.is_err(), "{refused:?}");
    let reset = loop {
        match tokio::time::timeout(Duration::from_secs(5), events.recv()).await {
            Ok(Ok(EngineEvent::Upserted(row))) if row.id == download.id => break row,
            Ok(Ok(_)) => {}
            other => panic!("no event for the reset row: {other:?}"),
        }
    };
    assert_eq!(reset.received_bytes, 0);
    assert_eq!(reset.status, DownloadStatus::Failed);

    drop(held);
    setup.server.serve("/a.bin", Resource::new(good.clone()));
    setup.engine.start(download.id).await.unwrap();
    let done = wait_status(&setup.engine, download.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), good);
}

/// Step 8 fourth review N9: a file already under its final name (a quit during the scan) that
/// fails its checksum is no longer what Sluice wrote, because its bytes were checked before the
/// rename. It may be the user's, so it stays as it is (R3), and the next start downloads the
/// file again under the next free name.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_after_a_file_in_place_failed_its_checksum_leaves_that_file_alone() {
    use sha2::{Digest, Sha256};
    let setup = Setup::new().await;
    let good = pattern(300 * KIB, 66);
    setup.server.serve("/a.bin", Resource::new(good.clone()));
    let mut new = paused(&setup.server.url("/a.bin"), DownloadSource::Manual);
    new.expected_sha256 = Some(format!("{:x}", Sha256::digest(&good)));
    let download = setup.engine.add(new).await.unwrap();
    // As a quit during the scan leaves it: every byte stored, the part file renamed. Then
    // something else rewrote the file at the same size: the antivirus, or the user.
    let total = good.len() as u64;
    let download = {
        let store = Store::open(&setup.engine.data_dirs().database()).unwrap();
        let answer = sluice_engine::FirstAnswer {
            final_url: Some(setup.server.url("/a.bin")),
            total_bytes: Some(total),
            resumable: true,
            ..Default::default()
        };
        let every_byte = [sluice_engine::SegmentRow {
            idx: 0,
            start: 0,
            end: Some(total),
            received: total,
        }];
        store
            .record_first_answer(download.id.0, &answer, &every_byte)
            .unwrap()
    };
    let theirs = pattern(300 * KIB, 67);
    fs::write(download.target_path(), &theirs).unwrap();

    setup.engine.start(download.id).await.unwrap();
    let failed = wait_status(&setup.engine, download.id, DownloadStatus::Failed).await;
    assert_eq!(failed.error.unwrap().code, ErrorCode::ChecksumMismatch);
    assert!(
        setup.server.requests_to("/a.bin").is_empty(),
        "nothing downloaded"
    );

    setup.engine.start(download.id).await.unwrap();
    let done = wait_status(&setup.engine, download.id, DownloadStatus::Completed).await;
    assert!(
        fs::read(download.target_path()).is_ok_and(|bytes| bytes == theirs),
        "the file that failed its checksum was moved, changed or deleted"
    );
    assert_eq!(done.file_name, "a (1).bin");
    assert!(fs::read(done.target_path()).is_ok_and(|bytes| bytes == good));
    let mut left: Vec<_> = fs::read_dir(&done.save_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["a (1).bin", "a.bin"],
        "nothing else is left in the folder"
    );
}

/// Step 10 on the fourth rework, N9's other route: removing a download whose file in place
/// failed its checksum deletes its row and nothing of that file, even with `delete_file`. The
/// file may be someone else's (R3).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_download_whose_file_in_place_failed_its_checksum_keeps_that_file() {
    use sha2::{Digest, Sha256};
    let setup = Setup::new().await;
    let good = pattern(64 * KIB, 68);
    setup.server.serve("/a.bin", Resource::new(good.clone()));
    let mut new = paused(&setup.server.url("/a.bin"), DownloadSource::Manual);
    new.expected_sha256 = Some(format!("{:x}", Sha256::digest(&good)));
    let download = setup.engine.add(new).await.unwrap();
    let total = good.len() as u64;
    let download = {
        let store = Store::open(&setup.engine.data_dirs().database()).unwrap();
        let answer = sluice_engine::FirstAnswer {
            final_url: Some(setup.server.url("/a.bin")),
            total_bytes: Some(total),
            resumable: true,
            ..Default::default()
        };
        let every_byte = [sluice_engine::SegmentRow {
            idx: 0,
            start: 0,
            end: Some(total),
            received: total,
        }];
        store
            .record_first_answer(download.id.0, &answer, &every_byte)
            .unwrap()
    };
    let theirs = pattern(64 * KIB, 69);
    fs::write(download.target_path(), &theirs).unwrap();
    setup.engine.start(download.id).await.unwrap();
    let failed = wait_status(&setup.engine, download.id, DownloadStatus::Failed).await;
    assert_eq!(failed.error.unwrap().code, ErrorCode::ChecksumMismatch);

    setup.engine.remove(download.id, true).await.unwrap();
    assert!(matches!(
        setup.engine.get(download.id).await,
        Err(EngineError::NotFound(_))
    ));
    assert!(
        fs::read(download.target_path()).is_ok_and(|bytes| bytes == theirs),
        "removing the download deleted or changed the file in place"
    );
}

// Step 10, every scenario: the ids (ST-07, SQ-05, ...) are the rows of the scenario map in the
// plan, "Step 10, continued — every scenario".

/// Five queue members on slow files, the first three active.
async fn five_in_the_queue(setup: &Setup) -> Vec<Download> {
    let mut added = Vec::new();
    for path in ["/a.bin", "/b.bin", "/c.bin", "/d.bin", "/e.bin"] {
        setup
            .server
            .serve(path, Resource::new(pattern(4 * MIB, 50)).rate(128 * 1024));
        added.push(setup.add(path, StartMode::Queue).await);
    }
    for download in &added[..3] {
        wait_status(&setup.engine, download.id, DownloadStatus::Active).await;
    }
    added
}

/// Upserted rows of `id`, in order, until one has `last`.
async fn upserts_until(
    events: &mut tokio::sync::broadcast::Receiver<EngineEvent>,
    id: DownloadId,
    last: DownloadStatus,
) -> Vec<Download> {
    let mut rows: Vec<Download> = Vec::new();
    while rows.last().is_none_or(|row| row.status != last) {
        let event = tokio::time::timeout(Duration::from_secs(20), events.recv())
            .await
            .expect("the events keep coming")
            .unwrap();
        if let EngineEvent::Upserted(row) = event
            && row.id == id
        {
            rows.push((*row).clone());
        }
    }
    rows
}

/// ST-07: a queue member can be paused before it starts, and the queue then passes it by.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queued_download_paused_before_it_starts_is_passed_by() {
    let setup = Setup::with(one_connection()).await;
    let added = five_in_the_queue(&setup).await;
    let paused = setup.engine.pause(added[3].id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);

    setup.engine.pause(added[0].id).await.unwrap();
    wait_status(&setup.engine, added[4].id, DownloadStatus::Active).await;
    assert_eq!(setup.status(added[3].id).await, DownloadStatus::Paused);
    assert!(
        setup.server.requests_to("/d.bin").is_empty(),
        "the paused one never started"
    );
    setup.engine.shutdown().await;
}

/// SQ-05: a queue member started by hand counts against the queue's 3, so when another member
/// stops the next one still waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queue_member_started_by_hand_holds_a_queue_slot() {
    let setup = Setup::with(one_connection()).await;
    let added = five_in_the_queue(&setup).await;
    setup.engine.start(added[3].id).await.unwrap();

    setup.engine.pause(added[0].id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        setup.status(added[4].id).await,
        DownloadStatus::Queued,
        "the one started by hand holds the freed slot"
    );
    setup.engine.pause(added[1].id).await.unwrap();
    wait_status(&setup.engine, added[4].id, DownloadStatus::Active).await;
    setup.engine.shutdown().await;
}

/// ST-16, SQ-04: a queue member that fails keeps its queue place and frees its slot, so the next
/// queued download starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_queue_member_keeps_its_place_and_frees_its_slot() {
    let setup = Setup::with(one_connection()).await;
    for path in ["/b.bin", "/c.bin", "/d.bin"] {
        setup
            .server
            .serve(path, Resource::new(pattern(4 * MIB, 51)).rate(128 * 1024));
    }
    // Nothing is served at /a.bin, so the test server answers 404.
    let a = setup.add("/a.bin", StartMode::Queue).await;
    let others = [
        setup.add("/b.bin", StartMode::Queue).await,
        setup.add("/c.bin", StartMode::Queue).await,
        setup.add("/d.bin", StartMode::Queue).await,
    ];
    let failed = wait_status(&setup.engine, a.id, DownloadStatus::Failed).await;
    assert_eq!(failed.queue_id, a.queue_id, "it keeps its queue");
    assert_eq!(failed.queue_position, a.queue_position, "and its place");
    for download in &others {
        wait_status(&setup.engine, download.id, DownloadStatus::Active).await;
    }
    setup.engine.shutdown().await;
}

/// ST-13: removing a finished download without `delete_file` keeps its file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_finished_download_without_delete_file_keeps_the_file() {
    let setup = Setup::new().await;
    let body = pattern(64 * KIB, 52);
    setup.server.serve("/a.bin", Resource::new(body.clone()));
    let download = setup.add("/a.bin", StartMode::Now).await;
    let done = wait_status(&setup.engine, download.id, DownloadStatus::Completed).await;
    setup.engine.remove(download.id, false).await.unwrap();
    let gone = setup.engine.get(download.id).await.unwrap_err();
    assert_eq!(gone.code(), ErrorCode::NotFound);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
}

/// ST-13: removing a failed download deletes its row and the part file it kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_a_failed_download_deletes_its_row_and_part_file() {
    let setup = Setup::with(one_connection()).await;
    setup
        .server
        .serve("/a.bin", Resource::new(pattern(512 * KIB, 53)));
    setup.server.fault_nth(
        "/a.bin",
        3,
        Fault::Status {
            status: 404,
            retry_after: None,
        },
    );
    let download = setup.add("/a.bin", StartMode::Now).await;
    let failed = wait_status(&setup.engine, download.id, DownloadStatus::Failed).await;
    assert!(failed.part_path().exists(), "the failure kept the bytes");
    setup.engine.remove(download.id, false).await.unwrap();
    let gone = setup.engine.get(download.id).await.unwrap_err();
    assert_eq!(gone.code(), ErrorCode::NotFound);
    assert!(!failed.part_path().exists());
}

/// ST-20, ST-22, SD-06: an engine dropped without `shutdown`, as in a crash, leaves its
/// downloads `active`; the next open pauses them, keeps their progress and starts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_an_engine_is_dropped_the_next_open_pauses_its_downloads() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    server.serve(
        "/big.bin",
        Resource::new(pattern(4 * MIB, 54)).rate(128 * 1024),
    );
    let id = {
        let engine = open(data.path(), downloads.path());
        let mut new = NewDownload::new(server.url("/big.bin"), DownloadSource::Manual);
        new.start = StartMode::Now;
        let download = engine.add(new).await.unwrap();
        wait_for(&engine, download.id, "some bytes", |download| {
            download.received_bytes > 0
        })
        .await;
        download.id
    };
    wait_until("the dropped engine's requests to end", || {
        server
            .log()
            .iter()
            .all(|request| request.finished.is_some())
    })
    .await;
    let before = server.log().len();

    let engine = open(data.path(), downloads.path());
    let paused = engine.get(id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);
    assert!(paused.received_bytes > 0, "the progress was kept");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.log().len(), before, "nothing started");
}

/// ST-25: a start that arrives once shutdown has begun is refused and starts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_start_sent_with_shutdown_is_refused() {
    let setup = Setup::new().await;
    setup
        .server
        .serve("/a.bin", Resource::new(pattern(64 * KIB, 55)));
    let download = setup.add("/a.bin", StartMode::Paused).await;
    // `join!` polls in order, so the shutdown is sent first.
    let ((), started) = tokio::join!(setup.engine.shutdown(), setup.engine.start(download.id));
    assert_eq!(started.unwrap_err().code(), ErrorCode::AppUnavailable);
    assert_eq!(setup.status(download.id).await, DownloadStatus::Paused);
    assert!(setup.server.requests_to("/a.bin").is_empty());
}

/// ST-26: after shutdown, add, list, get and remove still answer, and a download added then
/// starts at the next open.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_shutdown_the_store_answers_and_a_new_download_waits_for_the_next_open() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let body = pattern(64 * KIB, 56);
    server.serve("/a.bin", Resource::new(body.clone()));
    let id = {
        let engine = open(data.path(), downloads.path());
        engine.shutdown().await;
        let mut new = NewDownload::new(server.url("/a.bin"), DownloadSource::Manual);
        new.start = StartMode::Now;
        let added = engine.add(new).await.unwrap();
        let other = engine
            .add(paused("https://example.org/b.zip", DownloadSource::Manual))
            .await
            .unwrap();
        assert_eq!(engine.list(all()).await.unwrap().items.len(), 2);
        assert_eq!(
            engine.get(added.id).await.unwrap().status,
            DownloadStatus::Queued
        );
        engine.remove(other.id, true).await.unwrap();
        let gone = engine.get(other.id).await.unwrap_err();
        assert_eq!(gone.code(), ErrorCode::NotFound);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            server.requests_to("/a.bin").is_empty(),
            "nothing starts after shutdown"
        );
        added.id
    };
    let engine = open(data.path(), downloads.path());
    let done = wait_status(&engine, id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
}

/// ST-27: `start: now` replies with the stored row, `queued` outside the queues; `active`
/// follows as an event.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn start_now_replies_queued_and_sends_active_after() {
    let setup = Setup::new().await;
    setup
        .server
        .serve("/a.bin", Resource::new(pattern(64 * KIB, 57)));
    let mut events = setup.engine.subscribe();
    let added = setup.add("/a.bin", StartMode::Now).await;
    assert_eq!(added.status, DownloadStatus::Queued);
    assert_eq!(added.queue_id, None, "outside the queues");
    let statuses: Vec<DownloadStatus> =
        upserts_until(&mut events, added.id, DownloadStatus::Completed)
            .await
            .iter()
            .map(|row| row.status)
            .collect();
    assert_eq!(
        statuses[..2],
        [DownloadStatus::Queued, DownloadStatus::Active],
        "{statuses:?}"
    );
}

/// SD-02: at shutdown each stopped transfer's row goes back to `queued` with its own event.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_sends_an_event_for_each_requeued_download() {
    let setup = Setup::with(one_connection()).await;
    let mut ids = Vec::new();
    for path in ["/a.bin", "/b.bin"] {
        setup
            .server
            .serve(path, Resource::new(pattern(4 * MIB, 58)).rate(128 * 1024));
        ids.push(setup.add(path, StartMode::Now).await.id);
    }
    for &id in &ids {
        wait_status(&setup.engine, id, DownloadStatus::Active).await;
    }
    let mut events = setup.engine.subscribe();
    setup.engine.shutdown().await;
    let mut requeued = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let EngineEvent::Upserted(row) = event
            && row.status == DownloadStatus::Queued
        {
            requeued.push(row.id);
        }
    }
    requeued.sort_by_key(|id| id.0);
    assert_eq!(requeued, ids);
}

/// PE-04: a download sends an event when it becomes active, and another when the server's
/// name renames it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn events_follow_a_download_to_active_and_to_the_servers_name() {
    let setup = Setup::new().await;
    setup.server.serve(
        "/get",
        Resource::new(pattern(64 * KIB, 59))
            .content_disposition("attachment; filename=\"report.pdf\""),
    );
    let mut events = setup.engine.subscribe();
    let added = setup.add("/get", StartMode::Now).await;
    let seen: Vec<(DownloadStatus, String)> =
        upserts_until(&mut events, added.id, DownloadStatus::Completed)
            .await
            .into_iter()
            .map(|row| (row.status, row.file_name))
            .collect();
    let event = |status, name: &str| (status, name.to_owned());
    assert_eq!(seen[0], event(DownloadStatus::Queued, "get"), "{seen:?}");
    assert_eq!(seen[1], event(DownloadStatus::Active, "get"), "{seen:?}");
    assert!(
        seen.contains(&event(DownloadStatus::Active, "report.pdf")),
        "{seen:?}"
    );
    assert_eq!(
        seen.last(),
        Some(&event(DownloadStatus::Completed, "report.pdf"))
    );
}
