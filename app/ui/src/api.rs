//! Typed calls to the app (API design, surface A). Only what the window uses today.

use sluice_protocol::ErrorBody;
use sluice_protocol::ui::{
    AddDownload, AppInfo, BrowsersChanged, DownloadPage, DownloadView, DownloadsChanged,
    ListDownloads, RemoveDownload, command, event,
};

use crate::bridge;

pub async fn list_downloads(req: &ListDownloads) -> Result<DownloadPage, ErrorBody> {
    bridge::invoke(command::LIST_DOWNLOADS, req).await
}

pub async fn add_download(req: &AddDownload) -> Result<DownloadView, ErrorBody> {
    bridge::invoke(command::ADD_DOWNLOAD, req).await
}

pub async fn remove_download(req: &RemoveDownload) -> Result<(), ErrorBody> {
    bridge::invoke(command::REMOVE_DOWNLOAD, req).await
}

pub async fn app_info() -> Result<AppInfo, ErrorBody> {
    bridge::invoke_bare(command::APP_INFO).await
}

pub async fn on_downloads_changed(
    handler: impl Fn(DownloadsChanged) + 'static,
) -> Result<(), ErrorBody> {
    bridge::listen(event::DOWNLOADS_CHANGED, handler).await
}

pub async fn on_browsers_changed(
    handler: impl Fn(BrowsersChanged) + 'static,
) -> Result<(), ErrorBody> {
    bridge::listen(event::BROWSERS_CHANGED, handler).await
}
