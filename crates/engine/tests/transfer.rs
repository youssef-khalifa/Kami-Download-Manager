//! Transfers against the local test server (plan T10 and T11): ranges, connections, resume,
//! retries, redirects, names, broken answers, free space and the finish pipeline.

mod support;

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use sluice_engine::platform::zone_stream;
use sluice_engine::store::{NewRow, Store};
use sluice_engine::transfer::{self, Ended, Live, Shared, TransferConfig};
use sluice_engine::{Download, EngineEvent, MediaConfig};
use sluice_protocol::{DownloadSource, DownloadStatus, ErrorCode, Settings, StartMode};
use tempfile::TempDir;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use support::{Fault, Resource, Server, pattern};

const KIB: usize = 1024;

/// Production rules at test speed and size.
fn fast() -> TransferConfig {
    TransferConfig {
        piece_min_bytes: 64 * 1024,
        piece_max_bytes: 256 * 1024,
        piece_target: Duration::from_millis(200),
        min_segment_bytes: 64 * 1024,
        ramp_interval: Duration::from_millis(20),
        checkpoint_interval: Duration::from_millis(100),
        stall_window: Duration::from_millis(300),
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

struct Harness {
    dir: TempDir,
    server: Server,
    store: Arc<Store>,
    shared: Arc<Shared>,
    /// What the transfers send the window; subscribe before the run.
    events: broadcast::Sender<EngineEvent>,
}

impl Harness {
    async fn new() -> Harness {
        Self::with_settings(Settings::default()).await
    }

    async fn with_settings(settings: Settings) -> Harness {
        Self::build(settings, fast()).await
    }

    async fn build(settings: Settings, config: TransferConfig) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("downloads")).unwrap();
        let store = Arc::new(Store::open(&dir.path().join("sluice.db")).unwrap());
        let (events, _) = broadcast::channel(256);
        let shared = Shared::new(
            Arc::clone(&store),
            events.clone(),
            config,
            MediaConfig::default(),
            &settings,
        )
        .unwrap();
        Harness {
            dir,
            server: Server::start().await,
            store,
            shared,
            events,
        }
    }

    /// A download of `target` on the test server, saved as `name`, which is locked so that
    /// only the naming tests see the server's name.
    fn row(&self, target: &str, name: &str) -> NewRow {
        NewRow {
            url: self.server.url(target),
            referrer: None,
            user_agent: None,
            file_name: name.to_owned(),
            save_dir: self
                .dir
                .path()
                .join("downloads")
                .to_str()
                .unwrap()
                .to_owned(),
            start: StartMode::Now,
            source: DownloadSource::Manual,
            browser: None,
            total_bytes: None,
            content_type: None,
            expected_sha256: None,
            name_locked: true,
            stream: None,
        }
    }

    /// Stores the row and makes it active, as the scheduler does before a transfer starts.
    fn add(&self, row: NewRow) -> Download {
        let download = self.store.insert_download(&row).unwrap();
        self.store
            .set_status(
                download.id.0,
                &[DownloadStatus::Queued],
                DownloadStatus::Active,
                None,
            )
            .unwrap()
            .unwrap()
    }

    async fn run(&self, download: Download) -> Ended {
        transfer::run(
            Arc::clone(&self.shared),
            download,
            Arc::new(Live::new()),
            CancellationToken::new(),
        )
        .await
    }

    /// Starts a transfer in the background, waits until `bytes` have arrived, and pauses it.
    async fn run_until(&self, download: Download, bytes: u64) -> Download {
        let live = Arc::new(Live::new());
        let cancel = CancellationToken::new();
        let running = tokio::spawn(transfer::run(
            Arc::clone(&self.shared),
            download,
            Arc::clone(&live),
            cancel.clone(),
        ));
        wait_until(|| live.received() >= bytes).await;
        cancel.cancel();
        match running.await.unwrap() {
            Ended::Stopped(download) => download,
            other => panic!("the transfer should stop when cancelled: {other:?}"),
        }
    }
}

async fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn completed(ended: Ended) -> Download {
    match ended {
        Ended::Completed(download) => download,
        other => panic!("the download should complete: {other:?}"),
    }
}

fn failed(ended: Ended) -> Download {
    match ended {
        Ended::Failed(download) => download,
        other => panic!("the download should fail: {other:?}"),
    }
}

fn code(download: &Download) -> ErrorCode {
    download
        .error
        .as_ref()
        .expect("a failed download says why")
        .code
}

fn range_start(range: &str) -> u64 {
    range
        .strip_prefix("bytes=")
        .and_then(|spec| spec.split('-').next())
        .and_then(|start| start.parse().ok())
        .unwrap_or_else(|| panic!("not a range: {range}"))
}

