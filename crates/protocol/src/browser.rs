//! Browser protocol version 1 (extension ↔ app, relayed by the host) and the pipe
//! handshake between the host and the app.

use serde::{Deserialize, Serialize};
use std::fmt;

use crate::validate::{
    MAX_COOKIE_BYTES, MAX_FILE_NAME_HINT_BYTES, MAX_MIME_BYTES, MAX_SHORT_TEXT_BYTES,
    MAX_TITLE_BYTES, MAX_USER_AGENT_BYTES, check_optional_text, check_text, check_url,
};
use crate::{BrowserKind, ErrorBody, StreamKind, StreamMedia};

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
    pub const PROBE_MEDIA: &str = "probe_media";
    pub const MEDIA_INFO: &str = "media_info";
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
        /// Download pressed in the toolbar popup; follows the `context_menu` rules.
        Popup => "popup",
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
    /// Absent: a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamKind>,
    /// The tab's title, which names a stream. It never locks the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

fn yes() -> bool {
    true
}

impl Offer {
    /// Checks the fields the download depends on, and drops context addresses that are not
    /// usable `http`/`https` (a link clicked on a `file:` page, for example) and a title that
    /// is too long or holds control characters.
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
        if self
            .title
            .as_deref()
            .is_some_and(|title| check_text("title", title, MAX_TITLE_BYTES).is_err())
        {
            self.title = None;
        }
        Ok(self)
    }
}

/// Most manifests one `probe_media` may ask about.
pub const MAX_PROBE_ITEMS: usize = 20;

/// Asks what a download of each manifest would get, without downloading anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeMedia {
    pub items: Vec<ProbeItem>,
}

