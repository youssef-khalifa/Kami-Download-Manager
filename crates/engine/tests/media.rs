//! The segment fetcher against the local test server (media-capture plan T9; API design,
//! surface F): parts in flight within the limits, the answers a part can get, retries, the
//! failure count, renewing part addresses that expired (E13), and reading a playlist.

mod support;

use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use sluice_engine::media::fetcher::{Fetcher, Halt, Refresh, TrackParts};
use sluice_engine::media::hls::{self, Playlist};
use sluice_engine::media::workdir::{Track, WorkDir};
use sluice_engine::media::{ByteRange, MediaConfig, Part};
use sluice_engine::store::Store;
use sluice_engine::transfer::{Live, Shared, TransferConfig};
use sluice_protocol::{ErrorBody, ErrorCode, Settings};
use tempfile::TempDir;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use url::Url;

use support::{Fault, Resource, Server, pattern};

const KIB: usize = 1024;

/// The production rules, 10 failures in a row among them, with short waits.
fn fast() -> TransferConfig {
    TransferConfig {
        stall_window: Duration::from_millis(300),
        backoff_base: Duration::from_millis(5),
        backoff_cap: Duration::from_millis(20),
        retry_after_cap: Duration::from_secs(10),
        ..TransferConfig::default()
    }
}

struct Harness {
    _dir: TempDir,
    server: Server,
    shared: Arc<Shared>,
    work: WorkDir,
    live: Arc<Live>,
    cancel: CancellationToken,
}

impl Harness {
    async fn new() -> Harness {
        Self::with(Settings::default(), fast()).await
    }

    /// At most `connections` parts at once.
    async fn connections(connections: u8) -> Harness {
        let settings = Settings {
            max_connections: connections,
            ..Settings::default()
        };
        Self::with(settings, fast()).await
    }

    async fn with(settings: Settings, config: TransferConfig) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&dir.path().join("sluice.db")).unwrap());
        let (events, _) = broadcast::channel(16);
        let shared = Shared::new(store, events, config, MediaConfig::default(), &settings).unwrap();
        let work = WorkDir::create(dir.path(), "clip.mp4.sluice-media").unwrap();
        Harness {
            _dir: dir,
            server: Server::start().await,
            shared,
            work,
            live: Arc::new(Live::new()),
            cancel: CancellationToken::new(),
        }
    }

    /// Requests carry this user agent, and a referrer on another origin than the server's.
    fn fetcher(&self) -> Fetch {
        Fetch {
            fetcher: Fetcher::new(
                Arc::clone(&self.shared),
                Some("SluiceTest/1.0"),
                Some("http://page.test/watch?v=1"),
                Arc::clone(&self.live),
                self.cancel.clone(),
            ),
            work: self.work.clone(),
        }
    }

    fn url(&self, path: &str) -> Url {
        Url::parse(&self.server.url(path)).unwrap()
    }

    fn part(&self, path: &str) -> Part {
        Part {
            url: self.url(path),
            range: None,
            init: false,
        }
    }

    /// Serves `count` parts at `<dir>/<n>.ts`, `size` bytes each; the bytes of part `n` come
    /// from seed `seed + n`, so two folders served with one seed hold the same parts.
    fn serve_parts(
        &self,
        dir: &str,
        count: u32,
        size: usize,
        seed: u64,
    ) -> (Vec<Part>, Vec<Vec<u8>>) {
        (0..count)
            .map(|n| {
                let path = format!("{dir}/{n}.ts");
                let body = pattern(size, seed + u64::from(n));
                self.server.serve(
                    &path,
                    Resource::new(body.clone()).content_type(Some("video/mp2t")),
                );
                (self.part(&path), body)
            })
            .unzip()
    }

    /// Parts at `<dir>/<n>.ts` whose addresses answer every request with `status`.
    fn refused_parts(&self, dir: &str, count: u32, status: u16) -> Vec<Part> {
        (0..count)
            .map(|n| {
                let path = format!("{dir}/{n}.ts");
                self.server.refuse(&path, status);
                self.part(&path)
            })
            .collect()
    }

    /// One file at `path` whose `count` parts are byte ranges of `size` bytes each, the first
    /// one an init section.
    fn serve_ranges(&self, path: &str, count: u64, size: u64) -> (Vec<Part>, Vec<u8>) {
        let body = pattern(usize::try_from(count * size).unwrap(), 77);
        self.server.serve(
            path,
            Resource::new(body.clone()).content_type(Some("video/mp4")),
        );
        let parts = (0..count)
            .map(|n| Part {
                url: self.url(path),
                range: Some(ByteRange {
                    first: n * size,
                    last: (n + 1) * size - 1,
                }),
                init: n == 0,
            })
            .collect();
        (parts, body)
    }

    /// The complete part `index` of `track`.
    fn seg(&self, track: Track, index: u32) -> Vec<u8> {
        fs::read(self.work.part_seg(track, index)).unwrap()
    }

    /// The complete parts of `track` are `bodies`, in order.
    fn assert_parts(&self, track: Track, bodies: &[Vec<u8>]) {
        for (index, body) in (0..).zip(bodies) {
            assert!(
                self.seg(track, index) == *body,
                "{track:?} part {index} holds other bytes"
            );
        }
    }

    /// The complete parts of `track` are the `size`-byte ranges of `body`, in order.
    fn assert_ranges(&self, track: Track, body: &[u8], size: usize) {
        for (index, range) in (0..).zip(body.chunks(size)) {
            assert!(
                self.seg(track, index) == range,
                "{track:?} part {index} holds other bytes"
            );
        }
    }
}

