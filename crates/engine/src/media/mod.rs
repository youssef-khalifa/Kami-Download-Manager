//! Stream downloads: HLS and DASH (media-capture plan; API design, "Stream rules").
//!
//! `m3u8-rs` and `dash-mpd-core` parse the manifests into Sluice's own model. Nothing outside
//! the parsing modules sees the parsers' types.

pub mod dash;
pub mod fetcher;
pub mod hls;
pub mod mux;
pub mod plan;
pub(crate) mod probe;
mod session;
pub mod sidx;
pub mod workdir;

pub use session::run;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sluice_protocol::validate::check_url;
use sluice_protocol::{ErrorBody, ErrorCode, StreamKind};
use url::Url;

const MIB: u64 = 1024 * 1024;

/// Limits and timings of stream downloads and probes (API design, E). `Default` gives the
/// production values; tests shrink them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaConfig {
    /// A longer manifest is `unsupported_stream` (C18).
    pub max_manifest_bytes: u64,
    /// Variants of a master, or representations of a period.
    pub max_variants: usize,
    /// Parts of one track, init sections included.
    pub max_parts_per_track: u32,
    /// One document of a probe.
    pub probe_fetch_timeout: Duration,
    /// A whole probe.
    pub probe_budget: Duration,
    /// Documents one probe reads at once.
    pub probe_parallel: usize,
    /// Starts over of a stream that changed, before it fails (E14).
    pub max_restarts: u32,
    /// FFmpeg's error output kept for the log.
    pub ffmpeg_log_bytes: usize,
    /// The folders searched for `ffmpeg.exe` when the setting is empty: the app passes the
    /// folders of `PATH`, because the engine reads no environment variables (G "Finding it").
    pub ffmpeg_search: Vec<PathBuf>,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            max_manifest_bytes: 16 * MIB,
            max_variants: 1_000,
            max_parts_per_track: 100_000,
            probe_fetch_timeout: Duration::from_secs(10),
            probe_budget: Duration::from_secs(12),
            probe_parallel: 6,
            max_restarts: 3,
            ffmpeg_log_bytes: 8 * 1024,
            ffmpeg_search: Vec::new(),
        }
    }
}

/// The stream an address names by its path alone, in any case (API design, E "How
/// `Engine::add` treats streams"): a path ending in `.m3u8` is HLS, one ending in `.mpd` is
/// DASH. The query and the fragment do not count.
pub fn kind_of(url: &Url) -> Option<StreamKind> {
    let path = url.path().to_ascii_lowercase();
    if path.ends_with(".m3u8") {
        Some(StreamKind::Hls)
    } else if path.ends_with(".mpd") {
        Some(StreamKind::Dash)
    } else {
        None
    }
}

/// One request of a track (API design, "Parts"): an init section or a segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub url: Url,
    /// The bytes of `url` this part is, when it is only some of them.
    pub range: Option<ByteRange>,
    /// An init section (`#EXT-X-MAP`, a DASH `Initialization`). It counts once, before the
    /// first segment it applies to.
    pub init: bool,
}

/// Inclusive byte range, as `Range: bytes=<first>-<last>` asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub first: u64,
    pub last: u64,
}

/// An `unsupported_stream` failure (API design, "Error codes added"). The message names no
/// address.
pub(crate) fn unsupported(message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(ErrorCode::UnsupportedStream, message)
}

/// A stream that has not ended (C7).
pub(crate) fn live() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::LiveStream,
        "This is a live stream. Sluice downloads only streams that have ended",
    )
}

/// A protected stream (C7). Sluice never fetches a key and never decrypts.
pub(crate) fn protected() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Protected,
        "The stream is protected. Sluice never fetches keys or decrypts",
    )
}

/// A manifest with nothing Sluice can download.
pub(crate) fn nothing_to_download() -> ErrorBody {
    unsupported("The playlist has nothing Sluice can download")
}