impl ProbeMedia {
    /// Refuses a request with no items or more than [`MAX_PROBE_ITEMS`]. Otherwise every item
    /// keeps its place: an unusable address becomes that item's problem.
    pub fn checked(self) -> Result<Vec<Result<ProbeItem, ErrorBody>>, ErrorBody> {
        if !(1..=MAX_PROBE_ITEMS).contains(&self.items.len()) {
            return Err(ErrorBody::invalid(
                "items",
                format!("items must hold 1 to {MAX_PROBE_ITEMS} addresses"),
            ));
        }
        Ok(self.items.into_iter().map(ProbeItem::checked).collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeItem {
    pub url: String,
    pub stream: StreamKind,
    /// Sent as `Referer`; dropped when not a usable http(s) address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referrer: Option<String>,
}

impl ProbeItem {
    /// Checks the address and drops an unusable referrer.
    pub fn checked(mut self) -> Result<ProbeItem, ErrorBody> {
        check_url("url", &self.url)?;
        if self
            .referrer
            .as_deref()
            .is_some_and(|text| check_url("referrer", text).is_err())
        {
            self.referrer = None;
        }
        Ok(self)
    }
}

/// The answer to `probe_media`: one item per request item, in the same order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaInfo {
    pub items: Vec<MediaItemInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaItemInfo {
    /// `video` when the chosen main track has video, `audio` when only audio was chosen;
    /// absent when a lone media playlist cannot tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<StreamMedia>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Index, in this request, of a listed master that lists this playlist.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_of: Option<u32>,
    /// The refusal a download would meet, or why the probe could not read the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<ErrorBody>,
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

    /// API design (media capture), B.
    #[test]
    fn a_stream_offer_from_the_popup_parses() {
        let offer: Offer = serde_json::from_value(json!({
            "url": "https://cdn.example.net/talks/42/master.m3u8", "stream": "hls",
            "title": "Rust at scale", "source": "popup"
        }))
        .unwrap();
        assert_eq!(offer.source, OfferSource::Popup);
        assert_eq!(offer.stream, Some(StreamKind::Hls));
        let checked = offer.checked().unwrap();
        assert_eq!(checked.title.as_deref(), Some("Rust at scale"));
        let value = serde_json::to_value(&checked).unwrap();
        assert_eq!(
            (value["stream"].as_str(), value["source"].as_str()),
            (Some("hls"), Some("popup"))
        );

        let file: Offer = serde_json::from_value(
            json!({ "url": "https://example.org/a.zip", "source": "context_menu" }),
        )
        .unwrap();
        let value = serde_json::to_value(&file).unwrap();
        assert!(value.get("stream").is_none() && value.get("title").is_none());
    }

    #[test]
    fn checked_drops_an_unusable_title_but_keeps_the_offer() {
        for bad in ["x".repeat(MAX_TITLE_BYTES + 1), "two\nlines".to_owned()] {
            let offer: Offer = serde_json::from_value(json!({
                "url": "https://example.org/a.m3u8", "title": bad, "source": "popup"
            }))
            .unwrap();
            assert_eq!(offer.checked().unwrap().title, None);
        }
        let longest: Offer = serde_json::from_value(json!({
            "url": "https://example.org/a.m3u8", "title": "x".repeat(MAX_TITLE_BYTES), "source": "popup"
        }))
        .unwrap();
        assert_eq!(
            longest.checked().unwrap().title.map(|t| t.len()),
            Some(MAX_TITLE_BYTES)
        );
    }

    fn probe_of(count: usize) -> ProbeMedia {
        let items: Vec<_> = (0..count)
            .map(|n| json!({ "url": format!("https://cdn.example.net/{n}.m3u8"), "stream": "hls" }))
            .collect();
        serde_json::from_value(json!({ "items": items })).unwrap()
    }

    #[test]
    fn a_probe_holds_one_to_twenty_items() {
        for count in [0, MAX_PROBE_ITEMS + 1] {
            let error = probe_of(count).checked().unwrap_err();
            assert_eq!(
                (error.code, error.field.as_deref()),
                (ErrorCode::InvalidRequest, Some("items")),
                "{count} items"
            );
        }
        let items = probe_of(MAX_PROBE_ITEMS).checked().unwrap();
        assert_eq!(items.len(), MAX_PROBE_ITEMS);
        assert!(items.iter().all(Result::is_ok));
    }

    #[test]
    fn a_bad_probe_address_is_a_problem_for_that_item_only() {
        let probe: ProbeMedia = serde_json::from_value(json!({ "items": [
            { "url": "https://cdn.example.net/a.m3u8", "stream": "hls", "referrer": "file:///C:/page.html" },
            { "url": "ftp://cdn.example.net/b.mpd", "stream": "dash" },
            { "url": "https://cdn.example.net/c.mpd", "stream": "dash", "referrer": "https://video.example.org/" }
        ] }))
        .unwrap();
        let items = probe.checked().unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(
            items[0].as_ref().unwrap().referrer,
            None,
            "an unusable referrer is dropped"
        );
        assert_eq!(
            items[1].as_ref().unwrap_err().code,
            ErrorCode::UnsupportedScheme
        );
        assert_eq!(
            items[2].as_ref().unwrap().referrer.as_deref(),
            Some("https://video.example.org/")
        );
    }

    #[test]
    fn media_info_leaves_out_what_is_unknown() {
        let live = "This is a live stream. Sluice downloads only streams that have ended";
        let info = MediaInfo {
            items: vec![
                MediaItemInfo {
                    media: Some(StreamMedia::Video),
                    quality: Some("1080p".into()),
                    duration_ms: Some(2_843_000),
                    ..Default::default()
                },
                MediaItemInfo {
                    duration_ms: Some(2_843_000),
                    part_of: Some(0),
                    ..Default::default()
                },
                MediaItemInfo {
                    problem: Some(ErrorBody::new(ErrorCode::LiveStream, live)),
                    ..Default::default()
                },
            ],
        };
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(
            value,
            json!({ "items": [
                { "media": "video", "quality": "1080p", "duration_ms": 2843000 },
                { "duration_ms": 2843000, "part_of": 0 },
                { "problem": { "code": "live_stream", "message": live } }
            ] })
        );
        assert_eq!(serde_json::from_value::<MediaInfo>(value).unwrap(), info);
        assert_eq!(
            (kind::PROBE_MEDIA, kind::MEDIA_INFO),
            ("probe_media", "media_info")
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