/// Every part of `track` still to fetch.
fn all(track: Track, parts: Vec<Part>) -> TrackParts {
    let missing = (0..u32::try_from(parts.len()).unwrap()).collect();
    TrackParts {
        track,
        parts,
        missing,
    }
}

/// A fetcher and the work folder its parts go to.
struct Fetch {
    fetcher: Fetcher,
    work: WorkDir,
}

impl std::ops::Deref for Fetch {
    type Target = Fetcher;

    fn deref(&self) -> &Fetcher {
        &self.fetcher
    }
}

impl Fetch {
    async fn parts<R: Refresh>(
        &self,
        tracks: Vec<TrackParts>,
        refresh: &R,
        on_part: impl FnMut(Track, u32, u64) + Send,
    ) -> Result<(), Halt> {
        self.fetcher
            .parts(&self.work, tracks, refresh, on_part)
            .await
    }
}

/// Fetches `tracks`: how the fetch ended, and the parts it reported done, in that order.
async fn run(
    fetcher: &Fetch,
    tracks: Vec<TrackParts>,
    refresh: &impl Refresh,
) -> (Result<(), Halt>, Vec<(Track, u32, u64)>) {
    let mut done = Vec::new();
    let ended = fetcher
        .parts(tracks, refresh, |track, index, bytes| {
            done.push((track, index, bytes));
        })
        .await;
    (ended, done)
}

fn failure(ended: Result<(), Halt>) -> ErrorBody {
    match ended {
        Err(Halt::Failed(error)) => error,
        other => panic!("the fetch should have failed; it ended {other:?}"),
    }
}

/// For streams whose addresses never expire.
struct Never;

impl Refresh for Never {
    async fn refresh(&self) -> Result<Vec<Vec<Part>>, Halt> {
        panic!("no part address should have needed renewing")
    }
}

/// Renews the addresses the way a running download does: it reads the media playlist again,
/// through the fetcher. Call `n` reads `playlists[n]`, and the last one after that.
struct Reread<'a> {
    fetcher: &'a Fetcher,
    playlists: Vec<Url>,
    calls: AtomicUsize,
}

