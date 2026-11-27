//! Tauri command requests and responses, event payloads, and the command and event names.
//!
//! Every command takes no argument or exactly one argument named `req`.

use serde::{Deserialize, Serialize};

use crate::{BrowserKind, DownloadSource, DownloadStatus, ErrorBody, StartMode};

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
    /// Rounded up; absent when the size is unknown or nothing is arriving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_secs: Option<u64>,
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
}
