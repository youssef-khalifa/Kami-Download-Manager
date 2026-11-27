//! Engine types to wire types (plan DP15), and the one error shape commands reject with.

use serde::Serialize;
use sluice_engine::{Download, EngineError, Page};
use sluice_protocol::ErrorBody;
use sluice_protocol::ui::{DownloadPage, DownloadView};
use tracing::{debug, error};

pub fn view(download: &Download) -> DownloadView {
    DownloadView {
        id: download.id.0,
        url: download.url.clone(),
        file_name: download.file_name.clone(),
        save_dir: download.save_dir.clone(),
        status: download.status,
        source: download.source,
        browser: download.browser,
        queue_id: download.queue_id,
        total_bytes: download.total_bytes,
        received_bytes: download.received_bytes,
        error: download.error.clone(),
        created_at: download.created_at,
        completed_at: download.completed_at,
    }
}

pub fn page(page: &Page<Download>) -> DownloadPage {
    DownloadPage {
        items: page.items.iter().map(view).collect(),
        next_before_id: page.next_before_id.map(|id| id.0),
    }
}

/// Serialises as a plain `ErrorBody`, which is what the interface's promise rejects with.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct CommandError(ErrorBody);

impl From<EngineError> for CommandError {
    fn from(problem: EngineError) -> Self {
        if problem.is_internal() {
            error!(%problem, "command failed");
        } else {
            debug!(code = %problem.code(), "command refused");
        }
        CommandError(problem.to_body())
    }
}

impl From<ErrorBody> for CommandError {
    fn from(body: ErrorBody) -> Self {
        CommandError(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sluice_protocol::ErrorCode;

    #[test]
    fn command_errors_are_plain_error_bodies() {
        let error = CommandError::from(ErrorBody::invalid("url", "bad"));
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!({ "code": "invalid_request", "message": "bad", "field": "url" })
        );
        let internal = CommandError::from(EngineError::Task("panicked at secret.rs".into()));
        let value = serde_json::to_value(&internal).unwrap();
        assert_eq!(value["code"], ErrorCode::Internal.as_str());
        assert!(
            !value["message"].as_str().unwrap().contains("secret.rs"),
            "details stay in the log"
        );
    }
}
