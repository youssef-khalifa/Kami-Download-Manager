//! Downloading (plan Step 2; API design, surface F). [`run`] takes an `active` download and
//! ends it `completed` or `failed`, or saves it and hands it back when cancelled.
//!
//! The pure rules have no I/O and are tested directly: the segment map ([`segments`]) and the
//! request policy ([`request`]). [`part_file`] writes the bytes. The rest drives them: one
//! task per download, one task per connection.

mod failure;
mod fetch;
mod finish;
pub mod part_file;
pub(crate) mod progress;
pub mod request;
pub mod segments;
mod session;
mod worker;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use sluice_protocol::Settings;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::engine::EngineEvent;
use crate::error::EngineError;
use crate::http;
use crate::limits::{HostLimits, SpeedLimit};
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
/// limits, and the event channel.
#[derive(Debug)]
pub struct Shared {
    store: Arc<Store>,
    client: reqwest::Client,
    /// For addresses on this machine, which skip every proxy.
    local_client: reqwest::Client,
    config: TransferConfig,
    speed: SpeedLimit,
    hosts: Arc<HostLimits>,
    max_connections: AtomicU32,
    events: broadcast::Sender<EngineEvent>,
}

impl Shared {
    pub fn new(
        store: Arc<Store>,
        events: broadcast::Sender<EngineEvent>,
        config: TransferConfig,
        settings: &Settings,
    ) -> Result<Arc<Shared>, EngineError> {
        Ok(Arc::new(Shared {
            client: http::transfer_client(config.connect_timeout, true)?,
            local_client: http::transfer_client(config.connect_timeout, false)?,
            speed: SpeedLimit::new(settings.speed_limit_bps),
            hosts: HostLimits::new(u32::from(settings.max_connections_per_host)),
            max_connections: AtomicU32::new(u32::from(settings.max_connections)),
            store,
            config,
            events,
        }))
    }

    pub fn config(&self) -> &TransferConfig {
        &self.config
    }

    /// New settings reach the running transfers: the speed limit at once, the connection
    /// caps for the connections that open next.
    pub fn apply(&self, settings: &Settings) {
        self.speed.set_rate(settings.speed_limit_bps);
        self.hosts
            .set_cap(u32::from(settings.max_connections_per_host));
        self.max_connections
            .store(u32::from(settings.max_connections), Ordering::Relaxed);
    }

    fn max_connections(&self) -> u32 {
        self.max_connections.load(Ordering::Relaxed).max(1)
    }

    fn client_for(&self, url: &Url) -> &reqwest::Client {
        if http::is_loopback(url) {
            &self.local_client
        } else {
            &self.client
        }
    }

    fn emit(&self, download: &Download) {
        // No subscriber (no window, no host) is normal.
        let _ = self
            .events
            .send(EngineEvent::Upserted(Arc::new(download.clone())));
    }
}

const UNKNOWN: u64 = u64::MAX;

/// What a running transfer has received so far, for progress reports.
#[derive(Debug)]
pub struct Live {
    received: AtomicU64,
    /// [`UNKNOWN`] while the size is unknown.
    total: AtomicU64,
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
        }
    }

    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> Option<u64> {
        let total = self.total.load(Ordering::Relaxed);
        (total != UNKNOWN).then_some(total)
    }

    fn set(&self, received: u64, total: Option<u64>) {
        self.received.store(received, Ordering::Relaxed);
        self.total
            .store(total.unwrap_or(UNKNOWN), Ordering::Relaxed);
    }

    fn add(&self, bytes: u64) {
        self.received.fetch_add(bytes, Ordering::Relaxed);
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
