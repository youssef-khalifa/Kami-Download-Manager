//! The Tauri commands (API design, surface A). Each takes no argument or one named `req`,
//! returns the value itself, and rejects with an `ErrorBody`.

use sluice_engine::{DownloadId, ListQuery, NewDownload};
use sluice_protocol::ui::{
    AddDownload, AppInfo, DownloadPage, DownloadRef, DownloadView, ListDownloads, RemoveDownload,
};
use sluice_protocol::{DownloadSource, Settings, SettingsPatch};
use tauri::State;

use crate::dto::{self, CommandError};
use crate::state::AppState;

#[tauri::command]
pub async fn list_downloads(
    state: State<'_, AppState>,
    req: ListDownloads,
) -> Result<DownloadPage, CommandError> {
    let query = ListQuery {
        limit: req.limit()?,
        statuses: req.statuses,
        before_id: req.before_id.map(DownloadId),
    };
    Ok(dto::page(&state.engine.list(query).await?))
}

#[tauri::command]
pub async fn get_download(
    state: State<'_, AppState>,
    req: DownloadRef,
) -> Result<DownloadView, CommandError> {
    Ok(dto::view(&state.engine.get(DownloadId(req.id)).await?))
}

#[tauri::command]
pub async fn add_download(
    state: State<'_, AppState>,
    req: AddDownload,
) -> Result<DownloadView, CommandError> {
    let new = NewDownload {
        file_name: req.file_name,
        save_dir: req.save_dir,
        start: req.start,
        expected_sha256: req.expected_sha256,
        ..NewDownload::new(req.url, DownloadSource::Manual)
    };
    Ok(dto::view(&state.engine.add(new).await?))
}

#[tauri::command]
pub async fn remove_download(
    state: State<'_, AppState>,
    req: RemoveDownload,
) -> Result<(), CommandError> {
    state
        .engine
        .remove(DownloadId(req.id), req.delete_file)
        .await?;
    Ok(())
}

/// `active` at once, whatever the queue's limit; `conflict` for a completed download.
#[tauri::command]
pub async fn start_download(
    state: State<'_, AppState>,
    req: DownloadRef,
) -> Result<DownloadView, CommandError> {
    Ok(dto::view(&state.engine.start(DownloadId(req.id)).await?))
}

/// `paused`, once the transfer has stopped and saved its progress; `conflict` for a completed
/// or failed download.
#[tauri::command]
pub async fn pause_download(
    state: State<'_, AppState>,
    req: DownloadRef,
) -> Result<DownloadView, CommandError> {
    Ok(dto::view(&state.engine.pause(DownloadId(req.id)).await?))
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.engine.settings()
}

#[tauri::command]
pub async fn update_settings(
    state: State<'_, AppState>,
    req: SettingsPatch,
) -> Result<Settings, CommandError> {
    Ok(state.engine.update_settings(req).await?)
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        data_dir: state.engine.data_dirs().root().display().to_string(),
        pipe_name: state.pipe_name.clone(),
        browsers_connected: state.browsers.get(),
    }
}