#[tokio::test]
async fn a_server_without_ranges_is_downloaded_on_one_connection() {
    let h = Harness::new().await;
    let body = pattern(300 * KIB, 1);
    h.server
        .serve("/a.bin", Resource::new(body.clone()).without_ranges());
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(!done.resumable);
    assert_eq!(
        h.server.requests_to("/a.bin").len(),
        1,
        "the opening answer carries the whole file"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn eight_connections_give_identical_bytes() {
    let h = Harness::new().await;
    let body = pattern(2048 * KIB, 2);
    h.server
        .serve("/a.bin", Resource::new(body.clone()).rate(1024 * 1024));
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(done.resumable);
    // Each connection has one request going at a time, so this counts connections in use.
    let most = h.server.max_in_flight();
    assert!((4..=8).contains(&most), "{most} requests at once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_download_resumes_where_it_stopped() {
    let h = Harness::new().await;
    let body = pattern(2048 * KIB, 3);
    h.server
        .serve("/a.bin", Resource::new(body.clone()).rate(256 * 1024));
    let paused = h
        .run_until(h.add(h.row("/a.bin", "a.bin")), 256 * 1024)
        .await;
    let saved = h.store.segments(paused.id.0).unwrap();
    assert!(!saved.is_empty(), "the stop saved the segment map");
    assert!(paused.received_bytes > 0);
    assert_eq!(
        paused.received_bytes,
        saved.iter().map(|segment| segment.received).sum::<u64>()
    );
    assert_eq!(
        fs::read(paused.part_path()).unwrap().len(),
        body.len(),
        "the part file keeps its size"
    );
    let before = h.server.log().len();

    h.server.set_rate("/a.bin", None);
    let done = completed(h.run(paused).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let resumed = h.server.log().split_off(before);
    assert!(!resumed.is_empty());
    for request in &resumed {
        assert_eq!(request.if_range.as_deref(), Some("\"v1\""), "{request:?}");
        let range = request.range.as_deref().expect("every request is ranged");
        assert_ne!(range_start(range), 0, "nothing starts over: {request:?}");
    }
    let positions: Vec<u64> = saved
        .iter()
        .map(|segment| segment.start + segment.received)
        .collect();
    let first = range_start(resumed[0].range.as_deref().unwrap());
    assert!(
        positions.contains(&first),
        "{first} is not a saved position ({positions:?})"
    );
}

#[tokio::test]
async fn a_dropped_connection_is_retried() {
    let h = Harness::new().await;
    let body = pattern(512 * KIB, 4);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault("/a.bin", Fault::DropAfter(10_000));
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(h.server.requests_to("/a.bin").len() >= 2);
}

#[tokio::test]
async fn a_503_with_retry_after_waits_at_least_that_long() {
    let h = Harness::new().await;
    let body = pattern(128 * KIB, 5);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault(
        "/a.bin",
        Fault::Status {
            status: 503,
            retry_after: Some("1".into()),
        },
    );
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let log = h.server.requests_to("/a.bin");
    assert_eq!(log[0].status, 503);
    let waited = log[1].at.duration_since(log[0].at);
    assert!(waited >= Duration::from_secs(1), "waited {waited:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_503_no_new_connection_opens_until_the_wait_is_over() {
    let settings = Settings {
        max_connections: 2,
        ..Settings::default()
    };
    let h = Harness::with_settings(settings).await;
    let body = pattern(1024 * KIB, 6);
    h.server
        .serve("/a.bin", Resource::new(body.clone()).rate(256 * 1024));
    // The first request opens the download; the second is the first added connection's.
    h.server.fault_nth(
        "/a.bin",
        2,
        Fault::Status {
            status: 503,
            retry_after: Some("1".into()),
        },
    );
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let busy = h.server.requests_to("/a.bin")[1].clone();
    assert_eq!(busy.status, 503);
    let answered = busy.finished.expect("the 503 was sent");
    assert_eq!(
        h.server
            .most_in_flight(answered..busy.at + Duration::from_millis(950)),
        1,
        "a second connection worked during the wait"
    );
    assert_eq!(
        h.server.most_in_flight(
            busy.at + Duration::from_millis(1100)..busy.at + Duration::from_millis(2000)
        ),
        2,
        "the second connection came back after the wait"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_that_changed_on_resume_starts_again_from_byte_0() {
    let h = Harness::new().await;
    h.server.serve(
        "/a.bin",
        Resource::new(pattern(1024 * KIB, 7)).rate(256 * 1024),
    );
    let paused = h
        .run_until(h.add(h.row("/a.bin", "a.bin")), 64 * 1024)
        .await;
    let new = pattern(700 * KIB, 70);
    h.server
        .serve("/a.bin", Resource::new(new.clone()).etag(Some("\"v2\"")));
    let done = completed(h.run(paused).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), new);
    assert_eq!(done.etag.as_deref(), Some("\"v2\""));
    assert_eq!(done.total_bytes, Some(new.len() as u64));
}

#[tokio::test]
async fn content_disposition_names_an_unlocked_download_only() {
    let h = Harness::new().await;
    h.server.serve(
        "/get",
        Resource::new(pattern(10 * KIB, 8))
            .content_disposition("attachment; filename=\"report.pdf\""),
    );
    let mut unlocked = h.row("/get?id=3", "get");
    unlocked.name_locked = false;
    let renamed = completed(h.run(h.add(unlocked)).await);
    assert_eq!(renamed.file_name, "report.pdf");
    assert!(renamed.target_path().exists());

    let kept = completed(h.run(h.add(h.row("/get?id=4", "mine.pdf"))).await);
    assert_eq!(kept.file_name, "mine.pdf");
    assert!(kept.target_path().exists());
}

#[tokio::test]
async fn a_redirect_is_followed_and_stored_as_the_final_address() {
    let h = Harness::new().await;
    let body = pattern(100 * KIB, 9);
    h.server
        .serve("/files/tool.zip", Resource::new(body.clone()));
    h.server.redirect("/latest", 302, "/files/tool.zip");
    let mut row = h.row("/latest", "latest");
    row.name_locked = false;
    let done = completed(h.run(h.add(row)).await);
    assert_eq!(
        done.final_url.as_deref(),
        Some(h.server.url("/files/tool.zip").as_str())
    );
    assert_eq!(done.file_name, "tool.zip", "named after the final address");
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
}

#[tokio::test]
async fn redirects_that_break_the_rules_fail_the_download() {
    let h = Harness::new().await;
    h.server.redirect("/ftp", 302, "ftp://example.org/a.bin");
    let ftp = failed(h.run(h.add(h.row("/ftp", "ftp.bin"))).await);
    assert_eq!(code(&ftp), ErrorCode::UnsupportedScheme);

    let with_login = format!("http://user:secret@{}/a.bin", h.server.host());
    h.server.redirect("/login", 302, &with_login);
    let login = failed(h.run(h.add(h.row("/login", "login.bin"))).await);
    assert_eq!(code(&login), ErrorCode::InvalidRequest);

    for hop in 0..11 {
        h.server
            .redirect(&format!("/r{hop}"), 302, &format!("/r{}", hop + 1));
    }
    h.server.serve("/r11", Resource::new(pattern(10, 10)));
    let eleven = failed(h.run(h.add(h.row("/r0", "r0.bin"))).await);
    assert_eq!(code(&eleven), ErrorCode::HttpStatus);
    completed(h.run(h.add(h.row("/r1", "r1.bin"))).await);
}

#[tokio::test]
async fn requests_carry_the_user_agent_and_referer_and_never_a_cookie() {
    let h = Harness::new().await;
    h.server
        .serve("/a.bin", Resource::new(pattern(100 * KIB, 11)));
    let referrer = h.server.url("/page?from=test");
    let mut row = h.row("/a.bin", "a.bin");
    row.user_agent = Some("Mozilla/5.0 (Sluice test)".into());
    row.referrer = Some(referrer.clone());
    completed(h.run(h.add(row)).await);
    for request in h.server.requests_to("/a.bin") {
        assert_eq!(
            request.user_agent.as_deref(),
            Some("Mozilla/5.0 (Sluice test)")
        );
        assert_eq!(request.referer.as_deref(), Some(referrer.as_str()));
        assert_eq!(request.cookie, None);
        assert_eq!(request.authorization, None);
        assert_eq!(request.accept_encoding.as_deref(), Some("identity"));
    }

    completed(h.run(h.add(h.row("/a.bin", "b.bin"))).await);
    let last = h.server.requests_to("/a.bin").pop().unwrap();
    assert!(
        last.user_agent.as_deref().unwrap().starts_with("Sluice/"),
        "{last:?}"
    );
    assert_eq!(last.referer, None);
}

#[tokio::test]
async fn a_stalled_connection_is_abandoned_and_retried() {
    let h = Harness::new().await;
    let body = pattern(256 * KIB, 12);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault("/a.bin", Fault::StallAfter(10_000));
    let started = Instant::now();
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    // At least one stall window, and long before the server would give up (60 s).
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(300), "{took:?}");
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(h.server.requests_to("/a.bin").len() >= 2);
}

#[tokio::test]
async fn a_lying_content_range_falls_back_to_one_connection() {
    let h = Harness::new().await;
    let body = pattern(300 * KIB, 13);
    h.server
        .serve("/a.bin", Resource::new(body.clone()).lying_about_ranges());
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(!done.resumable);
    let log = h.server.requests_to("/a.bin");
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log[0].range.is_some());
    assert_eq!(
        log[1].range, None,
        "the second request asks for the whole file"
    );
}

#[tokio::test]
async fn more_bytes_than_announced_fail_and_never_reach_the_disk() {
    let settings = Settings {
        max_connections: 1,
        ..Settings::default()
    };
    let h = Harness::with_settings(settings).await;
    let body = pattern(512 * KIB, 14);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault("/a.bin", Fault::Overrun(100));
    let download = failed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(code(&download), ErrorCode::HttpStatus);
    let part = fs::read(download.part_path()).unwrap();
    assert_eq!(&part[..64 * KIB], &body[..64 * KIB], "the announced bytes");
    assert!(
        part[64 * KIB..64 * KIB + 100].iter().all(|&byte| byte == 0),
        "the excess never reached the disk"
    );
}

#[tokio::test]
async fn too_little_free_space_fails_before_any_byte_is_written() {
    let h = Harness::new().await;
    h.server.serve("/huge.bin", Resource::zeros(1 << 50));
    let download = failed(h.run(h.add(h.row("/huge.bin", "huge.bin"))).await);
    let error = download.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::DiskFull);
    assert!(error.message.contains("free"), "{}", error.message);
    assert!(!download.part_path().exists());
}

#[tokio::test]
async fn an_empty_file_completes_with_0_bytes() {
    let h = Harness::new().await;
    h.server.serve("/empty.txt", Resource::new(Vec::new()));
    let done = completed(h.run(h.add(h.row("/empty.txt", "empty.txt"))).await);
    assert_eq!(done.total_bytes, Some(0));
    assert_eq!(done.received_bytes, 0);
    assert_eq!(fs::read(done.target_path()).unwrap(), b"");
}

/// Step 10 on the third rework, N7 at its edge: an empty body of unknown size ends with no
/// segment at all. Its last checkpoint stores the size 0 and no rows, and it completes.
#[tokio::test]
async fn an_empty_file_of_unknown_size_completes_with_0_bytes() {
    let h = Harness::new().await;
    h.server.serve(
        "/empty.txt",
        Resource::new(Vec::new()).without_ranges().without_length(),
    );
    let done = completed(h.run(h.add(h.row("/empty.txt", "empty.txt"))).await);
    assert_eq!(done.total_bytes, Some(0));
    assert_eq!(done.received_bytes, 0);
    assert_eq!(fs::read(done.target_path()).unwrap(), b"");
    assert!(!done.part_path().exists());
}

#[tokio::test]
async fn a_part_file_already_on_disk_is_left_alone() {
    let h = Harness::new().await;
    let body = pattern(100 * KIB, 15);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    let download = h.add(h.row("/a.bin", "a.bin"));
    let stranger = download.part_path();
    fs::write(&stranger, b"not ours").unwrap();
    let done = completed(h.run(download).await);
    assert_eq!(done.file_name, "a (1).bin");
    assert_eq!(fs::read(&stranger).unwrap(), b"not ours");
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
}

#[tokio::test]
async fn a_matching_checksum_completes_and_a_mismatch_keeps_the_part_file() {
    let h = Harness::new().await;
    let body = pattern(100 * KIB, 16);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    let mut good = h.row("/a.bin", "good.bin");
    good.expected_sha256 = Some(format!("{:x}", Sha256::digest(&body)));
    completed(h.run(h.add(good)).await);

    let mut bad = h.row("/a.bin", "bad.bin");
    bad.expected_sha256 = Some("0".repeat(64));
    let mismatch = failed(h.run(h.add(bad)).await);
    assert_eq!(code(&mismatch), ErrorCode::ChecksumMismatch);
    assert_eq!(fs::read(mismatch.part_path()).unwrap(), body);
    assert!(!mismatch.target_path().exists());
}

#[tokio::test]
async fn a_file_created_meanwhile_at_the_target_gets_the_next_free_name() {
    let h = Harness::new().await;
    let body = pattern(100 * KIB, 17);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    let download = h.add(h.row("/a.bin", "a.bin"));
    fs::write(download.target_path(), b"someone else's").unwrap();
    let done = completed(h.run(download.clone()).await);
    assert_eq!(done.file_name, "a (1).bin");
    assert_eq!(fs::read(download.target_path()).unwrap(), b"someone else's");
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
}

#[tokio::test]
async fn a_finished_file_is_marked_and_leaves_its_queue() {
    let h = Harness::new().await;
    h.server
        .serve("/a.bin", Resource::new(pattern(100 * KIB, 18)));
    let mut row = h.row("/a.bin", "a.bin");
    row.start = StartMode::Queue;
    let download = h.add(row);
    assert!(download.queue_id.is_some());
    let done = completed(h.run(download).await);
    assert_eq!(done.status, DownloadStatus::Completed);
    assert!(done.completed_at.is_some());
    assert_eq!(done.queue_id, None);
    assert!(!done.part_path().exists());
    let zone = fs::read_to_string(zone_stream(&done.target_path())).unwrap();
    assert!(zone.contains("ZoneId=3"), "{zone}");
    assert!(
        zone.contains(&format!("HostUrl={}", h.server.url("/a.bin"))),
        "{zone}"
    );
}

/// R8-1 (B6): on these servers only a 206's validators or type can tell that the file was
/// replaced by another of the same size, so they must be compared.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_changed_file_is_never_mixed_with_the_old_one() {
    let h = Harness::new().await;
    let size = 1024 * KIB;
    let no_validator = |resource: Resource| resource.etag(None).last_modified(None);
    let cases = [
        (
            "a server that ignores If-Range",
            Resource::new(pattern(size, 20)),
            pattern(size, 21),
            (|body| Resource::new(body).etag(Some("\"v2\"")).ignoring_if_range())
                as fn(Vec<u8>) -> Resource,
        ),
        (
            "a weak ETag only",
            no_validator(Resource::new(pattern(size, 22))).etag(Some("W/\"a1\"")),
            pattern(size, 23),
            |body| {
                Resource::new(body)
                    .etag(Some("W/\"b2\""))
                    .last_modified(None)
            },
        ),
        (
            "no validator, another type",
            no_validator(Resource::new(pattern(size, 24))).content_type(Some("application/zip")),
            pattern(size, 25),
            |body| {
                Resource::new(body)
                    .etag(None)
                    .last_modified(None)
                    .content_type(Some("text/html"))
            },
        ),
    ];
    for (n, (case, old, new_body, new)) in cases.into_iter().enumerate() {
        let path = format!("/c{n}.bin");
        h.server.serve(&path, old.rate(256 * 1024));
        let paused = h
            .run_until(h.add(h.row(&path, &format!("c{n}.bin"))), 64 * 1024)
            .await;
        h.server.serve(&path, new(new_body.clone()));
        let done = completed(h.run(paused).await);
        assert!(
            fs::read(done.target_path()).unwrap() == new_body,
            "{case}: the file is not the new one"
        );
    }
}

/// R8-3 (B10, Q11): a split is stored at once, not at the next periodic checkpoint.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_split_is_checkpointed_at_once() {
    let config = TransferConfig {
        checkpoint_interval: Duration::from_secs(600),
        ..fast()
    };
    // 8 s for the whole file, so only a split can store two rows before the end.
    let settings = Settings {
        speed_limit_bps: 256 * 1024,
        ..Settings::default()
    };
    let h = Harness::build(settings, config).await;
    let size = 2048 * KIB;
    h.server.serve("/a.bin", Resource::new(pattern(size, 28)));
    let download = h.add(h.row("/a.bin", "a.bin"));
    let id = download.id.0;
    let cancel = CancellationToken::new();
    let running = tokio::spawn(transfer::run(
        Arc::clone(&h.shared),
        download,
        Arc::new(Live::new()),
        cancel.clone(),
    ));
    wait_until(|| h.store.segments(id).unwrap().len() >= 2).await;
    let stored: u64 = h
        .store
        .segments(id)
        .unwrap()
        .iter()
        .map(|row| row.received)
        .sum();
    assert!(
        stored < size as u64,
        "the rows came from the final checkpoint, not from a split"
    );
    cancel.cancel();
    running.await.unwrap();
}

/// R8-9: a quit during the antivirus scan leaves the file renamed, every byte stored, and the
/// row active (then paused by Q14). The next start finishes it instead of downloading a second
/// copy as `a (1).bin`.
#[tokio::test]
async fn a_file_renamed_before_a_quit_is_finished_not_downloaded_again() {
    let h = Harness::new().await;
    let body = pattern(200 * KIB, 29);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    let download = h.add(h.row("/a.bin", "a.bin"));
    let total = body.len() as u64;
    let every_byte = [sluice_engine::SegmentRow {
        idx: 0,
        start: 0,
        end: Some(total),
        received: total,
    }];
    let answer = sluice_engine::FirstAnswer {
        final_url: Some(h.server.url("/a.bin")),
        total_bytes: Some(total),
        resumable: true,
        etag: Some("\"v1\"".into()),
        ..Default::default()
    };
    let download = h
        .store
        .record_first_answer(download.id.0, &answer, &every_byte)
        .unwrap();
    // Where the rename left it; no part file any more.
    fs::write(download.target_path(), &body).unwrap();

    let done = completed(h.run(download).await);
    assert_eq!(done.file_name, "a.bin", "no second copy");
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(
        h.server.requests_to("/a.bin").is_empty(),
        "nothing downloaded again"
    );
    let zone = fs::read_to_string(zone_stream(&done.target_path())).unwrap();
    assert!(zone.contains("ZoneId=3"), "{zone}");

    // Not when the file there is another size: that file is not ours, so it is left alone.
    let other = h.add(h.row("/a.bin", "b.bin"));
    let other = h
        .store
        .record_first_answer(other.id.0, &answer, &every_byte)
        .unwrap();
    fs::write(other.target_path(), b"someone else's").unwrap();
    let again = completed(h.run(other.clone()).await);
    assert_eq!(again.file_name, "b (1).bin");
    assert_eq!(fs::read(other.target_path()).unwrap(), b"someone else's");
    assert_eq!(fs::read(again.target_path()).unwrap(), body);
}

/// Step 8 re-review N4a: R8-9 for an empty file, which has no segment rows and no bytes. A quit
/// during its scan must not leave a second empty file.
#[tokio::test]
async fn an_empty_file_renamed_before_a_quit_is_finished_not_downloaded_again() {
    let h = Harness::new().await;
    h.server.serve("/empty.txt", Resource::new(Vec::new()));
    let download = h.add(h.row("/empty.txt", "empty.txt"));
    let answer = sluice_engine::FirstAnswer {
        final_url: Some(h.server.url("/empty.txt")),
        total_bytes: Some(0),
        resumable: false,
        etag: Some("\"v1\"".into()),
        ..Default::default()
    };
    let download = h
        .store
        .record_first_answer(download.id.0, &answer, &[])
        .unwrap();
    // Where the rename left it; no part file any more.
    fs::write(download.target_path(), b"").unwrap();

    let done = completed(h.run(download).await);
    assert_eq!(done.file_name, "empty.txt", "no second copy");
    assert!(
        h.server.requests_to("/empty.txt").is_empty(),
        "nothing downloaded again"
    );
}

/// Step 8 re-review N4b: R8-9 for a file of unknown size. Its last checkpoint stored the size
/// learnt at the end of the body with the closed segment, before the rename (N7). Then the
/// part file is gone and the target holds exactly that many bytes.
#[tokio::test]
async fn a_file_of_unknown_size_renamed_before_a_quit_is_finished_not_downloaded_again() {
    let h = Harness::new().await;
    let body = pattern(200 * KIB, 63);
    h.server.serve(
        "/a.bin",
        Resource::new(body.clone())
            .without_ranges()
            .without_length(),
    );
    let download = h.add(h.row("/a.bin", "a.bin"));
    let size = body.len() as u64;
    let open = [sluice_engine::SegmentRow {
        idx: 0,
        start: 0,
        end: None,
        received: 0,
    }];
    let answer = sluice_engine::FirstAnswer {
        final_url: Some(h.server.url("/a.bin")),
        total_bytes: None,
        resumable: false,
        ..Default::default()
    };
    let id = download.id.0;
    h.store.record_first_answer(id, &answer, &open).unwrap();
    let closed = [sluice_engine::SegmentRow {
        end: Some(size),
        received: size,
        ..open[0]
    }];
    let download = h.store.checkpoint(id, &closed, 0, Some(size)).unwrap();
    assert_eq!(download.received_bytes, size);
    fs::write(download.target_path(), &body).unwrap();

    let done = completed(h.run(download).await);
    assert_eq!(done.file_name, "a.bin", "no second copy");
    assert_eq!(done.total_bytes, Some(size));
    assert!(
        h.server.requests_to("/a.bin").is_empty(),
        "nothing downloaded again"
    );
}

/// Step 8, third review N7: the last checkpoint of a download of unknown size stores the size
/// learnt at the end of the body before the file is renamed and completed. The row it sends
/// is still `active` and already has its size.
#[tokio::test]
async fn the_size_learnt_at_the_end_of_the_body_is_stored_before_the_rename() {
    let h = Harness::new().await;
    let body = pattern(200 * KIB, 72);
    h.server.serve(
        "/a.bin",
        Resource::new(body.clone())
            .without_ranges()
            .without_length(),
    );
    let mut events = h.events.subscribe();
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    let size = body.len() as u64;
    assert_eq!(done.total_bytes, Some(size));
    let mut rows = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let EngineEvent::Upserted(row) = event {
            rows.push(row);
        }
    }
    let last_active = rows
        .iter()
        .rev()
        .find(|row| row.status == DownloadStatus::Active)
        .expect("rows sent while active");
    assert_eq!(last_active.total_bytes, Some(size), "{rows:?}");
}

