//! Every string the window shows (plan D5: English first, one table). A second language is a
//! second `Strings` value plus a way to choose it; no component holds text of its own.

use sluice_protocol::{DownloadStatus, ErrorCode, StreamMedia};

pub struct Strings {
    pub app_title: &'static str,
    pub preview_note: &'static str,
    pub add_label: &'static str,
    pub add_placeholder: &'static str,
    pub add_button: &'static str,
    pub adding: &'static str,
    pub list_title: &'static str,
    pub loading: &'static str,
    pub empty_list: &'static str,
    pub col_name: &'static str,
    pub col_size: &'static str,
    pub col_progress: &'static str,
    pub col_status: &'static str,
    pub col_added: &'static str,
    pub col_actions: &'static str,
    pub remove: &'static str,
    pub load_more: &'static str,
    pub dismiss: &'static str,
    pub size_unknown: &'static str,
}

pub const EN: Strings = Strings {
    app_title: "Sluice",
    preview_note: "Preview: running in a browser, without the app. Nothing is saved.",
    add_label: "Address to download",
    add_placeholder: "https://example.org/file.zip",
    add_button: "Add",
    adding: "Adding…",
    list_title: "Downloads",
    loading: "Loading…",
    empty_list: "No downloads yet. Paste an address above, or use “Download with Sluice” in your browser.",
    col_name: "Name",
    col_size: "Size",
    col_progress: "Progress",
    col_status: "Status",
    col_added: "Added",
    col_actions: "Actions",
    remove: "Remove",
    load_more: "Show older downloads",
    dismiss: "Dismiss",
    size_unknown: "Unknown",
};

pub fn t() -> &'static Strings {
    &EN
}

/// `error.<code>` of the API design: the text shown for each error code.
pub fn error_text(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::InvalidRequest => "That does not look like a valid address.",
        ErrorCode::UnsupportedScheme => "Only http and https addresses can be downloaded.",
        ErrorCode::TooLarge => "That is too long.",
        ErrorCode::VersionMismatch => {
            "This part of Sluice is out of date. Update Sluice and try again."
        }
        ErrorCode::UnknownType => "This version of Sluice does not support that request.",
        ErrorCode::NotFound => "That download no longer exists.",
        ErrorCode::Conflict => {
            "That download cannot do this now, or another download already saves to the same file."
        }
        ErrorCode::CaptureDisabled => "Taking over browser downloads is turned off.",
        ErrorCode::PrivateWindow => "Downloads from private windows are not taken over.",
        ErrorCode::Busy => "Sluice is busy. Try again in a moment.",
        ErrorCode::AppUnavailable => "Sluice is not running.",
        ErrorCode::Io => {
            "The file could not be read or written. Check the folder and the free space."
        }
        ErrorCode::Database => "The download list could not be read or saved.",
        ErrorCode::Internal => "Something went wrong inside Sluice. The log has the details.",
        ErrorCode::Network => "The server could not be reached. Sluice tried several times.",
        ErrorCode::HttpStatus => {
            "The server refused the download, or answered in a way Sluice cannot use."
        }
        ErrorCode::DiskFull => "There is not enough free space on the drive.",
        ErrorCode::ChecksumMismatch => {
            "The file is not the expected one: its checksum does not match."
        }
        ErrorCode::Blocked => "Windows security or the antivirus blocked the file.",
        ErrorCode::Protected => "This stream is protected, so Sluice will not download it.",
        ErrorCode::LiveStream => "Sluice does not record live streams.",
        ErrorCode::UnsupportedStream => "Sluice cannot download this stream.",
        ErrorCode::FfmpegMissing => "FFmpeg is needed to join this stream's video and audio.",
    }
}

pub fn status_text(status: DownloadStatus) -> &'static str {
    match status {
        DownloadStatus::Queued => "Queued",
        DownloadStatus::Active => "Downloading",
        DownloadStatus::Paused => "Paused",
        DownloadStatus::Completed => "Complete",
        DownloadStatus::Failed => "Failed",
    }
}

/// The label next to a stream's name (C13). `None`: the first start has not chosen the tracks.
pub fn stream_label(media: Option<StreamMedia>) -> &'static str {
    match media {
        Some(StreamMedia::Video) => "Video stream",
        Some(StreamMedia::Audio) => "Audio stream",
        None => "Stream",
    }
}

/// A stream's progress while its size is unknown.
pub fn parts_text(done: u32, total: u32) -> String {
    format!("{done} of {total} parts")
}

/// Accessible name of a row's remove button.
pub fn remove_label(file_name: &str) -> String {
    format!("Remove {file_name}")
}

/// Accessible name of a row's progress bar.
pub fn progress_label(file_name: &str) -> String {
    format!("Progress of {file_name}")
}

/// The footer line.
pub fn status_line(version: &str, browsers_connected: u32) -> String {
    let browsers = match browsers_connected {
        0 => "no browser connected".to_owned(),
        1 => "1 browser connected".to_owned(),
        n => format!("{n} browsers connected"),
    };
    format!("Sluice {version} · {browsers}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_code_has_text() {
        for code in ErrorCode::ALL {
            assert!(!error_text(*code).is_empty(), "{code}");
        }
    }

    #[test]
    fn status_line_counts_browsers() {
        assert_eq!(
            status_line("0.1.0", 0),
            "Sluice 0.1.0 · no browser connected"
        );
        assert_eq!(
            status_line("0.1.0", 2),
            "Sluice 0.1.0 · 2 browsers connected"
        );
    }
}
