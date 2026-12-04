//! Log lines the engine promises, in a test binary of their own. A thread-local subscriber
//! misses events whose callsites another test registers at the same moment (tracing caches
//! each callsite's interest), so a test that reads the log shares its process with no other.

mod support;

use std::fs;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sluice_engine::MediaConfig;
use sluice_engine::store::{NewRow, Store};
use sluice_engine::transfer::{self, Ended, Live, Shared, TransferConfig};
use sluice_protocol::{DownloadSource, DownloadStatus, Settings, StartMode};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use support::{Resource, Server, pattern};

/// R8-4 (B6): a restart from byte 0 leaves a log line.
#[tokio::test]
async fn a_restart_from_byte_0_is_logged() {
    let logs = Captured::default();
    let writer = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _logging = tracing::subscriber::set_default(subscriber);

    let dir = tempfile::tempdir().unwrap();
    let downloads = dir.path().join("downloads");
    fs::create_dir_all(&downloads).unwrap();
    let store = Arc::new(Store::open(&dir.path().join("sluice.db")).unwrap());
    let (events, _) = broadcast::channel(256);
    let shared = Shared::new(
        Arc::clone(&store),
        events,
        TransferConfig::default(),
        MediaConfig::default(),
        &Settings::default(),
    )
    .unwrap();
    let server = Server::start().await;
    server.serve(
        "/a.bin",
        Resource::new(pattern(512 * 1024, 26)).rate(256 * 1024),
    );
    let row = store
        .insert_download(&NewRow {
            url: server.url("/a.bin"),
            referrer: None,
            user_agent: None,
            file_name: "a.bin".into(),
            save_dir: downloads.to_str().unwrap().to_owned(),
            start: StartMode::Now,
            source: DownloadSource::Manual,
            browser: None,
            total_bytes: None,
            content_type: None,
            expected_sha256: None,
            name_locked: true,
            stream: None,
        })
        .unwrap();
    let download = store
        .set_status(
            row.id.0,
            &[DownloadStatus::Queued],
            DownloadStatus::Active,
            None,
        )
        .unwrap()
        .unwrap();

    // Some bytes of the first file, then a pause.
    let live = Arc::new(Live::new());
    let cancel = CancellationToken::new();
    let running = tokio::spawn(transfer::run(
        Arc::clone(&shared),
        download,
        Arc::clone(&live),
        cancel.clone(),
    ));
    let deadline = Instant::now() + Duration::from_secs(20);
    while live.received() < 64 * 1024 {
        assert!(Instant::now() < deadline, "timed out waiting for bytes");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    cancel.cancel();
    let Ended::Stopped(paused) = running.await.unwrap() else {
        panic!("the transfer stops when cancelled");
    };

    // Another file at the address: the resume finds it changed.
    server.serve(
        "/a.bin",
        Resource::new(pattern(512 * 1024, 27)).etag(Some("\"v2\"")),
    );
    let ended = transfer::run(
        shared,
        paused,
        Arc::new(Live::new()),
        CancellationToken::new(),
    )
    .await;
    assert!(matches!(ended, Ended::Completed(_)), "{ended:?}");
    let text = logs.text();
    assert!(
        text.contains("the file changed on the server; starting again from byte 0"),
        "{text}"
    );
}

/// Log output kept in memory.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
