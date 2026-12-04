//! Why an attempt or a transfer stops, and the messages a failed download keeps (API design,
//! error codes). A message names the host and the status, never the path or query of an
//! address, because those can hold tokens.

use std::error::Error as _;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use sluice_protocol::{ErrorBody, ErrorCode};
use url::Url;

use super::TransferConfig;
use super::request::backoff;
use crate::error::EngineError;

/// Why a transfer cannot go on as it is.
#[derive(Debug)]
pub(crate) enum Stop {
    /// Pause, remove or shutdown.
    Cancelled,
    /// The download fails with this error.
    Fail(ErrorBody),
    /// The file is no longer the one the stored bytes came from: start again from byte 0.
    Changed,
    /// A download without ranges lost its connection: start again from byte 0 after this
    /// wait. The failure has been counted.
    Lost(Duration),
    /// The address a redirect gave refused a later piece, as an expired signed address does
    /// (P1): resume from the added address, which redirects afresh. The failure has been
    /// counted.
    Refresh,
}

impl From<EngineError> for Stop {
    fn from(error: EngineError) -> Self {
        if error.is_internal() {
            tracing::error!(%error, "a transfer failed inside Sluice");
        }
        Stop::Fail(error.to_body())
    }
}

/// A failed attempt that is worth another.
#[derive(Debug, Clone)]
pub(crate) struct Failure {
    pub(crate) error: ErrorBody,
    /// The wait `Retry-After` asked for.
    pub(crate) after: Option<Duration>,
    /// A 429 or 503: no new connection until the wait is over (B8).
    pub(crate) slow_down: bool,
}

impl Failure {
    /// The connection to `url` failed, stalled or broke.
    pub(crate) fn network(url: &Url, reason: &str) -> Self {
        Self {
            error: ErrorBody::new(
                ErrorCode::Network,
                format!("{} could not be reached: {reason}", host(url)),
            ),
            after: None,
            slow_down: false,
        }
    }

    /// A temporary status (408, 429, 500, 502, 503, 504), or an answer that does not fit.
    pub(crate) fn status(status: u16, after: Option<Duration>, slow_down: bool) -> Self {
        Self {
            error: status_error(status),
            after,
            slow_down,
        }
    }

    /// The wait before the next attempt: what the server asked for, else the back-off after
    /// `tries` failed attempts.
    pub(crate) fn wait(&self, tries: u32, config: &TransferConfig) -> Duration {
        self.after.unwrap_or_else(|| {
            backoff(
                tries,
                config.backoff_base,
                config.backoff_cap,
                fastrand::f64(),
            )
        })
    }

    /// The error the download fails with when this is failure number `attempts` in a row.
    pub(crate) fn last(&self, attempts: u32) -> ErrorBody {
        if self.error.code == ErrorCode::Network {
            ErrorBody::new(
                ErrorCode::Network,
                format!("{} ({attempts} attempts)", self.error.message),
            )
        } else {
            self.error.clone()
        }
    }
}

/// How one request ended, when not with an answer worth reading.
#[derive(Debug)]
pub(crate) enum Attempt {
    Retry(Failure),
    Stop(Stop),
}

impl From<Stop> for Attempt {
    fn from(stop: Stop) -> Self {
        Attempt::Stop(stop)
    }
}

pub(crate) fn status_error(status: u16) -> ErrorBody {
    let reason = reqwest::StatusCode::from_u16(status)
        .ok()
        .and_then(|code| code.canonical_reason());
    let message = match reason {
        Some(reason) => format!("The server answered {status} {reason}"),
        None => format!("The server answered {status}"),
    };
    ErrorBody::new(ErrorCode::HttpStatus, message)
}

pub(crate) fn too_many_redirects(max: u32) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::HttpStatus,
        format!("The server redirected more than {max} times"),
    )
}

pub(crate) fn bad_redirect() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::HttpStatus,
        "The server redirected to an address that is not valid",
    )
}

pub(crate) fn overrun() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::HttpStatus,
        "The server sent more bytes than it announced",
    )
}

pub(crate) fn kept_changing(url: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::HttpStatus,
        format!(
            "The file kept changing on {} during the download",
            host_of(url)
        ),
    )
}

/// A stream that changed at more starts over than allowed (E14).
pub(crate) fn stream_kept_changing(url: &str) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::HttpStatus,
        format!(
            "The stream kept changing on {} during the download",
            host_of(url)
        ),
    )
}

/// The host of `url`, for a message; "The server" when it has none.
fn host_of(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "The server".to_owned())
}

pub(crate) fn checksum_mismatch() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::ChecksumMismatch,
        "The file's SHA-256 does not match the expected one",
    )
}

pub(crate) fn blocked() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Blocked,
        "Windows security or the antivirus blocked the file",
    )
}

