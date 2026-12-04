//! Stream downloads through the engine, as the app runs them (media-capture plan T10;
//! database design, "Write order and crash safety"): adding a stream, the first start that
//! names it and records its plan, refusals before any part, pause, crash, quit and remove,
//! a stream that changed, FFmpeg gone, the finish table, DASH and byte ranges, renewed
//! addresses, and the progress the window sees. Against the local test server; no test needs
//! FFmpeg unless it is ignored by default.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use sluice_engine::platform::zone_stream;
use sluice_engine::store::Store;
use sluice_engine::{
    DataDirs, Download, DownloadId, Engine, EngineConfig, EngineEvent, MediaConfig, NewDownload,
    TransferConfig,
};
use sluice_protocol::{
    DownloadSource, DownloadStatus, ErrorCode, SettingsPatch, StartMode, StreamKind, StreamMedia,
};
use tempfile::TempDir;

use support::{Fault, Resource, Server, pattern};

const KIB: usize = 1024;
const HLS_TYPE: &str = "application/vnd.apple.mpegurl";
const DASH_TYPE: &str = "application/dash+xml";

/// Production rules at test speed: checkpoints every 100 ms, short waits.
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

fn open(data: &Path, downloads: &Path, media: MediaConfig) -> Engine {
    Engine::open(EngineConfig {
        data_dir: data.to_path_buf(),
        default_download_dir: downloads.to_path_buf(),
        transfer: fast(),
        media,
        runtime: tokio::runtime::Handle::current(),
    })
    .expect("engine opens")
}

/// An FFmpeg setting that names a file that is not there, so no FFmpeg is found whatever
/// `PATH` holds (API design, G "Finding it").
fn missing_ffmpeg(data: &Path) -> String {
    path_text(&data.join("no-ffmpeg").join("ffmpeg.exe"))
}

fn path_text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

/// An engine on temporary folders without FFmpeg, and the server its streams come from. The
/// engine comes first, so it closes before the folders go.
struct Setup {
    engine: Engine,
    server: Server,
    /// Kept so the data folder lives as long as the engine.
    _data: TempDir,
    downloads: TempDir,
}

impl Setup {
    async fn new() -> Setup {
        Self::with(MediaConfig::default(), SettingsPatch::default()).await
    }

    /// One part at a time, so a test can stop a stream between two parts.
    async fn one_at_a_time() -> Setup {
        Self::with(MediaConfig::default(), one_connection()).await
    }

    async fn with(media: MediaConfig, mut settings: SettingsPatch) -> Setup {
        let data = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let engine = open(data.path(), downloads.path(), media);
        if settings.ffmpeg_path.is_none() {
            settings.ffmpeg_path = Some(missing_ffmpeg(data.path()));
        }
        engine.update_settings(settings).await.unwrap();
        Setup {
            engine,
            server: Server::start().await,
            _data: data,
            downloads,
        }
    }

    fn dir(&self) -> &Path {
        self.downloads.path()
    }

    /// Serves `count` parts at `<dir>/seg<n>.ts`, `size` bytes each, from seeds `seed + n`.
    fn serve_parts(&self, dir: &str, count: u32, size: usize, seed: u64) -> Vec<Vec<u8>> {
        serve_parts(&self.server, dir, count, size, seed, None)
    }

    fn serve_text(&self, path: &str, text: &str, content_type: &str) {
        serve_text(&self.server, path, text, content_type);
    }

    /// Adds the stream at `path` with `title`, as the popup offers it.
    async fn offer(&self, path: &str, title: Option<&str>, start: StartMode) -> Download {
        let mut new = NewDownload::new(self.server.url(path), DownloadSource::Browser);
        new.title = title.map(str::to_owned);
        new.start = start;
        self.engine.add(new).await.unwrap()
    }
}

fn one_connection() -> SettingsPatch {
    SettingsPatch {
        max_connections: Some(1),
        ..Default::default()
    }
}

fn serve_parts(
    server: &Server,
    dir: &str,
    count: u32,
    size: usize,
    seed: u64,
    rate: Option<u64>,
) -> Vec<Vec<u8>> {
    (0..count)
        .map(|n| {
            let body = pattern(size, seed + u64::from(n));
            let mut resource = Resource::new(body.clone()).content_type(Some("video/mp2t"));
            if let Some(rate) = rate {
                resource = resource.rate(rate);
            }
            server.serve(&format!("{dir}/seg{n}.ts"), resource);
            body
        })
        .collect()
}

fn serve_text(server: &Server, path: &str, text: &str, content_type: &str) {
    server.serve(
        path,
        Resource::new(text.as_bytes().to_vec()).content_type(Some(content_type)),
    );
}

/// A media playlist of `count` MPEG-TS segments `seg<n>.ts`, ended or live.
fn media_playlist(count: u32, ended: bool) -> String {
    let mut text = String::from(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:0\n",
    );
    for n in 0..count {
        text.push_str(&format!("#EXTINF:4.000,\nseg{n}.ts\n"));
    }
    if ended {
        text.push_str("#EXT-X-ENDLIST\n");
    }
    text
}

/// Serves a lone media playlist at `<dir>/index.m3u8` and its `count` parts, sent at `rate`
/// bytes per second when given.
fn serve_stream(
    server: &Server,
    dir: &str,
    count: u32,
    size: usize,
    seed: u64,
    rate: Option<u64>,
) -> Vec<Vec<u8>> {
    let parts = serve_parts(server, dir, count, size, seed, rate);
    serve_text(
        server,
        &format!("{dir}/index.m3u8"),
        &media_playlist(count, true),
        HLS_TYPE,
    );
    parts
}

/// How long a wait lasts before the test fails. A completion waits for the antivirus (B10):
/// Microsoft Defender scans a `.ts` output as a script, which takes about a second and up to
/// about 11 when it asks the cloud, and Attachment Services scan one file at a time, so the
/// tests that run together queue behind each other's scans.
const PATIENCE: Duration = Duration::from_secs(120);

async fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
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
    let deadline = Instant::now() + PATIENCE;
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

/// Waits until the stream has stored `parts` complete parts at a checkpoint.
async fn wait_parts(engine: &Engine, id: DownloadId, parts: u32) -> Download {
    wait_for(engine, id, "complete parts", |download| {
        download
            .stream
            .as_ref()
            .is_some_and(|stream| stream.parts_done >= parts)
    })
    .await
}

fn kind(download: &Download) -> Option<StreamKind> {
    download.stream.as_ref().map(|stream| stream.kind)
}

/// The work folder the row names.
fn work_dir(download: &Download) -> PathBuf {
    let stream = download.stream.as_ref().expect("a stream");
    PathBuf::from(&download.save_dir).join(stream.media_dir.as_ref().expect("a work folder"))
}

