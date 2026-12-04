//! User settings: one typed document with defaults, stored one key per field.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ErrorBody;
use crate::browser::CaptureSettings;
use crate::validate::{check_dir, check_text, is_absolute_windows_path};

/// File types offered to Sluice by default (lowercase, no dot).
pub const DEFAULT_CAPTURE_EXTENSIONS: &[&str] = &[
    // archives
    "7z",
    "bz2",
    "cab",
    "gz",
    "iso",
    "lz",
    "lzma",
    "rar",
    "tar",
    "tgz",
    "xz",
    "zip",
    "zst",
    // programs and packages
    "apk",
    "appx",
    "appxbundle",
    "deb",
    "dmg",
    "exe",
    "msi",
    "msix",
    "msixbundle",
    "pkg",
    "rpm",
    // audio and video
    "aac",
    "avi",
    "flac",
    "flv",
    "m4a",
    "m4v",
    "mkv",
    "mov",
    "mp3",
    "mp4",
    "mpeg",
    "mpg",
    "ogg",
    "opus",
    "wav",
    "webm",
    "wma",
    "wmv",
    // documents
    "epub",
    "pdf",
    // disk images
    "bin",
    "img",
];

/// Smallest non-zero speed limit, so a typo cannot stall every download.
pub const MIN_SPEED_LIMIT_BPS: u64 = 16 * 1024;
pub const MAX_CAPTURE_EXTENSIONS: usize = 200;
pub const MAX_CONNECTIONS: u8 = 32;
pub const MAX_FFMPEG_PATH_BYTES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Absolute folder for new downloads. Empty until the engine fills in the Windows
    /// Downloads folder.
    pub download_dir: String,
    /// Connections per download.
    pub max_connections: u8,
    pub max_connections_per_host: u8,
    /// Bytes per second for all downloads together; 0 means unlimited.
    pub speed_limit_bps: u64,
    pub capture_enabled: bool,
    pub capture_extensions: Vec<String>,
    pub capture_min_bytes: u64,
    pub capture_private_windows: bool,
    pub start_app_on_capture: bool,
    pub notify_on_complete: bool,
    pub start_with_windows: bool,
    /// FFmpeg, which joins and remuxes streams: an absolute path to an `.exe`, or empty to look
    /// for `ffmpeg.exe` on `PATH`. Whether the file exists is checked when a stream needs it.
    pub ffmpeg_path: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            download_dir: String::new(),
            max_connections: 8,
            max_connections_per_host: 8,
            speed_limit_bps: 0,
            capture_enabled: true,
            capture_extensions: DEFAULT_CAPTURE_EXTENSIONS
                .iter()
                .map(|e| (*e).to_owned())
                .collect(),
            capture_min_bytes: 0,
            capture_private_windows: false,
            start_app_on_capture: true,
            notify_on_complete: true,
            start_with_windows: false,
            ffmpeg_path: String::new(),
        }
    }
}

/// Partial update: only the fields present change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_connections: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_connections_per_host: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_limit_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_extensions: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_min_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture_private_windows: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_app_on_capture: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notify_on_complete: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_with_windows: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ffmpeg_path: Option<String>,
}

impl Settings {
    pub fn validate(&self) -> Result<(), ErrorBody> {
        check_dir("download_dir", &self.download_dir)?;
        for (field, value) in [
            ("max_connections", self.max_connections),
            ("max_connections_per_host", self.max_connections_per_host),
        ] {
            if !(1..=MAX_CONNECTIONS).contains(&value) {
                return Err(ErrorBody::invalid(
                    field,
                    format!("{field} must be between 1 and {MAX_CONNECTIONS}"),
                ));
            }
        }
        if self.speed_limit_bps != 0 && self.speed_limit_bps < MIN_SPEED_LIMIT_BPS {
            return Err(ErrorBody::invalid(
                "speed_limit_bps",
                format!(
                    "a speed limit must be 0 (unlimited) or at least {MIN_SPEED_LIMIT_BPS} bytes per second"
                ),
            ));
        }
        if self.capture_extensions.len() > MAX_CAPTURE_EXTENSIONS {
            return Err(ErrorBody::invalid(
                "capture_extensions",
                format!("at most {MAX_CAPTURE_EXTENSIONS} file types"),
            ));
        }
        if let Some(bad) = self
            .capture_extensions
            .iter()
            .find(|e| !is_valid_extension(e))
        {
            return Err(ErrorBody::invalid(
                "capture_extensions",
                format!("{bad:?} is not a file type (1 to 16 lowercase letters or digits)"),
            ));
        }
        if !self.ffmpeg_path.is_empty() {
            check_program_path("ffmpeg_path", &self.ffmpeg_path)?;
        }
        Ok(())
    }

