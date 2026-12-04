//! Downloading (plan Step 2; API design, surface F). [`run`] takes an `active` download and
//! ends it `completed` or `failed`, or saves it and hands it back when cancelled.
//!
//! The pure rules have no I/O and are tested directly: the segment map ([`segments`]) and the
//! request policy ([`request`]). [`part_file`] writes the bytes. The rest drives them: one
//! task per download, one task per connection.

// Stream downloads (`crate::media`) make their requests, fail and finish the same way.
pub(crate) mod failure;
pub(crate) mod fetch;
pub(crate) mod finish;
pub mod part_file;
pub(crate) mod progress;
pub mod request;
pub mod segments;
mod session;
mod worker;

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use sluice_protocol::Settings;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::engine::EngineEvent;
use crate::error::EngineError;
use crate::http;
use crate::limits::{HostLimits, SpeedLimit};
use crate::media::MediaConfig;
use crate::model::Download;
use crate::store::Store;

const MIB: u64 = 1024 * 1024;

/// Timings and sizes. `Default` gives the production values; tests shrink them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferConfig {
    /// Smallest piece, and the size of the opening request.
    pub piece_min_bytes: u64,
    pub piece_max_bytes: u64,
    /// A piece is about this much data at the connection's current speed.
    pub piece_target: Duration,
    /// No split leaves a segment smaller than this.
    pub min_segment_bytes: u64,
    /// Connections double this often after the first 206.
    pub ramp_interval: Duration,
    pub checkpoint_interval: Duration,
    /// Less than `stall_min_bytes` in one window is a stall.
    pub stall_window: Duration,
    pub stall_min_bytes: u64,
    pub connect_timeout: Duration,
    pub backoff_base: Duration,
    pub backoff_cap: Duration,
    pub retry_after_cap: Duration,
    /// Failed attempts in a row without a new byte before the download fails.
    pub max_failures: u32,
    pub max_redirects: u32,
    pub progress_interval: Duration,
    pub speed_window: Duration,
}

impl Default for TransferConfig {
    fn default() -> Self {
        Self {
            piece_min_bytes: MIB,
            piece_max_bytes: 32 * MIB,
            piece_target: Duration::from_secs(2),
            min_segment_bytes: MIB,
            ramp_interval: Duration::from_millis(500),
            checkpoint_interval: Duration::from_secs(5),
            stall_window: Duration::from_secs(30),
            stall_min_bytes: 1024,
            connect_timeout: Duration::from_secs(15),
            backoff_base: Duration::from_secs(1),
            backoff_cap: Duration::from_secs(60),
            retry_after_cap: Duration::from_secs(600),
            max_failures: 10,
            max_redirects: 10,
            progress_interval: Duration::from_millis(250),
            speed_window: Duration::from_secs(2),
        }
    }
}

/// What every transfer shares: the store, the HTTP clients, the speed limit and the host
/// limits, the stream limits and the FFmpeg setting, and the event channel.
#[derive(Debug)]
pub struct Shared {
    store: Arc<Store>,
    client: reqwest::Client,
    /// For addresses on this machine, which skip every proxy.
    local_client: reqwest::Client,
    config: TransferConfig,
    media: MediaConfig,
    speed: SpeedLimit,
    hosts: Arc<HostLimits>,
    max_connections: AtomicU32,
    /// The `ffmpeg_path` setting: empty means the search folders of `media`.
    ffmpeg_path: RwLock<String>,
    events: broadcast::Sender<EngineEvent>,
}

impl Shared {
    pub fn new(
        store: Arc<Store>,
        events: broadcast::Sender<EngineEvent>,
        config: TransferConfig,
        media: MediaConfig,
        settings: &Settings,
    ) -> Result<Arc<Shared>, EngineError> {
        Ok(Arc::new(Shared {
            client: http::transfer_client(config.connect_timeout, true)?,
            local_client: http::transfer_client(config.connect_timeout, false)?,
            speed: SpeedLimit::new(settings.speed_limit_bps),
            hosts: HostLimits::new(u32::from(settings.max_connections_per_host)),
            max_connections: AtomicU32::new(u32::from(settings.max_connections)),
            ffmpeg_path: RwLock::new(settings.ffmpeg_path.clone()),
            store,
            config,
            media,
            events,
        }))
    }

    pub fn config(&self) -> &TransferConfig {
        &self.config
    }

