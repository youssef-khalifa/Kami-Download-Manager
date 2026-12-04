//! Probes through the engine (media-capture plan T11; API design, B "`probe_media`"): what a
//! download of each listed manifest would get, read without fetching a part, writing to the
//! store or the disk, or starting anything. Against the local test server.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use sluice_engine::{Engine, EngineConfig, EngineError, ListQuery, MediaConfig, TransferConfig};
use sluice_protocol::browser::{MediaInfo, MediaItemInfo, ProbeItem, ProbeMedia};
use sluice_protocol::{
    DownloadSource, DownloadStatus, ErrorCode, SettingsPatch, StartMode, StreamKind, StreamMedia,
};
use tempfile::TempDir;

use support::{Fault, Resource, Server};

const HLS_TYPE: &str = "application/vnd.apple.mpegurl";
const DASH_TYPE: &str = "application/dash+xml";

fn fast() -> TransferConfig {
    TransferConfig {
        connect_timeout: Duration::from_secs(5),
        backoff_base: Duration::from_millis(10),
        backoff_cap: Duration::from_millis(100),
        checkpoint_interval: Duration::from_millis(100),
        progress_interval: Duration::from_millis(50),
        ..TransferConfig::default()
    }
}

/// An engine on temporary folders, with an FFmpeg setting that names a missing file unless
/// `ffmpeg` is set, and the server the manifests come from. The engine comes first, so it
/// closes before the folders go.
struct Setup {
    engine: Engine,
    server: Server,
    data: TempDir,
    downloads: TempDir,
}

impl Setup {
    async fn new() -> Setup {
        Self::with(MediaConfig::default(), false).await
    }

    async fn with(media: MediaConfig, ffmpeg: bool) -> Setup {
        let data = tempfile::tempdir().unwrap();
        let downloads = tempfile::tempdir().unwrap();
        let engine = Engine::open(EngineConfig {
            data_dir: data.path().to_path_buf(),
            default_download_dir: downloads.path().to_path_buf(),
            transfer: fast(),
            media,
            runtime: tokio::runtime::Handle::current(),
        })
        .expect("engine opens");
        let program = data.path().join("ffmpeg").join("ffmpeg.exe");
        if ffmpeg {
            // Finding FFmpeg looks only for the file: a probe never runs it.
            fs::create_dir_all(program.parent().unwrap()).unwrap();
            fs::write(&program, b"not run").unwrap();
        }
        engine
            .update_settings(SettingsPatch {
                ffmpeg_path: Some(program.to_str().unwrap().to_owned()),
                ..Default::default()
            })
            .await
            .unwrap();
        Setup {
            engine,
            server: Server::start().await,
            data,
            downloads,
        }
    }

    fn text(&self, path: &str, text: &str, content_type: &str) {
        self.server.serve(
            path,
            Resource::new(text.as_bytes().to_vec()).content_type(Some(content_type)),
        );
    }

    fn hls(&self, path: &str) -> ProbeItem {
        item(self.server.url(path), StreamKind::Hls)
    }

    fn dash(&self, path: &str) -> ProbeItem {
        item(self.server.url(path), StreamKind::Dash)
    }

    async fn probe(&self, items: Vec<ProbeItem>) -> Vec<MediaItemInfo> {
        let asked = items.len();
        let info = self
            .engine
            .probe_media(ProbeMedia { items }, None)
            .await
            .expect("the probe answers");
        assert_eq!(info.items.len(), asked, "one answer per item, in order");
        info.items
    }
}

fn item(url: String, stream: StreamKind) -> ProbeItem {
    ProbeItem {
        url,
        stream,
        referrer: None,
    }
}

fn code(info: &MediaItemInfo) -> Option<ErrorCode> {
    info.problem.as_ref().map(|problem| problem.code)
}

/// A media playlist of `count` MPEG-TS segments of 4 s, ended or live.
fn media_playlist(count: u32, ended: bool) -> String {
    let mut text = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n");
    for n in 0..count {
        text.push_str(&format!("#EXTINF:4.000,\nseg{n}.ts\n"));
    }
    if ended {
        text.push_str("#EXT-X-ENDLIST\n");
    }
    text
}

