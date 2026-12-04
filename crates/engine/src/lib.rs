//! Sluice download engine: domain model, storage, the transfers and the scheduler that runs
//! them.
//!
//! This crate never depends on Tauri or Leptos (ADR 0001), so the shell can change without
//! touching download logic. It never reads environment variables either: binaries pass an
//! explicit [`EngineConfig`].

pub mod disposition;
mod engine;
pub mod error;
pub mod filename;
pub mod http;
pub mod limits;
pub mod media;
pub mod model;
pub mod paths;
#[allow(unsafe_code)]
pub mod platform;
mod scheduler;
pub mod store;
pub mod transfer;

pub use engine::{Engine, EngineConfig, EngineEvent, ListQuery, Page};
pub use error::EngineError;
pub use media::MediaConfig;
pub use model::{Download, DownloadId, FirstAnswer, NewDownload, SegmentRow, StreamRow};
pub use paths::DataDirs;
pub use transfer::TransferConfig;

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch, the time unit of every stored timestamp.
pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Runs store and disk work off the async threads.
pub(crate) async fn blocking<T, E, F>(work: F) -> Result<T, E>
where
    T: Send + 'static,
    E: From<EngineError> + Send + 'static,
    F: FnOnce() -> Result<T, E> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| E::from(EngineError::Task(error.to_string())))?
}