    /// Copy with the patch applied, not yet validated. File types are trimmed, lowercased,
    /// stripped of a leading dot, sorted and de-duplicated.
    pub fn apply(&self, patch: &SettingsPatch) -> Settings {
        let mut next = self.clone();
        if let Some(value) = &patch.download_dir {
            next.download_dir = value.clone();
        }
        if let Some(value) = patch.max_connections {
            next.max_connections = value;
        }
        if let Some(value) = patch.max_connections_per_host {
            next.max_connections_per_host = value;
        }
        if let Some(value) = patch.speed_limit_bps {
            next.speed_limit_bps = value;
        }
        if let Some(value) = patch.capture_enabled {
            next.capture_enabled = value;
        }
        if let Some(list) = &patch.capture_extensions {
            next.capture_extensions = normalise_extensions(list);
        }
        if let Some(value) = patch.capture_min_bytes {
            next.capture_min_bytes = value;
        }
        if let Some(value) = patch.capture_private_windows {
            next.capture_private_windows = value;
        }
        if let Some(value) = patch.start_app_on_capture {
            next.start_app_on_capture = value;
        }
        if let Some(value) = patch.notify_on_complete {
            next.notify_on_complete = value;
        }
        if let Some(value) = patch.start_with_windows {
            next.start_with_windows = value;
        }
        if let Some(value) = &patch.ffmpeg_path {
            next.ffmpeg_path = value.clone();
        }
        next
    }

    /// The part of the settings the extension needs.
    pub fn capture(&self) -> CaptureSettings {
        CaptureSettings {
            enabled: self.capture_enabled,
            extensions: self.capture_extensions.clone(),
            min_bytes: self.capture_min_bytes,
            private_windows: self.capture_private_windows,
            start_app: self.start_app_on_capture,
        }
    }

