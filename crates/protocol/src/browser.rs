//! Browser protocol version 1 (extension ↔ app, relayed by the host) and the pipe
//! handshake between the host and the app.

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::validate::{
    MAX_COOKIE_BYTES, MAX_FILE_NAME_HINT_BYTES, MAX_MIME_BYTES, MAX_SHORT_TEXT_BYTES,
    MAX_USER_AGENT_BYTES, check_optional_text, check_text, check_url,
};
use crate::{BrowserKind, ErrorBody};

/// Message types.
pub mod kind {
    pub use crate::envelope::ERROR_TYPE as ERROR;

    pub const HELLO: &str = "hello";
    pub const WELCOME: &str = "welcome";
    pub const OFFER: &str = "offer";
    pub const OFFER_RESULT: &str = "offer_result";
    pub const PING: &str = "ping";
    pub const PONG: &str = "pong";
    pub const APP_STATE: &str = "app_state";
    pub const CAPTURE_SETTINGS: &str = "capture_settings";
    pub const CLIENT_HELLO: &str = "client_hello";
    pub const SERVER_HELLO: &str = "server_hello";
}

/// Request id the host uses for its own requests; the extension numbers from 1.
pub const HOST_REQUEST_ID: u32 = 0;

const MAX_ORIGIN_BYTES: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub extension_version: String,
    pub browser: BrowserKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
}

impl Hello {
    pub fn validate(&self) -> Result<(), ErrorBody> {
        check_text(
            "extension_version",
            &self.extension_version,
            MAX_SHORT_TEXT_BYTES,
        )?;
        check_optional_text(
            "user_agent",
            self.user_agent.as_deref(),
            MAX_USER_AGENT_BYTES,
        )
    }
}

/// What the extension needs to decide which downloads to offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureSettings {
    pub enabled: bool,
    pub extensions: Vec<String>,
    pub min_bytes: u64,
    pub private_windows: bool,
    pub start_app: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Welcome {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
    pub app_running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<CaptureSettings>,
}

string_enum! {
    /// What made the extension offer a download.
    pub enum OfferSource {
        ContextMenu => "context_menu",
        Download => "download",
    }
}

/// Text that must never reach a log: `Debug` prints a placeholder.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
    /// The browser's suggested file name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_url: Option<String>,
    #[serde(default)]
    pub private_window: bool,
    pub source: OfferSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_download_id: Option<u32>,
    /// The host starts the app for this offer only when true.
    #[serde(default = "yes")]
    pub start_app: bool,
    /// `Cookie` header for the address; kept in memory only, never stored or logged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookies: Option<Secret>,
}

fn yes() -> bool {
    true
}

impl Offer {
    /// Checks the fields the download depends on and drops context addresses that are not
    /// usable `http`/`https` (a link clicked on a `file:` page, for example).
    pub fn checked(mut self) -> Result<Offer, ErrorBody> {
        check_url("url", &self.url)?;
        check_optional_text(
            "file_name",
            self.file_name.as_deref(),
            MAX_FILE_NAME_HINT_BYTES,
        )?;
        check_optional_text("mime", self.mime.as_deref(), MAX_MIME_BYTES)?;
        if let Some(cookies) = &self.cookies {
            check_text("cookies", cookies.expose(), MAX_COOKIE_BYTES)?;
        }
        for (field, value) in [
            ("final_url", &mut self.final_url),
            ("referrer", &mut self.referrer),
            ("tab_url", &mut self.tab_url),
        ] {
            if value
                .as_deref()
                .is_some_and(|text| check_url(field, text).is_err())
            {
                *value = None;
            }
        }
        Ok(self)
    }
}

string_enum! {
    pub enum OfferDecision {
        Accepted => "accepted",
        Declined => "declined",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfferResult {
    pub decision: OfferDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ErrorBody>,
}

impl OfferResult {
    pub fn accepted(download_id: i64) -> Self {
        Self {
            decision: OfferDecision::Accepted,
            download_id: Some(download_id),
            reason: None,
        }
    }

    pub fn declined(reason: ErrorBody) -> Self {
        Self {
            decision: OfferDecision::Declined,
            download_id: None,
            reason: Some(reason),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppState {
    pub app_running: bool,
}

string_enum! {
    pub enum HostFamily {
        Chromium => "chromium",
        Firefox => "firefox",
    }
}

/// First message of every pipe connection, sent by the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientHello {
    pub host_version: String,
    pub family: HostFamily,
    /// `chrome-extension://<id>/` or the Firefox add-on id.
    pub origin: String,
}

impl ClientHello {
    pub fn validate(&self) -> Result<(), ErrorBody> {
        check_text("host_version", &self.host_version, MAX_SHORT_TEXT_BYTES)?;
        check_text("origin", &self.origin, MAX_ORIGIN_BYTES)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerHello {
    pub app_version: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorCode;
    use serde_json::json;

    #[test]
    fn minimal_offer_parses_with_defaults() {
        let offer: Offer = serde_json::from_value(
            json!({ "url": "https://example.org/a.zip", "source": "context_menu" }),
        )
        .unwrap();
        assert!(offer.start_app);
        assert!(!offer.private_window);
        assert_eq!(offer.source, OfferSource::ContextMenu);
        assert!(offer.checked().is_ok());
    }

    #[test]
    fn checked_drops_unusable_context_but_refuses_bad_targets() {
        let offer: Offer = serde_json::from_value(json!({
            "url": "https://example.org/a.zip",
            "referrer": "file:///C:/page.html",
            "tab_url": "https://example.org/page",
            "source": "download"
        }))
        .unwrap();
        let checked = offer.checked().unwrap();
        assert_eq!(checked.referrer, None);
        assert_eq!(checked.tab_url.as_deref(), Some("https://example.org/page"));

        let bad: Offer = serde_json::from_value(
            json!({ "url": "blob:https://example.org/1", "source": "download" }),
        )
        .unwrap();
        assert_eq!(
            bad.checked().unwrap_err().code,
            ErrorCode::UnsupportedScheme
        );
    }

    #[test]
    fn cookies_never_show_in_debug_output() {
        let offer: Offer = serde_json::from_value(json!({
            "url": "https://example.org/a.zip", "source": "download", "cookies": "session=abc123"
        }))
        .unwrap();
        let debug = format!("{offer:?}");
        assert!(!debug.contains("abc123"));
        assert!(debug.contains("[redacted]"));
        assert_eq!(offer.cookies.unwrap().expose(), "session=abc123");
    }

    #[test]
    fn offer_results_serialise_compactly() {
        assert_eq!(
            serde_json::to_value(OfferResult::accepted(42)).unwrap(),
            json!({ "decision": "accepted", "download_id": 42 })
        );
        let declined =
            OfferResult::declined(ErrorBody::new(ErrorCode::CaptureDisabled, "capture is off"));
        assert_eq!(
            serde_json::to_value(&declined).unwrap()["reason"]["code"],
            "capture_disabled"
        );
    }

    #[test]
    fn handshake_validation() {
        let hello = ClientHello {
            host_version: "0.1.0".into(),
            family: HostFamily::Chromium,
            origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop/".into(),
        };
        assert!(hello.validate().is_ok());
        let long = ClientHello {
            origin: "x".repeat(300),
            ..hello
        };
        assert_eq!(long.validate().unwrap_err().code, ErrorCode::TooLarge);
    }
}
