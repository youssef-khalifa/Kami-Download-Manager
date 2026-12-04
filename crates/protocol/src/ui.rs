//! Tauri command requests and responses, event payloads, and the command and event names.
//!
//! Every command takes no argument or exactly one argument named `req`.

use serde::{Deserialize, Serialize};

use crate::{
    BrowserKind, DownloadSource, DownloadStatus, ErrorBody, StartMode, StreamKind, StreamMedia,
};

/// Command names (also the operation ids of the API design).
pub mod command {
    pub const LIST_DOWNLOADS: &str = "list_downloads";
    pub const GET_DOWNLOAD: &str = "get_download";
    pub const ADD_DOWNLOAD: &str = "add_download";
    pub const REMOVE_DOWNLOAD: &str = "remove_download";
    pub const GET_SETTINGS: &str = "get_settings";
    pub const UPDATE_SETTINGS: &str = "update_settings";
    pub const APP_INFO: &str = "app_info";
    pub const START_DOWNLOAD: &str = "start_download";
    pub const PAUSE_DOWNLOAD: &str = "pause_download";

    /// Every command; the app's build script generates one permission per entry.
    pub const ALL: &[&str] = &[
        LIST_DOWNLOADS,
        GET_DOWNLOAD,
        ADD_DOWNLOAD,
        REMOVE_DOWNLOAD,
        GET_SETTINGS,
        UPDATE_SETTINGS,
        APP_INFO,
        START_DOWNLOAD,
        PAUSE_DOWNLOAD,
    ];
}

/// Event names (`<area>:<what>`).
pub mod event {
    pub const DOWNLOADS_CHANGED: &str = "downloads:changed";
    pub const SETTINGS_CHANGED: &str = "settings:changed";
    pub const BROWSERS_CHANGED: &str = "browsers:changed";
    /// Payload: `[ProgressTick]`, at most every 250 ms while downloads are active.
    pub const DOWNLOADS_PROGRESS: &str = "downloads:progress";
}

pub const LIST_LIMIT_DEFAULT: u32 = 200;
pub const LIST_LIMIT_MAX: u32 = 1000;

