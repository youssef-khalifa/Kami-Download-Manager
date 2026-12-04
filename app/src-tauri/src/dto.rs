//! Engine types to wire types (plan DP15), and the one error shape commands reject with.

use serde::Serialize;
use sluice_engine::{Download, EngineError, Page, StreamRow};
use sluice_protocol::ErrorBody;
use sluice_protocol::ui::{DownloadPage, DownloadView, StreamView};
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
        stream: download.stream.as_ref().map(stream_view),
    }
}

/// The work folder and the plan stay inside the app.
fn stream_view(stream: &StreamRow) -> StreamView {
    StreamView {
        kind: stream.kind,
        media: stream.media,
        quality: stream.quality.clone(),
        parts_done: stream.parts_done,
        parts_total: stream.parts_total,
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

    /// API design (media capture), A: a stream row's view says what the row knows, and never
    /// its work folder or plan.
    #[test]
    fn a_stream_row_maps_to_its_stream_view() {
        use sluice_engine::store::{NewRow, Store, StreamPlanRow};
        use sluice_protocol::ui::StreamView;
        use sluice_protocol::{DownloadSource, DownloadStatus, StartMode, StreamKind, StreamMedia};

        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("sluice.db")).unwrap();
        let new = |file_name: &str, stream: Option<StreamKind>| NewRow {
            url: format!("https://cdn.example.net/{file_name}"),
            referrer: None,
            user_agent: None,
            file_name: file_name.to_owned(),
            save_dir: r"C:\Downloads".into(),
            start: StartMode::Now,
            source: DownloadSource::Browser,
            browser: None,
            total_bytes: None,
            content_type: None,
            expected_sha256: None,
            name_locked: false,
            stream,
        };
        let file = store.insert_download(&new("a.zip", None)).unwrap();
        assert_eq!(view(&file).stream, None);

        let added = store
            .insert_download(&new("talk.mp4", Some(StreamKind::Dash)))
            .unwrap();
        assert_eq!(
            view(&added).stream,
            Some(StreamView {
                kind: StreamKind::Dash,
                media: None,
                quality: None,
                parts_done: 0,
                parts_total: None,
            })
        );
        store
            .set_status(
                added.id.0,
                &[DownloadStatus::Queued],
                DownloadStatus::Active,
                None,
            )
            .unwrap();
        let planned = store
            .record_stream_plan(
                added.id.0,
                &StreamPlanRow {
                    kind: StreamKind::Dash,
                    media: Some(StreamMedia::Video),
                    quality: Some("1080p"),
                    parts_total: 571,
                    parts_done: 96,
                    received_bytes: 73_400_320,
                    media_dir: "talk.mp4.sluice-media",
                    plan_json: "{}",
                    final_url: None,
                },
            )
            .unwrap();
        let value = serde_json::to_value(view(&planned)).unwrap();
        assert_eq!(
            value["stream"],
            json!({ "kind": "dash", "media": "video", "quality": "1080p", "parts_done": 96, "parts_total": 571 })
        );
        assert_eq!(value["received_bytes"], 73_400_320);
    }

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

    #[test]
    fn start_and_pause_refusals_keep_their_codes() {
        let wrong = CommandError::from(EngineError::WrongStatus {
            id: sluice_engine::DownloadId(41),
            status: sluice_protocol::DownloadStatus::Completed,
        });
        assert_eq!(
            serde_json::to_value(&wrong).unwrap(),
            json!({ "code": "conflict", "message": "download 41 is completed", "field": "id" })
        );
        let stopped = serde_json::to_value(CommandError::from(EngineError::Stopped)).unwrap();
        assert_eq!(stopped["code"], ErrorCode::AppUnavailable.as_str());
    }

    #[test]
    fn every_command_is_granted_to_the_main_window() {
        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/main.json")).unwrap();
        let granted: Vec<&str> = capability["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        for command in sluice_protocol::ui::command::ALL {
            let permission = format!("allow-{}", command.replace('_', "-"));
            assert!(
                granted.contains(&permission.as_str()),
                "{permission} is missing"
            );
        }
    }

    /// AC-02: `generate_handler!` registers exactly the commands of the protocol. The macro
    /// leaves nothing to inspect at run time, so the test reads its list in `main.rs`.
    #[test]
    fn every_command_has_a_handler_and_every_handler_a_command() {
        let main = include_str!("main.rs");
        let open = "generate_handler![";
        let list = &main[main.find(open).expect("main.rs registers handlers") + open.len()..];
        let list = &list[..list.find(']').unwrap()];
        let mut handled: Vec<&str> = list
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| entry.strip_prefix("commands::").unwrap_or(entry))
            .collect();
        handled.sort_unstable();
        let mut commands = sluice_protocol::ui::command::ALL.to_vec();
        commands.sort_unstable();
        assert_eq!(handled, commands);
    }
}
