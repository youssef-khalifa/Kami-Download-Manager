//! The engine facade, as the app uses it.

use std::path::Path;

use sluice_engine::{
    DownloadId, Engine, EngineConfig, EngineError, EngineEvent, ListQuery, NewDownload,
};
use sluice_protocol::{DownloadSource, DownloadStatus, ErrorCode, SettingsPatch, StartMode};

fn open(data: &Path, downloads: &Path) -> Engine {
    Engine::open(EngineConfig {
        data_dir: data.to_path_buf(),
        default_download_dir: downloads.to_path_buf(),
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

#[tokio::test]
async fn adds_and_lists_newest_first() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let engine = open(data.path(), downloads.path());

    let first = engine
        .add(NewDownload::new(
            "https://example.org/files/tool-2.1.zip?token=x",
            DownloadSource::Manual,
        ))
        .await
        .unwrap();
    let mut second = NewDownload::new("https://example.org/get", DownloadSource::Browser);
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
    std::fs::write(downloads.path().join("setup.exe"), b"old").unwrap();
    let engine = open(data.path(), downloads.path());

    let url = "https://example.org/setup.exe";
    let a = engine
        .add(NewDownload::new(url, DownloadSource::Manual))
        .await
        .unwrap();
    let b = engine
        .add(NewDownload::new(url, DownloadSource::Manual))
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
        .add(NewDownload::new(
            "https://example.org/big.iso",
            DownloadSource::CommandLine,
        ))
        .await
        .unwrap();
    std::fs::write(download.part_path(), b"partial").unwrap();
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
        let mut new = NewDownload::new(url, DownloadSource::Browser);
        new.file_name = hint.map(str::to_owned);
        new.start = StartMode::Paused;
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
            .add(NewDownload::new(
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
