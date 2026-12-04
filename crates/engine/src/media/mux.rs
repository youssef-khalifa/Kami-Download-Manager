//! FFmpeg (API design, surface G): where it is, the argument list, and a run inside the work
//! folder with stream copy, MP4 first and Matroska when MP4 refuses the codecs.

use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use sluice_protocol::{ErrorBody, ErrorCode};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStderr, Command};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{debug, warn};

use super::PartFormat;
use super::workdir::WorkDir;
use crate::platform;

/// The program looked for in each folder of the search list.
const PROGRAM: &str = "ffmpeg.exe";

/// The names FFmpeg sees: relative, inside the work folder it runs in, so that neither long
/// paths nor the user's folders reach its command line (E9). They are [`WorkDir`]'s names for
/// the committed tracks and the output.
const MAIN_INPUT: &str = "video.part";
const AUDIO_INPUT: &str = "audio.part";
const OUTPUT: &str = "out.tmp";

/// `CREATE_NO_WINDOW`: FFmpeg is a console program, and Sluice has no console to lend it.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// What FFmpeg writes: MP4 first, Matroska when MP4 refuses the codecs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    Mp4,
    Matroska,
}

impl Container {
    /// FFmpeg's `-f` for the output.
    fn muxer(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Matroska => "matroska",
        }
    }
}

/// FFmpeg's arguments for the committed tracks (G "Arguments"): the main track, and the
/// separate audio track when there is one, copied into `container` as `out.tmp`.
pub fn arguments(main: PartFormat, audio: Option<PartFormat>, container: Container) -> Vec<String> {
    // Each input is a local file read with a named demuxer, so a hostile part can neither
    // reach the network nor steer FFmpeg into a playlist or concat demuxer.
    let input = |format: PartFormat, name: &'static str| {
        [
            "-protocol_whitelist",
            "file",
            "-f",
            format.demuxer(),
            "-i",
            name,
        ]
    };
    let mut args = vec![
        "-hide_banner",
        "-nostdin",
        "-nostats",
        "-loglevel",
        "error",
        "-n",
    ];
    args.extend(input(main, MAIN_INPUT));
    match audio {
        // A join: the main track's video and the audio track's audio. The video's own audio,
        // if it has any, gives way.
        Some(audio) => {
            args.extend(input(audio, AUDIO_INPUT));
            args.extend(["-map", "0:v", "-map", "1:a"]);
        }
        // A remux (C10): whichever of video and audio the track has. Data streams and
        // subtitles stay out.
        None => args.extend(["-map", "0:v?", "-map", "0:a?"]),
    }
    args.extend(["-c", "copy"]);
    if container == Container::Mp4 {
        args.extend(["-movflags", "+faststart"]);
    }
    args.extend(["-f", container.muxer(), OUTPUT]);
    args.into_iter().map(str::to_owned).collect()
}

/// Where FFmpeg is (G "Finding it"). A set `setting` is the only place looked at: that file,
/// if it is one and its path is absolute. Otherwise the first `ffmpeg.exe` that is a file in
/// an absolute folder of `search`, in order. The current folder never picks the program. The
/// engine reads no environment variables, so the app passes the folders of `PATH` as
/// `search`. Looks at the disk: callers keep it off the async threads.
pub fn find(setting: &str, search: &[PathBuf]) -> Option<PathBuf> {
    if !setting.is_empty() {
        let chosen = PathBuf::from(setting);
        return (chosen.is_absolute() && chosen.is_file()).then_some(chosen);
    }
    search
        .iter()
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(PROGRAM))
        .find(|candidate| candidate.is_file())
}

/// The last bytes of FFmpeg's error output, which go to the log only.
struct Tail {
    keep: usize,
    bytes: VecDeque<u8>,
}