/// Keyset page of downloads, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListDownloads {
    /// Empty means every status.
    pub statuses: Vec<DownloadStatus>,
    /// Only ids lower than this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl ListDownloads {
    pub fn limit(&self) -> Result<u32, ErrorBody> {
        match self.limit {
            None => Ok(LIST_LIMIT_DEFAULT),
            Some(n) if (1..=LIST_LIMIT_MAX).contains(&n) => Ok(n),
            Some(_) => Err(ErrorBody::invalid(
                "limit",
                format!("limit must be between 1 and {LIST_LIMIT_MAX}"),
            )),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadPage {
    pub items: Vec<DownloadView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_before_id: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadRef {
    pub id: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddDownload {
    pub url: String,
    /// Name hint; sanitised, and made unique when it clashes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// Absolute folder; the settings' download folder when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_dir: Option<String>,
    #[serde(default)]
    pub start: StartMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveDownload {
    pub id: i64,
    #[serde(default)]
    pub delete_file: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadView {
    pub id: i64,
    pub url: String,
    pub file_name: String,
    pub save_dir: String,
    pub status: DownloadStatus,
    pub source: DownloadSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<BrowserKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    pub received_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    /// Absent for a file download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamView>,
}

/// What a view says about a stream download. For a stream, `received_bytes` counts the bytes
/// of the parts so far, and `total_bytes` stays absent until the output exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamView {
    pub kind: StreamKind,
    /// Absent until the first start chose the tracks, and when a lone media playlist cannot tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<StreamMedia>,
    /// The quality label, such as `1080p` or `128 kb/s`; absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    pub parts_done: u32,
    /// Absent until the first start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts_total: Option<u32>,
}

/// Payload of `downloads:changed`. `resync` asks the interface to reload the whole list
/// (sent when the app dropped events because the interface fell behind).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadsChanged {
    pub upserted: Vec<DownloadView>,
    pub removed: Vec<i64>,
    #[serde(skip_serializing_if = "is_false")]
    pub resync: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub version: String,
    pub data_dir: String,
    pub pipe_name: String,
    pub browsers_connected: u32,
}

/// One active download in a `downloads:progress` batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressTick {
    pub id: i64,
    pub received_bytes: u64,
    /// Absent while the size is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// Bytes per second over the last 2 seconds.
    pub speed_bps: u64,
    /// Rounded up; absent when the size is unknown or nothing is arriving, and for streams.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_secs: Option<u64>,
    /// Streams only: the parts fetched so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts_done: Option<u32>,
    /// Streams only, once the first start counted them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts_total: Option<u32>,
}

/// Payload of `browsers:changed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowsersChanged {
    pub browsers_connected: u32,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn list_limit_has_a_default_and_a_ceiling() {
        assert_eq!(
            ListDownloads::default().limit().unwrap(),
            LIST_LIMIT_DEFAULT
        );
        assert_eq!(
            ListDownloads {
                limit: Some(1000),
                ..Default::default()
            }
            .limit()
            .unwrap(),
            1000
        );
        assert!(
            ListDownloads {
                limit: Some(0),
                ..Default::default()
            }
            .limit()
            .is_err()
        );
        assert!(
            ListDownloads {
                limit: Some(1001),
                ..Default::default()
            }
            .limit()
            .is_err()
        );
        let parsed: ListDownloads = serde_json::from_value(json!({})).unwrap();
        assert_eq!(parsed, ListDownloads::default());
    }

    #[test]
    fn all_lists_every_command_once() {
        assert!(command::ALL.contains(&command::START_DOWNLOAD));
        assert!(command::ALL.contains(&command::PAUSE_DOWNLOAD));
        assert_eq!(command::ALL.len(), 9);
        let unique: std::collections::BTreeSet<_> = command::ALL.iter().collect();
        assert_eq!(unique.len(), command::ALL.len());
        assert_eq!(event::DOWNLOADS_PROGRESS, "downloads:progress");
    }

    #[test]
    fn progress_ticks_leave_out_what_is_unknown() {
        let known = ProgressTick {
            id: 42,
            received_bytes: 5,
            total_bytes: Some(10),
            speed_bps: 2,
            eta_secs: Some(3),
            parts_done: None,
            parts_total: None,
        };
        assert_eq!(
            serde_json::to_value(known).unwrap(),
            json!({ "id": 42, "received_bytes": 5, "total_bytes": 10, "speed_bps": 2, "eta_secs": 3 })
        );
        let unknown = ProgressTick {
            total_bytes: None,
            eta_secs: None,
            ..known
        };
        assert_eq!(
            serde_json::to_value(unknown).unwrap(),
            json!({ "id": 42, "received_bytes": 5, "speed_bps": 2 })
        );
        let parsed: ProgressTick =
            serde_json::from_value(json!({ "id": 1, "received_bytes": 0, "speed_bps": 0 }))
                .unwrap();
        assert_eq!((parsed.total_bytes, parsed.eta_secs), (None, None));
    }

    #[test]
    fn add_download_needs_only_a_url() {
        let add: AddDownload =
            serde_json::from_value(json!({ "url": "https://example.org/a.zip" })).unwrap();
        assert_eq!(add.start, StartMode::Queue);
        assert!(serde_json::from_value::<AddDownload>(json!({})).is_err());
    }

    #[test]
    fn views_leave_out_empty_fields() {
        let view = DownloadView {
            id: 1,
            url: "https://example.org/a.zip".into(),
            file_name: "a.zip".into(),
            save_dir: r"C:\Downloads".into(),
            status: DownloadStatus::Queued,
            source: DownloadSource::Manual,
            browser: None,
            queue_id: Some(1),
            total_bytes: None,
            received_bytes: 0,
            error: None,
            created_at: 1,
            completed_at: None,
            stream: None,
        };
        let value = serde_json::to_value(&view).unwrap();
        assert!(value.get("browser").is_none() && value.get("total_bytes").is_none());
        let changed = serde_json::to_value(DownloadsChanged {
            upserted: vec![view],
            ..Default::default()
        })
        .unwrap();
        assert!(changed.get("resync").is_none());
        assert_eq!(changed["removed"], json!([]));
    }

    fn file_view() -> DownloadView {
        DownloadView {
            id: 57,
            url: "https://cdn.example.net/talks/42/master.m3u8".into(),
            file_name: "Rust at scale (1080p).mp4".into(),
            save_dir: r"C:\Downloads".into(),
            status: DownloadStatus::Active,
            source: DownloadSource::Browser,
            browser: None,
            queue_id: None,
            total_bytes: None,
            received_bytes: 73_400_320,
            error: None,
            created_at: 1_764_670_000_000,
            completed_at: None,
            stream: None,
        }
    }

    /// API design (media capture), A: `stream` is absent for files and says only what is known.
    #[test]
    fn a_stream_view_says_what_it_knows() {
        let file = serde_json::to_value(file_view()).unwrap();
        assert!(file.get("stream").is_none());
        // A view written before streams existed still reads.
        let old: DownloadView = serde_json::from_value(file).unwrap();
        assert_eq!(old.stream, None);

        let mut view = file_view();
        view.stream = Some(StreamView {
            kind: StreamKind::Hls,
            media: None,
            quality: None,
            parts_done: 0,
            parts_total: None,
        });
        assert_eq!(
            serde_json::to_value(&view).unwrap()["stream"],
            json!({ "kind": "hls", "parts_done": 0 })
        );

        view.stream = Some(StreamView {
            kind: StreamKind::Dash,
            media: Some(StreamMedia::Video),
            quality: Some("1080p".into()),
            parts_done: 96,
            parts_total: Some(571),
        });
        let value = serde_json::to_value(&view).unwrap();
        assert_eq!(
            value["stream"],
            json!({ "kind": "dash", "media": "video", "quality": "1080p", "parts_done": 96, "parts_total": 571 })
        );
        let back: DownloadView = serde_json::from_value(value).unwrap();
        assert_eq!(back, view);
    }

    #[test]
    fn progress_ticks_carry_parts_only_for_streams() {
        let file = ProgressTick {
            id: 42,
            received_bytes: 5,
            total_bytes: Some(10),
            speed_bps: 2,
            eta_secs: Some(3),
            parts_done: None,
            parts_total: None,
        };
        let value = serde_json::to_value(file).unwrap();
        assert!(value.get("parts_done").is_none() && value.get("parts_total").is_none());

        let stream = ProgressTick {
            id: 57,
            received_bytes: 73_400_320,
            total_bytes: None,
            speed_bps: 3_145_728,
            eta_secs: None,
            parts_done: Some(96),
            parts_total: Some(571),
        };
        let value = serde_json::to_value(stream).unwrap();
        assert_eq!(
            value,
            json!({ "id": 57, "received_bytes": 73400320, "speed_bps": 3145728, "parts_done": 96, "parts_total": 571 })
        );
        assert_eq!(
            serde_json::from_value::<ProgressTick>(value).unwrap(),
            stream
        );
    }
}