/// Step 8, third review N7: a pause of a download of unknown size stores the same open row a
/// finished body does. Someone renames the part file to the final name, to look at the part
/// downloaded so far. The next start must not take that prefix for the finished file: it
/// downloads the file again beside it, and the renamed prefix stays as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_part_file_of_unknown_size_renamed_to_the_final_name_is_not_completed() {
    let h = Harness::new().await;
    let body = pattern(1024 * KIB, 71);
    h.server.serve(
        "/a.bin",
        Resource::new(body.clone())
            .without_ranges()
            .without_length()
            .rate(256 * 1024),
    );
    let paused = h
        .run_until(h.add(h.row("/a.bin", "a.bin")), 64 * 1024)
        .await;
    let kept = paused.received_bytes;
    assert!(kept > 0 && kept < body.len() as u64, "{kept} bytes kept");
    assert_eq!(fs::metadata(paused.part_path()).unwrap().len(), kept);
    fs::rename(paused.part_path(), paused.target_path()).unwrap();
    h.server.set_rate("/a.bin", None);

    let done = completed(h.run(paused.clone()).await);
    assert_eq!(
        fs::read(done.target_path()).unwrap(),
        body,
        "the whole file"
    );
    assert_eq!(done.file_name, "a (1).bin", "beside the renamed prefix");
    assert_eq!(h.server.requests_to("/a.bin").len(), 2, "downloaded again");
    let prefix = fs::read(paused.target_path()).unwrap();
    assert_eq!(prefix.as_slice(), &body[..prefix.len()], "left as it was");
}

