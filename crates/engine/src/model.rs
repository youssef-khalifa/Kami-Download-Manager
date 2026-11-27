use std::fmt;
use std::path::PathBuf;

use sluice_protocol::{BrowserKind, DownloadSource, DownloadStatus, ErrorBody, StartMode};

/// Extension of the partial file written next to the target until the download completes.
pub const PART_EXTENSION: &str = "sluice-part";

/// Row id of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DownloadId(pub i64);

impl fmt::Display for DownloadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One row of the `downloads` table.
#[derive(Debug, Clone, PartialEq)]
pub struct Download {
    pub id: DownloadId,
    pub url: String,
    pub final_url: Option<String>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    pub file_name: String,
    pub save_dir: String,
    pub status: DownloadStatus,
    pub source: DownloadSource,
    pub browser: Option<BrowserKind>,
    pub queue_id: Option<i64>,
    pub queue_position: Option<i64>,
    pub total_bytes: Option<u64>,
    pub received_bytes: u64,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_type: Option<String>,
    pub expected_sha256: Option<String>,
    pub attempts: u32,
    pub error: Option<ErrorBody>,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
    /// A person or a browser chose the name, so the server's name never replaces it.
    pub name_locked: bool,
}

/// One stored range of a download: `[start, end)` with `received` contiguous bytes from
/// `start`. `end` is `None` for the single open-ended segment of a download of unknown size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegmentRow {
    pub idx: u32,
    pub start: u64,
    pub end: Option<u64>,
    pub received: u64,
}

/// What the first answer of a transfer taught (database design, Q16).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirstAnswer {
    pub final_url: Option<String>,
    pub total_bytes: Option<u64>,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_type: Option<String>,
}

impl Download {
    /// Final file.
    pub fn target_path(&self) -> PathBuf {
        PathBuf::from(&self.save_dir).join(&self.file_name)
    }

    /// Partial file, renamed to the target on completion.
    pub fn part_path(&self) -> PathBuf {
        PathBuf::from(&self.save_dir).join(format!("{}.{PART_EXTENSION}", self.file_name))
    }
}

/// A download to add, from the interface, a browser offer or the command line.
#[derive(Debug, Clone, PartialEq)]
pub struct NewDownload {
    pub url: String,
    /// Name hint; sanitised and made unique.
    pub file_name: Option<String>,
    /// Absolute folder; the settings' download folder when `None`.
    pub save_dir: Option<String>,
    pub start: StartMode,
    pub source: DownloadSource,
    pub browser: Option<BrowserKind>,
    pub referrer: Option<String>,
    pub user_agent: Option<String>,
    pub expected_sha256: Option<String>,
    pub total_bytes_hint: Option<u64>,
    pub mime_hint: Option<String>,
}

impl NewDownload {
    pub fn new(url: impl Into<String>, source: DownloadSource) -> Self {
        Self {
            url: url.into(),
            file_name: None,
            save_dir: None,
            start: StartMode::Queue,
            source,
            browser: None,
            referrer: None,
            user_agent: None,
            expected_sha256: None,
            total_bytes_hint: None,
            mime_hint: None,
        }
    }
}