impl Tail {
    fn new(keep: usize) -> Tail {
        Tail {
            keep,
            bytes: VecDeque::new(),
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        let chunk = &chunk[chunk.len().saturating_sub(self.keep)..];
        let over = (self.bytes.len() + chunk.len()).saturating_sub(self.keep);
        self.bytes.drain(..over);
        self.bytes.extend(chunk);
    }

    fn into_bytes(self) -> Vec<u8> {
        self.bytes.into()
    }
}

/// Why a run left no output.
#[derive(Debug, thiserror::Error)]
pub enum MuxError {
    /// The program could not be started: missing, not a program, or not allowed to run.
    #[error("FFmpeg could not be started: {0}")]
    NotStarted(#[source] io::Error),
    /// FFmpeg ran, and neither container worked. `code` is the last run's exit code.
    #[error("FFmpeg refused both containers (exit code {code:?})")]
    Refused { code: Option<i32> },
    /// A pause, a removal or quitting ended the run.
    #[error("the FFmpeg run was cancelled")]
    Cancelled,
    /// The work folder failed under the run: the old output could not go, or the new one could
    /// not be read.
    #[error("the work folder failed: {0}")]
    Io(#[source] io::Error),
}

impl MuxError {
    /// The failure the download records (E16, E17). A cancel is not a failure, and a disk
    /// error is reported the way the session reports every other disk error. The message
    /// never quotes FFmpeg's output.
    pub fn failure(&self) -> Option<ErrorBody> {
        match self {
            MuxError::NotStarted(_) => Some(ErrorBody::new(
                ErrorCode::FfmpegMissing,
                "FFmpeg could not be started",
            )),
            MuxError::Refused { code } => {
                let refused = "FFmpeg could not put this stream into MP4 or Matroska";
                let message = match code {
                    Some(code) => format!("{refused} (exit code {code})"),
                    None => refused.to_owned(),
                };
                Some(ErrorBody::new(ErrorCode::UnsupportedStream, message))
            }
            MuxError::Cancelled | MuxError::Io(_) => None,
        }
    }
}

/// A started FFmpeg, its error output read in the background.
struct Running {
    child: Child,
    errors: Option<JoinHandle<Vec<u8>>>,
}

/// How a run ended.
#[derive(Debug)]
struct Exit {
    code: Option<i32>,
    success: bool,
    /// The last bytes of FFmpeg's error output, for the log only.
    errors: Vec<u8>,
}

/// Starts `program` with `args` in `folder` (G "Running it"): no shell, no window, no console
/// input or output, the error output kept to its last `tail_bytes`, and the process in the
/// job that ends it when Sluice ends.
fn start(
    program: &Path,
    args: &[String],
    folder: &Path,
    tail_bytes: usize,
) -> Result<Running, MuxError> {
    let mut child = Command::new(program)
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(MuxError::NotStarted)?;
    if let Some(Err(error)) = child.raw_handle().map(platform::end_with_sluice) {
        warn!(%error, "FFmpeg runs outside the job that ends it with Sluice");
    }
    let errors = child
        .stderr
        .take()
        .map(|pipe| tokio::spawn(read_tail(pipe, tail_bytes)));
    Ok(Running { child, errors })
}

/// Reads `pipe` to its end, keeping its last `keep` bytes. A read error ends the reading; what
/// came before it is still worth logging.
async fn read_tail(mut pipe: ChildStderr, keep: usize) -> Vec<u8> {
    let mut tail = Tail::new(keep);
    let mut buffer = vec![0; 4096];
    while let Ok(read @ 1..) = pipe.read(&mut buffer).await {
        tail.push(&buffer[..read]);
    }
    tail.into_bytes()
}

impl Running {
    fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    /// Waits for FFmpeg to exit. A cancel wins: it kills FFmpeg and waits until the process
    /// is gone.
    async fn wait(mut self, cancel: &CancellationToken) -> Result<Exit, MuxError> {
        let status = tokio::select! {
            biased;
            () = cancel.cancelled() => {
                if let Err(error) = self.child.kill().await {
                    warn!(%error, "FFmpeg could not be ended");
                }
                return Err(MuxError::Cancelled);
            }
            status = self.child.wait() => status.map_err(MuxError::Io)?,
        };
        let errors = match self.errors {
            Some(reading) => reading.await.unwrap_or_default(),
            None => Vec::new(),
        };
        Ok(Exit {
            code: status.code(),
            success: status.success(),
            errors,
        })
    }
}

/// Joins or remuxes the committed tracks in `work` into `out.tmp` (G "Running it"): MP4
/// first, then Matroska when MP4 fails. Success is exit code 0 and an `out.tmp` of at least
/// one byte, which stays for the caller to commit under its extension. After a refusal or a
/// cancel `out.tmp` is gone. The tracks always stay.
pub async fn run(
    program: &Path,
    work: &WorkDir,
    main: PartFormat,
    audio: Option<PartFormat>,
    cancel: &CancellationToken,
    tail_bytes: usize,
) -> Result<Container, MuxError> {
    let output = work.output_tmp();
    let mut code = None;
    for container in [Container::Mp4, Container::Matroska] {
        // Left by an earlier run or by the MP4 attempt, and Sluice's own. FFmpeg runs with
        // `-n`, so it would refuse to write over it (G "Leftovers").
        remove_output(&output).await?;
        if cancel.is_cancelled() {
            return Err(MuxError::Cancelled);
        }
        let running = start(
            program,
            &arguments(main, audio, container),
            work.root(),
            tail_bytes,
        )?;
        debug!(pid = ?running.pid(), ?container, "FFmpeg started");
        let exit = match running.wait(cancel).await {
            Ok(exit) => exit,
            Err(error) => {
                left_over(remove_output(&output).await);
                return Err(error);
            }
        };
        if !exit.errors.is_empty() {
            let errors = String::from_utf8_lossy(&exit.errors);
            warn!(?container, code = ?exit.code, ?errors, "FFmpeg reported errors");
        }
        if exit.success && output_size(&output).await? > 0 {
            return Ok(container);
        }
        code = exit.code;
    }
    left_over(remove_output(&output).await);
    Err(MuxError::Refused { code })
}

/// The outcome of a run stands when its output cannot be deleted: the next run deletes it
/// first, and so does removing the download.
fn left_over(removed: Result<(), MuxError>) {
    if let Err(error) = removed {
        warn!(%error, "FFmpeg's output stayed in the work folder");
    }
}

/// Deletes FFmpeg's output, if there is one.
async fn remove_output(output: &Path) -> Result<(), MuxError> {
    let output = output.to_owned();
    disk(move || match fs::remove_file(&output) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    })
    .await
}

/// The size of FFmpeg's output: 0 when it wrote none, or wrote something that is not a file.
async fn output_size(output: &Path) -> Result<u64, MuxError> {
    let output = output.to_owned();
    disk(move || match fs::symlink_metadata(&output) {
        Ok(metadata) if metadata.is_file() => Ok(metadata.len()),
        Ok(_) => Ok(0),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error),
    })
    .await
}

/// Disk work in the work folder, off the async threads.
async fn disk<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, MuxError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| MuxError::Io(io::Error::other(error.to_string())))?
        .map_err(MuxError::Io)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, Instant};

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    /// API design, G "Arguments": the main track and a separate audio track.
    #[test]
    fn a_join_reads_each_track_with_its_own_demuxer() {
        assert_eq!(
            arguments(PartFormat::Mpegts, Some(PartFormat::Aac), Container::Mp4),
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-nostats",
                "-loglevel",
                "error",
                "-n",
                "-protocol_whitelist",
                "file",
                "-f",
                "mpegts",
                "-i",
                "video.part",
                "-protocol_whitelist",
                "file",
                "-f",
                "aac",
                "-i",
                "audio.part",
                "-map",
                "0:v",
                "-map",
                "1:a",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
                "out.tmp",
            ])
        );
    }

    /// One track, remuxed: only its video and audio, whichever it has.
    #[test]
    fn a_single_track_keeps_its_video_and_audio_only() {
        assert_eq!(
            arguments(PartFormat::IsoBmff, None, Container::Mp4),
            strings(&[
                "-hide_banner",
                "-nostdin",
                "-nostats",
                "-loglevel",
                "error",
                "-n",
                "-protocol_whitelist",
                "file",
                "-f",
                "mov",
                "-i",
                "video.part",
                "-map",
                "0:v?",
                "-map",
                "0:a?",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
                "out.tmp",
            ])
        );
    }

    #[test]
    fn matroska_takes_the_same_inputs_without_faststart() {
        let mp4 = arguments(PartFormat::Webm, Some(PartFormat::Webm), Container::Mp4);
        let matroska = arguments(
            PartFormat::Webm,
            Some(PartFormat::Webm),
            Container::Matroska,
        );
        let without_faststart: Vec<String> = mp4
            .iter()
            .filter(|arg| *arg != "-movflags" && *arg != "+faststart")
            .map(|arg| {
                if arg == "mp4" {
                    "matroska".to_owned()
                } else {
                    arg.clone()
                }
            })
            .collect();
        assert_eq!(matroska, without_faststart);
    }

    /// Every input is a local file read with a named demuxer, so a hostile part can neither
    /// reach the network nor steer FFmpeg into a playlist or concat demuxer (E9).
    #[test]
    fn every_input_is_local_and_read_with_its_named_demuxer() {
        let formats = [
            PartFormat::Mpegts,
            PartFormat::IsoBmff,
            PartFormat::Webm,
            PartFormat::Aac,
            PartFormat::Mp3,
            PartFormat::Ac3,
            PartFormat::Eac3,
        ];
        for main in formats {
            for audio in [None].into_iter().chain(formats.map(Some)) {
                for container in [Container::Mp4, Container::Matroska] {
                    let args = arguments(main, audio, container);
                    let inputs: Vec<usize> = (0..args.len()).filter(|&i| args[i] == "-i").collect();
                    assert_eq!(inputs.len(), 1 + usize::from(audio.is_some()));
                    for (input, format) in
                        inputs.iter().zip([Some(main), audio].into_iter().flatten())
                    {
                        assert_eq!(
                            args[input - 4..*input],
                            strings(&["-protocol_whitelist", "file", "-f", format.demuxer()])
                        );
                    }
                    assert_eq!(args.last().map(String::as_str), Some("out.tmp"));
                    assert!(args.contains(&"-n".to_owned()), "never overwrite");
                    assert_eq!(args.iter().filter(|arg| *arg == "copy").count(), 1);
                    assert!(
                        !args
                            .iter()
                            .any(|arg| arg.contains(':') && arg.contains('/'))
                    );
                }
            }
        }
    }

    /// API design, G "Finding it" 1: a set path is the only place looked at.
    #[test]
    fn the_setting_is_the_only_place_looked_at_when_set() {
        let dir = tempfile::tempdir().unwrap();
        let on_path = dir.path().join("bin");
        fs::create_dir(&on_path).unwrap();
        fs::write(on_path.join("ffmpeg.exe"), b"").unwrap();
        let chosen = dir.path().join("Tools").join("FFMPEG.EXE");
        fs::create_dir(chosen.parent().unwrap()).unwrap();
        fs::write(&chosen, b"").unwrap();
        let search = [on_path.clone()];

        assert_eq!(
            find(chosen.to_str().unwrap(), &search),
            Some(chosen.clone())
        );
        let missing = dir.path().join("gone").join("ffmpeg.exe");
        assert_eq!(
            find(missing.to_str().unwrap(), &search),
            None,
            "nothing else is tried"
        );
        assert_eq!(find("", &search), Some(on_path.join("ffmpeg.exe")));
    }

    /// G "Finding it" 2: Sluice resolves `PATH` itself; relative and empty entries, missing
    /// folders and a folder named `ffmpeg.exe` are skipped.
    #[test]
    fn the_search_takes_the_first_real_ffmpeg_in_an_absolute_folder() {
        let dir = tempfile::tempdir().unwrap();
        let decoy = dir.path().join("decoy");
        fs::create_dir_all(decoy.join("ffmpeg.exe")).unwrap();
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        for folder in [&first, &second] {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join("ffmpeg.exe"), b"").unwrap();
        }
        let search = [
            PathBuf::new(),
            PathBuf::from("first"),
            dir.path().join("missing"),
            decoy,
            first.clone(),
            second,
        ];
        assert_eq!(find("", &search), Some(first.join("ffmpeg.exe")));
        assert_eq!(find("", &[]), None);
    }

    /// G "Finding it": the current folder never picks the program, not even through a
    /// relative setting (which the settings check already refuses).
    #[test]
    fn a_relative_setting_is_never_looked_up() {
        // Unit tests run in the package folder, where `Cargo.toml` is a file.
        assert!(Path::new("Cargo.toml").is_file());
        assert_eq!(find("Cargo.toml", &[]), None);
    }

    #[test]
    fn the_error_tail_keeps_the_last_bytes() {
        let mut tail = Tail::new(8);
        tail.push(b"hello ");
        tail.push(b"world");
        assert_eq!(tail.into_bytes(), b"lo world");
        let mut long = Tail::new(4);
        long.push(b"0123456789");
        assert_eq!(long.into_bytes(), b"6789");
        assert_eq!(Tail::new(4).into_bytes(), b"");
    }

    #[test]
    fn only_the_errors_of_ffmpeg_itself_fail_the_download() {
        let missing = MuxError::NotStarted(io::Error::from(io::ErrorKind::NotFound))
            .failure()
            .unwrap();
        assert_eq!(
            (missing.code, missing.message.as_str()),
            (ErrorCode::FfmpegMissing, "FFmpeg could not be started")
        );
        let refused = MuxError::Refused { code: Some(1) }.failure().unwrap();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "FFmpeg could not put this stream into MP4 or Matroska (exit code 1)"
            )
        );
        let no_code = MuxError::Refused { code: None }.failure().unwrap();
        assert_eq!(
            no_code.message,
            "FFmpeg could not put this stream into MP4 or Matroska"
        );
        assert!(MuxError::Cancelled.failure().is_none());
        assert!(MuxError::Io(io::Error::other("disk")).failure().is_none());
    }

    fn ffmpeg_on_path() -> PathBuf {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let search: Vec<PathBuf> = std::env::split_paths(&path).collect();
        find("", &search).expect("ffmpeg.exe is on PATH")
    }

    /// Whether the process `pid` runs FFmpeg, as `tasklist` sees it.
    fn ffmpeg_runs_as(pid: u32) -> bool {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout)
            .to_ascii_lowercase()
            .contains("\"ffmpeg.exe\"")
    }

    /// G "Running it": a cancel kills FFmpeg and waits for it.
    #[tokio::test]
    #[ignore = "needs ffmpeg.exe on PATH"]
    async fn a_cancel_ends_ffmpeg() {
        let dir = tempfile::tempdir().unwrap();
        // Ten minutes of generated video in real time: it runs until something ends it.
        let args = strings(&[
            "-hide_banner",
            "-nostdin",
            "-re",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=600:size=64x48:rate=5",
            "-f",
            "null",
            "-",
        ]);
        let running = start(&ffmpeg_on_path(), &args, dir.path(), 8192).unwrap();
        let pid = running.pid().expect("a started process has an id");
        let cancel = CancellationToken::new();
        let canceller = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            canceller.cancel();
        });
        let started = Instant::now();
        let ended = tokio::time::timeout(Duration::from_secs(20), running.wait(&cancel))
            .await
            .expect("the cancel ended the wait");
        assert!(matches!(ended, Err(MuxError::Cancelled)), "{ended:?}");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(!ffmpeg_runs_as(pid), "FFmpeg is gone once the wait returns");
    }
}