impl<'a> Reread<'a> {
    fn new(fetcher: &'a Fetcher, playlists: Vec<Url>) -> Self {
        Self {
            fetcher,
            playlists,
            calls: AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Refresh for Reread<'_> {
    async fn refresh(&self) -> Result<Vec<Vec<Part>>, Halt> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        let url = &self.playlists[call.min(self.playlists.len() - 1)];
        let document = self.fetcher.document(url, 64 * 1024).await?;
        match hls::parse(&document.body, &document.url) {
            Ok(Playlist::Media(media)) => Ok(vec![media.parts]),
            Ok(Playlist::Master(_)) => panic!("the tests serve media playlists"),
            Err(error) => Err(Halt::Failed(error)),
        }
    }
}

/// A media playlist that has ended, listing `addresses`.
fn playlist(addresses: &[String]) -> Resource {
    let mut text = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n");
    for address in addresses {
        text.push_str("#EXTINF:4.0,\n");
        text.push_str(address);
        text.push('\n');
    }
    text.push_str("#EXT-X-ENDLIST\n");
    Resource::new(text.into_bytes()).content_type(Some("application/vnd.apple.mpegurl"))
}

/// `<dir>/0.ts` to `<dir>/<count - 1>.ts`, relative to a playlist at the server's root.
fn listed(dir: &str, count: u32) -> Vec<String> {
    (0..count).map(|n| format!("{dir}/{n}.ts")).collect()
}

fn paths(dir: &str, count: u32) -> Vec<String> {
    (0..count).map(|n| format!("/{dir}/{n}.ts")).collect()
}

// --- Parts in flight -------------------------------------------------------------------------

/// D2: one pool of `max_connections` serves both tracks, and it is used to the full.
#[tokio::test]
async fn parts_in_flight_stay_within_max_connections_across_both_tracks() {
    let h = Harness::connections(3).await;
    let (video, video_bodies) = h.serve_parts("/v", 6, 24 * KIB, 0);
    let (audio, audio_bodies) = h.serve_parts("/a", 4, 12 * KIB, 100);
    for path in paths("v", 6).iter().chain(&paths("a", 4)) {
        h.server.set_rate(path, Some(96 * 1024));
    }
    let tracks = vec![all(Track::Main, video), all(Track::Audio, audio)];
    let (ended, mut done) = run(&h.fetcher(), tracks, &Never).await;
    ended.unwrap();

    assert_eq!(
        h.server.max_in_flight(),
        3,
        "three parts at once, never more"
    );
    let first: Vec<String> = h
        .server
        .log()
        .iter()
        .take(3)
        .map(|request| request.target.clone())
        .collect();
    assert!(
        first.iter().any(|target| target.starts_with("/v/"))
            && first.iter().any(|target| target.starts_with("/a/")),
        "both tracks share the pool from the start: {first:?}"
    );
    h.assert_parts(Track::Main, &video_bodies);
    h.assert_parts(Track::Audio, &audio_bodies);
    done.sort_by_key(|&(track, index, _)| (track == Track::Audio, index));
    let video_size = 24 * KIB as u64;
    let audio_size = 12 * KIB as u64;
    let expected: Vec<(Track, u32, u64)> = (0..6)
        .map(|index| (Track::Main, index, video_size))
        .chain((0..4).map(|index| (Track::Audio, index, audio_size)))
        .collect();
    assert_eq!(done, expected, "each part is reported once, with its size");
    assert_eq!(h.live.received(), 6 * video_size + 4 * audio_size);
}

/// F, "Retries and limits": every request also takes a slot on its host.
#[tokio::test]
async fn every_part_waits_for_a_slot_on_its_host() {
    let settings = Settings {
        max_connections: 8,
        max_connections_per_host: 2,
        ..Settings::default()
    };
    let h = Harness::with(settings, fast()).await;
    let (parts, bodies) = h.serve_parts("/v", 6, 16 * KIB, 0);
    for path in paths("v", 6) {
        h.server.set_rate(&path, Some(64 * 1024));
    }
    let (ended, _) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    ended.unwrap();
    assert_eq!(h.server.max_in_flight(), 2);
    h.assert_parts(Track::Main, &bodies);
}

#[tokio::test]
async fn only_the_missing_parts_are_fetched() {
    let h = Harness::new().await;
    let (parts, bodies) = h.serve_parts("/v", 4, 4 * KIB, 0);
    let track = TrackParts {
        track: Track::Main,
        parts,
        missing: vec![3, 1, 3],
    };
    let (ended, mut done) = run(&h.fetcher(), vec![track], &Never).await;
    ended.unwrap();
    done.sort_by_key(|&(_, index, _)| index);
    let size = 4 * KIB as u64;
    assert_eq!(done, [(Track::Main, 1, size), (Track::Main, 3, size)]);
    for done_before in ["/v/0.ts", "/v/2.ts"] {
        assert!(
            h.server.requests_to(done_before).is_empty(),
            "{done_before}"
        );
    }
    assert_eq!(
        h.server.requests_to("/v/3.ts").len(),
        1,
        "listed twice, fetched once"
    );
    assert!(h.seg(Track::Main, 1) == bodies[1] && h.seg(Track::Main, 3) == bodies[3]);
    assert!(!h.work.part_seg(Track::Main, 0).exists());
}

#[tokio::test]
async fn nothing_to_fetch_ends_at_once() {
    let h = Harness::new().await;
    let (parts, _) = h.serve_parts("/v", 2, KIB, 0);
    let done_already = TrackParts {
        track: Track::Main,
        parts,
        missing: Vec::new(),
    };
    for tracks in [Vec::new(), vec![done_already]] {
        let (ended, done) = run(&h.fetcher(), tracks, &Never).await;
        ended.unwrap();
        assert!(done.is_empty());
    }
    assert!(h.server.log().is_empty());
}

/// A missing part the track does not have is a bug in the caller, and nothing is fetched.
#[tokio::test]
async fn a_missing_part_the_track_does_not_have_is_refused() {
    let h = Harness::new().await;
    let (parts, _) = h.serve_parts("/v", 2, KIB, 0);
    let track = TrackParts {
        track: Track::Main,
        parts,
        missing: vec![0, 2],
    };
    let error = failure(run(&h.fetcher(), vec![track], &Never).await.0);
    assert_eq!(error.code, ErrorCode::Internal);
    assert!(h.server.log().is_empty(), "nothing is fetched");
}

/// F, "Headers": the stored user agent and referrer, the identity encoding, a range only for a
/// ranged part, and never a cookie, credentials or `If-Range`.
#[tokio::test]
async fn parts_carry_the_stream_headers_and_nothing_more() {
    let h = Harness::new().await;
    let (whole, _) = h.serve_parts("/v", 1, KIB, 0);
    let (ranged, _) = h.serve_ranges("/r/all.mp4", 1, 2 * KIB as u64);
    let tracks = vec![all(Track::Main, whole), all(Track::Audio, ranged)];
    run(&h.fetcher(), tracks, &Never).await.0.unwrap();
    let plain = &h.server.requests_to("/v/0.ts")[0];
    let piece = &h.server.requests_to("/r/all.mp4")[0];
    for request in [plain, piece] {
        assert_eq!(request.method, "GET");
        assert_eq!(request.user_agent.as_deref(), Some("SluiceTest/1.0"));
        assert_eq!(
            request.referer.as_deref(),
            Some("http://page.test/"),
            "another origin gets the origin only"
        );
        assert_eq!(request.accept_encoding.as_deref(), Some("identity"));
        assert_eq!(request.cookie, None);
        assert_eq!(request.authorization, None);
        assert_eq!(request.if_range, None);
    }
    assert_eq!(plain.range, None);
    assert_eq!(piece.range.as_deref(), Some("bytes=0-2047"));
}

// --- Answers ---------------------------------------------------------------------------------

#[tokio::test]
async fn a_redirected_part_is_fetched_where_it_points() {
    let h = Harness::new().await;
    let (_, bodies) = h.serve_parts("/cdn", 1, 4 * KIB, 0);
    h.server.redirect("/v/0.ts", 302, "/cdn/0.ts");
    let (ended, _) = run(
        &h.fetcher(),
        vec![all(Track::Main, vec![h.part("/v/0.ts")])],
        &Never,
    )
    .await;
    ended.unwrap();
    h.assert_parts(Track::Main, &bodies);
}

/// Without `Content-Length` the body ends with its connection, as for files.
#[tokio::test]
async fn a_part_without_a_length_ends_with_its_connection() {
    let h = Harness::new().await;
    let body = pattern(20 * KIB, 5);
    h.server
        .serve("/v/0.ts", Resource::new(body.clone()).without_length());
    let (ended, done) = run(
        &h.fetcher(),
        vec![all(Track::Main, vec![h.part("/v/0.ts")])],
        &Never,
    )
    .await;
    ended.unwrap();
    assert_eq!(done, [(Track::Main, 0, 20 * KIB as u64)]);
    h.assert_parts(Track::Main, &[body]);
}

/// E10: a `200` to a ranged part means the server ignores ranges; every part would be the
/// whole file, so the download fails without writing it.
#[tokio::test]
async fn a_server_that_ignores_byte_ranges_fails_a_ranged_stream() {
    let h = Harness::connections(1).await;
    let (parts, body) = h.serve_ranges("/r/all.mp4", 2, 4 * KIB as u64);
    h.server
        .serve("/r/all.mp4", Resource::new(body).without_ranges());
    let error = failure(
        run(&h.fetcher(), vec![all(Track::Main, parts)], &Never)
            .await
            .0,
    );
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            ErrorCode::HttpStatus,
            "The server ignores byte ranges, which this stream needs"
        )
    );
    assert_eq!(h.server.requests_to("/r/all.mp4").len(), 1, "never retried");
    assert!(
        !h.work.part_tmp(Track::Main, 0).exists(),
        "nothing is written"
    );
}