/// A track with more than `max` parts, init sections included (C18).
pub(crate) fn too_many_parts(max: u32) -> ErrorBody {
    unsupported(format!(
        "A track has more than {} parts",
        grouped(u64::from(max))
    ))
}

/// `number` with a comma between groups of three digits, as the messages write numbers.
pub(crate) fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// What an address in a manifest is fetched as, which names it in an error.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Fetched {
    Part,
    Playlist,
}

/// An address in a manifest that Sluice may not fetch.
pub(crate) fn unfetchable() -> ErrorBody {
    unsupported("The playlist has an address Sluice cannot fetch")
}

/// `reference` resolved against `base`, when `check_url` allows it: http or https, a host, no
/// user name or password, and at most 8,192 bytes. A manifest can never point Sluice at a
/// local file or another scheme.
pub(crate) fn address(base: &Url, reference: &str, fetched: Fetched) -> Result<Url, ErrorBody> {
    let url = base.join(reference.trim()).map_err(|_| unfetchable())?;
    check_url("url", url.as_str()).map_err(|error| match (error.code, fetched) {
        (ErrorCode::TooLarge, Fetched::Part) => {
            unsupported("A part's address is longer than 8,192 bytes")
        }
        (ErrorCode::TooLarge, Fetched::Playlist) => {
            unsupported("A playlist's address is longer than 8,192 bytes")
        }
        _ => unfetchable(),
    })
}

/// `length` bytes from `first`: at least one, and all of them nameable.
pub(crate) fn byte_range(first: u64, length: u64) -> Result<ByteRange, ErrorBody> {
    let last = length
        .checked_sub(1)
        .and_then(|more| first.checked_add(more))
        .ok_or_else(bad_range)?;
    Ok(ByteRange { first, last })
}

pub(crate) fn bad_range() -> ErrorBody {
    unsupported("The playlist has a byte range Sluice cannot read")
}

/// The gate every manifest is parsed through: one at a time in the whole engine.
static PARSING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// Runs `parse` on a blocking thread, one parse at a time in the whole engine. Even within
/// the limits of [`hls::MAX_LINES`] and [`dash::MAX_ELEMENTS`], a hostile manifest costs a
/// few hundred megabytes and a second of CPU to parse; one at a time, probes and downloads
/// cannot multiply that, and the async threads are never held (Step 10, T10-1). The gate
/// stays held until the parse ends, even when the caller stopped waiting.
pub(crate) async fn gated<T: Send + 'static>(
    parse: impl FnOnce() -> Result<T, ErrorBody> + Send + 'static,
) -> Result<T, ErrorBody> {
    let cannot_read = || unsupported("The manifest cannot be read");
    let permit = PARSING.acquire().await.map_err(|_| cannot_read())?;
    tokio::task::spawn_blocking(move || {
        let _held = permit;
        parse()
    })
    .await
    .map_err(|_| cannot_read())?
}

/// What a track's parts are (API design, "Output"), which names the demuxer FFmpeg reads the
/// committed track with. The plan stores it per track (database design, `formats`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartFormat {
    Mpegts,
    /// ISO BMFF: fragmented MP4 and CMAF.
    IsoBmff,
    Webm,
    /// HLS packed audio.
    Aac,
    Mp3,
    Ac3,
    Eac3,
}

impl PartFormat {
    /// FFmpeg's `-f` for this format, so that FFmpeg never guesses (E9).
    pub fn demuxer(self) -> &'static str {
        match self {
            PartFormat::Mpegts => "mpegts",
            PartFormat::IsoBmff => "mov",
            PartFormat::Webm => "matroska",
            PartFormat::Aac => "aac",
            PartFormat::Mp3 => "mp3",
            PartFormat::Ac3 => "ac3",
            PartFormat::Eac3 => "eac3",
        }
    }
}