/// Every request the server saw was for a manifest: no part, no key, no index.
fn only_manifests_requested(server: &Server) {
    for request in server.log() {
        let path = request.target.split(['?', '#']).next().unwrap_or_default();
        assert!(
            path.ends_with(".m3u8") || path.ends_with(".mpd"),
            "a probe asked for {}",
            request.target
        );
        assert_eq!(request.range, None, "a probe asked for a range");
    }
}

const TWO_VARIANTS: &str = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION=1280x720,CODECS=\"avc1.64001f,mp4a.40.2\"
v720/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4500000,RESOLUTION=1920x1080,CODECS=\"avc1.640028,mp4a.40.2\"
v1080/index.m3u8
";

const VIDEO_AND_AUDIO: &str = "#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,AUTOSELECT=YES,URI=\"audio/index.m3u8\"
#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720,CODECS=\"avc1.64001f,mp4a.40.2\",AUDIO=\"aud\"
video/index.m3u8
";

const AUDIO_ONLY: &str = "#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=64000,CODECS=\"mp4a.40.5\"
low/index.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=128000,CODECS=\"mp4a.40.2\"
high/index.m3u8
";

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

const DASH_AUDIO_INDEXED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" minBufferTime="PT2S" profiles="urn:mpeg:dash:profile:isoff-on-demand:2011">
  <Period id="0" duration="PT30S">
    <AdaptationSet contentType="audio" mimeType="audio/mp4">
      <Representation id="a1" bandwidth="128000" codecs="mp4a.40.2">
        <BaseURL>song.m4a</BaseURL>
        <SegmentBase indexRange="700-899"><Initialization range="0-699"/></SegmentBase>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>
"#;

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

// ---------------------------------------------------------------------------------------
// The request.

#[tokio::test]
async fn a_probe_asks_about_one_to_twenty_addresses() {
    let setup = Setup::new().await;
    setup.text("/a/index.m3u8", &media_playlist(1, true), HLS_TYPE);
    for count in [0, 21] {
        let items = vec![setup.hls("/a/index.m3u8"); count];
        let refused = setup
            .engine
            .probe_media(ProbeMedia { items }, None)
            .await
            .expect_err("refused");
        let body = refused.to_body();
        assert_eq!(
            (body.code, body.field.as_deref()),
            (ErrorCode::InvalidRequest, Some("items")),
            "{count} items"
        );
    }
    assert!(
        setup.server.log().is_empty(),
        "a refused probe reads nothing"
    );
    let answers = setup.probe(vec![setup.hls("/a/index.m3u8"); 20]).await;
    assert!(answers.iter().all(|info| info.problem.is_none()));
    // Within one probe, each address is read once.
    assert_eq!(setup.server.requests_to("/a/index.m3u8").len(), 1);
}