#[tokio::test]
async fn a_206_for_another_range_is_asked_again() {
    let h = Harness::connections(1).await;
    let size = 4 * KIB;
    let (parts, body) = h.serve_ranges("/r/all.mp4", 2, size as u64);
    h.server.fault("/r/all.mp4", Fault::WrongRange);
    let (ended, _) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    ended.unwrap();
    assert_eq!(h.server.requests_to("/r/all.mp4").len(), 3);
    h.assert_ranges(Track::Main, &body, size);
}

/// R6: bytes past a part's range fail the download and never reach the disk.
#[tokio::test]
async fn bytes_past_a_parts_range_fail_the_download_and_are_never_written() {
    let h = Harness::connections(1).await;
    let size = 8 * KIB as u64;
    let (parts, _) = h.serve_ranges("/r/all.mp4", 1, size);
    h.server.fault("/r/all.mp4", Fault::Overrun(500));
    let error = failure(
        run(&h.fetcher(), vec![all(Track::Main, parts)], &Never)
            .await
            .0,
    );
    assert_eq!(
        (error.code, error.message.as_str()),
        (
            ErrorCode::HttpStatus,
            "The server sent more bytes than it announced"
        )
    );
    let written = fs::metadata(h.work.part_tmp(Track::Main, 0)).map_or(0, |file| file.len());
    assert!(
        written <= size,
        "{written} bytes written for a part of {size}"
    );
    assert!(!h.work.part_seg(Track::Main, 0).exists());
}

#[tokio::test]
async fn a_part_that_is_not_found_fails_the_download_at_once() {
    let h = Harness::connections(1).await;
    let (mut parts, _) = h.serve_parts("/v", 1, KIB, 0);
    parts.push(h.part("/v/missing.ts"));
    let error = failure(
        run(&h.fetcher(), vec![all(Track::Main, parts)], &Never)
            .await
            .0,
    );
    assert_eq!(
        (error.code, error.message.as_str()),
        (ErrorCode::HttpStatus, "The server answered 404 Not Found")
    );
    assert_eq!(
        h.server.requests_to("/v/missing.ts").len(),
        1,
        "never retried"
    );
}