/// Step 8 re-review P3: when the first answer cannot be stored (Q16), the part file just made
/// for it goes too. Otherwise the next start would take it for someone else's file and move
/// to `a (1).bin`, leaving it behind. Here the row is removed while the opening request waits
/// for its headers.
#[tokio::test]
async fn a_first_answer_that_cannot_be_stored_leaves_no_part_file() {
    let h = Harness::new().await;
    h.server
        .serve("/a.bin", Resource::new(pattern(200 * KIB, 67)));
    // The first request never answers, so the row can go before the retry's answer is stored.
    h.server.fault_nth("/a.bin", 1, Fault::Silent);
    let download = h.add(h.row("/a.bin", "a.bin"));
    let part = download.part_path();
    let running = tokio::spawn(transfer::run(
        Arc::clone(&h.shared),
        download.clone(),
        Arc::new(Live::new()),
        CancellationToken::new(),
    ));
    wait_until(|| !h.server.requests_to("/a.bin").is_empty()).await;
    assert!(h.store.delete_download(download.id.0).unwrap());
    let ended = running.await.unwrap();
    assert!(matches!(ended, Ended::Failed(_)), "{ended:?}");
    assert_eq!(
        h.server.requests_to("/a.bin").len(),
        2,
        "the retry was answered"
    );
    assert!(!part.exists(), "the part file was left behind");
}