/// The indexes of the complete parts in a track folder (`v` or `a`).
fn complete_parts(track: &Path) -> BTreeSet<u32> {
    fs::read_dir(track)
        .map(|entries| {
            entries
                .filter_map(|entry| {
                    let name = entry.unwrap().file_name().to_string_lossy().into_owned();
                    name.strip_suffix(".seg")?.parse().ok()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The names in `dir`, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Every request the server saw was for a playlist or a manifest: no part was asked for.
fn only_manifests_requested(server: &Server) {
    for request in server.log() {
        let path = request.target.split('?').next().unwrap_or_default();
        assert!(
            path.ends_with(".m3u8") || path.ends_with(".mpd"),
            "a part was requested: {}",
            request.target
        );
    }
}

fn plan_json(download: &Download) -> serde_json::Value {
    let plan = download
        .stream
        .as_ref()
        .and_then(|stream| stream.plan.as_ref());
    serde_json::from_str(plan.expect("a stored plan")).unwrap()
}

// ---------------------------------------------------------------------------------------
// Adding a stream (API design, E "How `Engine::add` treats streams").

/// A download that waits for `start`, so these tests send no request.
fn waiting(setup: &Setup, path: &str) -> NewDownload {
    let mut new = NewDownload::new(setup.server.url(path), DownloadSource::Browser);
    new.start = StartMode::Paused;
    new
}

#[tokio::test]
async fn add_takes_a_stream_from_the_path_or_the_offer() {
    let setup = Setup::new().await;
    let add = |new: NewDownload| setup.engine.add(new);

    // The path rule, in any case, with the query and the fragment left out.
    let hls = add(waiting(&setup, "/talks/42/Master.M3U8?token=x#t=1"))
        .await
        .unwrap();
    let dash = add(waiting(&setup, "/films/manifest.mpd")).await.unwrap();
    let file = add(waiting(&setup, "/films/manifest.mpd.zip"))
        .await
        .unwrap();
    let mut offered = waiting(&setup, "/play?id=7");
    offered.stream = Some(StreamKind::Dash);
    let offered = add(offered).await.unwrap();
    assert_eq!(kind(&hls), Some(StreamKind::Hls));
    assert_eq!(kind(&dash), Some(StreamKind::Dash));
    assert_eq!(kind(&file), None);
    assert_eq!(kind(&offered), Some(StreamKind::Dash));

    // Until its first start a stream is `<base>.mp4`: the address's last segment without its
    // extension, percent-decoded, else `stream`.
    assert_eq!(hls.file_name, "Master.mp4");
    assert_eq!(dash.file_name, "manifest.mp4");
    assert_eq!(file.file_name, "manifest.mpd.zip");
    assert_eq!(offered.file_name, "play.mp4");
    let decoded = add(waiting(&setup, "/talks/Rust%20talk.m3u8"))
        .await
        .unwrap();
    assert_eq!(decoded.file_name, "Rust talk.mp4");
    let mut bare = waiting(&setup, "/");
    bare.stream = Some(StreamKind::Hls);
    assert_eq!(add(bare).await.unwrap().file_name, "stream.mp4");

    // A title names it, without locking the name; a slash in a title is not a folder.
    let mut titled = waiting(&setup, "/a/index.m3u8");
    titled.title = Some("AC/DC: live".into());
    let titled = add(titled).await.unwrap();
    assert_eq!(titled.file_name, "AC_DC_ live.mp4");
    assert!(!titled.name_locked);
    let mut again = waiting(&setup, "/b/index.m3u8");
    again.title = Some("AC/DC: live".into());
    assert_eq!(add(again).await.unwrap().file_name, "AC_DC_ live (1).mp4");

    // A name hint locks the name, as for files.
    let mut hinted = waiting(&setup, "/c/index.m3u8");
    hinted.file_name = Some("Lecture.mkv".into());
    hinted.title = Some("Ignored".into());
    let hinted = add(hinted).await.unwrap();
    assert_eq!(hinted.file_name, "Lecture.mkv");
    assert!(hinted.name_locked);

    // The size and type hints describe the manifest, so a stream does not keep them.
    let mut described = waiting(&setup, "/d/index.m3u8");
    described.total_bytes_hint = Some(999);
    described.mime_hint = Some(HLS_TYPE.into());
    let described = add(described).await.unwrap();
    assert_eq!(
        (described.total_bytes, described.content_type),
        (None, None)
    );

    // Nothing is chosen before the first start.
    let stream = described.stream.unwrap();
    assert_eq!(
        (
            stream.media,
            stream.quality,
            stream.parts_total,
            stream.parts_done,
            stream.media_dir,
            stream.plan,
        ),
        (None, None, None, 0, None, None)
    );
    assert!(setup.server.log().is_empty(), "adding sends no request");
}

#[tokio::test]
async fn add_checks_the_title_and_refuses_a_checksum_for_a_stream() {
    let setup = Setup::new().await;
    let titled = |title: String| {
        let mut new = waiting(&setup, "/a/index.m3u8");
        new.title = Some(title);
        new
    };
    let refused = |result: Result<Download, sluice_engine::EngineError>| {
        let body = result.expect_err("refused").to_body();
        (body.code, body.field)
    };

    assert_eq!(
        refused(setup.engine.add(titled("x".repeat(1_025))).await),
        (ErrorCode::TooLarge, Some("title".into()))
    );
    assert_eq!(
        refused(setup.engine.add(titled("bell\u{7}".into())).await),
        (ErrorCode::InvalidRequest, Some("title".into()))
    );
    let longest = setup.engine.add(titled("x".repeat(1_024))).await.unwrap();
    assert!(longest.file_name.ends_with(".mp4"), "{}", longest.file_name);

    // E19: a remuxed file's hash cannot be known in advance.
    let hash = "a".repeat(64);
    let mut checked = waiting(&setup, "/b/index.m3u8");
    checked.expected_sha256 = Some(hash.clone());
    assert_eq!(
        refused(setup.engine.add(checked).await),
        (ErrorCode::InvalidRequest, Some("expected_sha256".into()))
    );
    let mut file = waiting(&setup, "/b/file.bin");
    file.expected_sha256 = Some(hash);
    assert!(setup.engine.add(file).await.is_ok(), "a file keeps it");
}

// ---------------------------------------------------------------------------------------
// The first start, and what refuses a stream before any part.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_hls_ts_stream_completes_as_ts_without_ffmpeg() {
    let setup = Setup::new().await;
    let parts = serve_stream(&setup.server, "/show", 3, 40 * KIB, 1, None);
    let added = setup
        .offer("/show/index.m3u8", Some("Rust at scale"), StartMode::Now)
        .await;
    assert_eq!(added.file_name, "Rust at scale.mp4");

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    // A lone media playlist tells no quality, and its parts stay as appended without FFmpeg.
    assert_eq!(done.file_name, "Rust at scale.ts");
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    let size = (3 * 40 * KIB) as u64;
    assert_eq!((done.total_bytes, done.received_bytes), (Some(size), size));
    let stream = done.stream.clone().unwrap();
    assert_eq!(
        (
            stream.kind,
            stream.media,
            stream.quality,
            stream.parts_total,
            stream.parts_done,
            stream.media_dir,
            stream.plan,
        ),
        (StreamKind::Hls, None, None, Some(3), 3, None, None)
    );
    assert_eq!(done.error, None);
    // No work folder or part file is left.
    assert_eq!(names_in(setup.dir()), vec!["Rust at scale.ts".to_owned()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_mark_names_the_manifests_final_address() {
    let setup = Setup::new().await;
    let parts = serve_stream(&setup.server, "/cdn/v1", 2, 16 * KIB, 5, None);
    let final_url = setup.server.url("/cdn/v1/index.m3u8");
    setup.server.redirect("/watch/show.m3u8", 302, &final_url);
    let mut new = NewDownload::new(
        setup.server.url("/watch/show.m3u8"),
        DownloadSource::Browser,
    );
    new.referrer = Some("https://page.test/watch?v=1".into());
    new.start = StartMode::Now;
    let added = setup.engine.add(new).await.unwrap();

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    // The parts resolve against the final address too.
    assert_eq!(kind(&done), Some(StreamKind::Hls));
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    assert_eq!(done.final_url.as_deref(), Some(final_url.as_str()));
    let zone = fs::read_to_string(zone_stream(&done.target_path())).unwrap();
    assert!(zone.contains("ZoneId=3"), "{zone}");
    assert!(zone.contains(&format!("HostUrl={final_url}")), "{zone}");
}

const TWO_VARIANTS: &str = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x720,CODECS=\"avc1.64001f,mp4a.40.2\"
v720/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4500000,RESOLUTION=1920x1080,CODECS=\"avc1.640028,mp4a.40.2\"
v1080/index.m3u8
";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_first_start_names_the_stream_and_records_its_plan() {
    let setup = Setup::one_at_a_time().await;
    setup.serve_text("/talk/master.m3u8", TWO_VARIANTS, HLS_TYPE);
    serve_stream(&setup.server, "/talk/v720", 4, 32 * KIB, 70, None);
    let parts = serve_stream(
        &setup.server,
        "/talk/v1080",
        4,
        32 * KIB,
        10,
        Some(64 * 1024),
    );
    let added = setup
        .offer("/talk/master.m3u8", Some("Talk"), StartMode::Now)
        .await;

    wait_parts(&setup.engine, added.id, 1).await;
    let paused = setup.engine.pause(added.id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);
    // Named once, at the first start, with the quality label and the output's extension.
    assert_eq!(paused.file_name, "Talk (1080p).ts");
    assert!(!paused.name_locked);
    let stream = paused.stream.clone().unwrap();
    assert_eq!(stream.media, Some(StreamMedia::Video));
    assert_eq!(stream.quality.as_deref(), Some("1080p"));
    assert_eq!(stream.parts_total, Some(4));
    assert_eq!(
        stream.media_dir.as_deref(),
        Some("Talk (1080p).ts.sluice-media")
    );
    assert!(work_dir(&paused).is_dir());
    assert_eq!(
        plan_json(&paused),
        serde_json::json!({
            "version": 1,
            "main": {
                "type": "hls_variant",
                "bandwidth": 4_500_000,
                "resolution": [1920, 1080],
                "codecs": "avc1.640028,mp4a.40.2"
            },
            "parts": [4],
            "formats": ["mpegts"],
            "output": "as_appended"
        })
    );
    assert_eq!(
        paused.final_url.as_deref(),
        Some(setup.server.url("/talk/master.m3u8").as_str())
    );
    assert_eq!(
        paused.total_bytes, None,
        "the size is unknown until the output"
    );

    setup.server.release();
    for n in 0..4 {
        setup
            .server
            .set_rate(&format!("/talk/v1080/seg{n}.ts"), None);
    }
    setup.engine.start(added.id).await.unwrap();
    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(
        done.file_name, "Talk (1080p).ts",
        "later starts keep the name"
    );
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    // Only the chosen variant was read.
    assert!(setup.server.requests_to("/talk/v720/index.m3u8").is_empty());
    assert!(setup.server.requests_to("/talk/v720/seg0.ts").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_locked_name_keeps_its_base() {
    let setup = Setup::new().await;
    let mut ids = Vec::new();
    for (dir, hint) in [("/a", "My clip.mp4"), ("/b", "lecture")] {
        serve_stream(&setup.server, dir, 2, 8 * KIB, 3, None);
        let mut new = NewDownload::new(
            setup.server.url(&format!("{dir}/index.m3u8")),
            DownloadSource::Browser,
        );
        new.file_name = Some(hint.into());
        new.start = StartMode::Now;
        ids.push(setup.engine.add(new).await.unwrap().id);
    }
    let mut names = Vec::new();
    for id in ids {
        let done = wait_status(&setup.engine, id, DownloadStatus::Completed).await;
        assert!(done.name_locked);
        names.push(done.file_name);
    }
    // A media extension gives way to the output's; any other name gets it added.
    assert_eq!(names, ["My clip.ts", "lecture.ts"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_work_folder_that_is_not_sluices_gives_the_next_free_name() {
    let setup = Setup::new().await;
    let foreign = setup.dir().join("Show.ts.sluice-media");
    fs::create_dir(&foreign).unwrap();
    fs::write(foreign.join("notes.txt"), b"mine").unwrap();
    let parts = serve_stream(&setup.server, "/show", 2, 8 * KIB, 4, None);
    let added = setup
        .offer("/show/index.m3u8", Some("Show"), StartMode::Now)
        .await;

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(done.file_name, "Show (1).ts");
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    // R3: the folder that was there stays as it was.
    assert_eq!(names_in(&foreign), vec!["notes.txt".to_owned()]);
    assert_eq!(fs::read(foreign.join("notes.txt")).unwrap(), b"mine");
}

const PROTECTED_DASH: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT8S" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-live:2011">
  <Period id="0">
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>
      <SegmentTemplate timescale="1000" duration="4000" startNumber="1" initialization="v/init.mp4" media="v/seg-$Number$.m4s"/>
      <Representation id="v1" bandwidth="2500000" width="1280" height="720" codecs="avc1.64001f"/>
    </AdaptationSet>
  </Period>
</MPD>
"#;

const LIVE_DASH: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="dynamic" availabilityStartTime="2026-01-01T00:00:00Z" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-live:2011">
  <Period id="0" start="PT0S">
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <SegmentTemplate timescale="1000" duration="4000" startNumber="1" initialization="v/init.mp4" media="v/seg-$Number$.m4s"/>
      <Representation id="v1" bandwidth="2500000" width="1280" height="720" codecs="avc1.64001f"/>
    </AdaptationSet>
  </Period>
</MPD>
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn protected_and_live_streams_fail_before_any_segment_request() {
    let setup = Setup::new().await;
    let key = "#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n";
    let encrypted = media_playlist(2, true).replacen("#EXTINF", &format!("{key}#EXTINF"), 1);
    let last_only = {
        let at = media_playlist(2, true).rfind("#EXTINF").unwrap();
        let mut text = media_playlist(2, true);
        text.insert_str(at, key);
        text
    };
    let session_key = "#EXTM3U
#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"skd://key\",KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXT-X-STREAM-INF:BANDWIDTH=1000000
v/index.m3u8
";
    let cases = [
        ("/aes/index.m3u8", encrypted, HLS_TYPE, ErrorCode::Protected),
        (
            "/last/index.m3u8",
            last_only,
            HLS_TYPE,
            ErrorCode::Protected,
        ),
        (
            "/live/index.m3u8",
            media_playlist(2, false),
            HLS_TYPE,
            ErrorCode::LiveStream,
        ),
        (
            "/session/master.m3u8",
            session_key.to_owned(),
            HLS_TYPE,
            ErrorCode::Protected,
        ),
        (
            "/drm/manifest.mpd",
            PROTECTED_DASH.to_owned(),
            DASH_TYPE,
            ErrorCode::Protected,
        ),
        (
            "/dynamic/manifest.mpd",
            LIVE_DASH.to_owned(),
            DASH_TYPE,
            ErrorCode::LiveStream,
        ),
    ];
    for (path, text, content_type, _) in &cases {
        setup.serve_text(path, text, content_type);
        let dir = path.rsplit_once('/').unwrap().0;
        setup.serve_parts(dir, 2, 4 * KIB, 9);
        setup.serve_text(
            &format!("{dir}/v/index.m3u8"),
            &media_playlist(1, true),
            HLS_TYPE,
        );
    }
    for (path, _, _, code) in &cases {
        let added = setup.offer(path, Some("Refused"), StartMode::Now).await;
        let failed = wait_status(&setup.engine, added.id, DownloadStatus::Failed).await;
        let error = failed.error.clone().unwrap();
        assert_eq!(error.code, *code, "{path}: {error:?}");
        let expected = match code {
            ErrorCode::Protected => {
                "The stream is protected. Sluice never fetches keys or decrypts"
            }
            _ => "This is a live stream. Sluice downloads only streams that have ended",
        };
        assert_eq!(error.message, expected, "{path}");
        // No rename and no folder: the refusal came first.
        assert_eq!(failed.file_name, added.file_name, "{path}");
        assert_eq!(failed.stream.as_ref().unwrap().media_dir, None, "{path}");
    }
    assert!(
        !names_in(setup.dir())
            .iter()
            .any(|name| name.ends_with(".sluice-media")),
        "no work folder: {:?}",
        names_in(setup.dir())
    );
    only_manifests_requested(&setup.server);
    assert!(setup.server.requests_to("/aes/key.bin").is_empty());
    assert!(
        setup.server.requests_to("/session/v/index.m3u8").is_empty(),
        "a protected master is refused before its variants are read"
    );
}

const VIDEO_AND_AUDIO: &str = "#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,AUTOSELECT=YES,URI=\"audio/index.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720,CODECS=\"avc1.64001f,mp4a.40.2\",AUDIO=\"aud\"
video/index.m3u8
";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_without_ffmpeg_fails_before_any_segment_request() {
    let setup = Setup::new().await;
    setup.serve_text("/movie/master.m3u8", VIDEO_AND_AUDIO, HLS_TYPE);
    serve_stream(&setup.server, "/movie/video", 2, 8 * KIB, 1, None);
    serve_stream(&setup.server, "/movie/audio", 2, 4 * KIB, 2, None);
    let added = setup
        .offer("/movie/master.m3u8", Some("Movie"), StartMode::Now)
        .await;

    let failed = wait_status(&setup.engine, added.id, DownloadStatus::Failed).await;
    let error = failed.error.unwrap();
    assert_eq!(error.code, ErrorCode::FfmpegMissing);
    assert_eq!(
        error.message,
        "This stream has separate video and audio. Joining them needs FFmpeg, which was not found"
    );
    assert_eq!(failed.file_name, "Movie.mp4", "no rename");
    only_manifests_requested(&setup.server);
    assert_eq!(names_in(setup.dir()), Vec::<String>::new());
}

// ---------------------------------------------------------------------------------------
// Pause, crash, quit and remove (D1 of the transfer engine; R3).

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_then_start_fetches_only_the_missing_segments() {
    let setup = Setup::one_at_a_time().await;
    let count = 8;
    let parts = serve_stream(&setup.server, "/show", count, 32 * KIB, 2, Some(128 * 1024));
    let added = setup.offer("/show/index.m3u8", None, StartMode::Now).await;

    wait_parts(&setup.engine, added.id, 2).await;
    let paused = setup.engine.pause(added.id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);
    let work = work_dir(&paused);
    let kept = complete_parts(&work.join("v"));
    assert!(kept.len() >= 2 && kept.len() < count as usize, "{kept:?}");
    let stream = paused.stream.clone().unwrap();
    // The pause stored the progress; the folder may hold a part the pause cut off after its
    // last byte, so it never holds less.
    assert!(
        stream.parts_done >= 2 && stream.parts_done as usize <= kept.len(),
        "{stream:?} {kept:?}"
    );
    assert_eq!(
        paused.received_bytes,
        u64::from(stream.parts_done) * (32 * KIB) as u64
    );

    for n in 0..count {
        setup.server.set_rate(&format!("/show/seg{n}.ts"), None);
    }
    setup.engine.start(added.id).await.unwrap();
    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    for n in &kept {
        assert_eq!(
            setup.server.requests_to(&format!("/show/seg{n}.ts")).len(),
            1,
            "part {n} was complete before the pause"
        );
    }
    assert!(!work.exists(), "the work folder went with the finish");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crash_resumes_from_the_work_folder() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let count = 8;
    let parts = serve_stream(&server, "/show", count, 32 * KIB, 20, Some(128 * 1024));
    let (id, work) = {
        let engine = open(data.path(), downloads.path(), MediaConfig::default());
        engine
            .update_settings(SettingsPatch {
                ffmpeg_path: Some(missing_ffmpeg(data.path())),
                ..one_connection()
            })
            .await
            .unwrap();
        let mut new = NewDownload::new(server.url("/show/index.m3u8"), DownloadSource::Browser);
        new.start = StartMode::Now;
        let added = engine.add(new).await.unwrap();
        let some = wait_parts(&engine, added.id, 2).await;
        (added.id, work_dir(&some))
        // The engine goes without `shutdown`, as in a crash.
    };
    wait_until("the dropped engine's requests to end", || {
        server
            .log()
            .iter()
            .all(|request| request.finished.is_some())
    })
    .await;
    let kept = complete_parts(&work.join("v"));
    assert!(kept.len() >= 2, "{kept:?}");

    for n in 0..count {
        server.set_rate(&format!("/show/seg{n}.ts"), None);
    }
    let engine = open(data.path(), downloads.path(), MediaConfig::default());
    let paused = engine.get(id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused, "a crash pauses it");
    engine.start(id).await.unwrap();
    let done = wait_status(&engine, id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    for n in &kept {
        assert_eq!(
            server.requests_to(&format!("/show/seg{n}.ts")).len(),
            1,
            "part {n} was complete before the crash"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quitting_requeues_a_stream_like_a_file() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let count = 8;
    let parts = serve_stream(&server, "/show", count, 32 * KIB, 30, Some(128 * 1024));
    let (id, kept) = {
        let engine = open(data.path(), downloads.path(), MediaConfig::default());
        engine
            .update_settings(SettingsPatch {
                ffmpeg_path: Some(missing_ffmpeg(data.path())),
                ..one_connection()
            })
            .await
            .unwrap();
        let mut new = NewDownload::new(server.url("/show/index.m3u8"), DownloadSource::Browser);
        new.start = StartMode::Now;
        let added = engine.add(new).await.unwrap();
        wait_parts(&engine, added.id, 2).await;

        engine.shutdown().await;
        let stopped = engine.get(added.id).await.unwrap();
        assert_eq!(stopped.status, DownloadStatus::Queued);
        assert!(stopped.stream.as_ref().unwrap().parts_done >= 2);
        (added.id, complete_parts(&work_dir(&stopped).join("v")))
    };

    for n in 0..count {
        server.set_rate(&format!("/show/seg{n}.ts"), None);
    }
    // The next open continues it by itself.
    let engine = open(data.path(), downloads.path(), MediaConfig::default());
    let done = wait_status(&engine, id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    for n in &kept {
        assert_eq!(server.requests_to(&format!("/show/seg{n}.ts")).len(), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_deletes_the_work_folder_and_nothing_else() {
    let setup = Setup::one_at_a_time().await;
    serve_stream(&setup.server, "/a", 6, 32 * KIB, 40, Some(64 * 1024));
    serve_stream(&setup.server, "/b", 6, 32 * KIB, 50, Some(64 * 1024));
    fs::write(setup.dir().join("notes.txt"), b"keep me").unwrap();

    // While it runs: the transfer stops, then its folder goes.
    let running = setup
        .offer("/a/index.m3u8", Some("First"), StartMode::Now)
        .await;
    let running = wait_parts(&setup.engine, running.id, 1).await;
    let first = work_dir(&running);
    // A file named like a file download's part file is not a stream's: it stays.
    let lookalike = setup
        .dir()
        .join(format!("{}.sluice-part", running.file_name));
    fs::write(&lookalike, b"not Sluice's").unwrap();
    setup.engine.remove(running.id, false).await.unwrap();
    assert!(!first.exists(), "the work folder is gone");
    assert_eq!(
        setup.engine.get(running.id).await.unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(fs::read(setup.dir().join("notes.txt")).unwrap(), b"keep me");
    assert_eq!(fs::read(&lookalike).unwrap(), b"not Sluice's");

    // Paused, with a file of someone else's in its folder: that file and its folder stay.
    let second = setup
        .offer("/b/index.m3u8", Some("Second"), StartMode::Now)
        .await;
    wait_parts(&setup.engine, second.id, 1).await;
    let paused = setup.engine.pause(second.id).await.unwrap();
    let folder = work_dir(&paused);
    fs::write(folder.join("mine.txt"), b"mine").unwrap();
    setup.engine.remove(second.id, false).await.unwrap();
    assert_eq!(names_in(&folder), vec!["mine.txt".to_owned()]);
}

// ---------------------------------------------------------------------------------------
// A stream that changed (E14), FFmpeg gone (E17), and the finish table.

/// Pauses a slow lone-playlist stream of `count` parts at `/s` once a part is complete, after
/// serving `count` parts from seed `seed`.
async fn paused_stream(setup: &Setup, count: u32, seed: u64) -> Download {
    serve_stream(&setup.server, "/s", count, 16 * KIB, seed, Some(32 * 1024));
    let added = setup
        .offer("/s/index.m3u8", Some("Clip"), StartMode::Now)
        .await;
    wait_parts(&setup.engine, added.id, 1).await;
    let paused = setup.engine.pause(added.id).await.unwrap();
    assert_eq!(paused.status, DownloadStatus::Paused);
    paused
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_that_changed_starts_over() {
    let media = MediaConfig {
        max_restarts: 1,
        ..MediaConfig::default()
    };
    let setup = Setup::with(media, one_connection()).await;
    let paused = paused_stream(&setup, 4, 60).await;
    let before = setup.server.requests_to("/s/seg0.ts").len();

    // The playlist now lists other parts.
    let parts = serve_stream(&setup.server, "/s", 6, 16 * KIB, 600, None);
    setup.engine.start(paused.id).await.unwrap();
    let done = wait_status(&setup.engine, paused.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    assert_eq!(done.stream.as_ref().unwrap().parts_total, Some(6));
    assert_eq!(done.file_name, "Clip.ts", "starting over keeps the name");
    assert_eq!(
        setup.server.requests_to("/s/seg0.ts").len(),
        before + 1,
        "the old parts went, and every part was fetched again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_that_keeps_changing_fails() {
    let media = MediaConfig {
        max_restarts: 0,
        ..MediaConfig::default()
    };
    let setup = Setup::with(media, one_connection()).await;
    let paused = paused_stream(&setup, 4, 61).await;
    serve_stream(&setup.server, "/s", 6, 16 * KIB, 610, None);

    setup.engine.start(paused.id).await.unwrap();
    let failed = wait_status(&setup.engine, paused.id, DownloadStatus::Failed).await;
    let error = failed.error.unwrap();
    assert_eq!(error.code, ErrorCode::HttpStatus);
    assert_eq!(
        error.message,
        "The stream kept changing on 127.0.0.1 during the download"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stored_plan_that_needs_ffmpeg_fails_when_ffmpeg_is_gone() {
    let data = tempfile::tempdir().unwrap();
    // Any file is FFmpeg to the plan: it is run only once every part is in.
    let fake = data.path().join("ffmpeg.exe");
    fs::write(&fake, b"not a program").unwrap();
    let settings = SettingsPatch {
        ffmpeg_path: Some(path_text(&fake)),
        ..one_connection()
    };
    let setup = Setup::with(MediaConfig::default(), settings).await;
    let paused = paused_stream(&setup, 4, 62).await;
    assert_eq!(plan_json(&paused)["output"], "ffmpeg");
    assert_eq!(paused.file_name, "Clip.mp4");

    setup
        .engine
        .update_settings(SettingsPatch {
            ffmpeg_path: Some(missing_ffmpeg(data.path())),
            ..Default::default()
        })
        .await
        .unwrap();
    let before = setup.server.log().len();
    setup.engine.start(paused.id).await.unwrap();
    let failed = wait_status(&setup.engine, paused.id, DownloadStatus::Failed).await;
    let error = failed.error.unwrap();
    assert_eq!(error.code, ErrorCode::FfmpegMissing);
    assert_eq!(
        error.message,
        "This download needs FFmpeg, which was not found"
    );
    assert_eq!(setup.server.log().len(), before, "nothing more was fetched");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ffmpeg_that_cannot_start_fails_the_download_and_keeps_the_track() {
    let data = tempfile::tempdir().unwrap();
    let fake = data.path().join("ffmpeg.exe");
    fs::write(&fake, b"not a program").unwrap();
    let setup = Setup::with(
        MediaConfig::default(),
        SettingsPatch {
            ffmpeg_path: Some(path_text(&fake)),
            ..Default::default()
        },
    )
    .await;
    let parts = serve_stream(&setup.server, "/s", 3, 8 * KIB, 63, None);
    let added = setup
        .offer("/s/index.m3u8", Some("Clip"), StartMode::Now)
        .await;

    let failed = wait_status(&setup.engine, added.id, DownloadStatus::Failed).await;
    let error = failed.error.clone().unwrap();
    assert_eq!(error.code, ErrorCode::FfmpegMissing);
    assert_eq!(error.message, "FFmpeg could not be started");
    // The appended track stays, so FFmpeg found later needs no part again.
    let track = work_dir(&failed).join("video.part");
    assert_eq!(fs::read(track).unwrap(), parts.concat());
}

/// Pauses a stream, then closes the engine, so a test can set up what a crash at a later
/// moment would leave. Returns the paused row.
async fn closed_after_a_pause(data: &Path, downloads: &Path, server: &Server) -> Download {
    let engine = open(data, downloads, MediaConfig::default());
    engine
        .update_settings(SettingsPatch {
            ffmpeg_path: Some(missing_ffmpeg(data)),
            ..one_connection()
        })
        .await
        .unwrap();
    serve_stream(server, "/s", 4, 16 * KIB, 64, Some(32 * 1024));
    let mut new = NewDownload::new(server.url("/s/index.m3u8"), DownloadSource::Browser);
    new.title = Some("Clip".into());
    new.start = StartMode::Now;
    let added = engine.add(new).await.unwrap();
    wait_parts(&engine, added.id, 1).await;
    let paused = engine.pause(added.id).await.unwrap();
    engine.shutdown().await;
    for n in 0..4 {
        server.set_rate(&format!("/s/seg{n}.ts"), None);
    }
    paused
}

/// Q26 on the closed engine's database: the output's size is stored.
fn output_ready(data: &Path, id: DownloadId, size: u64) {
    let store = Store::open(&DataDirs::new(data.to_path_buf()).database()).unwrap();
    store.stream_output_ready(id.0, size).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_output_in_the_folder_is_finished_without_fetching() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let paused = closed_after_a_pause(data.path(), downloads.path(), &server).await;
    // A crash after Q26, before the output moved.
    let output = b"the finished output".to_vec();
    fs::write(work_dir(&paused).join("out.ts"), &output).unwrap();
    output_ready(data.path(), paused.id, output.len() as u64);

    let engine = open(data.path(), downloads.path(), MediaConfig::default());
    let before = server.log().len();
    engine.start(paused.id).await.unwrap();
    let done = wait_status(&engine, paused.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), output);
    assert_eq!(server.log().len(), before, "nothing was fetched");
    assert!(!work_dir(&paused).exists());
    let zone = fs::read_to_string(zone_stream(&done.target_path())).unwrap();
    assert!(zone.contains("ZoneId=3"), "{zone}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_output_already_in_place_is_completed_without_a_copy() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let paused = closed_after_a_pause(data.path(), downloads.path(), &server).await;
    // A crash after the output moved, before Q19.
    let output = b"already in place".to_vec();
    fs::write(paused.target_path(), &output).unwrap();
    output_ready(data.path(), paused.id, output.len() as u64);

    let engine = open(data.path(), downloads.path(), MediaConfig::default());
    let before = server.log().len();
    engine.start(paused.id).await.unwrap();
    let done = wait_status(&engine, paused.id, DownloadStatus::Completed).await;
    assert_eq!(done.file_name, paused.file_name);
    assert_eq!(fs::read(done.target_path()).unwrap(), output);
    assert_eq!(server.log().len(), before, "nothing was fetched");
    assert!(!work_dir(&paused).exists(), "the folder was cleaned up");
    assert_eq!(names_in(downloads.path()), vec![paused.file_name.clone()]);
}

/// R8-1: a crash after "Finish" removed the work folder and before Q19. The output is in place,
/// so it is completed as it is: no request, no second copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_output_in_place_completes_when_its_work_folder_is_gone() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let paused = closed_after_a_pause(data.path(), downloads.path(), &server).await;
    let output = b"already in place, folder gone".to_vec();
    fs::write(paused.target_path(), &output).unwrap();
    output_ready(data.path(), paused.id, output.len() as u64);
    fs::remove_dir_all(work_dir(&paused)).unwrap();

    let engine = open(data.path(), downloads.path(), MediaConfig::default());
    let before = server.log().len();
    engine.start(paused.id).await.unwrap();
    let done = wait_status(&engine, paused.id, DownloadStatus::Completed).await;
    assert_eq!(done.file_name, paused.file_name);
    assert_eq!(fs::read(done.target_path()).unwrap(), output);
    assert_eq!(server.log().len(), before, "nothing was fetched");
    assert_eq!(names_in(downloads.path()), vec![paused.file_name.clone()]);
    let zone = fs::read_to_string(zone_stream(&done.target_path())).unwrap();
    assert!(zone.contains("ZoneId=3"), "{zone}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_output_starts_the_stream_over() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let paused = closed_after_a_pause(data.path(), downloads.path(), &server).await;
    // Q26 stored a size, but no output is in the folder, and the target holds someone
    // else's file of another size.
    output_ready(data.path(), paused.id, 12_345);
    fs::write(paused.target_path(), b"someone else's").unwrap();
    let before = server.requests_to("/s/seg0.ts").len();

    let engine = open(data.path(), downloads.path(), MediaConfig::default());
    engine.start(paused.id).await.unwrap();
    let done = wait_status(&engine, paused.id, DownloadStatus::Completed).await;
    let parts: Vec<Vec<u8>> = (0..4).map(|n| pattern(16 * KIB, 64 + n)).collect();
    assert_eq!(
        done.file_name, "Clip (1).ts",
        "the file at the target stays"
    );
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    assert_eq!(fs::read(paused.target_path()).unwrap(), b"someone else's");
    assert_eq!(server.requests_to("/s/seg0.ts").len(), before + 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_work_folder_that_is_gone_starts_the_stream_over() {
    let setup = Setup::one_at_a_time().await;
    let paused = paused_stream(&setup, 4, 65).await;
    fs::remove_dir_all(work_dir(&paused)).unwrap();
    for n in 0..4 {
        setup.server.set_rate(&format!("/s/seg{n}.ts"), None);
    }
    let before = setup.server.requests_to("/s/seg0.ts").len();

    setup.engine.start(paused.id).await.unwrap();
    let done = wait_status(&setup.engine, paused.id, DownloadStatus::Completed).await;
    let parts: Vec<Vec<u8>> = (0..4).map(|n| pattern(16 * KIB, 65 + n)).collect();
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    assert_eq!(setup.server.requests_to("/s/seg0.ts").len(), before + 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_part_on_disk_finishes_without_reading_the_manifests() {
    let data = tempfile::tempdir().unwrap();
    let downloads = tempfile::tempdir().unwrap();
    let server = Server::start().await;
    let paused = closed_after_a_pause(data.path(), downloads.path(), &server).await;
    // A crash after the last part, before the append: every part is in the folder.
    let parts: Vec<Vec<u8>> = (0..4).map(|n| pattern(16 * KIB, 64 + n)).collect();
    let track = work_dir(&paused).join("v");
    for (n, part) in parts.iter().enumerate() {
        fs::write(track.join(format!("{n:06}.seg")), part).unwrap();
    }
    // The server no longer has the stream: the parts on disk are all it needs.
    server.refuse("/s/index.m3u8", 404);

    let engine = open(data.path(), downloads.path(), MediaConfig::default());
    let before = server.log().len();
    engine.start(paused.id).await.unwrap();
    let done = wait_status(&engine, paused.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    assert_eq!(server.log().len(), before, "nothing was asked for");
    assert!(!work_dir(&paused).exists());
}

// ---------------------------------------------------------------------------------------
// DASH, byte ranges, renewed addresses, and progress.

const DASH_VIDEO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT12S" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-live:2011">
  <Period id="0">
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <SegmentTemplate timescale="1000" duration="4000" startNumber="1" initialization="video/$RepresentationID$/init.mp4" media="video/$RepresentationID$/seg-$Number$.m4s"/>
      <Representation id="v1" bandwidth="2500000" width="1280" height="720" codecs="avc1.64001f"/>
    </AdaptationSet>
  </Period>
</MPD>
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dash_stream_completes_as_appended() {
    let setup = Setup::new().await;
    setup.serve_text("/dash/manifest.mpd", DASH_VIDEO, DASH_TYPE);
    let mut expected = Vec::new();
    for (n, name) in ["init.mp4", "seg-1.m4s", "seg-2.m4s", "seg-3.m4s"]
        .iter()
        .enumerate()
    {
        let body = pattern(6 * KIB, 80 + n as u64);
        setup.server.serve(
            &format!("/dash/video/v1/{name}"),
            Resource::new(body.clone()).content_type(Some("video/mp4")),
        );
        expected.extend(body);
    }
    let added = setup
        .offer("/dash/manifest.mpd", Some("Film"), StartMode::Now)
        .await;
    assert_eq!(kind(&added), Some(StreamKind::Dash));

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(done.file_name, "Film (720p).mp4");
    assert_eq!(fs::read(done.target_path()).unwrap(), expected);
    assert_eq!(done.stream.as_ref().unwrap().parts_total, Some(4));
}

/// A version 0 `sidx` box whose references are `sizes` bytes long, right after the box.
fn sidx_box(sizes: &[u32]) -> Vec<u8> {
    let mut body = vec![0, 0, 0, 0];
    body.extend(1u32.to_be_bytes()); // reference_ID
    body.extend(48_000u32.to_be_bytes()); // timescale
    body.extend(0u32.to_be_bytes()); // earliest_presentation_time
    body.extend(0u32.to_be_bytes()); // first_offset
    body.extend([0, 0]);
    body.extend(u16::try_from(sizes.len()).unwrap().to_be_bytes());
    for size in sizes {
        body.extend(size.to_be_bytes());
        body.extend(96_000u32.to_be_bytes());
        body.extend(0x9000_0000u32.to_be_bytes());
    }
    let mut boxed = u32::try_from(body.len() + 8)
        .unwrap()
        .to_be_bytes()
        .to_vec();
    boxed.extend(b"sidx");
    boxed.extend(body);
    boxed
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dash_segment_base_stream_reads_its_index() {
    let setup = Setup::new().await;
    let init = pattern(100, 90);
    let index = sidx_box(&[1000, 1000, 1000]);
    let segments = pattern(3000, 91);
    let mut file = init.clone();
    file.extend(&index);
    file.extend(&segments);
    setup.server.serve(
        "/song/audio.mp4",
        Resource::new(file).content_type(Some("audio/mp4")),
    );
    let index_last = 100 + index.len() - 1;
    let manifest = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT6S" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011">
  <Period id="0">
    <AdaptationSet contentType="audio" mimeType="audio/mp4">
      <Representation id="a1" bandwidth="128000" codecs="mp4a.40.2">
        <BaseURL>audio.mp4</BaseURL>
        <SegmentBase indexRange="100-{index_last}"><Initialization range="0-99"/></SegmentBase>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>
"#
    );
    setup.serve_text("/song/manifest.mpd", &manifest, DASH_TYPE);
    let added = setup
        .offer("/song/manifest.mpd", Some("Song"), StartMode::Now)
        .await;

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    // Audio only, as appended: the init section, then the segments the index lists.
    assert_eq!(done.file_name, "Song.m4a");
    assert_eq!(
        fs::read(done.target_path()).unwrap(),
        [init, segments].concat()
    );
    let ranges: BTreeSet<String> = setup
        .server
        .requests_to("/song/audio.mp4")
        .into_iter()
        .map(|request| request.range.expect("every request asks for a range"))
        .collect();
    let first = 100 + index.len();
    let expected: BTreeSet<String> = [
        "bytes=0-99".to_owned(),
        format!("bytes=100-{index_last}"),
        format!("bytes={first}-{}", first + 999),
        format!("bytes={}-{}", first + 1000, first + 1999),
        format!("bytes={}-{}", first + 2000, first + 2999),
    ]
    .into_iter()
    .collect();
    assert_eq!(ranges, expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_byte_range_hls_stream_asks_for_its_ranges() {
    let setup = Setup::new().await;
    let file = pattern(30 * KIB, 95);
    setup.server.serve(
        "/br/all.ts",
        Resource::new(file.clone()).content_type(Some("video/mp2t")),
    );
    let part = 10 * KIB;
    let playlist = format!(
        "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:4\n\
         #EXTINF:4.0,\n#EXT-X-BYTERANGE:{part}@0\nall.ts\n\
         #EXTINF:4.0,\n#EXT-X-BYTERANGE:{part}\nall.ts\n\
         #EXTINF:4.0,\n#EXT-X-BYTERANGE:{part}\nall.ts\n#EXT-X-ENDLIST\n"
    );
    setup.serve_text("/br/index.m3u8", &playlist, HLS_TYPE);
    let added = setup.offer("/br/index.m3u8", None, StartMode::Now).await;

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), file);
    let mut ranges: Vec<String> = setup
        .server
        .requests_to("/br/all.ts")
        .into_iter()
        .map(|request| request.range.expect("a range"))
        .collect();
    ranges.sort();
    assert_eq!(
        ranges,
        ["bytes=0-10239", "bytes=10240-20479", "bytes=20480-30719"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_expired_part_address_is_renewed_from_the_playlist() {
    let setup = Setup::new().await;
    let parts = serve_stream(&setup.server, "/x", 3, 8 * KIB, 97, None);
    setup.server.fault_nth(
        "/x/seg1.ts",
        1,
        Fault::Status {
            status: 403,
            retry_after: None,
        },
    );
    let added = setup.offer("/x/index.m3u8", None, StartMode::Now).await;

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(fs::read(done.target_path()).unwrap(), parts.concat());
    // C8: the playlist was read again for the part's new address.
    assert_eq!(setup.server.requests_to("/x/index.m3u8").len(), 2);
    assert_eq!(setup.server.requests_to("/x/seg1.ts").len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn progress_and_checkpoints_carry_the_part_counts() {
    let setup = Setup::one_at_a_time().await;
    serve_stream(&setup.server, "/p", 4, 16 * KIB, 98, Some(64 * 1024));
    let mut events = setup.engine.subscribe();
    let added = setup.offer("/p/index.m3u8", None, StartMode::Now).await;
    let mut ticks = Vec::new();
    let mut rows = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(20), events.recv())
            .await
            .expect("the stream ends")
            .unwrap();
        match event {
            EngineEvent::Progress(batch) => {
                ticks.extend(batch.iter().filter(|tick| tick.id == added.id.0).cloned());
            }
            EngineEvent::Upserted(row) if row.id == added.id => {
                let done = row.status == DownloadStatus::Completed;
                rows.push(row);
                if done {
                    break;
                }
            }
            _ => {}
        }
    }
    assert!(!ticks.is_empty());
    for tick in &ticks {
        assert!(tick.parts_done.is_some_and(|done| done <= 4), "{tick:?}");
        assert_eq!((tick.eta_secs, tick.total_bytes), (None, None), "{tick:?}");
    }
    assert!(ticks.iter().any(|tick| tick.parts_total == Some(4)));
    // The window reads progress from the rows: a checkpoint between the first part and the
    // last stored the parts done.
    assert!(
        rows.iter().any(|row| {
            row.status == DownloadStatus::Active
                && row
                    .stream
                    .as_ref()
                    .is_some_and(|stream| stream.parts_done > 0 && stream.parts_done < 4)
        }),
        "{rows:#?}"
    );
    // E8: the output's size is stored, and sent, while the row is still active, before the
    // output moves (Q26).
    let size = (4 * 16 * KIB) as u64;
    let before_done = &rows[rows.len() - 2];
    assert_eq!(
        (
            before_done.status,
            before_done.total_bytes,
            before_done.received_bytes
        ),
        (DownloadStatus::Active, Some(size), size),
        "{rows:#?}"
    );
}

// ---------------------------------------------------------------------------------------
// With FFmpeg (plan T8, C10): ignored by default; run with `--include-ignored`.

fn search() -> Vec<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect()
}

fn ffmpeg_tool(name: &str) -> PathBuf {
    search()
        .into_iter()
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("{name} is on PATH"))
}

/// Makes `path` with FFmpeg from `args`.
fn make(path: &Path, args: &[&str]) {
    let status = Command::new(ffmpeg_tool("ffmpeg.exe"))
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "making {} failed", path.display());
}

/// `<type>:<codec>` of each stream in `path`, and its container, by ffprobe.
fn probe(path: &Path) -> (String, Vec<String>) {
    let output = Command::new(ffmpeg_tool("ffprobe.exe"))
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=format_name:stream=codec_type,codec_name",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let format = json["format"]["format_name"].as_str().unwrap().to_owned();
    let streams = json["streams"]
        .as_array()
        .unwrap()
        .iter()
        .map(|stream| {
            format!(
                "{}:{}",
                stream["codec_type"].as_str().unwrap(),
                stream["codec_name"].as_str().unwrap()
            )
        })
        .collect();
    (format, streams)
}

/// An engine that finds FFmpeg on `PATH`, as the app does.
async fn with_ffmpeg() -> Setup {
    let media = MediaConfig {
        ffmpeg_search: search(),
        ..MediaConfig::default()
    };
    Setup::with(
        media,
        SettingsPatch {
            ffmpeg_path: Some(String::new()),
            ..Default::default()
        },
    )
    .await
}

/// Serves `file` as the one part of a lone media playlist at `<dir>/index.m3u8`.
fn serve_one_part(server: &Server, dir: &str, file: &Path) {
    server.serve(
        &format!("{dir}/seg0.ts"),
        Resource::new(fs::read(file).unwrap()).content_type(Some("video/mp2t")),
    );
    serve_text(
        server,
        &format!("{dir}/index.m3u8"),
        &media_playlist(1, true),
        HLS_TYPE,
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs ffmpeg.exe and ffprobe.exe on PATH"]
async fn separate_video_and_audio_are_joined_into_an_mp4() {
    let made = tempfile::tempdir().unwrap();
    let video = made.path().join("video.ts");
    let audio = made.path().join("audio.ts");
    make(
        &video,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=160x120:rate=10",
            "-c:v",
            "mpeg4",
            "-f",
            "mpegts",
        ],
    );
    make(
        &audio,
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=duration=2",
            "-c:a",
            "aac",
            "-f",
            "mpegts",
        ],
    );
    let setup = with_ffmpeg().await;
    serve_one_part(&setup.server, "/movie/video", &video);
    serve_one_part(&setup.server, "/movie/audio", &audio);
    setup.serve_text(
        "/movie/master.m3u8",
        &VIDEO_AND_AUDIO.replace("1280x720", "160x120"),
        HLS_TYPE,
    );
    let added = setup
        .offer("/movie/master.m3u8", Some("Movie"), StartMode::Now)
        .await;

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(done.file_name, "Movie (120p).mp4");
    let (format, streams) = probe(&done.target_path());
    assert!(format.contains("mp4"), "{format}");
    assert_eq!(streams, ["video:mpeg4", "audio:aac"]);
    assert_eq!(
        done.total_bytes,
        Some(fs::metadata(done.target_path()).unwrap().len())
    );
    assert_eq!(names_in(setup.dir()), vec!["Movie (120p).mp4".to_owned()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs ffmpeg.exe and ffprobe.exe on PATH"]
async fn a_single_track_is_remuxed_into_an_mp4() {
    let made = tempfile::tempdir().unwrap();
    let both = made.path().join("both.ts");
    make(
        &both,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=160x120:rate=10",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=2",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-shortest",
            "-f",
            "mpegts",
        ],
    );
    let setup = with_ffmpeg().await;
    serve_one_part(&setup.server, "/clip", &both);
    let added = setup
        .offer("/clip/index.m3u8", Some("Clip"), StartMode::Now)
        .await;

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(done.file_name, "Clip.mp4");
    let (format, streams) = probe(&done.target_path());
    assert!(format.contains("mp4"), "{format}");
    assert_eq!(streams, ["video:mpeg4", "audio:aac"]);
    // E8: the size is the output's, not the parts'.
    let size = fs::metadata(done.target_path()).unwrap().len();
    assert_ne!(size, fs::metadata(&both).unwrap().len());
    assert_eq!((done.total_bytes, done.received_bytes), (Some(size), size));
}

/// One WebM representation whose whole file is its one part.
const WEBM_DASH: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT2S" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011">
  <Period id="0">
    <AdaptationSet contentType="video" mimeType="video/webm">
      <Representation id="w1" bandwidth="500000" width="160" height="120" codecs="wmv2">
        <BaseURL>old.mkv</BaseURL>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs ffmpeg.exe and ffprobe.exe on PATH"]
async fn a_matroska_fallback_changes_only_the_extension() {
    let made = tempfile::tempdir().unwrap();
    let track = made.path().join("old.mkv");
    // MP4 refuses WMV2, so the remux goes into Matroska (G "Matroska fallback").
    make(
        &track,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=160x120:rate=10",
            "-c:v",
            "wmv2",
            "-f",
            "matroska",
        ],
    );
    let setup = with_ffmpeg().await;
    setup.server.serve(
        "/old/old.mkv",
        Resource::new(fs::read(&track).unwrap()).content_type(Some("video/webm")),
    );
    setup.serve_text("/old/manifest.mpd", WEBM_DASH, DASH_TYPE);
    let added = setup
        .offer("/old/manifest.mpd", Some("Old"), StartMode::Now)
        .await;

    let done = wait_status(&setup.engine, added.id, DownloadStatus::Completed).await;
    assert_eq!(done.file_name, "Old (120p).mkv");
    let (format, streams) = probe(&done.target_path());
    assert!(format.contains("matroska"), "{format}");
    assert_eq!(streams, ["video:wmv2"]);
    assert_eq!(names_in(setup.dir()), vec!["Old (120p).mkv".to_owned()]);
}

/// Step 10, T10-1 and T10-2: a playlist whose byte range or init section the parser drops, one
/// whose segment address is not UTF-8, and manifests too large to parse safely each fail as
/// `unsupported_stream` before any part is asked for, without a work folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreadable_or_oversized_manifests_fail_before_any_segment_request() {
    let setup = Setup::new().await;
    let playlist = media_playlist(2, true);
    let cases: [(&str, Vec<u8>, &str, &str); 5] = [
        (
            "/range/index.m3u8",
            playlist
                .replacen("seg0.ts", "#EXT-X-BYTERANGE:-1@0\nseg0.ts", 1)
                .into_bytes(),
            HLS_TYPE,
            "The playlist has a byte range Sluice cannot read",
        ),
        (
            "/map/index.m3u8",
            playlist
                .replacen("#EXTINF", "#EXT-X-MAP:BYTERANGE=\"5@0\"\n#EXTINF", 1)
                .into_bytes(),
            HLS_TYPE,
            "The playlist has an init section Sluice cannot read",
        ),
        (
            "/bytes/index.m3u8",
            {
                // One byte that is not UTF-8 in the first segment's address.
                let mut bytes = playlist.replacen("seg0.ts", "seg0~.ts", 1).into_bytes();
                let at = bytes.iter().position(|&byte| byte == b'~').unwrap();
                bytes[at] = 0xff;
                bytes
            },
            HLS_TYPE,
            "The playlist has a line Sluice cannot read",
        ),
        (
            "/lines/index.m3u8",
            format!(
                "#EXTM3U\n#EXT-X-TARGETDURATION:1\n{}#EXT-X-ENDLIST\n",
                "#EXTINF:1,\nseg0.ts\n".repeat(200_001)
            )
            .into_bytes(),
            HLS_TYPE,
            "The playlist has more than 400,000 lines",
        ),
        (
            "/periods/manifest.mpd",
            format!(
                "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
                 mediaPresentationDuration=\"PT8S\">{}</MPD>",
                "<Period/>".repeat(150_001)
            )
            .into_bytes(),
            DASH_TYPE,
            "The manifest has more than 150,000 elements",
        ),
    ];
    for (path, body, content_type, _) in &cases {
        setup.server.serve(
            path,
            Resource::new(body.clone()).content_type(Some(content_type)),
        );
        let dir = path.rsplit_once('/').unwrap().0;
        setup.serve_parts(dir, 2, 4 * KIB, 9);
    }
    for (path, _, _, message) in &cases {
        let added = setup.offer(path, Some("Hostile"), StartMode::Now).await;
        let failed = wait_status(&setup.engine, added.id, DownloadStatus::Failed).await;
        let error = failed.error.clone().unwrap();
        assert_eq!(
            (error.code, error.message.as_str()),
            (ErrorCode::UnsupportedStream, *message),
            "{path}"
        );
        assert_eq!(failed.stream.as_ref().unwrap().media_dir, None, "{path}");
    }
    assert!(
        !names_in(setup.dir())
            .iter()
            .any(|name| name.ends_with(".sluice-media")),
        "no work folder: {:?}",
        names_in(setup.dir())
    );
    only_manifests_requested(&setup.server);
}