// --- Retries and the failure count -----------------------------------------------------------

/// W32: a part is never resumed. An attempt that broke off is fetched again from its start.
#[tokio::test]
async fn a_part_cut_short_is_fetched_again_whole() {
    let h = Harness::connections(1).await;
    let (parts, bodies) = h.serve_parts("/v", 3, 16 * KIB, 0);
    h.server.fault("/v/1.ts", Fault::DropAfter(5000));
    let (ended, done) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    ended.unwrap();
    let asked = h.server.requests_to("/v/1.ts");
    assert_eq!(asked.len(), 2);
    assert!(
        asked.iter().all(|request| request.range.is_none()),
        "asked again from its start"
    );
    h.assert_parts(Track::Main, &bodies);
    let size = 16 * KIB as u64;
    assert_eq!(
        done,
        [
            (Track::Main, 0, size),
            (Track::Main, 1, size),
            (Track::Main, 2, size)
        ]
    );
    assert_eq!(
        h.live.received(),
        3 * size,
        "the bytes of the broken attempt are taken back"
    );
}

#[tokio::test]
async fn a_ranged_part_cut_short_is_asked_again_for_its_whole_range() {
    let h = Harness::connections(1).await;
    let size = 8 * KIB;
    let (parts, body) = h.serve_ranges("/r/all.mp4", 3, size as u64);
    h.server.fault_nth("/r/all.mp4", 2, Fault::DropAfter(3000));
    let (ended, _) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    ended.unwrap();
    let ranges: Vec<String> = h
        .server
        .requests_to("/r/all.mp4")
        .into_iter()
        .map(|request| request.range.unwrap_or_default())
        .collect();
    assert_eq!(
        ranges,
        [
            "bytes=0-8191",
            "bytes=8192-16383",
            "bytes=8192-16383",
            "bytes=16384-24575"
        ]
    );
    h.assert_ranges(Track::Main, &body, size);
    assert_eq!(h.live.received(), 3 * size as u64);
}

/// A body that ends early, with no `Content-Length` to tell, is still too short for its range.
#[tokio::test]
async fn a_ranged_part_that_ends_early_without_a_length_is_asked_again() {
    let h = Harness::connections(1).await;
    let size = 8 * KIB;
    let (parts, body) = h.serve_ranges("/r/all.mp4", 2, size as u64);
    h.server
        .serve("/r/all.mp4", Resource::new(body.clone()).without_length());
    h.server.fault("/r/all.mp4", Fault::DropAfter(3000));
    let (ended, _) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    ended.unwrap();
    assert_eq!(h.server.requests_to("/r/all.mp4").len(), 3);
    h.assert_ranges(Track::Main, &body, size);
    assert_eq!(h.live.received(), 2 * size as u64);
}

/// Under `stall_min_bytes` in a `stall_window` is a stall, given up on long before the server
/// would close the connection (60 s).
#[tokio::test]
async fn a_stalled_part_is_fetched_again() {
    let h = Harness::connections(1).await;
    let (parts, bodies) = h.serve_parts("/v", 2, 16 * KIB, 0);
    h.server.fault("/v/0.ts", Fault::StallAfter(2000));
    let started = Instant::now();
    let (ended, _) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    let took = started.elapsed();
    h.server.release();
    ended.unwrap();
    assert!(took < Duration::from_secs(5), "took {took:?}");
    assert_eq!(h.server.requests_to("/v/0.ts").len(), 2);
    h.assert_parts(Track::Main, &bodies);
}

/// F, "Answers": the speed limit is drawn as the bytes arrive.
#[tokio::test]
async fn parts_draw_on_the_speed_limit() {
    let settings = Settings {
        speed_limit_bps: 128 * 1024,
        ..Settings::default()
    };
    let h = Harness::with(settings, fast()).await;
    let (parts, bodies) = h.serve_parts("/v", 4, 32 * KIB, 0);
    let started = Instant::now();
    let (ended, _) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    ended.unwrap();
    // 128 KiB at 128 KiB a second, from an empty bucket.
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(800), "took {took:?}");
    h.assert_parts(Track::Main, &bodies);
}