/// Step 8 re-review P4: a download without ranges whose every byte is stored, still in its
/// part file (a quit between the last checkpoint and the rename), is finished from the part
/// file instead of downloaded again from byte 0.
#[tokio::test]
async fn a_download_without_ranges_stored_whole_is_finished_from_its_part_file() {
    let h = Harness::new().await;
    let body = pattern(200 * KIB, 68);
    h.server
        .serve("/a.bin", Resource::new(body.clone()).without_ranges());
    let download = h.add(h.row("/a.bin", "a.bin"));
    let total = body.len() as u64;
    let every_byte = [sluice_engine::SegmentRow {
        idx: 0,
        start: 0,
        end: Some(total),
        received: total,
    }];
    let answer = sluice_engine::FirstAnswer {
        final_url: Some(h.server.url("/a.bin")),
        total_bytes: Some(total),
        resumable: false,
        ..Default::default()
    };
    let download = h
        .store
        .record_first_answer(download.id.0, &answer, &every_byte)
        .unwrap();
    fs::write(download.part_path(), &body).unwrap();

    let done = completed(h.run(download).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(!done.part_path().exists());
    assert!(
        h.server.requests_to("/a.bin").is_empty(),
        "nothing downloaded again"
    );
}

/// Step 8 third review P6: a download finished from its part file, as P4 finishes every whole
/// one without ranges, is marked with the address its bytes came from: the stored final
/// address after redirects, not the address it was added with. Strict, like the other zone
/// tests, so it holds only where Windows marks 127.0.0.1 as the Internet.
#[tokio::test]
async fn a_download_finished_from_its_part_file_is_marked_with_its_final_address() {
    let h = Harness::new().await;
    let body = pattern(200 * KIB, 75);
    h.server
        .serve("/files/a.bin", Resource::new(body.clone()).without_ranges());
    h.server.redirect("/latest", 302, "/files/a.bin");
    let download = h.add(h.row("/latest", "a.bin"));
    let total = body.len() as u64;
    let every_byte = [sluice_engine::SegmentRow {
        idx: 0,
        start: 0,
        end: Some(total),
        received: total,
    }];
    let answer = sluice_engine::FirstAnswer {
        final_url: Some(h.server.url("/files/a.bin")),
        total_bytes: Some(total),
        resumable: false,
        ..Default::default()
    };
    let download = h
        .store
        .record_first_answer(download.id.0, &answer, &every_byte)
        .unwrap();
    fs::write(download.part_path(), &body).unwrap();

    let done = completed(h.run(download).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(
        h.server.requests_to("/latest").is_empty()
            && h.server.requests_to("/files/a.bin").is_empty(),
        "nothing downloaded again"
    );
    let zone = fs::read_to_string(zone_stream(&done.target_path())).unwrap();
    assert!(zone.contains("ZoneId=3"), "{zone}");
    assert!(
        zone.contains(&format!("HostUrl={}", h.server.url("/files/a.bin"))),
        "{zone}"
    );
}

/// Step 9 again V9-1: R8-9's finish checks `expected_sha256` again. An antivirus that rewrote
/// the file in place, at the same size, during the scan the quit cut short leaves other bytes.
/// The download then fails `checksum_mismatch` instead of completing them. It is still marked
/// as Windows marks a file from that address. Step 8 fourth review N9: the file stays where it
/// is. Its bytes were checked before the rename, so it is no longer what Sluice wrote, and
/// Sluice never moves or deletes a file that may not be its own (R3).
#[tokio::test]
async fn a_file_in_place_that_fails_its_checksum_is_not_completed() {
    let h = Harness::new().await;
    let body = pattern(200 * KIB, 69);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    let mut row = h.row("/a.bin", "a.bin");
    row.expected_sha256 = Some(format!("{:x}", Sha256::digest(&body)));
    let download = h.add(row);
    let total = body.len() as u64;
    let every_byte = [sluice_engine::SegmentRow {
        idx: 0,
        start: 0,
        end: Some(total),
        received: total,
    }];
    let answer = sluice_engine::FirstAnswer {
        final_url: Some(h.server.url("/a.bin")),
        total_bytes: Some(total),
        resumable: true,
        etag: Some("\"v1\"".into()),
        ..Default::default()
    };
    let download = h
        .store
        .record_first_answer(download.id.0, &answer, &every_byte)
        .unwrap();
    let rewritten = pattern(200 * KIB, 70);
    fs::write(download.target_path(), &rewritten).unwrap();

    let refused = failed(h.run(download).await);
    assert_eq!(code(&refused), ErrorCode::ChecksumMismatch);
    assert!(
        h.server.requests_to("/a.bin").is_empty(),
        "nothing downloaded"
    );
    assert!(
        fs::read(refused.target_path()).is_ok_and(|bytes| bytes == rewritten),
        "the file that failed its checksum was moved, changed or deleted"
    );
    assert!(!refused.part_path().exists());
    let control = h.dir.path().join("control.bin");
    fs::write(&control, b"x").unwrap();
    sluice_engine::platform::attachment_save(&control, &h.server.url("/a.bin"), None).unwrap();
    assert_eq!(
        fs::read_to_string(zone_stream(&refused.target_path())).ok(),
        fs::read_to_string(zone_stream(&control)).ok(),
        "marked as Windows marks a file from that address"
    );
}

/// A file in place that cannot be read, because another program holds it sharing only delete,
/// fails `io` and stays under its final name, so the next start checks it again and completes
/// it.
#[tokio::test]
async fn a_file_in_place_that_cannot_be_read_stays_in_place() {
    use std::os::windows::fs::OpenOptionsExt;
    let h = Harness::new().await;
    let body = pattern(64 * KIB, 74);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    let mut row = h.row("/a.bin", "a.bin");
    row.expected_sha256 = Some(format!("{:x}", Sha256::digest(&body)));
    let download = h.add(row);
    let total = body.len() as u64;
    let every_byte = [sluice_engine::SegmentRow {
        idx: 0,
        start: 0,
        end: Some(total),
        received: total,
    }];
    let answer = sluice_engine::FirstAnswer {
        final_url: Some(h.server.url("/a.bin")),
        total_bytes: Some(total),
        resumable: true,
        ..Default::default()
    };
    let download = h
        .store
        .record_first_answer(download.id.0, &answer, &every_byte)
        .unwrap();
    fs::write(download.target_path(), &body).unwrap();
    // FILE_SHARE_DELETE alone: the file cannot be read, but it could be moved.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(4)
        .open(download.target_path())
        .unwrap();

    let refused = failed(h.run(download).await);
    drop(held);
    assert_eq!(code(&refused), ErrorCode::Io);
    assert_eq!(fs::read(refused.target_path()).unwrap(), body);
    assert!(!refused.part_path().exists());

    let again = h
        .store
        .set_status(
            refused.id.0,
            &[DownloadStatus::Failed],
            DownloadStatus::Active,
            None,
        )
        .unwrap()
        .unwrap();
    let done = completed(h.run(again).await);
    assert_eq!(done.file_name, "a.bin");
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(
        h.server.requests_to("/a.bin").is_empty(),
        "nothing downloaded"
    );
}

// Step 10, every scenario: the ids (H-03, RD-01, ...) are the rows of the scenario map in the
// plan, "Step 10, continued — every scenario".

fn one_connection() -> Settings {
    Settings {
        max_connections: 1,
        ..Settings::default()
    }
}

fn status(status: u16) -> Fault {
    Fault::Status {
        status,
        retry_after: None,
    }
}

/// Where each logged request's range starts.
fn starts(log: &[support::Logged]) -> Vec<u64> {
    log.iter()
        .map(|request| range_start(request.range.as_deref().expect("a ranged request")))
        .collect()
}

/// H-03: a later 206 for another size is another file, even when its ETag and date still
/// match: the download starts again from byte 0 and never mixes the two.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_later_206_with_another_total_starts_again_from_byte_0() {
    let h = Harness::new().await;
    h.server.serve(
        "/a.bin",
        Resource::new(pattern(1024 * KIB, 30)).rate(256 * 1024),
    );
    let paused = h
        .run_until(h.add(h.row("/a.bin", "a.bin")), 64 * 1024)
        .await;
    // The same ETag and date, so `If-Range` matches and the server answers 206.
    let new = pattern(900 * KIB, 31);
    h.server.serve("/a.bin", Resource::new(new.clone()));
    let before = h.server.log().len();
    let done = completed(h.run(paused).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), new);
    assert_eq!(done.total_bytes, Some(new.len() as u64));
    let resumed = h.server.log().split_off(before);
    assert_eq!(resumed[0].status, 206, "{:?}", resumed[0]);
    assert!(
        starts(&resumed[1..]).contains(&0),
        "a request starts again at byte 0: {resumed:?}"
    );
}

/// H-03: a later 206 for other bytes than asked is retried; the bytes already in stay and
/// nothing starts over.
#[tokio::test]
async fn a_one_off_wrong_range_is_asked_for_again_and_the_progress_kept() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(512 * KIB, 32);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    // Request 1 opens the download; request 2 asks for the next piece.
    h.server.fault_nth("/a.bin", 2, Fault::WrongRange);
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let starts = starts(&h.server.requests_to("/a.bin"));
    assert_eq!(starts[1], starts[2], "the same piece again: {starts:?}");
    assert!(
        starts[1..].iter().all(|&start| start > 0),
        "nothing starts over: {starts:?}"
    );
}

/// H-07: an opening 416 without `bytes */0` says nothing about the size, so ranges cannot be
/// trusted: the download goes on one connection, without `Range`.
#[tokio::test]
async fn an_opening_416_that_is_not_an_empty_file_goes_to_one_connection() {
    let h = Harness::new().await;
    let body = pattern(300 * KIB, 33);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault_nth("/a.bin", 1, status(416));
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(!done.resumable);
    let log = h.server.requests_to("/a.bin");
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(log[0].status, 416);
    assert_eq!(log[1].range, None, "the whole file, on one connection");
}

/// H-08: a 416 to a later piece means the file is shorter now: start again from byte 0.
#[tokio::test]
async fn a_later_416_starts_again_from_byte_0() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(512 * KIB, 34);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault_nth("/a.bin", 2, status(416));
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let log = h.server.requests_to("/a.bin");
    assert_eq!(log[1].status, 416);
    assert_eq!(starts(&log[2..3]), [0], "{log:?}");
    assert_eq!(log[2].if_range, None, "a fresh start, not a resume");
}

/// H-09: temporary statuses are retried, on the opening request and on a later piece.
#[tokio::test]
async fn temporary_statuses_are_retried_on_the_opening_and_a_later_request() {
    let h = Harness::with_settings(one_connection()).await;
    for code in [408, 429, 500, 502, 504] {
        let path = format!("/s{code}.bin");
        let body = pattern(256 * KIB, u64::from(code));
        h.server.serve(&path, Resource::new(body.clone()));
        for n in [1, 3] {
            h.server.fault_nth(&path, n, status(code));
        }
        let done = completed(h.run(h.add(h.row(&path, &format!("s{code}.bin")))).await);
        assert_eq!(fs::read(done.target_path()).unwrap(), body, "{code}");
        let answered: Vec<u16> = h
            .server
            .requests_to(&path)
            .iter()
            .map(|request| request.status)
            .collect();
        assert_eq!(
            answered.iter().filter(|&&status| status == code).count(),
            2,
            "{code}: {answered:?}"
        );
    }
}

