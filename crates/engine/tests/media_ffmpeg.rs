//! FFmpeg runs on tiny streams made at test time (plan T8, C14). They need `ffmpeg.exe` and
//! `ffprobe.exe` on `PATH`, so they are ignored by default; run them with
//! `cargo test -p sluice-engine --test media_ffmpeg -- --include-ignored`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use sluice_engine::media::PartFormat;
use sluice_engine::media::mux::{self, Container, MuxError};
use sluice_engine::media::workdir::{Track, WorkDir};
use sluice_protocol::ErrorCode;
use tokio_util::sync::CancellationToken;

const TAIL: usize = 8 * 1024;
const TESTSRC: &str = "testsrc=duration=2:size=160x120:rate=10";
const SINE: &str = "sine=duration=2";
const FRAGMENTED: &str = "frag_keyframe+empty_moov+default_base_moof";

fn search() -> Vec<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect()
}

fn ffmpeg() -> PathBuf {
    mux::find("", &search()).expect("ffmpeg.exe is on PATH")
}

fn ffprobe() -> PathBuf {
    search()
        .into_iter()
        .map(|dir| dir.join("ffprobe.exe"))
        .find(|candidate| candidate.is_file())
        .expect("ffprobe.exe is on PATH")
}

/// Makes `path` with FFmpeg: `args` are the inputs and the encoding, `path` the output.
fn make(path: &Path, args: &[&str]) {
    let status = Command::new(ffmpeg())
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "making {} failed", path.display());
}