pub(crate) fn not_enough_space(dir: &Path, needed: u64, free: u64) -> ErrorBody {
    ErrorBody::new(
        ErrorCode::DiskFull,
        format!(
            "Not enough free space on {}: {} needed, {} free",
            volume(dir),
            size_text(needed),
            size_text(free)
        ),
    )
}

/// A failed disk operation in `dir`: `disk_full` when the drive is full, else `io`.
pub(crate) fn disk(dir: &Path, error: &io::Error) -> Stop {
    Stop::Fail(disk_error(dir, error))
}

/// The error of a failed disk operation in `dir`: `disk_full` when the drive is full, else
/// `io`.
pub(crate) fn disk_error(dir: &Path, error: &io::Error) -> ErrorBody {
    tracing::warn!(%error, "a disk operation of a transfer failed");
    if error.kind() == io::ErrorKind::StorageFull {
        ErrorBody::new(
            ErrorCode::DiskFull,
            format!("Not enough free space on {}", volume(dir)),
        )
    } else {
        ErrorBody::new(
            ErrorCode::Io,
            "The download could not be written to the disk",
        )
    }
}

/// A few words on what went wrong with a connection. reqwest's own message is never used,
/// because it carries the whole address.
pub(crate) fn describe(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        return "timed out";
    }
    let mut cause = error.source();
    while let Some(current) = cause {
        if let Some(io) = current.downcast_ref::<io::Error>() {
            return match io.kind() {
                io::ErrorKind::ConnectionRefused => "connection refused",
                io::ErrorKind::ConnectionReset => "connection reset",
                io::ErrorKind::ConnectionAborted => "connection aborted",
                io::ErrorKind::TimedOut => "timed out",
                io::ErrorKind::UnexpectedEof => "the connection closed early",
                _ => "connection error",
            };
        }
        cause = current.source();
    }
    if error.is_connect() {
        "connection failed"
    } else if error.is_body() || error.is_decode() {
        "the connection broke"
    } else {
        "connection error"
    }
}

fn host(url: &Url) -> &str {
    url.host_str().unwrap_or("The server")
}

/// `1.2 GB`, `300 MB`: 1024-based units, one decimal below 10.
fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value < 10.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// The drive a folder is on, `D:\` or `\\server\share\`.
fn volume(dir: &Path) -> String {
    let root: PathBuf = dir
        .components()
        .take_while(|part| matches!(part, Component::Prefix(_) | Component::RootDir))
        .collect();
    if root.as_os_str().is_empty() {
        dir.display().to_string()
    } else {
        root.display().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_the_spec_examples() {
        assert_eq!(size_text(300 * 1024 * 1024), "300 MB");
        assert_eq!(size_text(1288490189), "1.2 GB");
        assert_eq!(size_text(512), "512 B");
        assert_eq!(size_text(1 << 50), "1.0 PB");
    }

    #[test]
    fn the_free_space_message_names_the_drive() {
        let body = not_enough_space(
            Path::new(r"D:\Downloads\big"),
            1288490189,
            300 * 1024 * 1024,
        );
        assert_eq!(body.code, ErrorCode::DiskFull);
        assert_eq!(
            body.message,
            r"Not enough free space on D:\: 1.2 GB needed, 300 MB free"
        );
        assert_eq!(volume(Path::new(r"\\nas\share\files")), r"\\nas\share\");
    }

    #[test]
    fn messages_name_the_host_and_the_status_only() {
        assert_eq!(
            status_error(404).message,
            "The server answered 404 Not Found"
        );
        assert_eq!(status_error(599).message, "The server answered 599");
        let url = Url::parse("https://example.org/secret/file.zip?token=abc").unwrap();
        let failure = Failure::network(&url, "connection reset");
        assert_eq!(
            failure.last(10).message,
            "example.org could not be reached: connection reset (10 attempts)"
        );
        assert_eq!(
            Failure::status(503, None, true).last(10).message,
            "The server answered 503 Service Unavailable"
        );
    }

    /// CS-05: a write that finds the disk full is `disk_full` naming the drive; any other
    /// write error is `io`.
    #[test]
    fn a_full_disk_is_disk_full_and_other_write_errors_are_io() {
        let dir = Path::new(r"D:\Downloads");
        let body = |kind: io::ErrorKind| match disk(dir, &io::Error::from(kind)) {
            Stop::Fail(body) => body,
            other => panic!("a disk error fails the download: {other:?}"),
        };
        let full = body(io::ErrorKind::StorageFull);
        assert_eq!(full.code, ErrorCode::DiskFull);
        assert_eq!(full.message, r"Not enough free space on D:\");
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::Other] {
            let other = body(kind);
            assert_eq!(other.code, ErrorCode::Io, "{kind:?}");
            assert_eq!(
                other.message,
                "The download could not be written to the disk"
            );
        }
    }
}