/// H-12: statuses that will not change fail at once with `http_status` naming the status,
/// with nothing written: 403, 404, 410, a redirect without `Location`, and 304.
#[tokio::test]
async fn final_statuses_fail_at_once_with_http_status() {
    let h = Harness::new().await;
    for code in [403, 404, 410, 301, 302, 303, 307, 308, 304] {
        let path = format!("/s{code}.bin");
        h.server.serve(&path, Resource::new(pattern(64 * KIB, 35)));
        h.server.fault(&path, status(code));
        let download = failed(h.run(h.add(h.row(&path, &format!("s{code}.bin")))).await);
        let error = download.error.clone().unwrap();
        assert_eq!(error.code, ErrorCode::HttpStatus, "{code}");
        assert!(
            error.message.contains(&code.to_string()),
            "{code}: {}",
            error.message
        );
        assert_eq!(h.server.requests_to(&path).len(), 1, "{code}: no retry");
        assert!(!download.part_path().exists(), "{code}: nothing written");
    }
}

/// H-12: a final status on a later piece fails the download; the bytes already in stay, and
/// the next start continues from them.
#[tokio::test]
async fn a_404_on_a_later_piece_fails_keeps_the_progress_and_resumes_from_it() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(512 * KIB, 36);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault_nth("/a.bin", 3, status(404));
    let download = failed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(code(&download), ErrorCode::HttpStatus);
    let id = download.id.0;
    let kept = h.store.get_download(id).unwrap().unwrap().received_bytes;
    assert!(kept >= 64 * 1024, "{kept} bytes kept");
    let segments: u64 = h
        .store
        .segments(id)
        .unwrap()
        .iter()
        .map(|row| row.received)
        .sum();
    assert_eq!(kept, segments);
    let part = fs::read(download.part_path()).unwrap();
    let kept_len = usize::try_from(kept).unwrap();
    assert_eq!(&part[..kept_len], &body[..kept_len]);

    // As `start_download` does for a failed download.
    let again = h
        .store
        .set_status(id, &[DownloadStatus::Failed], DownloadStatus::Active, None)
        .unwrap()
        .unwrap();
    let before = h.server.log().len();
    let done = completed(h.run(again).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert_eq!(starts(&h.server.log()[before..before + 1]), [kept]);
}

/// H-14: a TLS failure is a network failure: retried, then the download fails with `network`.
#[tokio::test]
async fn a_tls_failure_is_retried_as_a_network_failure() {
    let h = Harness::new().await;
    h.server
        .serve("/a.bin", Resource::new(pattern(64 * KIB, 37)));
    // The test server speaks plain HTTP, so every TLS handshake with it fails.
    let mut row = h.row("/a.bin", "a.bin");
    row.url = row.url.replacen("http://", "https://", 1);
    let download = failed(h.run(h.add(row)).await);
    let error = download.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::Network);
    assert!(error.message.ends_with("(4 attempts)"), "{}", error.message);
    assert!(h.server.requests_to("/a.bin").is_empty());
}

/// H-15: an answer that never starts is given up after `stall_window` and retried, on the
/// opening request and on a later piece.
#[tokio::test]
async fn headers_that_never_come_are_retried_after_the_stall_window() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(256 * KIB, 38);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault_nth("/a.bin", 1, Fault::Silent);
    h.server.fault_nth("/a.bin", 3, Fault::Silent);
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let log = h.server.requests_to("/a.bin");
    // The engine starts the window before it connects, and the server logs a request only
    // once it has read it. Under load the silent request can reach the server tens of
    // milliseconds late, so the gap seen here can fall short of the window by that much
    // (299.4 ms was seen once, with the timer itself never early). A retry that skipped the
    // window would come after the back-off alone, at most 100 ms here.
    let (window, delivery) = (Duration::from_millis(300), Duration::from_millis(50));
    for silent in [0, 2] {
        let waited = log[silent + 1].at.duration_since(log[silent].at);
        assert!(
            (window - delivery..Duration::from_secs(5)).contains(&waited),
            "after request {}: {waited:?}",
            silent + 1
        );
    }
}

/// H-17: a body without `Content-Length` ends when the server closes the connection, and the
/// size is known once it has.
#[tokio::test]
async fn a_body_without_a_length_is_complete_when_the_connection_closes() {
    let h = Harness::new().await;
    let body = pattern(300 * KIB, 39);
    h.server.serve(
        "/a.bin",
        Resource::new(body.clone())
            .without_ranges()
            .without_length(),
    );
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(!done.resumable);
    assert_eq!(done.received_bytes, body.len() as u64);
    assert_eq!(done.total_bytes, Some(body.len() as u64));
}

/// H-17: without ranges or a size, the bytes of a pause cannot be continued: the next start
/// downloads from byte 0 again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_paused_download_without_ranges_or_a_size_starts_again_from_byte_0() {
    let h = Harness::new().await;
    let body = pattern(1024 * KIB, 40);
    h.server.serve(
        "/a.bin",
        Resource::new(body.clone())
            .without_ranges()
            .without_length()
            .rate(256 * 1024),
    );
    let paused = h
        .run_until(h.add(h.row("/a.bin", "a.bin")), 64 * 1024)
        .await;
    assert!(!paused.resumable);
    h.server.set_rate("/a.bin", None);
    let done = completed(h.run(paused).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let log = h.server.requests_to("/a.bin");
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(log[1].if_range, None, "a fresh start, not a resume");
}

/// RD-01: every redirect status is followed.
#[tokio::test]
async fn every_redirect_status_is_followed() {
    let h = Harness::new().await;
    let body = pattern(64 * KIB, 41);
    h.server.serve("/files/a.bin", Resource::new(body.clone()));
    for code in [301, 302, 303, 307, 308] {
        let path = format!("/r{code}");
        h.server.redirect(&path, code, "/files/a.bin");
        let done = completed(h.run(h.add(h.row(&path, &format!("r{code}.bin")))).await);
        assert_eq!(fs::read(done.target_path()).unwrap(), body, "{code}");
        assert_eq!(
            done.final_url.as_deref(),
            Some(h.server.url("/files/a.bin").as_str()),
            "{code}"
        );
    }
}

/// RD-03: a redirect to an address over 8,192 bytes fails as adding that address would, and is
/// never requested.
#[tokio::test]
async fn a_redirect_to_an_overlong_address_fails_without_following_it() {
    let h = Harness::new().await;
    h.server
        .redirect("/go", 302, &format!("/{}", "a".repeat(8192)));
    let download = failed(h.run(h.add(h.row("/go", "go.bin"))).await);
    let error = download.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::TooLarge);
    assert_eq!(
        error.field, None,
        "about the redirect, not a field of the request"
    );
    assert_eq!(h.server.log().len(), 1, "only the redirect was requested");
}

/// RD-04, RD-06: a resume begins again at the added address, so a redirect signed per request
/// is a fresh one, and every hop carries `Range`; a resume's hops also carry `If-Range`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resume_begins_at_the_added_address_and_every_hop_carries_range_and_if_range() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(1024 * KIB, 42);
    h.server
        .serve("/files/a.bin", Resource::new(body.clone()).rate(256 * 1024));
    h.server.redirect("/go", 302, "/files/a.bin");
    let paused = h.run_until(h.add(h.row("/go", "a.bin")), 64 * 1024).await;
    let opening = h.server.log();
    assert_eq!(opening[0].target, "/go");
    assert!(
        opening[..2].iter().all(|hop| hop.range.is_some()),
        "{opening:?}"
    );

    h.server.set_rate("/files/a.bin", None);
    let before = h.server.log().len();
    let done = completed(h.run(paused).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let resumed = h.server.log().split_off(before);
    assert_eq!(resumed[0].target, "/go", "{resumed:?}");
    assert_eq!(resumed[1].target, "/files/a.bin", "{resumed:?}");
    for hop in &resumed[..2] {
        assert!(hop.range.is_some(), "{hop:?}");
        assert_eq!(hop.if_range.as_deref(), Some("\"v1\""), "{hop:?}");
    }
}