/// B8: a 429 or 503 holds every new request until the wait it asks for is over.
#[tokio::test]
async fn a_503_with_retry_after_holds_new_requests_until_then() {
    let h = Harness::connections(2).await;
    let (parts, bodies) = h.serve_parts("/v", 3, 4 * KIB, 0);
    h.server.fault(
        "/v/0.ts",
        Fault::Status {
            status: 503,
            retry_after: Some("1".into()),
        },
    );
    // Part 1 is still arriving when the 503 comes, and it ends long before the wait does.
    h.server.set_rate("/v/1.ts", Some(20 * 1024));
    let (ended, _) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    ended.unwrap();
    let busy = h.server.requests_to("/v/0.ts");
    assert_eq!(busy.len(), 2);
    let wait = Duration::from_secs(1);
    let again = busy[1].at - busy[0].at;
    assert!(again >= wait, "part 0 was asked again after {again:?}");
    let next = h.server.requests_to("/v/2.ts")[0].at - busy[0].at;
    assert!(next >= wait, "part 2 was asked {next:?} after the 503");
    h.assert_parts(Track::Main, &bodies);
}

/// Ten failed attempts in a row, with no part completed, fail the download with the last
/// failure's code.
#[tokio::test]
async fn ten_failures_in_a_row_fail_with_network() {
    let h = Harness::connections(1).await;
    let (parts, _) = h.serve_parts("/v", 2, 4 * KIB, 0);
    for _ in 0..12 {
        h.server.fault("/v/1.ts", Fault::DropAfter(0));
    }
    let (ended, done) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    let error = failure(ended);
    assert_eq!(error.code, ErrorCode::Network);
    assert!(
        error
            .message
            .starts_with("127.0.0.1 could not be reached: ")
            && error.message.ends_with(" (10 attempts)"),
        "{}",
        error.message
    );
    assert_eq!(h.server.requests_to("/v/1.ts").len(), 10);
    assert_eq!(done, [(Track::Main, 0, 4 * KIB as u64)]);
}

#[tokio::test]
async fn a_completed_part_starts_the_failure_count_again() {
    let h = Harness::connections(1).await;
    let (parts, bodies) = h.serve_parts("/v", 3, 4 * KIB, 0);
    // Twelve failures in all, never more than six in a row.
    for path in ["/v/0.ts", "/v/1.ts"] {
        for _ in 0..6 {
            h.server.fault(path, Fault::DropAfter(100));
        }
    }
    let (ended, _) = run(&h.fetcher(), vec![all(Track::Main, parts)], &Never).await;
    ended.unwrap();
    assert_eq!(h.server.requests_to("/v/0.ts").len(), 7);
    assert_eq!(h.server.requests_to("/v/1.ts").len(), 7);
    h.assert_parts(Track::Main, &bodies);
}