    pub fn media(&self) -> &MediaConfig {
        &self.media
    }

    /// New settings reach the running transfers: the speed limit at once, the connection
    /// caps for the connections that open next, the FFmpeg setting for the next FFmpeg run.
    pub fn apply(&self, settings: &Settings) {
        self.speed.set_rate(settings.speed_limit_bps);
        self.hosts
            .set_cap(u32::from(settings.max_connections_per_host));
        self.max_connections
            .store(u32::from(settings.max_connections), Ordering::Relaxed);
        settings.ffmpeg_path.clone_into(
            &mut self
                .ffmpeg_path
                .write()
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// The `ffmpeg_path` setting as it is now.
    pub(crate) fn ffmpeg_path(&self) -> String {
        self.ffmpeg_path
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Connections one download may have open at once.
    pub(crate) fn max_connections(&self) -> u32 {
        self.max_connections.load(Ordering::Relaxed).max(1)
    }

    /// The speed limit every byte received draws from.
    pub(crate) fn speed(&self) -> &SpeedLimit {
        &self.speed
    }

    fn client_for(&self, url: &Url) -> &reqwest::Client {
        if http::is_loopback(url) {
            &self.local_client
        } else {
            &self.client
        }
    }

    pub(crate) fn emit(&self, download: &Download) {
        // No subscriber (no window, no host) is normal.
        let _ = self
            .events
            .send(EngineEvent::Upserted(Arc::new(download.clone())));
    }
}

const UNKNOWN: u64 = u64::MAX;
const UNKNOWN_PARTS: u32 = u32::MAX;

/// What a running transfer has received so far, for progress reports.
#[derive(Debug)]
pub struct Live {
    received: AtomicU64,
    /// [`UNKNOWN`] while the size is unknown.
    total: AtomicU64,
    /// Streams only: the complete parts.
    parts_done: AtomicU32,
    /// Streams only: every part, once the first start counted them; [`UNKNOWN_PARTS`] before.
    parts_total: AtomicU32,
}

impl Default for Live {
    fn default() -> Self {
        Self::new()
    }
}

impl Live {
    pub fn new() -> Self {
        Self {
            received: AtomicU64::new(0),
            total: AtomicU64::new(UNKNOWN),
            parts_done: AtomicU32::new(0),
            parts_total: AtomicU32::new(UNKNOWN_PARTS),
        }
    }

    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> Option<u64> {
        let total = self.total.load(Ordering::Relaxed);
        (total != UNKNOWN).then_some(total)
    }

    /// Streams only: the complete parts, and every part once they are counted.
    pub fn parts(&self) -> (u32, Option<u32>) {
        let total = self.parts_total.load(Ordering::Relaxed);
        (
            self.parts_done.load(Ordering::Relaxed),
            (total != UNKNOWN_PARTS).then_some(total),
        )
    }

    pub(crate) fn set(&self, received: u64, total: Option<u64>) {
        self.received.store(received, Ordering::Relaxed);
        self.total
            .store(total.unwrap_or(UNKNOWN), Ordering::Relaxed);
    }

    pub(crate) fn set_parts(&self, done: u32, total: Option<u32>) {
        self.parts_done.store(done, Ordering::Relaxed);
        self.parts_total
            .store(total.unwrap_or(UNKNOWN_PARTS), Ordering::Relaxed);
    }

    /// One more part is complete.
    pub(crate) fn add_part(&self) {
        self.parts_done.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn add(&self, bytes: u64) {
        self.received.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Takes back `bytes` that will be fetched again, as a stream part's failed attempt
    /// does. Never below zero.
    pub(crate) fn remove(&self, bytes: u64) {
        let mut received = self.received.load(Ordering::Relaxed);
        while let Err(now) = self.received.compare_exchange_weak(
            received,
            received.saturating_sub(bytes),
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            received = now;
        }
    }
}

/// How a transfer ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Ended {
    /// Every byte arrived and the file is in place.
    Completed(Download),
    /// Stored as `failed`; `error` says why.
    Failed(Download),
    /// Cancelled. The progress is saved and the row is still `active`, for the caller to move.
    Stopped(Download),
}

/// Downloads `download`, which the caller has made `active`, until it completes, fails or
/// `cancel` fires.
pub async fn run(
    shared: Arc<Shared>,
    download: Download,
    live: Arc<Live>,
    cancel: CancellationToken,
) -> Ended {
    session::run(shared, download, live, cancel).await
}
