//! Engine events to interface events (API design, surface A). Emitting with no window open is
//! a no-op; a window that opens later loads the current state itself.

use serde::Serialize;
use sluice_engine::EngineEvent;
use sluice_protocol::ui::{BrowsersChanged, DownloadsChanged, event};
use tauri::{AppHandle, Emitter};
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::RecvError;
use tracing::warn;

use crate::dto;

pub fn forward(app: AppHandle, mut events: Receiver<EngineEvent>) {
    tauri::async_runtime::spawn(async move {
        while let Some((name, payload)) = on_received(events.recv().await) {
            emit(&app, name, payload);
        }
    });
}

/// What the window hears for one receive: the interface event for an engine event, or nothing
/// once the engine has gone. When changes were dropped, the interface is asked to reload
/// (`resync`) rather than show a gap.
fn on_received(
    received: Result<EngineEvent, RecvError>,
) -> Option<(&'static str, serde_json::Value)> {
    match received {
        Ok(engine_event) => Some(interface_event(&engine_event)),
        Err(RecvError::Lagged(missed)) => {
            warn!(missed, "the interface fell behind; asking it to reload");
            let change = DownloadsChanged {
                resync: true,
                ..Default::default()
            };
            Some((event::DOWNLOADS_CHANGED, payload(change)))
        }
        Err(RecvError::Closed) => None,
    }
}

/// The interface event for an engine event: its name and its payload.
fn interface_event(engine_event: &EngineEvent) -> (&'static str, serde_json::Value) {
    match engine_event {
        EngineEvent::Upserted(download) => (
            event::DOWNLOADS_CHANGED,
            payload(DownloadsChanged {
                upserted: vec![dto::view(download)],
                ..Default::default()
            }),
        ),
        EngineEvent::Removed(id) => (
            event::DOWNLOADS_CHANGED,
            payload(DownloadsChanged {
                removed: vec![id.0],
                ..Default::default()
            }),
        ),
        EngineEvent::SettingsChanged(settings) => (event::SETTINGS_CHANGED, payload(&**settings)),
        EngineEvent::Progress(ticks) => (event::DOWNLOADS_PROGRESS, payload(&**ticks)),
    }
}

fn payload(value: impl Serialize) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or_else(|problem| {
        warn!(%problem, "an event payload could not be serialised");
        serde_json::Value::Null
    })
}

pub fn browsers_changed(app: &AppHandle, browsers_connected: u32) {
    emit(
        app,
        event::BROWSERS_CHANGED,
        BrowsersChanged { browsers_connected },
    );
}

fn emit<T: Serialize + Clone>(app: &AppHandle, name: &str, payload: T) {
    if let Err(problem) = app.emit(name, payload) {
        warn!(%problem, event = name, "could not notify the window");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sluice_protocol::ui::ProgressTick;
    use std::sync::Arc;

    #[test]
    fn a_progress_batch_goes_out_as_downloads_progress() {
        let ticks = vec![
            ProgressTick {
                id: 42,
                received_bytes: 5_242_880,
                total_bytes: Some(10_485_760),
                speed_bps: 2_097_152,
                eta_secs: Some(3),
                parts_done: None,
                parts_total: None,
            },
            ProgressTick {
                id: 46,
                received_bytes: 1_048_576,
                total_bytes: None,
                speed_bps: 524_288,
                eta_secs: None,
                parts_done: None,
                parts_total: None,
            },
        ];
        let (name, payload) = interface_event(&EngineEvent::Progress(Arc::new(ticks)));
        assert_eq!(name, event::DOWNLOADS_PROGRESS);
        assert_eq!(
            payload,
            json!([
                { "id": 42, "received_bytes": 5_242_880, "total_bytes": 10_485_760, "speed_bps": 2_097_152, "eta_secs": 3 },
                { "id": 46, "received_bytes": 1_048_576, "speed_bps": 524_288 }
            ])
        );
    }

    /// PE-05: a window that falls behind is asked to reload (`resync`) instead of showing a
    /// gap, the newest change still follows, and forwarding ends with the engine.
    #[tokio::test]
    async fn a_lagged_receiver_asks_the_window_to_reload() {
        let (sender, mut receiver) = tokio::sync::broadcast::channel(1);
        for id in [1, 2] {
            sender
                .send(EngineEvent::Removed(sluice_engine::DownloadId(id)))
                .unwrap();
        }
        let (name, payload) = on_received(receiver.recv().await).expect("an event for the window");
        assert_eq!(name, event::DOWNLOADS_CHANGED);
        assert_eq!(payload["resync"], json!(true), "{payload}");
        let (_, newest) = on_received(receiver.recv().await).expect("the newest change");
        assert_eq!(newest["removed"], json!([2]));
        drop(sender);
        assert!(
            on_received(receiver.recv().await).is_none(),
            "the engine has gone"
        );
    }

    #[test]
    fn a_removal_goes_out_as_downloads_changed() {
        let (name, payload) = interface_event(&EngineEvent::Removed(sluice_engine::DownloadId(7)));
        assert_eq!(name, event::DOWNLOADS_CHANGED);
        assert_eq!(payload["removed"], json!([7]));
    }
}