#[tokio::test]
async fn a_cancel_ends_the_fetch_and_keeps_the_parts_done() {
    let h = Harness::new().await;
    let (parts, bodies) = h.serve_parts("/v", 2, 8 * KIB, 0);
    h.server.fault("/v/1.ts", Fault::StallAfter(4 * KIB as u64));
    let cancel = h.cancel.clone();
    let started = Instant::now();
    let ended = h
        .fetcher()
        .parts(vec![all(Track::Main, parts)], &Never, |_, index, _| {
            if index == 0 {
                cancel.cancel();
            }
        })
        .await;
    h.server.release();
    assert!(matches!(ended, Err(Halt::Cancelled)), "{ended:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(h.seg(Track::Main, 0) == bodies[0]);
    assert!(!h.work.part_seg(Track::Main, 1).exists());
    assert_eq!(
        h.live.received(),
        8 * KIB as u64,
        "the bytes of the part cut off are taken back"
    );
}

// --- Expired addresses (C8, E13, E14) --------------------------------------------------------

/// A part refused with 401, 403 or 410 may have an address that expired. The playlist is read
/// again once, and the parts not yet done continue from their new addresses.
#[tokio::test]
async fn an_expired_part_address_is_renewed_with_one_playlist_read() {
    let h = Harness::connections(1).await;
    let (old, bodies) = h.serve_parts("/old", 4, 8 * KIB, 0);
    h.server.refuse("/old/2.ts", 403);
    h.server.refuse("/old/3.ts", 403);
    h.serve_parts("/new", 4, 8 * KIB, 0);
    h.server.serve("/v.m3u8", playlist(&listed("new", 4)));
    let fetcher = h.fetcher();
    let reread = Reread::new(&fetcher, vec![h.url("/v.m3u8")]);
    let (ended, done) = run(&fetcher, vec![all(Track::Main, old)], &reread).await;
    ended.unwrap();
    assert_eq!(reread.calls(), 1);
    assert_eq!(h.server.requests_to("/v.m3u8").len(), 1);
    assert_eq!(h.server.requests_to("/old/2.ts").len(), 1);
    assert!(
        h.server.requests_to("/old/3.ts").is_empty(),
        "a part still waiting takes its new address"
    );
    for (n, path) in paths("new", 4).iter().enumerate() {
        let expected = usize::from(n >= 2);
        assert_eq!(h.server.requests_to(path).len(), expected, "{path}");
    }
    h.assert_parts(Track::Main, &bodies);
    assert_eq!(done.len(), 4);
}

#[tokio::test]
async fn parts_that_expire_together_share_one_renewal() {
    let h = Harness::new().await;
    let old = h.refused_parts("/old", 4, 410);
    let (_, bodies) = h.serve_parts("/new", 4, 8 * KIB, 0);
    h.server.serve("/v.m3u8", playlist(&listed("new", 4)));
    let fetcher = h.fetcher();
    let reread = Reread::new(&fetcher, vec![h.url("/v.m3u8")]);
    let (ended, _) = run(&fetcher, vec![all(Track::Main, old)], &reread).await;
    ended.unwrap();
    assert_eq!(reread.calls(), 1);
    for path in paths("old", 4).iter().chain(&paths("new", 4)) {
        assert_eq!(h.server.requests_to(path).len(), 1, "{path}");
    }
    h.assert_parts(Track::Main, &bodies);
}

/// E14: a renewal that lists another number of parts means the stream changed.
#[tokio::test]
async fn a_renewal_with_another_part_count_means_the_stream_changed() {
    let h = Harness::connections(1).await;
    let old = h.refused_parts("/old", 4, 403);
    h.serve_parts("/new", 5, 4 * KIB, 0);
    h.server.serve("/v.m3u8", playlist(&listed("new", 5)));
    let fetcher = h.fetcher();
    let reread = Reread::new(&fetcher, vec![h.url("/v.m3u8")]);
    let (ended, done) = run(&fetcher, vec![all(Track::Main, old)], &reread).await;
    assert!(matches!(ended, Err(Halt::Changed)), "{ended:?}");
    assert_eq!(reread.calls(), 1);
    assert!(done.is_empty());
    assert!(
        paths("new", 5)
            .iter()
            .all(|path| h.server.requests_to(path).is_empty())
    );
}

/// E13: one renewal between two completed parts. An address still refused after it fails
/// the download with `http_status`.
#[tokio::test]
async fn an_address_still_refused_after_its_renewal_fails_with_http_status() {
    let h = Harness::connections(1).await;
    let old = h.refused_parts("/old", 2, 403);
    h.refused_parts("/new", 2, 403);
    h.server.serve("/v.m3u8", playlist(&listed("new", 2)));
    let fetcher = h.fetcher();
    let reread = Reread::new(&fetcher, vec![h.url("/v.m3u8")]);
    let error = failure(run(&fetcher, vec![all(Track::Main, old)], &reread).await.0);
    assert_eq!(
        (error.code, error.message.as_str()),
        (ErrorCode::HttpStatus, "The server answered 403 Forbidden")
    );
    assert_eq!(reread.calls(), 1);
    assert_eq!(h.server.requests_to("/new/0.ts").len(), 1);
}

/// E13: once a part completes, a later expiry may renew the addresses again.
#[tokio::test]
async fn a_completed_part_allows_another_renewal() {
    let h = Harness::connections(1).await;
    // The first addresses refuse part 0. The second ones serve part 0 and refuse part 1. The
    // third ones serve everything.
    h.server.refuse("/one/0.ts", 403);
    let first: Vec<Part> = paths("one", 3).iter().map(|path| h.part(path)).collect();
    let (_, bodies) = h.serve_parts("/two", 3, 4 * KIB, 0);
    h.server.refuse("/two/1.ts", 401);
    h.serve_parts("/three", 3, 4 * KIB, 0);
    h.server.serve("/second.m3u8", playlist(&listed("two", 3)));
    h.server.serve("/third.m3u8", playlist(&listed("three", 3)));
    let fetcher = h.fetcher();
    let reread = Reread::new(&fetcher, vec![h.url("/second.m3u8"), h.url("/third.m3u8")]);
    let (ended, _) = run(&fetcher, vec![all(Track::Main, first)], &reread).await;
    ended.unwrap();
    assert_eq!(reread.calls(), 2);
    let asked = |path: &str| h.server.requests_to(path).len();
    assert_eq!(
        [asked("/two/0.ts"), asked("/two/1.ts"), asked("/two/2.ts")],
        [1, 1, 0]
    );
    assert_eq!(
        [
            asked("/three/0.ts"),
            asked("/three/1.ts"),
            asked("/three/2.ts")
        ],
        [0, 1, 1]
    );
    h.assert_parts(Track::Main, &bodies);
}

/// E13: a renewal counts as a failed attempt, so it is never one too many.
#[tokio::test]
async fn a_renewal_counts_as_a_failed_attempt() {
    let settings = Settings {
        max_connections: 1,
        ..Settings::default()
    };
    let config = TransferConfig {
        max_failures: 3,
        ..fast()
    };
    let h = Harness::with(settings, config).await;
    let (parts, _) = h.serve_parts("/v", 1, KIB, 0);
    for fault in [
        Fault::DropAfter(100),
        Fault::DropAfter(100),
        Fault::Status {
            status: 403,
            retry_after: None,
        },
    ] {
        h.server.fault("/v/0.ts", fault);
    }
    let fetcher = h.fetcher();
    let reread = Reread::new(&fetcher, vec![h.url("/v.m3u8")]);
    let error = failure(
        run(&fetcher, vec![all(Track::Main, parts)], &reread)
            .await
            .0,
    );
    assert_eq!(
        (error.code, error.message.as_str()),
        (ErrorCode::HttpStatus, "The server answered 403 Forbidden")
    );
    assert_eq!(
        reread.calls(),
        0,
        "the third failure in a row ends it first"
    );
}

// --- Playlists of a running download ---------------------------------------------------------

/// F, "Retries and limits": a running download reads a playlist under the parts' rules. The
/// address that answered, after redirects, is the base of the addresses inside it.
#[tokio::test]
async fn a_playlist_is_read_after_redirects_and_temporary_failures() {
    let h = Harness::new().await;
    h.server.redirect("/watch.m3u8", 302, "/cdn/list.m3u8");
    h.server
        .serve("/cdn/list.m3u8", playlist(&listed("seg", 2)));
    h.server.fault(
        "/cdn/list.m3u8",
        Fault::Status {
            status: 503,
            retry_after: None,
        },
    );
    h.server.fault("/cdn/list.m3u8", Fault::DropAfter(10));
    let document = h
        .fetcher()
        .document(&h.url("/watch.m3u8"), 64 * 1024)
        .await
        .unwrap();
    assert_eq!(document.url, h.url("/cdn/list.m3u8"));
    assert!(document.body.starts_with(b"#EXTM3U\n"));
    assert_eq!(h.server.requests_to("/cdn/list.m3u8").len(), 3);
    assert_eq!(h.live.received(), 0, "a playlist is not part of the stream");
}

#[tokio::test]
async fn a_playlist_larger_than_the_limit_is_unsupported() {
    let h = Harness::new().await;
    h.server
        .serve("/big.m3u8", Resource::new(vec![b'#'; 2 * KIB]));
    h.server.serve(
        "/unannounced.m3u8",
        Resource::new(vec![b'#'; 2 * KIB]).without_length(),
    );
    for path in ["/big.m3u8", "/unannounced.m3u8"] {
        let error = match h.fetcher().document(&h.url(path), KIB as u64).await {
            Err(Halt::Failed(error)) => error,
            other => panic!("{path}: {other:?}"),
        };
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "The playlist is larger than 1 KiB"
            ),
            "{path}"
        );
        assert_eq!(
            h.server.requests_to(path).len(),
            1,
            "{path} is not asked again"
        );
    }
    h.server.serve("/full.m3u8", Resource::new(vec![b'#'; KIB]));
    let full = h
        .fetcher()
        .document(&h.url("/full.m3u8"), KIB as u64)
        .await
        .unwrap();
    assert_eq!(full.body.len(), KIB, "exactly the limit is fine");
}

