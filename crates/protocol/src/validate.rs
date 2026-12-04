//! Size limits and input checks shared by every entry point (interface, pipe, command line).
//!
//! Every message from outside the app is untrusted: the app runs these checks even when the
//! host already looked at the envelope.

use crate::{ErrorBody, ErrorCode};

/// Largest frame or message on the pipe and on native messaging (Chrome caps host → browser at 1 MiB).
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
pub const MAX_URL_BYTES: usize = 8192;
pub const MAX_FILE_NAME_HINT_BYTES: usize = 1024;
pub const MAX_SAVE_DIR_BYTES: usize = 1024;
pub const MAX_USER_AGENT_BYTES: usize = 1024;
pub const MAX_MIME_BYTES: usize = 255;
pub const MAX_COOKIE_BYTES: usize = 16 * 1024;
pub const MAX_SHORT_TEXT_BYTES: usize = 128;
pub const MAX_TYPE_BYTES: usize = 64;
/// A tab title that names a stream.
pub const MAX_TITLE_BYTES: usize = 1024;

/// Length and control-character check for any text field.
pub fn check_text(field: &str, value: &str, max_bytes: usize) -> Result<(), ErrorBody> {
    if value.len() > max_bytes {
        return Err(ErrorBody::new(
            ErrorCode::TooLarge,
            format!("{field} is longer than {max_bytes} bytes"),
        )
        .with_field(field));
    }
    if value.chars().any(char::is_control) {
        return Err(ErrorBody::invalid(
            field,
            format!("{field} contains control characters"),
        ));
    }
    Ok(())
}

/// Absolute `http` or `https` address with a host and no user name or password.
pub fn check_url(field: &str, value: &str) -> Result<url::Url, ErrorBody> {
    check_text(field, value, MAX_URL_BYTES)?;
    let parsed = url::Url::parse(value)
        .map_err(|_| ErrorBody::invalid(field, format!("{field} is not a valid address")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ErrorBody::new(
            ErrorCode::UnsupportedScheme,
            "Only http and https addresses can be downloaded",
        )
        .with_field(field));
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(ErrorBody::invalid(field, format!("{field} has no host")));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ErrorBody::invalid(
            field,
            "Addresses with a user name or password inside are not supported",
        ));
    }
    Ok(parsed)
}

/// Optional variant of [`check_url`].
pub fn check_optional_url(field: &str, value: Option<&str>) -> Result<(), ErrorBody> {
    match value {
        Some(text) => check_url(field, text).map(drop),
        None => Ok(()),
    }
}

/// Optional variant of [`check_text`].
pub fn check_optional_text(
    field: &str,
    value: Option<&str>,
    max_bytes: usize,
) -> Result<(), ErrorBody> {
    match value {
        Some(text) => check_text(field, text, max_bytes),
        None => Ok(()),
    }
}

/// 64 hexadecimal characters in any case; returns them in lowercase.
pub fn check_sha256(field: &str, value: &str) -> Result<String, ErrorBody> {
    if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ErrorBody::invalid(
            field,
            format!("{field} must be 64 hexadecimal characters"),
        ));
    }
    Ok(value.to_ascii_lowercase())
}

/// Absolute Windows directory: `C:\...` or `\\server\share\...`.
pub fn check_dir(field: &str, value: &str) -> Result<(), ErrorBody> {
    check_text(field, value, MAX_SAVE_DIR_BYTES)?;
    if !is_absolute_windows_path(value) {
        return Err(ErrorBody::invalid(
            field,
            format!("{field} must be an absolute folder path"),
        ));
    }
    Ok(())
}

/// Platform-independent check, so the interface (wasm) and the app agree.
pub fn is_absolute_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let unc = path.starts_with(r"\\")
        && path[2..]
            .split(['\\', '/'])
            .filter(|p| !p.is_empty())
            .count()
            >= 2;
    drive || unc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_plain_https() {
        let url = check_url("url", "https://example.org/files/a.zip?x=1").unwrap();
        assert_eq!(url.host_str(), Some("example.org"));
    }

    #[test]
    fn refuses_other_schemes() {
        for bad in [
            "ftp://example.org/a",
            "file:///C:/a.txt",
            "javascript:alert(1)",
            "data:text/plain,hi",
        ] {
            let err = check_url("url", bad).unwrap_err();
            assert_eq!(err.code, ErrorCode::UnsupportedScheme, "{bad}");
            assert_eq!(err.field.as_deref(), Some("url"));
        }
    }

    #[test]
    fn refuses_credentials_and_garbage() {
        assert_eq!(
            check_url("url", "https://user:secret@example.org/a")
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            check_url("url", "not a url").unwrap_err().code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            check_url("url", "https://exa\nmple.org/").unwrap_err().code,
            ErrorCode::InvalidRequest
        );
    }

    #[test]
    fn limits_length() {
        let long = format!("https://example.org/{}", "a".repeat(MAX_URL_BYTES));
        assert_eq!(
            check_url("url", &long).unwrap_err().code,
            ErrorCode::TooLarge
        );
        assert!(check_text("name", "ok", 2).is_ok());
        assert_eq!(
            check_text("name", "abc", 2).unwrap_err().code,
            ErrorCode::TooLarge
        );
    }

    #[test]
    fn sha256_is_normalised() {
        let hex = "AB".repeat(32);
        assert_eq!(check_sha256("h", &hex).unwrap(), "ab".repeat(32));
        assert!(check_sha256("h", "abc").is_err());
        assert!(check_sha256("h", &"zz".repeat(32)).is_err());
    }

    #[test]
    fn windows_paths() {
        assert!(is_absolute_windows_path(r"C:\Users\me\Downloads"));
        assert!(is_absolute_windows_path("d:/data"));
        assert!(is_absolute_windows_path(r"\\server\share\folder"));
        assert!(!is_absolute_windows_path(r"relative\path"));
        assert!(!is_absolute_windows_path(r"C:relative"));
        assert!(!is_absolute_windows_path(r"\\server"));
        assert!(!is_absolute_windows_path(""));
        assert!(check_dir("save_dir", "C:\\").is_ok());
        assert!(check_dir("save_dir", "Downloads").is_err());
    }
}