#[tokio::test]
async fn an_address_sluice_cannot_fetch_is_that_items_problem() {
    let setup = Setup::new().await;
    setup.text("/a/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    let answers = setup
        .probe(vec![
            item("file:///C:/videos/index.m3u8".into(), StreamKind::Hls),
            item("not an address".into(), StreamKind::Hls),
            item("http://user:pass@127.0.0.1/x.m3u8".into(), StreamKind::Hls),
            setup.hls("/a/index.m3u8"),
        ])
        .await;
    assert_eq!(code(&answers[0]), Some(ErrorCode::UnsupportedScheme));
    assert_eq!(code(&answers[1]), Some(ErrorCode::InvalidRequest));
    assert_eq!(code(&answers[2]), Some(ErrorCode::InvalidRequest));
    assert_eq!(answers[3].problem, None);
    assert_eq!(answers[3].duration_ms, Some(8_000));
}

// ---------------------------------------------------------------------------------------
// What a probe says about a stream.

#[tokio::test]
async fn a_master_gives_its_label_and_length_and_the_playlists_it_lists_point_to_it() {
    let setup = Setup::new().await;
    setup.text("/talk/master.m3u8", TWO_VARIANTS, HLS_TYPE);
    setup.text("/talk/v720/index.m3u8", &media_playlist(3, true), HLS_TYPE);
    setup.text("/talk/v1080/index.m3u8", &media_playlist(3, true), HLS_TYPE);
    setup.text("/other/index.m3u8", &media_playlist(5, true), HLS_TYPE);

    let answers = setup
        .probe(vec![
            setup.hls("/talk/v1080/index.m3u8"),
            setup.hls("/talk/master.m3u8"),
            setup.hls("/talk/v720/index.m3u8#t=10"),
            setup.hls("/other/index.m3u8"),
        ])
        .await;
    // C6 chose 1080p; the length is the chosen playlist's.
    assert_eq!(
        answers[1],
        MediaItemInfo {
            media: Some(StreamMedia::Video),
            quality: Some("1080p".into()),
            duration_ms: Some(12_000),
            part_of: None,
            problem: None,
        }
    );
    // A lone media playlist cannot tell its media or its quality. A listed variant points to
    // its master, whatever its place in the request and without its fragment.
    assert_eq!(
        answers[0],
        MediaItemInfo {
            duration_ms: Some(12_000),
            part_of: Some(1),
            ..Default::default()
        }
    );
    assert_eq!(answers[2].part_of, Some(1));
    assert_eq!(answers[2].duration_ms, Some(12_000));
    assert_eq!(answers[3].part_of, None);
    assert_eq!(answers[3].duration_ms, Some(20_000));

    // Each address once, though the chosen variant is also an item; no part.
    for path in [
        "/talk/master.m3u8",
        "/talk/v1080/index.m3u8",
        "/talk/v720/index.m3u8",
        "/other/index.m3u8",
    ] {
        assert_eq!(setup.server.requests_to(path).len(), 1, "{path}");
    }
    only_manifests_requested(&setup.server);
}

#[tokio::test]
async fn the_first_listed_master_wins_and_a_dash_item_points_nowhere() {
    let setup = Setup::new().await;
    setup.text("/a/master.m3u8", TWO_VARIANTS, HLS_TYPE);
    let elsewhere = TWO_VARIANTS
        .replace("v720/index.m3u8", "/a/v720/index.m3u8")
        .replace("v1080/index.m3u8", "/b/v1080/index.m3u8");
    setup.text("/b/master.m3u8", &elsewhere, HLS_TYPE);
    setup.text("/a/v720/index.m3u8", &media_playlist(1, true), HLS_TYPE);
    setup.text("/a/v1080/index.m3u8", &media_playlist(1, true), HLS_TYPE);
    setup.text("/b/v1080/index.m3u8", &media_playlist(1, true), HLS_TYPE);
    // A master that lists its own address.
    setup.text(
        "/self/master.m3u8",
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nmaster.m3u8\n",
        HLS_TYPE,
    );

    let answers = setup
        .probe(vec![
            setup.hls("/a/v720/index.m3u8"),
            setup.hls("/b/master.m3u8"),
            setup.hls("/a/master.m3u8"),
            // Offered as DASH at an address a master lists.
            setup.dash("/a/v1080/index.m3u8"),
            setup.hls("/self/master.m3u8"),
        ])
        .await;
    // Both masters list /a/v720; the first in the request wins.
    assert_eq!(answers[0].part_of, Some(1));
    assert_eq!(answers[3].part_of, None, "a DASH item points nowhere");
    assert_eq!(answers[4].part_of, None, "a master is not its own");
}

#[tokio::test]
async fn a_join_without_ffmpeg_says_so_with_what_is_known() {
    let setup = Setup::new().await;
    setup.text("/movie/master.m3u8", VIDEO_AND_AUDIO, HLS_TYPE);
    setup.text(
        "/movie/video/index.m3u8",
        &media_playlist(2, true),
        HLS_TYPE,
    );
    setup.text(
        "/movie/audio/index.m3u8",
        &media_playlist(2, true),
        HLS_TYPE,
    );

    let answers = setup
        .probe(vec![
            setup.hls("/movie/master.m3u8"),
            setup.hls("/movie/audio/index.m3u8"),
        ])
        .await;
    assert_eq!(code(&answers[0]), Some(ErrorCode::FfmpegMissing));
    assert_eq!(
        answers[0].problem.as_ref().unwrap().message,
        "This stream has separate video and audio. Joining them needs FFmpeg, which was not found"
    );
    assert_eq!(answers[0].media, Some(StreamMedia::Video));
    assert_eq!(answers[0].quality.as_deref(), Some("720p"));
    assert_eq!(answers[0].duration_ms, Some(8_000));
    // An audio rendition the master lists points to it too.
    assert_eq!(answers[1].part_of, Some(0));
    only_manifests_requested(&setup.server);
}

#[tokio::test]
async fn with_ffmpeg_a_join_is_no_problem() {
    let setup = Setup::with(MediaConfig::default(), true).await;
    setup.text("/movie/master.m3u8", VIDEO_AND_AUDIO, HLS_TYPE);
    setup.text(
        "/movie/video/index.m3u8",
        &media_playlist(2, true),
        HLS_TYPE,
    );
    setup.text(
        "/movie/audio/index.m3u8",
        &media_playlist(2, true),
        HLS_TYPE,
    );

    let answers = setup.probe(vec![setup.hls("/movie/master.m3u8")]).await;
    assert_eq!(answers[0].problem, None);
    assert_eq!(answers[0].quality.as_deref(), Some("720p"));
}

#[tokio::test]
async fn audio_says_so_and_takes_its_bandwidth_as_its_label() {
    let setup = Setup::new().await;
    setup.text("/radio/master.m3u8", AUDIO_ONLY, HLS_TYPE);
    setup.text("/radio/high/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    let packed = media_playlist(3, true).replace(".ts", ".aac");
    setup.text("/radio/packed/index.m3u8", &packed, HLS_TYPE);
    setup.text("/song/manifest.mpd", DASH_AUDIO_INDEXED, DASH_TYPE);

    let answers = setup
        .probe(vec![
            setup.hls("/radio/master.m3u8"),
            setup.hls("/radio/packed/index.m3u8"),
            setup.dash("/song/manifest.mpd"),
        ])
        .await;
    assert_eq!(answers[0].media, Some(StreamMedia::Audio));
    assert_eq!(answers[0].quality.as_deref(), Some("128 kb/s"));
    assert_eq!(answers[0].problem, None);
    // Packed audio cannot hold video.
    assert_eq!(answers[1].media, Some(StreamMedia::Audio));
    assert_eq!(answers[1].quality, None);
    assert_eq!(answers[1].duration_ms, Some(12_000));
    // DASH: one document, even for an indexed representation; the period gives the length.
    assert_eq!(
        answers[2],
        MediaItemInfo {
            media: Some(StreamMedia::Audio),
            quality: Some("128 kb/s".into()),
            duration_ms: Some(30_000),
            part_of: None,
            problem: None,
        }
    );
    assert!(setup.server.requests_to("/song/song.m4a").is_empty());
    assert_eq!(setup.server.requests_to("/radio/low/index.m3u8").len(), 0);
    only_manifests_requested(&setup.server);
}

#[tokio::test]
async fn dash_video_gives_its_label_and_its_length_from_one_document() {
    let setup = Setup::new().await;
    setup.text("/film/manifest.mpd", DASH_VIDEO, DASH_TYPE);

    let answers = setup.probe(vec![setup.dash("/film/manifest.mpd")]).await;
    assert_eq!(
        answers[0],
        MediaItemInfo {
            media: Some(StreamMedia::Video),
            quality: Some("720p".into()),
            duration_ms: Some(12_000),
            part_of: None,
            problem: None,
        }
    );
    assert_eq!(setup.server.log().len(), 1);
}

#[tokio::test]
async fn protected_and_live_streams_say_so() {
    let setup = Setup::new().await;
    let key = "#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n";
    let encrypted = media_playlist(2, true).replacen("#EXTINF", &format!("{key}#EXTINF"), 1);
    setup.text("/aes/index.m3u8", &encrypted, HLS_TYPE);
    setup.text("/live/index.m3u8", &media_playlist(3, false), HLS_TYPE);
    let session_key = "#EXTM3U
#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"skd://key\",KEYFORMAT=\"com.apple.streamingkeydelivery\"
#EXT-X-STREAM-INF:BANDWIDTH=1000000
v/index.m3u8
";
    setup.text("/session/master.m3u8", session_key, HLS_TYPE);
    setup.text("/session/v/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    // A master whose chosen playlist is encrypted.
    setup.text("/talk/master.m3u8", TWO_VARIANTS, HLS_TYPE);
    setup.text("/talk/v1080/index.m3u8", &encrypted, HLS_TYPE);
    setup.text("/drm/manifest.mpd", PROTECTED_DASH, DASH_TYPE);
    setup.text("/on-air/manifest.mpd", LIVE_DASH, DASH_TYPE);

    let answers = setup
        .probe(vec![
            setup.hls("/aes/index.m3u8"),
            setup.hls("/live/index.m3u8"),
            setup.hls("/session/master.m3u8"),
            setup.hls("/talk/master.m3u8"),
            setup.dash("/drm/manifest.mpd"),
            setup.dash("/on-air/manifest.mpd"),
        ])
        .await;
    let codes: Vec<_> = answers.iter().map(code).collect();
    assert_eq!(
        codes,
        vec![
            Some(ErrorCode::Protected),
            Some(ErrorCode::LiveStream),
            Some(ErrorCode::Protected),
            Some(ErrorCode::Protected),
            Some(ErrorCode::Protected),
            Some(ErrorCode::LiveStream),
        ]
    );
    // What is known stays: the length of an ended playlist, none for a live one, and the
    // label of a choice made before its playlist was refused.
    assert_eq!(answers[0].duration_ms, Some(8_000));
    assert_eq!(answers[1].duration_ms, None);
    assert_eq!(answers[3].quality.as_deref(), Some("1080p"));
    assert_eq!(answers[3].media, Some(StreamMedia::Video));
    assert_eq!(answers[3].duration_ms, Some(8_000));
    assert_eq!(answers[4].duration_ms, Some(8_000));
    // A refused master's playlists are never read, and no key is ever asked for.
    assert!(setup.server.requests_to("/session/v/index.m3u8").is_empty());
    only_manifests_requested(&setup.server);
}

#[tokio::test]
async fn what_is_not_a_stream_sluice_can_read_says_so() {
    let setup = Setup::with(
        MediaConfig {
            max_manifest_bytes: 1024,
            ..MediaConfig::default()
        },
        false,
    )
    .await;
    setup.text(
        "/page.m3u8",
        "<!doctype html><title>Not a playlist</title>",
        "text/html",
    );
    // Its length says it is too large, so not a byte of it is read: sent at 1 KiB/s, reading
    // up to the limit would take a second.
    setup.server.serve(
        "/big/index.m3u8",
        Resource::new(media_playlist(100, true).into_bytes())
            .content_type(Some(HLS_TYPE))
            .rate(1024),
    );
    setup.server.serve(
        "/unsized/index.m3u8",
        Resource::new(media_playlist(100, true).into_bytes())
            .content_type(Some(HLS_TYPE))
            .without_length(),
    );
    setup.text(
        "/nested/master.m3u8",
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\ninner.m3u8\n",
        HLS_TYPE,
    );
    setup.text("/nested/inner.m3u8", TWO_VARIANTS, HLS_TYPE);
    setup.text("/empty/manifest.mpd", "<html/>", DASH_TYPE);

    let started = Instant::now();
    let big = setup.probe(vec![setup.hls("/big/index.m3u8")]).await;
    let took = started.elapsed();
    assert!(
        took < Duration::from_millis(600),
        "the probe read the body: {took:?}"
    );
    let answers = setup
        .probe(vec![
            setup.hls("/page.m3u8"),
            setup.hls("/big/index.m3u8"),
            setup.hls("/nested/master.m3u8"),
            setup.dash("/empty/manifest.mpd"),
            setup.hls("/unsized/index.m3u8"),
        ])
        .await;
    assert_eq!(answers[1], big[0]);
    for (at, answer) in answers.iter().enumerate() {
        assert_eq!(
            code(answer),
            Some(ErrorCode::UnsupportedStream),
            "item {at}: {answer:?}"
        );
    }
    // Whether or not the answer says its length.
    for at in [1, 4] {
        assert_eq!(
            answers[at].problem.as_ref().unwrap().message,
            "The playlist is larger than 1 KiB"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Reading.

#[tokio::test]
async fn an_address_that_cannot_be_read_fails_that_item_only() {
    let setup = Setup::new().await;
    setup.text("/good/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    setup.server.refuse("/gone/index.m3u8", 404);
    setup.server.refuse("/forbidden/index.m3u8", 403);
    // Cut short: what arrived would read as a live playlist.
    setup.text("/cut/index.m3u8", &media_playlist(4, true), HLS_TYPE);
    setup.server.fault("/cut/index.m3u8", Fault::DropAfter(60));
    // An address on this machine that nothing listens on.
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };

    let answers = setup
        .probe(vec![
            setup.hls("/gone/index.m3u8"),
            item(format!("http://{closed}/index.m3u8"), StreamKind::Hls),
            setup.hls("/good/index.m3u8"),
            setup.hls("/forbidden/index.m3u8"),
            setup.hls("/cut/index.m3u8"),
        ])
        .await;
    assert_eq!(code(&answers[0]), Some(ErrorCode::HttpStatus));
    assert_eq!(code(&answers[1]), Some(ErrorCode::Network));
    assert_eq!(answers[2].problem, None);
    assert_eq!(answers[2].duration_ms, Some(8_000));
    assert_eq!(code(&answers[3]), Some(ErrorCode::HttpStatus));
    assert_eq!(
        code(&answers[4]),
        Some(ErrorCode::Network),
        "{:?}",
        answers[4]
    );
}

#[tokio::test]
async fn a_probe_reads_each_document_once_without_retrying() {
    let setup = Setup::new().await;
    setup.text("/busy/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    setup.server.fault(
        "/busy/index.m3u8",
        Fault::Status {
            status: 503,
            retry_after: Some("1".into()),
        },
    );
    setup.text("/moved/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    setup.server.redirect(
        "/old/index.m3u8",
        302,
        &setup.server.url("/moved/index.m3u8"),
    );

    let started = Instant::now();
    let answers = setup
        .probe(vec![
            setup.hls("/busy/index.m3u8"),
            setup.hls("/old/index.m3u8"),
        ])
        .await;
    assert_eq!(code(&answers[0]), Some(ErrorCode::HttpStatus));
    assert_eq!(setup.server.requests_to("/busy/index.m3u8").len(), 1);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "a probe waited for Retry-After"
    );
    // Redirects are followed, as for a download.
    assert_eq!(answers[1].problem, None);
    assert_eq!(answers[1].duration_ms, Some(8_000));
}

#[tokio::test]
async fn a_slow_document_is_cut_at_the_fetch_limit() {
    let setup = Setup::with(
        MediaConfig {
            probe_fetch_timeout: Duration::from_millis(300),
            ..MediaConfig::default()
        },
        false,
    )
    .await;
    setup.text("/slow/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    setup.server.fault("/slow/index.m3u8", Fault::Silent);
    setup.text("/fast/index.m3u8", &media_playlist(2, true), HLS_TYPE);

    let started = Instant::now();
    let answers = setup
        .probe(vec![
            setup.hls("/slow/index.m3u8"),
            setup.hls("/fast/index.m3u8"),
        ])
        .await;
    let took = started.elapsed();
    setup.server.release();
    assert_eq!(code(&answers[0]), Some(ErrorCode::Network));
    assert_eq!(answers[1].problem, None);
    assert!(took < Duration::from_secs(3), "the probe took {took:?}");
}

#[tokio::test]
async fn the_whole_probe_answers_within_its_budget() {
    let setup = Setup::with(
        MediaConfig {
            probe_budget: Duration::from_secs(1),
            ..MediaConfig::default()
        },
        false,
    )
    .await;
    // Sent slowly enough to outlast the budget, but never stalled.
    setup.server.serve(
        "/slow/index.m3u8",
        Resource::new(media_playlist(400, true).into_bytes())
            .content_type(Some(HLS_TYPE))
            .rate(4 * 1024),
    );
    setup.text("/fast/index.m3u8", &media_playlist(2, true), HLS_TYPE);

    let started = Instant::now();
    let answers = setup
        .probe(vec![
            setup.hls("/fast/index.m3u8"),
            setup.hls("/slow/index.m3u8"),
        ])
        .await;
    let took = started.elapsed();
    assert_eq!(answers[0].problem, None);
    let late = answers[1]
        .problem
        .as_ref()
        .expect("the slow item has a problem");
    assert_eq!(late.code, ErrorCode::Network);
    assert_eq!(late.message, "No answer within 1 second");
    assert!(
        took < Duration::from_millis(2_500),
        "the probe took {took:?}"
    );
}

#[tokio::test]
async fn at_most_six_documents_are_read_at_once() {
    let setup = Setup::new().await;
    let mut items = Vec::new();
    for n in 0..12 {
        let path = format!("/s{n}/index.m3u8");
        setup.server.serve(
            &path,
            Resource::new(media_playlist(30, true).into_bytes())
                .content_type(Some(HLS_TYPE))
                .rate(2 * 1024),
        );
        items.push(setup.hls(&path));
    }

    let answers = setup.probe(items).await;
    assert!(answers.iter().all(|info| info.problem.is_none()));
    let most = setup.server.max_in_flight();
    assert!((2..=6).contains(&most), "{most} documents at once");
}

#[tokio::test]
async fn a_probe_sends_the_browsers_user_agent_and_the_items_referrer_only() {
    let setup = Setup::new().await;
    setup.text("/a/index.m3u8", &media_playlist(1, true), HLS_TYPE);
    setup.text("/b/index.m3u8", &media_playlist(1, true), HLS_TYPE);
    let mut first = setup.hls("/a/index.m3u8");
    first.referrer = Some("http://video.example.org/watch?v=1".into());
    let mut second = setup.hls("/b/index.m3u8");
    second.referrer = Some("javascript:alert(1)".into());

    let info = setup
        .engine
        .probe_media(
            ProbeMedia {
                items: vec![first, second],
            },
            Some("Mozilla/5.0 (Test) Browser/1".into()),
        )
        .await
        .unwrap();
    assert!(info.items.iter().all(|item| item.problem.is_none()));
    let a = &setup.server.requests_to("/a/index.m3u8")[0];
    let b = &setup.server.requests_to("/b/index.m3u8")[0];
    for request in [a, b] {
        assert_eq!(
            request.user_agent.as_deref(),
            Some("Mozilla/5.0 (Test) Browser/1")
        );
        assert_eq!((&request.cookie, &request.authorization), (&None, &None));
        assert_eq!(request.accept_encoding.as_deref(), Some("identity"));
    }
    // Another origin's referrer is sent as its origin only (F); an unusable one not at all.
    assert_eq!(a.referer.as_deref(), Some("http://video.example.org/"));
    assert_eq!(b.referer, None);

    // Without the browser's user agent, Sluice's own.
    setup.probe(vec![setup.hls("/a/index.m3u8")]).await;
    let again = setup.server.requests_to("/a/index.m3u8");
    let own = again.last().unwrap().user_agent.clone().unwrap_or_default();
    assert!(own.starts_with("Sluice/"), "{own}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_running_download_does_not_hold_up_a_probe() {
    let setup = Setup::new().await;
    setup
        .engine
        .update_settings(SettingsPatch {
            max_connections_per_host: Some(1),
            ..Default::default()
        })
        .await
        .unwrap();
    setup
        .server
        .serve("/big.bin", Resource::zeros(8 * 1024 * 1024).rate(64 * 1024));
    setup.text("/a/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    let mut new =
        sluice_engine::NewDownload::new(setup.server.url("/big.bin"), DownloadSource::Manual);
    new.start = StartMode::Now;
    let download = setup.engine.add(new).await.unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let row = setup.engine.get(download.id).await.unwrap();
        if row.status == DownloadStatus::Active && row.received_bytes > 0 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the download did not start: {row:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let started = Instant::now();
    let answers = setup.probe(vec![setup.hls("/a/index.m3u8")]).await;
    assert_eq!(answers[0].problem, None);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the probe waited for the host's only slot"
    );
    setup.engine.pause(download.id).await.unwrap();
}

// ---------------------------------------------------------------------------------------
// Nothing else happens.

/// Every file under `dir`, with its size and when it last changed.
fn snapshot(dir: &Path) -> BTreeMap<String, (u64, SystemTime)> {
    let mut files = BTreeMap::new();
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let meta = entry.metadata().unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if meta.is_dir() {
            for (inner, value) in snapshot(&entry.path()) {
                files.insert(format!("{name}/{inner}"), value);
            }
        } else {
            files.insert(name, (meta.len(), meta.modified().unwrap()));
        }
    }
    files
}

#[tokio::test]
async fn the_probe_never_writes_to_the_store_or_the_disk() {
    let setup = Setup::new().await;
    setup.text("/talk/master.m3u8", TWO_VARIANTS, HLS_TYPE);
    setup.text("/talk/v1080/index.m3u8", &media_playlist(3, true), HLS_TYPE);
    setup.text("/film/manifest.mpd", DASH_VIDEO, DASH_TYPE);
    let mut events = setup.engine.subscribe();
    let data_before = snapshot(setup.data.path());
    let downloads_before = snapshot(setup.downloads.path());

    let answers = setup
        .probe(vec![
            setup.hls("/talk/master.m3u8"),
            setup.dash("/film/manifest.mpd"),
        ])
        .await;
    assert!(answers.iter().all(|info| info.problem.is_none()));
    assert_eq!(snapshot(setup.data.path()), data_before);
    assert_eq!(snapshot(setup.downloads.path()), downloads_before);
    let listed = setup
        .engine
        .list(ListQuery {
            statuses: Vec::new(),
            before_id: None,
            limit: 10,
        })
        .await
        .unwrap();
    assert!(listed.items.is_empty());
    assert!(events.try_recv().is_err(), "a probe sent an event");
    assert!(!setup.engine.keeping_awake());
}

#[tokio::test]
async fn a_probe_still_answers_after_shutdown() {
    let setup = Setup::new().await;
    setup.text("/a/index.m3u8", &media_playlist(2, true), HLS_TYPE);
    setup.engine.shutdown().await;

    let info: Result<MediaInfo, EngineError> = setup
        .engine
        .probe_media(
            ProbeMedia {
                items: vec![setup.hls("/a/index.m3u8")],
            },
            None,
        )
        .await;
    assert_eq!(info.unwrap().items[0].duration_ms, Some(8_000));
}

/// Step 10, T10-1 and T10-2: the popup probes what a hostile page loads. Playlists and
/// manifests that would cost the parser gigabytes are refused before they are parsed, and one
/// whose byte range the parser drops says so; a good stream in the same probe still answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hostile_manifests_get_their_problem_and_a_good_stream_still_answers() {
    let setup = Setup::new().await;
    let flood = format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:1\n{}#EXT-X-ENDLIST\n",
        "#EXTINF:1,\nx\n".repeat(200_001)
    );
    for n in 0..4 {
        setup.text(&format!("/flood{n}/index.m3u8"), &flood, HLS_TYPE);
    }
    setup.text(
        "/periods/manifest.mpd",
        &format!(
            "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
             mediaPresentationDuration=\"PT8S\">{}</MPD>",
            "<Period/>".repeat(150_001)
        ),
        DASH_TYPE,
    );
    setup.text(
        "/range/index.m3u8",
        &media_playlist(2, true).replacen("seg0.ts", "#EXT-X-BYTERANGE:abc\nseg0.ts", 1),
        HLS_TYPE,
    );
    setup.text("/good/index.m3u8", &media_playlist(2, true), HLS_TYPE);

    let mut items: Vec<ProbeItem> = (0..4)
        .map(|n| setup.hls(&format!("/flood{n}/index.m3u8")))
        .collect();
    items.push(setup.dash("/periods/manifest.mpd"));
    items.push(setup.hls("/range/index.m3u8"));
    items.push(setup.hls("/good/index.m3u8"));
    let started = Instant::now();
    let answers = setup.probe(items).await;
    let took = started.elapsed();

    let problems: Vec<_> = answers
        .iter()
        .map(|info| {
            info.problem
                .as_ref()
                .map(|problem| (problem.code, problem.message.as_str()))
        })
        .collect();
    let lines = Some((
        ErrorCode::UnsupportedStream,
        "The playlist has more than 400,000 lines",
    ));
    assert_eq!(
        problems,
        vec![
            lines,
            lines,
            lines,
            lines,
            Some((
                ErrorCode::UnsupportedStream,
                "The manifest has more than 150,000 elements"
            )),
            Some((
                ErrorCode::UnsupportedStream,
                "The playlist has a byte range Sluice cannot read"
            )),
            None,
        ]
    );
    assert_eq!(answers[6].duration_ms, Some(8_000));
    assert!(took < Duration::from_secs(3), "{took:?}");
    only_manifests_requested(&setup.server);
}
