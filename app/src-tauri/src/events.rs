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
        loop {
            match events.recv().await {
                Ok(EngineEvent::Upserted(download)) => {
                    let change = DownloadsChanged {
                        upserted: vec![dto::view(&download)],
                        ..Default::default()
                    };
                    emit(&app, event::DOWNLOADS_CHANGED, change);
                }
                Ok(EngineEvent::Removed(id)) => {
                    let change = DownloadsChanged {
                        removed: vec![id.0],
                        ..Default::default()
                    };
                    emit(&app, event::DOWNLOADS_CHANGED, change);
                }
                Ok(EngineEvent::SettingsChanged(settings)) => {
                    emit(&app, event::SETTINGS_CHANGED, &*settings)
                }
                Err(RecvError::Lagged(missed)) => {
                    // Changes were dropped: ask the interface to reload rather than show a gap.
                    warn!(missed, "the interface fell behind; asking it to reload");
                    let change = DownloadsChanged {
                        resync: true,
                        ..Default::default()
                    };
                    emit(&app, event::DOWNLOADS_CHANGED, change);
                }
                Err(RecvError::Closed) => return,
            }
        }
    });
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
