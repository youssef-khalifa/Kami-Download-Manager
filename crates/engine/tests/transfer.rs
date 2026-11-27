//! Transfers against the local test server (plan T10 and T11): ranges, connections, resume,
//! retries, redirects, names, broken answers, free space and the finish pipeline.

mod support;

use std::fs;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use sluice_engine::Download;
use sluice_engine::platform::zone_stream;
use sluice_engine::store::{NewRow, Store};
use sluice_engine::transfer::{self, Ended, Live, Shared, TransferConfig};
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
}

impl Harness {
    async fn new() -> Harness {
        Self::with_settings(Settings::default()).await
    }

    async fn with_settings(settings: Settings) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("downloads")).unwrap();
        let store = Arc::new(Store::open(&dir.path().join("sluice.db")).unwrap());
        let (events, _) = broadcast::channel(256);
        let shared = Shared::new(Arc::clone(&store), events, fast(), &settings).unwrap();
        Harness {
            dir,
            server: Server::start().await,
            store,
            shared,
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