#[tokio::test]
async fn a_playlist_that_is_refused_fails_at_once() {
    let h = Harness::new().await;
    h.server.refuse("/denied.m3u8", 403);
    for (path, message) in [
        ("/gone.m3u8", "The server answered 404 Not Found"),
        ("/denied.m3u8", "The server answered 403 Forbidden"),
    ] {
        let error = match h.fetcher().document(&h.url(path), KIB as u64).await {
            Err(Halt::Failed(error)) => error,
            other => panic!("{path}: {other:?}"),
        };
        assert_eq!(
            (error.code, error.message.as_str()),
            (ErrorCode::HttpStatus, message),
            "{path}"
        );
        assert_eq!(h.server.requests_to(path).len(), 1, "{path}");
    }
}

#[tokio::test]
async fn a_playlist_that_keeps_failing_fails_with_network() {
    let h = Harness::new().await;
    h.server.serve("/list.m3u8", playlist(&listed("seg", 1)));
    for _ in 0..12 {
        h.server.fault("/list.m3u8", Fault::DropAfter(5));
    }
    let error = match h.fetcher().document(&h.url("/list.m3u8"), KIB as u64).await {
        Err(Halt::Failed(error)) => error,
        other => panic!("{other:?}"),
    };
    assert_eq!(error.code, ErrorCode::Network);
    assert!(
        error.message.ends_with(" (10 attempts)"),
        "{}",
        error.message
    );
    assert_eq!(h.server.requests_to("/list.m3u8").len(), 10);
}

#[tokio::test]
async fn a_cancel_ends_a_playlist_read() {
    let h = Harness::new().await;
    h.server.serve("/list.m3u8", playlist(&listed("seg", 1)));
    for _ in 0..12 {
        h.server.fault("/list.m3u8", Fault::Silent);
    }
    let cancel = h.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        cancel.cancel();
    });
    let started = Instant::now();
    let ended = h.fetcher().document(&h.url("/list.m3u8"), KIB as u64).await;
    h.server.release();
    assert!(matches!(ended, Err(Halt::Cancelled)), "{ended:?}");
    assert!(started.elapsed() < Duration::from_secs(1));
}