    /// One `(key, JSON text)` pair per field, for the settings table.
    pub fn to_entries(&self) -> Vec<(String, String)> {
        match serde_json::to_value(self) {
            Ok(Value::Object(map)) => map
                .into_iter()
                .map(|(key, value)| (key, value.to_string()))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Rebuilds settings from stored entries. Missing keys use the defaults; unknown keys
    /// and values of the wrong type are skipped and reported as warnings.
    pub fn from_entries<I>(entries: I) -> (Settings, Vec<String>)
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let known = Settings::default().to_entries();
        let mut merged = Map::new();
        let mut warnings = Vec::new();
        for (key, text) in entries {
            if !known.iter().any(|(name, _)| *name == key) {
                warnings.push(format!("unknown setting {key:?} ignored"));
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                warnings.push(format!(
                    "setting {key:?} is not valid JSON; using the default"
                ));
                continue;
            };
            let mut probe = Map::new();
            probe.insert(key.clone(), value.clone());
            if serde_json::from_value::<Settings>(Value::Object(probe)).is_ok() {
                merged.insert(key, value);
            } else {
                warnings.push(format!(
                    "setting {key:?} has the wrong type; using the default"
                ));
            }
        }
        let settings = serde_json::from_value(Value::Object(merged)).unwrap_or_default();
        (settings, warnings)
    }
}

/// An absolute Windows path (the [`check_dir`] shape) ending in `.exe`, in any case.
fn check_program_path(field: &str, value: &str) -> Result<(), ErrorBody> {
    check_text(field, value, MAX_FFMPEG_PATH_BYTES)?;
    let is_exe = value
        .len()
        .checked_sub(4)
        .and_then(|start| value.get(start..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(".exe"));
    if !is_exe || !is_absolute_windows_path(value) {
        return Err(ErrorBody::invalid(
            field,
            format!("{field} must be empty or an absolute path to an .exe file"),
        ));
    }
    Ok(())
}

fn is_valid_extension(ext: &str) -> bool {
    (1..=16).contains(&ext.len())
        && ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn normalise_extensions(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = list
        .iter()
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorCode;

    fn valid() -> Settings {
        Settings {
            download_dir: r"C:\Users\me\Downloads".into(),
            ..Settings::default()
        }
    }

    #[test]
    fn defaults_are_valid_once_a_folder_is_set() {
        assert_eq!(DEFAULT_CAPTURE_EXTENSIONS.len(), 46);
        assert!(valid().validate().is_ok());
        assert_eq!(
            Settings::default().validate().unwrap_err().field.as_deref(),
            Some("download_dir")
        );
    }

    #[test]
    fn ranges_are_enforced() {
        let patch = SettingsPatch {
            max_connections: Some(0),
            ..Default::default()
        };
        let err = valid().apply(&patch).validate().unwrap_err();
        assert_eq!(
            (err.code, err.field.as_deref()),
            (ErrorCode::InvalidRequest, Some("max_connections"))
        );
        let slow = SettingsPatch {
            speed_limit_bps: Some(100),
            ..Default::default()
        };
        assert!(valid().apply(&slow).validate().is_err());
        let unlimited = SettingsPatch {
            speed_limit_bps: Some(0),
            ..Default::default()
        };
        assert!(valid().apply(&unlimited).validate().is_ok());
    }

    #[test]
    fn extensions_are_normalised() {
        let patch = SettingsPatch {
            capture_extensions: Some(vec![" .ZIP".into(), "zip".into(), "Mp4".into(), "".into()]),
            ..Default::default()
        };
        let next = valid().apply(&patch);
        assert_eq!(next.capture_extensions, vec!["mp4", "zip"]);
        let bad = SettingsPatch {
            capture_extensions: Some(vec!["tar.gz".into()]),
            ..Default::default()
        };
        assert!(valid().apply(&bad).validate().is_err());
    }

    /// API design (media capture), A: empty, or an absolute path to an `.exe`.
    #[test]
    fn ffmpeg_path_is_empty_or_an_absolute_exe() {
        assert_eq!(Settings::default().ffmpeg_path, "");
        for good in [
            "",
            r"C:\Tools\ffmpeg\bin\ffmpeg.exe",
            "D:/ffmpeg/FFMPEG.EXE",
            r"\\server\share\ffmpeg.exe",
        ] {
            let patch = SettingsPatch {
                ffmpeg_path: Some(good.into()),
                ..Default::default()
            };
            let next = valid().apply(&patch);
            assert_eq!(next.ffmpeg_path, good);
            assert!(next.validate().is_ok(), "{good}");
        }
        let too_long = format!(r"C:\{}\ffmpeg.exe", "a".repeat(1100));
        for bad in [
            "ffmpeg.exe",
            r"bin\ffmpeg.exe",
            r"C:\Tools\ffmpeg",
            r"C:\Tools\ffmpeg.exe.txt",
            "C:\\Tools\\ff\tmpeg.exe",
            too_long.as_str(),
        ] {
            let patch = SettingsPatch {
                ffmpeg_path: Some(bad.into()),
                ..Default::default()
            };
            let error = valid().apply(&patch).validate().unwrap_err();
            assert_eq!(error.field.as_deref(), Some("ffmpeg_path"), "{bad}");
        }
    }

    #[test]
    fn entries_round_trip() {
        let mut settings = valid();
        settings.max_connections = 12;
        settings.capture_enabled = false;
        settings.ffmpeg_path = r"C:\Tools\ffmpeg.exe".into();
        let (back, warnings) = Settings::from_entries(settings.to_entries());
        assert_eq!(back, settings);
        assert!(warnings.is_empty());
    }

    #[test]
    fn bad_entries_fall_back_to_defaults() {
        let entries = vec![
            ("max_connections".to_owned(), "\"many\"".to_owned()),
            ("max_connections_per_host".to_owned(), "300".to_owned()),
            ("from_the_future".to_owned(), "true".to_owned()),
            ("capture_min_bytes".to_owned(), "1048576".to_owned()),
        ];
        let (settings, warnings) = Settings::from_entries(entries);
        assert_eq!(settings.max_connections, 8);
        assert_eq!(settings.max_connections_per_host, 8);
        assert_eq!(settings.capture_min_bytes, 1_048_576);
        assert_eq!(warnings.len(), 3);
    }

    #[test]
    fn capture_view_follows_the_settings() {
        let capture = valid().capture();
        assert!(capture.enabled && capture.start_app && !capture.private_windows);
        assert_eq!(capture.extensions.len(), 46);
    }
}
