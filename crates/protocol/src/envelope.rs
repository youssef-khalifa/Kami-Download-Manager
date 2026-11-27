//! `{ "v": 1, "id"?: u32, "re"?: u32, "type": "...", "body"?: {...} }`
//!
//! A request carries `id`, a reply carries `re` (the request's `id`), an event carries
//! neither. Bodies stay as JSON values until the receiver knows the type, so the host can
//! relay messages it does not understand.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::validate::MAX_TYPE_BYTES;
use crate::{ErrorBody, ErrorCode, PROTOCOL_VERSION};

/// Message type of an error reply.
pub const ERROR_TYPE: &str = "error";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub re: Option<u32>,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
}

impl Envelope {
    fn build(id: Option<u32>, re: Option<u32>, kind: &str, body: Option<Value>) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            id,
            re,
            kind: kind.to_owned(),
            body,
        }
    }

    pub fn request<T: Serialize>(id: u32, kind: &str, body: &T) -> Self {
        Self::build(Some(id), None, kind, Some(to_value(body)))
    }

    pub fn request_empty(id: u32, kind: &str) -> Self {
        Self::build(Some(id), None, kind, None)
    }

    pub fn reply<T: Serialize>(re: u32, kind: &str, body: &T) -> Self {
        Self::build(None, Some(re), kind, Some(to_value(body)))
    }

    pub fn reply_empty(re: u32, kind: &str) -> Self {
        Self::build(None, Some(re), kind, None)
    }

    pub fn event<T: Serialize>(kind: &str, body: &T) -> Self {
        Self::build(None, None, kind, Some(to_value(body)))
    }

    /// Error reply; `re` is `None` when the failed message had no readable id.
    pub fn error(re: Option<u32>, error: &ErrorBody) -> Self {
        Self::build(None, re, ERROR_TYPE, Some(to_value(error)))
    }

    /// Parses one frame. Checks the shape, not the version (see [`Envelope::check_version`]),
    /// so the caller can still answer with the right `re`.
    pub fn decode(bytes: &[u8]) -> Result<Self, ErrorBody> {
        let envelope: Envelope = serde_json::from_slice(bytes).map_err(|e| {
            ErrorBody::new(
                ErrorCode::InvalidRequest,
                format!("message is not a valid envelope: {e}"),
            )
        })?;
        let kind_ok = !envelope.kind.is_empty()
            && envelope.kind.len() <= MAX_TYPE_BYTES
            && envelope
                .kind
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_');
        if !kind_ok {
            return Err(ErrorBody::invalid(
                "type",
                "message type must be lowercase letters and underscores",
            ));
        }
        Ok(envelope)
    }

    pub fn check_version(&self) -> Result<(), ErrorBody> {
        if self.v == PROTOCOL_VERSION {
            Ok(())
        } else {
            Err(ErrorBody::new(
                ErrorCode::VersionMismatch,
                format!(
                    "protocol version {} is not supported (this side speaks {PROTOCOL_VERSION})",
                    self.v
                ),
            ))
        }
    }

    /// Request id, required for every request this side answers.
    pub fn require_id(&self) -> Result<u32, ErrorBody> {
        self.id
            .ok_or_else(|| ErrorBody::invalid("id", "request has no id"))
    }

    /// Deserialises the body; a missing body reads as `{}` so all-default bodies work.
    pub fn body_as<T: DeserializeOwned>(&self) -> Result<T, ErrorBody> {
        let value = self
            .body
            .clone()
            .unwrap_or_else(|| Value::Object(Default::default()));
        serde_json::from_value(value).map_err(|e| {
            ErrorBody::new(
                ErrorCode::InvalidRequest,
                format!("invalid {} body: {e}", self.kind),
            )
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("an envelope always serialises")
    }
}

fn to_value<T: Serialize>(body: &T) -> Value {
    serde_json::to_value(body).expect("protocol bodies always serialise")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn request_reply_and_event_shapes() {
        let request = Envelope::request(7, "offer", &json!({ "url": "https://example.org/a" }));
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({ "v": 1, "id": 7, "type": "offer", "body": { "url": "https://example.org/a" } })
        );
        let reply = Envelope::reply_empty(7, "pong");
        assert_eq!(
            serde_json::to_value(&reply).unwrap(),
            json!({ "v": 1, "re": 7, "type": "pong" })
        );
        let event = Envelope::event("app_state", &json!({ "app_running": true }));
        assert_eq!(event.id, None);
        assert_eq!(event.re, None);
    }

    #[test]
    fn decode_round_trips_and_ignores_unknown_fields() {
        let bytes = br#"{"v":1,"id":3,"type":"ping","extra":"ignored"}"#;
        let envelope = Envelope::decode(bytes).unwrap();
        assert_eq!(envelope.kind, "ping");
        assert_eq!(envelope.require_id().unwrap(), 3);
        assert_eq!(Envelope::decode(&envelope.encode()).unwrap(), envelope);
    }

    #[test]
    fn decode_rejects_bad_input() {
        assert_eq!(
            Envelope::decode(b"not json").unwrap_err().code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            Envelope::decode(br#"{"v":1,"type":"Bad-Type"}"#)
                .unwrap_err()
                .code,
            ErrorCode::InvalidRequest
        );
        let future = Envelope::decode(br#"{"v":2,"id":1,"type":"hello"}"#).unwrap();
        assert_eq!(
            future.check_version().unwrap_err().code,
            ErrorCode::VersionMismatch
        );
        assert!(
            Envelope::decode(br#"{"v":1,"type":"hello"}"#)
                .unwrap()
                .require_id()
                .is_err()
        );
    }

    #[test]
    fn missing_body_reads_as_empty_object() {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct AllDefault {
            flag: bool,
        }
        let envelope = Envelope::request_empty(1, "ping");
        assert!(!envelope.body_as::<AllDefault>().unwrap().flag);
    }
}