/// The container's `format_name` and `<type>:<codec>` for each stream, by ffprobe.
fn probe(path: &Path) -> (String, Vec<String>) {
    let output = Command::new(ffprobe())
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
    let format = json["format"]["format_name"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let streams = json["streams"]
        .as_array()
        .map(|streams| {
            streams
                .iter()
                .map(|stream| {
                    format!(
                        "{}:{}",
                        stream["codec_type"].as_str().unwrap_or_default(),
                        stream["codec_name"].as_str().unwrap_or_default()
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    (format, streams)
}

fn work() -> (tempfile::TempDir, WorkDir) {
    let dir = tempfile::tempdir().unwrap();
    let work = WorkDir::create(dir.path(), "t.mp4.sluice-media").unwrap();
    (dir, work)
}

async fn run(
    work: &WorkDir,
    main: PartFormat,
    audio: Option<PartFormat>,
) -> Result<Container, MuxError> {
    mux::run(
        &ffmpeg(),
        work,
        main,
        audio,
        &CancellationToken::new(),
        TAIL,
    )
    .await
}

/// K5: ADTS audio from MPEG-TS joins with no option, because the MP4 muxer converts it.
#[tokio::test]
#[ignore = "needs ffmpeg.exe and ffprobe.exe on PATH"]
async fn ts_video_and_ts_audio_join_into_an_mp4_with_both_streams() {
    let (_dir, work) = work();
    let (video, audio) = (work.track_part(Track::Main), work.track_part(Track::Audio));
    make(
        &video,
        &[
            "-f", "lavfi", "-i", TESTSRC, "-c:v", "mpeg4", "-f", "mpegts",
        ],
    );
    make(
        &audio,
        &["-f", "lavfi", "-i", SINE, "-c:a", "aac", "-f", "mpegts"],
    );
    let container = run(&work, PartFormat::Mpegts, Some(PartFormat::Mpegts))
        .await
        .unwrap();
    assert_eq!(container, Container::Mp4);
    let (format, streams) = probe(&work.output_tmp());
    assert!(format.contains("mp4"), "{format}");
    assert_eq!(streams, ["video:mpeg4", "audio:aac"]);
}

#[tokio::test]
#[ignore = "needs ffmpeg.exe and ffprobe.exe on PATH"]
async fn fragmented_mp4_video_and_audio_join_into_an_mp4() {
    let (_dir, work) = work();
    let (video, audio) = (work.track_part(Track::Main), work.track_part(Track::Audio));
    make(
        &video,
        &[
            "-f",
            "lavfi",
            "-i",
            TESTSRC,
            "-c:v",
            "mpeg4",
            "-f",
            "mp4",
            "-movflags",
            FRAGMENTED,
        ],
    );
    make(
        &audio,
        &[
            "-f",
            "lavfi",
            "-i",
            SINE,
            "-c:a",
            "aac",
            "-f",
            "mp4",
            "-movflags",
            FRAGMENTED,
        ],
    );
    let container = run(&work, PartFormat::IsoBmff, Some(PartFormat::IsoBmff))
        .await
        .unwrap();
    assert_eq!(container, Container::Mp4);
    let (format, streams) = probe(&work.output_tmp());
    assert!(format.contains("mp4"), "{format}");
    assert_eq!(streams, ["video:mpeg4", "audio:aac"]);
}

/// C10: with FFmpeg, a single track is remuxed too, keeping its video and its audio.
#[tokio::test]
#[ignore = "needs ffmpeg.exe and ffprobe.exe on PATH"]
async fn one_ts_track_with_video_and_audio_is_remuxed_into_an_mp4() {
    let (_dir, work) = work();
    make(
        &work.track_part(Track::Main),
        &[
            "-f", "lavfi", "-i", TESTSRC, "-f", "lavfi", "-i", SINE, "-c:v", "mpeg4", "-c:a",
            "aac", "-f", "mpegts",
        ],
    );
    let container = run(&work, PartFormat::Mpegts, None).await.unwrap();
    assert_eq!(container, Container::Mp4);
    let (format, streams) = probe(&work.output_tmp());
    assert!(format.contains("mp4"), "{format}");
    assert_eq!(streams, ["video:mpeg4", "audio:aac"]);
}

/// G "Arguments", the Matroska fallback: FFmpeg 9 refuses WMV2 in MP4 and takes it in
/// Matroska (checked on 2026-12-02 with FFmpeg 9.0.1).
#[tokio::test]
#[ignore = "needs ffmpeg.exe and ffprobe.exe on PATH"]
async fn a_codec_mp4_refuses_goes_into_matroska() {
    let (_dir, work) = work();
    make(
        &work.track_part(Track::Main),
        &[
            "-f", "lavfi", "-i", TESTSRC, "-c:v", "wmv2", "-f", "matroska",
        ],
    );
    let container = run(&work, PartFormat::Webm, None).await.unwrap();
    assert_eq!(container, Container::Matroska);
    let (format, streams) = probe(&work.output_tmp());
    assert!(format.contains("matroska"), "{format}");
    assert_eq!(streams, ["video:wmv2"]);
}

/// E16: both containers failing is `unsupported_stream`, and no output is kept.
#[tokio::test]
#[ignore = "needs ffmpeg.exe on PATH"]
async fn a_track_neither_container_takes_is_an_unsupported_stream() {
    let (_dir, work) = work();
    fs::write(work.track_part(Track::Main), b"not a stream at all").unwrap();
    let error = run(&work, PartFormat::Mpegts, None).await.unwrap_err();
    assert!(
        matches!(error, MuxError::Refused { code: Some(code) } if code != 0),
        "{error:?}"
    );
    let failure = error.failure().unwrap();
    assert_eq!(failure.code, ErrorCode::UnsupportedStream);
    assert!(
        failure
            .message
            .starts_with("FFmpeg could not put this stream into MP4 or Matroska (exit code "),
        "{}",
        failure.message
    );
    assert!(!work.output_tmp().exists());
    assert!(
        work.track_part(Track::Main).exists(),
        "the track stays for another try"
    );
}

/// G "Leftovers": an `out.tmp` from an earlier run is Sluice's own and goes before FFmpeg
/// starts (FFmpeg runs with `-n`, which never overwrites).
#[tokio::test]
#[ignore = "needs ffmpeg.exe and ffprobe.exe on PATH"]
async fn an_output_left_by_an_earlier_run_is_replaced() {
    let (_dir, work) = work();
    make(
        &work.track_part(Track::Main),
        &[
            "-f", "lavfi", "-i", TESTSRC, "-c:v", "mpeg4", "-f", "mpegts",
        ],
    );
    fs::write(work.output_tmp(), b"half of an earlier output").unwrap();
    assert_eq!(
        run(&work, PartFormat::Mpegts, None).await.unwrap(),
        Container::Mp4
    );
    assert_eq!(probe(&work.output_tmp()).1, ["video:mpeg4"]);
}

/// G "Running it", cancel: the process is ended and its output deleted; the tracks stay.
#[tokio::test]
#[ignore = "needs ffmpeg.exe on PATH"]
async fn a_cancelled_run_leaves_no_output() {
    let (_dir, work) = work();
    make(
        &work.track_part(Track::Main),
        &[
            "-f", "lavfi", "-i", TESTSRC, "-c:v", "mpeg4", "-f", "mpegts",
        ],
    );
    let cancel = CancellationToken::new();
    cancel.cancel();
    let error = mux::run(&ffmpeg(), &work, PartFormat::Mpegts, None, &cancel, TAIL)
        .await
        .unwrap_err();
    assert!(matches!(error, MuxError::Cancelled), "{error:?}");
    assert!(!work.output_tmp().exists());
    assert!(work.track_part(Track::Main).exists());
}

/// E16: FFmpeg that cannot start is `ffmpeg_missing`. No FFmpeg needed.
#[tokio::test]
async fn a_program_that_cannot_start_is_ffmpeg_missing() {
    let (dir, work) = work();
    fs::write(work.track_part(Track::Main), b"x").unwrap();
    let missing = dir.path().join("no-such-ffmpeg.exe");
    let error = mux::run(
        &missing,
        &work,
        PartFormat::Mpegts,
        None,
        &CancellationToken::new(),
        TAIL,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, MuxError::NotStarted(_)), "{error:?}");
    let failure = error.failure().unwrap();
    assert_eq!(
        (failure.code, failure.message.as_str()),
        (ErrorCode::FfmpegMissing, "FFmpeg could not be started")
    );
}