/// Step 8 re-review P1: a signed address that a redirect gave can expire during a long
/// download. A later piece refused there with 401, 403 or 410 ends the session, and the next
/// session resumes from the added address with a fresh redirect, keeping every byte. When the
/// fresh redirect is refused too, the download fails: one refresh, no loop.
#[tokio::test]
async fn an_expired_redirect_target_is_asked_for_again_through_the_added_address() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(512 * KIB, 66);
    h.server.serve("/files/a.bin", Resource::new(body.clone()));
    h.server.redirect("/go", 302, "/files/a.bin");
    // The second request to the file asks for a later piece; its signature has expired.
    h.server.fault_nth("/files/a.bin", 2, status(403));
    let done = completed(h.run(h.add(h.row("/go", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let log = h.server.log();
    let targets: Vec<&str> = log.iter().map(|request| request.target.as_str()).collect();
    assert_eq!(
        targets[..5],
        ["/go", "/files/a.bin", "/files/a.bin", "/go", "/files/a.bin"],
        "{targets:?}"
    );
    for hop in &log[3..5] {
        let start = range_start(hop.range.as_deref().expect("a ranged request"));
        assert!(start > 0, "the bytes were kept: {hop:?}");
        assert_eq!(hop.if_range.as_deref(), Some("\"v1\""), "{hop:?}");
    }

    h.server.serve("/files/b.bin", Resource::new(body.clone()));
    h.server.redirect("/go-b", 302, "/files/b.bin");
    h.server.fault_nth("/files/b.bin", 2, status(403));
    h.server.fault_nth("/files/b.bin", 3, status(403));
    let refused = failed(h.run(h.add(h.row("/go-b", "b.bin"))).await);
    assert_eq!(
        refused.error.clone().unwrap().message,
        "The server answered 403 Forbidden"
    );
    assert_eq!(h.server.requests_to("/go-b").len(), 2, "one refresh");
}

/// Step 10 (P1): an expired signature can also be answered with 401 or 410. Each is asked
/// for again through the added address, keeping the bytes, and the download completes.
#[tokio::test]
async fn a_401_or_410_from_an_expired_redirect_target_is_refreshed_too() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(512 * KIB, 67);
    for refusal in [401, 410] {
        let (file, go) = (format!("/files/r{refusal}.bin"), format!("/go-{refusal}"));
        h.server.serve(&file, Resource::new(body.clone()));
        h.server.redirect(&go, 302, &file);
        h.server.fault_nth(&file, 2, status(refusal));
        let done = completed(h.run(h.add(h.row(&go, &format!("r{refusal}.bin")))).await);
        assert_eq!(fs::read(done.target_path()).unwrap(), body, "{refusal}");
        assert_eq!(h.server.requests_to(&go).len(), 2, "{refusal}: one refresh");
        let after = &h.server.requests_to(&file)[2];
        let start = range_start(after.range.as_deref().expect("a ranged request"));
        assert!(start > 0, "{refusal}: the bytes were kept: {after:?}");
    }
}

/// Step 10 (P1): without a redirect, a fresh request would meet the same refusal. A later
/// piece refused with 401, 403 or 410 at the added address fails at once, with no refresh,
/// and the bytes already in stay.
#[tokio::test]
async fn a_later_piece_refused_at_the_added_address_fails_without_a_refresh() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(512 * KIB, 68);
    for refusal in [401, 403, 410] {
        let path = format!("/n{refusal}.bin");
        h.server.serve(&path, Resource::new(body.clone()));
        h.server.fault_nth(&path, 2, status(refusal));
        let download = failed(h.run(h.add(h.row(&path, &format!("n{refusal}.bin")))).await);
        let error = download.error.clone().unwrap();
        assert_eq!(error.code, ErrorCode::HttpStatus, "{refusal}");
        assert!(
            error.message.contains(&refusal.to_string()),
            "{refusal}: {}",
            error.message
        );
        assert_eq!(
            h.server.requests_to(&path).len(),
            2,
            "{refusal}: no refresh, no retry"
        );
        let kept = h.store.get_download(download.id.0).unwrap().unwrap();
        assert!(
            kept.received_bytes > 0,
            "{refusal}: the bytes already in stay"
        );
        assert!(
            download.part_path().exists(),
            "{refusal}: the part file stays"
        );
    }
}

/// RD-06: a restart from byte 0 begins again at the added address, not at the last one.
#[tokio::test]
async fn a_restart_from_byte_0_begins_again_at_the_added_address() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(512 * KIB, 43);
    h.server.serve("/files/a.bin", Resource::new(body.clone()));
    h.server.redirect("/go", 302, "/files/a.bin");
    // The second request to the file asks for a later piece; a 416 there restarts.
    h.server.fault_nth("/files/a.bin", 2, status(416));
    let done = completed(h.run(h.add(h.row("/go", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let log = h.server.log();
    let targets: Vec<&str> = log.iter().map(|request| request.target.as_str()).collect();
    assert_eq!(
        targets[..5],
        ["/go", "/files/a.bin", "/files/a.bin", "/go", "/files/a.bin"],
        "{targets:?}"
    );
}

/// RL-02: a download out of attempts fails with the last failure's code: here a status that
/// came after a network failure.
#[tokio::test]
async fn running_out_of_attempts_fails_with_the_last_failures_code() {
    let h = Harness::new().await;
    h.server
        .serve("/a.bin", Resource::new(pattern(64 * KIB, 44)));
    h.server.fault("/a.bin", Fault::Silent);
    for _ in 0..3 {
        h.server.fault("/a.bin", status(503));
    }
    let download = failed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    let error = download.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::HttpStatus);
    assert_eq!(error.message, "The server answered 503 Service Unavailable");
    assert_eq!(h.server.requests_to("/a.bin").len(), 4, "max_failures");
}

/// RL-03: without ranges, a dropped connection starts the file again from byte 0.
#[tokio::test]
async fn without_ranges_a_drop_starts_again_from_byte_0() {
    let h = Harness::new().await;
    let body = pattern(512 * KIB, 45);
    h.server
        .serve("/a.bin", Resource::new(body.clone()).without_ranges());
    h.server.fault("/a.bin", Fault::DropAfter(100 * 1024));
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert!(!done.resumable);
    assert_eq!(h.server.requests_to("/a.bin").len(), 2);
}

/// RL-03: bytes that a restart fetches again are no progress, so a server that always drops
/// the connection runs the download out of attempts.
#[tokio::test]
async fn without_ranges_drops_that_never_end_run_out_of_attempts() {
    let h = Harness::new().await;
    h.server.serve(
        "/a.bin",
        Resource::new(pattern(512 * KIB, 46)).without_ranges(),
    );
    for _ in 0..10 {
        h.server.fault("/a.bin", Fault::DropAfter(100 * 1024));
    }
    let download = failed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(code(&download), ErrorCode::Network);
    assert_eq!(h.server.requests_to("/a.bin").len(), 4, "max_failures");
}

/// RL-04: a file that is another one at every request fails after 3 restarts, with a message
/// that says so.
#[tokio::test]
async fn a_file_that_keeps_changing_fails_after_three_restarts() {
    let h = Harness::with_settings(one_connection()).await;
    h.server
        .serve("/a.bin", Resource::new(pattern(512 * KIB, 47)).changing());
    let download = failed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    let error = download.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::HttpStatus);
    assert_eq!(
        error.message,
        "The file kept changing on 127.0.0.1 during the download"
    );
    let openings = h
        .server
        .requests_to("/a.bin")
        .iter()
        .filter(|request| request.if_range.is_none())
        .count();
    assert_eq!(openings, 4, "the first try and 3 restarts");
}

/// Step 8 re-review N5 (B6): within a session, every later 206 is compared with the first
/// answer. This server ignores `If-Range` and gives every answer a new ETag, so only the
/// worker's own comparison can see that the file keeps changing.
#[tokio::test]
async fn a_later_206_of_another_version_is_caught_within_the_session() {
    let h = Harness::with_settings(one_connection()).await;
    h.server.serve(
        "/a.bin",
        Resource::new(pattern(512 * KIB, 60))
            .changing()
            .ignoring_if_range(),
    );
    let download = failed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(
        download.error.clone().unwrap().message,
        "The file kept changing on 127.0.0.1 during the download"
    );
    assert!(
        h.server
            .requests_to("/a.bin")
            .iter()
            .all(|request| request.status == 206),
        "every answer was a 206, so no 200 gave the change away"
    );
}

/// Step 8 re-review N1: a server stamps every answer with its own Last-Modified but keeps one
/// strong ETag, as servers of generated files do. The ETag shows the file is the same, so the
/// download completes without starting over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_strong_etag_outweighs_a_date_stamped_on_every_answer() {
    let h = Harness::new().await;
    let body = pattern(2048 * KIB, 61);
    h.server
        .serve("/a.bin", Resource::new(body.clone()).restamped());
    let done = completed(h.run(h.add(h.row("/a.bin", "a.bin"))).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let log = h.server.requests_to("/a.bin");
    assert!(log.len() > 1, "later answers were compared: {log:?}");
    let openings = log
        .iter()
        .filter(|request| request.if_range.is_none())
        .count();
    assert_eq!(openings, 1, "it never started over: {log:?}");
}

/// RL-10: the per-host limit counts the connections of every download to the host.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_per_host_limit_counts_across_downloads() {
    let settings = Settings {
        max_connections_per_host: 2,
        ..Settings::default()
    };
    let h = Harness::with_settings(settings).await;
    let (a, b) = (pattern(1024 * KIB, 48), pattern(1024 * KIB, 49));
    h.server
        .serve("/a.bin", Resource::new(a.clone()).rate(512 * 1024));
    h.server
        .serve("/b.bin", Resource::new(b.clone()).rate(512 * 1024));
    let (first, second) = tokio::join!(
        h.run(h.add(h.row("/a.bin", "a.bin"))),
        h.run(h.add(h.row("/b.bin", "b.bin"))),
    );
    assert_eq!(fs::read(completed(first).target_path()).unwrap(), a);
    assert_eq!(fs::read(completed(second).target_path()).unwrap(), b);
    let most = h.server.max_in_flight();
    assert!(most <= 2, "{most} requests at once");
    let span = |path: &str| {
        let log = h.server.requests_to(path);
        let end = log.iter().filter_map(|request| request.finished).max();
        (log[0].at, end.unwrap())
    };
    let ((a_from, a_to), (b_from, b_to)) = (span("/a.bin"), span("/b.bin"));
    assert!(
        a_from < b_to && b_from < a_to,
        "the two ran at the same time"
    );
}

/// RV-02: with only a Last-Modified date, the date is the `If-Range` validator and a resume
/// continues.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_only_a_date_the_date_validates_the_resume() {
    let h = Harness::new().await;
    let body = pattern(1024 * KIB, 50);
    h.server.serve(
        "/a.bin",
        Resource::new(body.clone()).etag(None).rate(256 * 1024),
    );
    let paused = h
        .run_until(h.add(h.row("/a.bin", "a.bin")), 64 * 1024)
        .await;
    assert_eq!(paused.etag, None);
    h.server.set_rate("/a.bin", None);
    let before = h.server.log().len();
    let done = completed(h.run(paused).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let resumed = h.server.log().split_off(before);
    for request in &resumed {
        assert_eq!(
            request.if_range.as_deref(),
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            "{request:?}"
        );
    }
    assert!(
        starts(&resumed).iter().all(|&start| start > 0),
        "nothing starts over"
    );
}

/// RV-03: without validators a resume sends no `If-Range`, and the same size and type let it
/// continue (another type starts over: `a_changed_file_is_never_mixed_with_the_old_one`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_validators_the_same_size_and_type_continue() {
    let h = Harness::new().await;
    let body = pattern(1024 * KIB, 51);
    h.server.serve(
        "/a.bin",
        Resource::new(body.clone())
            .etag(None)
            .last_modified(None)
            .rate(256 * 1024),
    );
    let paused = h
        .run_until(h.add(h.row("/a.bin", "a.bin")), 64 * 1024)
        .await;
    h.server.set_rate("/a.bin", None);
    let before = h.server.log().len();
    let done = completed(h.run(paused).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let resumed = h.server.log().split_off(before);
    assert!(
        resumed.iter().all(|request| request.if_range.is_none()),
        "{resumed:?}"
    );
    assert!(
        starts(&resumed).iter().all(|&start| start > 0),
        "nothing starts over"
    );
}

/// RV-05: an ETag too long to store still guards the session's own requests; the row keeps
/// none, so a resume relies on the date.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_etag_too_long_to_store_guards_the_session_and_the_date_a_resume() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(1024 * KIB, 52);
    let etag = format!("\"{}\"", "e".repeat(2000));
    h.server.serve(
        "/a.bin",
        Resource::new(body.clone())
            .etag(Some(&etag))
            .rate(256 * 1024),
    );
    let paused = h
        .run_until(h.add(h.row("/a.bin", "a.bin")), 128 * 1024)
        .await;
    assert_eq!(paused.etag, None, "too long to store");
    let session = h.server.requests_to("/a.bin");
    assert!(session.len() >= 2, "{session:?}");
    for later in &session[1..] {
        assert_eq!(later.if_range.as_deref(), Some(etag.as_str()));
    }

    h.server.set_rate("/a.bin", None);
    let done = completed(h.run(paused).await);
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    let resumed = h.server.requests_to("/a.bin").split_off(session.len());
    for request in &resumed {
        assert_eq!(
            request.if_range.as_deref(),
            Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            "{request:?}"
        );
    }
    assert!(
        starts(&resumed).iter().all(|&start| start > 0),
        "nothing starts over"
    );
}

