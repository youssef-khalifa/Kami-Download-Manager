//! The one error shape used by Tauri commands, pipe replies and the extension.

use serde::{Deserialize, Serialize};
use std::fmt;

string_enum! {
    /// Machine-readable error code. The interface shows the string `error.<code>`
    /// from its string table, so the code doubles as the translation key.
    pub enum ErrorCode {
        InvalidRequest => "invalid_request",
        UnsupportedScheme => "unsupported_scheme",
        TooLarge => "too_large",
        VersionMismatch => "version_mismatch",
        UnknownType => "unknown_type",
        NotFound => "not_found",
        Conflict => "conflict",
        CaptureDisabled => "capture_disabled",
        PrivateWindow => "private_window",
        Busy => "busy",
        AppUnavailable => "app_unavailable",
        Io => "io",
        Database => "database",
        Internal => "internal",
        Network => "network",
        HttpStatus => "http_status",
        DiskFull => "disk_full",
        ChecksumMismatch => "checksum_mismatch",
        Blocked => "blocked",
        /// An encrypted stream (any HLS key method but `NONE`, any DASH `ContentProtection`).
        /// Sluice never fetches a key and never decrypts.
        Protected => "protected",
        /// A stream that has not ended.
        LiveStream => "live_stream",
        /// A stream Sluice cannot read or produce.
        UnsupportedStream => "unsupported_stream",
        /// A stream needs FFmpeg, which was not found or did not start.
        FfmpegMissing => "ffmpeg_missing",
    }
}

/// `{ "code": ..., "message": ..., "field"?: ... }`. `message` is English, for logs and
/// as a fallback; internal details never go into it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

impl ErrorBody {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            field: None,
        }
    }

    /// Names the request field the error is about.
    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    pub fn invalid(field: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidRequest, message).with_field(field)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
}

impl fmt::Display for ErrorBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.field {
            Some(field) => write!(f, "{} ({field}): {}", self.code, self.message),
            None => write!(f, "{}: {}", self.code, self.message),
        }
    }
}

impl std::error::Error for ErrorBody {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_as_snake_case() {
        for code in ErrorCode::ALL {
            let json = serde_json::to_string(code).unwrap();
            assert_eq!(json, format!("\"{}\"", code.as_str()));
            assert_eq!(ErrorCode::parse(code.as_str()), Some(*code));
        }
    }

    #[test]
    fn transfer_codes_have_their_spelling() {
        let codes = [
            (ErrorCode::Network, "network"),
            (ErrorCode::HttpStatus, "http_status"),
            (ErrorCode::DiskFull, "disk_full"),
            (ErrorCode::ChecksumMismatch, "checksum_mismatch"),
            (ErrorCode::Blocked, "blocked"),
        ];
        for (code, spelling) in codes {
            assert_eq!(code.as_str(), spelling);
            assert_eq!(ErrorCode::parse(spelling), Some(code));
        }
    }

    /// API design (media capture), "Error codes added".
    #[test]
    fn media_codes_have_their_spelling() {
        let codes = [
            (ErrorCode::Protected, "protected"),
            (ErrorCode::LiveStream, "live_stream"),
            (ErrorCode::UnsupportedStream, "unsupported_stream"),
            (ErrorCode::FfmpegMissing, "ffmpeg_missing"),
        ];
        for (code, spelling) in codes {
            assert_eq!(code.as_str(), spelling);
            assert_eq!(ErrorCode::parse(spelling), Some(code));
            assert_eq!(
                serde_json::to_string(&code).unwrap(),
                format!("\"{spelling}\"")
            );
        }
        assert_eq!(ErrorCode::ALL.len(), 23);
    }

    #[test]
    fn field_is_left_out_when_absent() {
        let body = ErrorBody::new(ErrorCode::NotFound, "no such download");
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({ "code": "not_found", "message": "no such download" })
        );
        let with_field = body.with_field("id");
        assert_eq!(with_field.field.as_deref(), Some("id"));
    }
}