#[cfg(test)]
mod tests {
    /// T1: both parsers are in, and they read a playlist and a manifest.
    #[test]
    fn the_parsers_read_a_playlist_and_a_manifest() {
        let playlist =
            m3u8_rs::parse_playlist_res(include_bytes!("../../tests/fixtures/media/media-ts.m3u8"))
                .expect("the playlist parses");
        match playlist {
            m3u8_rs::Playlist::MediaPlaylist(media) => {
                assert_eq!(media.segments.len(), 3);
                assert!(media.end_list);
            }
            m3u8_rs::Playlist::MasterPlaylist(_) => panic!("a media playlist was read as a master"),
        }

        let mpd = dash_mpd_core::parse(include_str!("../../tests/fixtures/media/template.mpd"))
            .expect("the manifest parses");
        assert_eq!(mpd.periods.len(), 1);
        assert_eq!(mpd.periods[0].adaptations.len(), 2);
    }

    /// API design, G "Arguments", and the stored plan's `formats` (database design).
    #[test]
    fn each_part_format_names_its_demuxer_and_its_stored_spelling() {
        use super::PartFormat;
        let expected = [
            (PartFormat::Mpegts, "mpegts", "mpegts"),
            (PartFormat::IsoBmff, "mov", "iso_bmff"),
            (PartFormat::Webm, "matroska", "webm"),
            (PartFormat::Aac, "aac", "aac"),
            (PartFormat::Mp3, "mp3", "mp3"),
            (PartFormat::Ac3, "ac3", "ac3"),
            (PartFormat::Eac3, "eac3", "eac3"),
        ];
        for (format, demuxer, stored) in expected {
            assert_eq!(format.demuxer(), demuxer);
            assert_eq!(
                serde_json::to_string(&format).unwrap(),
                format!("\"{stored}\"")
            );
            assert_eq!(
                serde_json::from_str::<PartFormat>(&format!("\"{stored}\"")).unwrap(),
                format
            );
        }
    }

    /// Step 10, T10-1: manifests are parsed on a blocking thread, so even a runtime with one
    /// thread goes on with its other work meanwhile; and one at a time in the whole engine,
    /// a parse whose caller stopped waiting holding the gate until it ends. A parser that
    /// panics gives an unreadable manifest and lets the gate go. One test, so that no other
    /// test holds the shared gate while this one counts.
    #[tokio::test(flavor = "current_thread")]
    async fn manifests_are_parsed_one_at_a_time_off_the_async_thread() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::time::{Duration, Instant};

        let started = Instant::now();
        let slow = tokio::spawn(super::gated(|| {
            std::thread::sleep(Duration::from_millis(300));
            Ok::<_, sluice_protocol::ErrorBody>(())
        }));
        // The parse starts while this task sleeps.
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(
            started.elapsed() < Duration::from_millis(150),
            "{:?}",
            started.elapsed()
        );
        slow.await.unwrap().unwrap();

        static INSIDE: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        let parse = || {
            let now = INSIDE.fetch_add(1, SeqCst) + 1;
            MOST.fetch_max(now, SeqCst);
            std::thread::sleep(Duration::from_millis(40));
            INSIDE.fetch_sub(1, SeqCst);
            Ok::<_, sluice_protocol::ErrorBody>(7)
        };
        let abandoned = tokio::spawn(super::gated(parse));
        while INSIDE.load(SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        abandoned.abort();
        let callers: Vec<_> = (0..4).map(|_| tokio::spawn(super::gated(parse))).collect();
        for caller in callers {
            assert_eq!(caller.await.unwrap().unwrap(), 7);
        }
        assert_eq!(MOST.load(SeqCst), 1);

        // A parser that panics makes the manifest unreadable and lets the gate go.
        let error =
            super::gated(|| -> Result<(), sluice_protocol::ErrorBody> { panic!("a parser bug") })
                .await
                .unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                sluice_protocol::ErrorCode::UnsupportedStream,
                "The manifest cannot be read"
            )
        );
        let after = tokio::time::timeout(Duration::from_secs(5), super::gated(parse)).await;
        assert_eq!(after.expect("the gate was let go").unwrap(), 7);
    }
}