/// NM-07: a server's name that another unfinished download in the folder holds is not taken;
/// the download gets the next free name.
#[tokio::test]
async fn a_server_name_held_by_another_unfinished_download_gives_way() {
    let h = Harness::new().await;
    h.server.serve(
        "/get",
        Resource::new(pattern(10 * KIB, 53))
            .content_disposition("attachment; filename=\"report.pdf\""),
    );
    // Unfinished, so the folder has only its row, no report.pdf.
    let holder = h
        .store
        .insert_download(&h.row("/elsewhere", "report.pdf"))
        .unwrap();
    let mut row = h.row("/get?id=5", "get");
    row.name_locked = false;
    let done = completed(h.run(h.add(row)).await);
    assert_eq!(done.file_name, "report (1).pdf");
    let holder = h.store.get_download(holder.id.0).unwrap().unwrap();
    assert_eq!(holder.file_name, "report.pdf");
}

/// NM-08: the server's name is taken once, from the first answer; a resume keeps it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resume_keeps_the_name_the_first_answer_gave() {
    let h = Harness::new().await;
    let body = pattern(1024 * KIB, 54);
    let named = |name: &str| {
        Resource::new(body.clone()).content_disposition(&format!("attachment; filename=\"{name}\""))
    };
    h.server.serve("/get", named("first.bin").rate(256 * 1024));
    let mut row = h.row("/get", "get");
    row.name_locked = false;
    let paused = h.run_until(h.add(row), 64 * 1024).await;
    assert_eq!(paused.file_name, "first.bin");
    h.server.serve("/get", named("second.bin"));
    let done = completed(h.run(paused).await);
    assert_eq!(done.file_name, "first.bin");
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
}

/// CS-05: a download folder that is gone when the download starts fails it with `io` before
/// any byte is written (a full disk is `disk_full`: `failure.rs`, unit tests).
#[tokio::test]
async fn a_download_folder_that_is_gone_fails_with_io() {
    let h = Harness::new().await;
    h.server
        .serve("/a.bin", Resource::new(pattern(64 * KIB, 55)));
    let gone = h.dir.path().join("gone");
    let mut row = h.row("/a.bin", "a.bin");
    row.save_dir = gone.to_str().unwrap().to_owned();
    let download = failed(h.run(h.add(row)).await);
    let error = download.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::Io);
    assert_eq!(
        error.message,
        "The download could not be written to the disk"
    );
    assert!(!gone.exists());
}

/// CS-08: Q19 clears the failed attempts a download counted on its way.
#[tokio::test]
async fn completing_clears_the_attempts_counted_on_the_way() {
    let h = Harness::with_settings(one_connection()).await;
    let body = pattern(256 * KIB, 56);
    h.server.serve("/a.bin", Resource::new(body.clone()));
    h.server.fault_nth(
        "/a.bin",
        2,
        Fault::Status {
            status: 503,
            retry_after: Some("1".into()),
        },
    );
    let download = h.add(h.row("/a.bin", "a.bin"));
    let id = download.id.0;
    let running = tokio::spawn(transfer::run(
        Arc::clone(&h.shared),
        download,
        Arc::new(Live::new()),
        CancellationToken::new(),
    ));
    wait_until(|| h.store.get_download(id).unwrap().unwrap().attempts > 0).await;
    let done = completed(running.await.unwrap());
    assert_eq!(fs::read(done.target_path()).unwrap(), body);
    assert_eq!(done.attempts, 0);
    assert!(done.error.is_none());
}
