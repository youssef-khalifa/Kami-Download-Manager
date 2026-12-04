//! The engine facade: the one entry point the app uses (API design, surface E).

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use sluice_protocol::browser::{MediaInfo, ProbeMedia};
use sluice_protocol::ui::ProgressTick;
use sluice_protocol::validate::{
    MAX_MIME_BYTES, MAX_TITLE_BYTES, MAX_USER_AGENT_BYTES, check_dir, check_optional_text,
    check_optional_url, check_sha256, check_url,
};
use sluice_protocol::{DownloadStatus, ErrorBody, Settings, SettingsPatch};
use tokio::runtime::Handle;
use tokio::sync::{Mutex as AsyncMutex, broadcast};
use tracing::{info, warn};

use crate::blocking;
use crate::error::EngineError;
use crate::filename;
use crate::media::{self, MediaConfig};
use crate::model::{Download, DownloadId, NewDownload};
use crate::paths::DataDirs;
use crate::scheduler::Scheduler;
use crate::store::{NewRow, Store};
use crate::transfer::{Shared, TransferConfig};

const EVENT_CAPACITY: usize = 256;

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Data folder (database and logs).
    pub data_dir: PathBuf,
    /// Used when the settings do not name a download folder yet.
    pub default_download_dir: PathBuf,
    /// Timings and sizes of the transfers: `TransferConfig::default()` outside tests.
    pub transfer: TransferConfig,
    /// Limits of stream downloads and probes, and where FFmpeg is looked for.
    pub media: MediaConfig,
    /// Where the scheduler and the transfers run. `open` itself may run outside any runtime,
    /// as in Tauri's `setup`.
    pub runtime: Handle,
}

/// Changes the app forwards to the interface. The broadcast channel clones each event for
/// every subscriber, so the large payloads are shared rather than copied.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    Upserted(Arc<Download>),
    Removed(DownloadId),
    SettingsChanged(Arc<Settings>),
    /// One batch per `progress_interval` while downloads are active, one tick each; never
    /// empty, and nothing while idle.
    Progress(Arc<Vec<ProgressTick>>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListQuery {
    pub statuses: Vec<DownloadStatus>,
    pub before_id: Option<DownloadId>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Cursor for the next page, `None` on the last page.
    pub next_before_id: Option<DownloadId>,
}

/// Cheap to clone; every clone shares the same store and event channel.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<Store>,
    dirs: DataDirs,
    settings: RwLock<Settings>,
    settings_writer: AsyncMutex<()>,
    events: broadcast::Sender<EngineEvent>,
    /// The HTTP clients and limits every transfer shares; settings changes reach it at once.
    transfers: Arc<Shared>,
    scheduler: Scheduler,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("data_dir", &self.inner.dirs.root())
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// Opens the store, migrates it, pauses downloads interrupted by the last shutdown, loads
    /// the settings, then starts the scheduler on `config.runtime`. The scheduler starts the
    /// queued downloads outside the queues (Q15) and fills the Main queue (Q6, Q7).
    pub fn open(config: EngineConfig) -> Result<Engine, EngineError> {
        let dirs = DataDirs::new(config.data_dir);
        dirs.ensure()?;
        let store = Store::open(&dirs.database())?;
        let paused = store.pause_interrupted()?;
        if paused > 0 {
            info!(
                paused,
                "downloads interrupted by the last shutdown are now paused"
            );
        }
        let (mut settings, warnings) = store.load_settings()?;
        for warning in &warnings {
            warn!("{warning}");
        }
        let default_dir = path_text("download_dir", &config.default_download_dir)?;
        if settings.download_dir.is_empty() {
            settings.download_dir = default_dir.clone();
        }
        if let Err(problem) = settings.validate() {
            warn!(%problem, "stored settings are invalid; using the defaults");
            settings = Settings {
                download_dir: default_dir,
                ..Settings::default()
            };
        }
        let store = Arc::new(store);
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let transfers = Shared::new(
            Arc::clone(&store),
            events.clone(),
            config.transfer,
            config.media,
            &settings,
        )?;
        let scheduler = Scheduler::spawn(
            &config.runtime,
            Arc::clone(&transfers),
            Arc::clone(&store),
            events.clone(),
        );
        Ok(Engine {
            inner: Arc::new(Inner {
                store,
                dirs,
                settings: RwLock::new(settings),
                settings_writer: AsyncMutex::new(()),
                events,
                transfers,
                scheduler,
            }),
        })
    }

    pub fn data_dirs(&self) -> &DataDirs {
        &self.inner.dirs
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EngineEvent> {
        self.inner.events.subscribe()
    }

    pub fn settings(&self) -> Settings {
        self.inner
            .settings
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Validates, names (unique within the folder) and stores a new download. Every entry
    /// point (interface, browser offer, command line) goes through these same checks.
    pub async fn add(&self, new: NewDownload) -> Result<Download, EngineError> {
        let url = check_url("url", &new.url)?;
        check_optional_url("referrer", new.referrer.as_deref())?;
        check_optional_text(
            "user_agent",
            new.user_agent.as_deref(),
            MAX_USER_AGENT_BYTES,
        )?;
        check_optional_text("mime", new.mime_hint.as_deref(), MAX_MIME_BYTES)?;
        check_optional_text("title", new.title.as_deref(), MAX_TITLE_BYTES)?;
        let expected_sha256 = new
            .expected_sha256
            .as_deref()
            .map(|hash| check_sha256("expected_sha256", hash))
            .transpose()?;
        // The offer's kind, else the path's (API design, E "How `Engine::add` treats streams").
        let stream = new.stream.or_else(|| media::kind_of(&url));
        if stream.is_some() && expected_sha256.is_some() {
            // E19: a joined or remuxed file's hash cannot be known in advance.
            return Err(EngineError::Invalid(ErrorBody::invalid(
                "expected_sha256",
                "expected_sha256 cannot be checked on a stream download",
            )));
        }
        let save_dir = match new.save_dir {
            Some(dir) => {
                check_dir("save_dir", &dir)?;
                dir
            }
            None => self.settings().download_dir,
        };
        let wanted = match stream {
            Some(_) => {
                filename::choose_stream_name(new.file_name.as_deref(), new.title.as_deref(), &url)
            }
            None => filename::choose_name(new.file_name.as_deref(), &url),
        };
        // The size and type hints describe a stream's manifest, not its output.
        let (total_bytes, content_type) = match stream {
            Some(_) => (None, None),
            None => (new.total_bytes_hint, new.mime_hint),
        };
        // A usable hint means a person or a browser chose the name (database design).
        let name_locked = new
            .file_name
            .as_deref()
            .and_then(filename::sanitize)
            .is_some();
        let host = url.host_str().unwrap_or_default().to_owned();
        let store = Arc::clone(&self.inner.store);
        let row_url = url.as_str().to_owned();
        let download = blocking(move || {
            std::fs::create_dir_all(&save_dir)?;
            let dir = PathBuf::from(&save_dir);
            let file_name = filename::unique_name(&dir, &wanted, |candidate| {
                store.unfinished_target_exists(&save_dir, candidate)
            })?
            .ok_or_else(|| EngineError::TargetInUse(dir.join(&wanted)))?;
            store.insert_download(&NewRow {
                url: row_url,
                referrer: new.referrer,
                user_agent: new.user_agent,
                file_name,
                save_dir,
                start: new.start,
                source: new.source,
                browser: new.browser,
                total_bytes,
                content_type,
                expected_sha256,
                name_locked,
                stream,
            })
        })
        .await?;
        info!(id = %download.id, source = %download.source, %host, "download added");
        self.emit(EngineEvent::Upserted(Arc::new(download.clone())));
        self.inner.scheduler.added(&download);
        Ok(download)
    }

    /// Newest first; `next_before_id` is set when more rows exist.
    pub async fn list(&self, query: ListQuery) -> Result<Page<Download>, EngineError> {
        let store = Arc::clone(&self.inner.store);
        let limit = query.limit.max(1);
        let mut items = blocking(move || {
            store.list_downloads(
                &query.statuses,
                query.before_id.map(|id| id.0),
                limit.saturating_add(1),
            )
        })
        .await?;
        let next_before_id = if items.len() > limit as usize {
            items.truncate(limit as usize);
            items.last().map(|d| d.id)
        } else {
            None
        };
        Ok(Page {
            items,
            next_before_id,
        })
    }

    pub async fn get(&self, id: DownloadId) -> Result<Download, EngineError> {
        let store = Arc::clone(&self.inner.store);
        blocking(move || store.get_download(id.0))
            .await?
            .ok_or(EngineError::NotFound(id))
    }

    /// Runs a queued, paused or failed download at once, whatever the queue's limit (B13); a
    /// download in the Main queue keeps its place (D5). An active one comes back unchanged; a
    /// completed one is a `WrongStatus`.
    pub async fn start(&self, id: DownloadId) -> Result<Download, EngineError> {
        self.inner.scheduler.start(id).await
    }

    /// Pauses a queued or active download. For an active one it returns once the transfer has
    /// stopped and saved its progress, so `received_bytes` is where a resume starts. A paused
    /// one comes back unchanged; a completed or failed one is a `WrongStatus`.
    pub async fn pause(&self, id: DownloadId) -> Result<Download, EngineError> {
        self.inner.scheduler.pause(id).await
    }

    /// Stops a running transfer first, then deletes the row and its segments. The partial file
    /// of an unfinished download is always deleted (it cannot be resumed without the row); a
    /// completed file only when `delete_file` is true and no other download points at it (R5).
    pub async fn remove(&self, id: DownloadId, delete_file: bool) -> Result<(), EngineError> {
        self.inner.scheduler.remove(id, delete_file).await
    }

    /// Stops every transfer, each after a last checkpoint, and returns the active downloads to
    /// `queued`, so the next open continues them (D1). Idempotent. Afterwards `start` and
    /// `pause` fail with `Stopped`; the rest keeps working on the store, and downloads added
    /// now start at the next open.
    pub async fn shutdown(&self) {
        self.inner.scheduler.shutdown().await;
    }

    /// Reads up to 20 manifests and says what a download of each would get, without fetching a
    /// part, writing to the store or the disk, or starting anything (C4). Requests carry
    /// `user_agent`, the browser's, else Sluice's own. Fails only for a request with no items
    /// or more than 20; every other problem is the item's. Works after `shutdown` too.
    pub async fn probe_media(
        &self,
        request: ProbeMedia,
        user_agent: Option<String>,
    ) -> Result<MediaInfo, EngineError> {
        let count = request.items.len();
        let info =
            media::probe::probe(Arc::clone(&self.inner.transfers), request, user_agent).await?;
        let problems = info
            .items
            .iter()
            .filter(|item| item.problem.is_some())
            .count();
        info!(items = count, problems, "media probed");
        Ok(info)
    }

    /// Whether Sluice is asking Windows not to sleep, which it does while a transfer runs
    /// (B14).
    pub fn keeping_awake(&self) -> bool {
        self.inner.scheduler.keeping_awake()
    }

    /// Applies, validates and saves a settings patch. The speed limit and the connection
    /// limits reach running transfers at once.
    pub async fn update_settings(&self, patch: SettingsPatch) -> Result<Settings, EngineError> {
        let _writer = self.inner.settings_writer.lock().await;
        let next = self.settings().apply(&patch);
        next.validate()?;
        let store = Arc::clone(&self.inner.store);
        let saved = next.clone();
        blocking(move || store.save_settings(&saved)).await?;
        *self
            .inner
            .settings
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next.clone();
        self.inner.transfers.apply(&next);
        info!("settings saved");
        self.emit(EngineEvent::SettingsChanged(Arc::new(next.clone())));
        Ok(next)
    }

    fn emit(&self, event: EngineEvent) {
        // No subscriber (no window, no host) is normal.
        let _ = self.inner.events.send(event);
    }
}

fn path_text(field: &str, path: &Path) -> Result<String, EngineError> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        EngineError::Invalid(ErrorBody::invalid(
            field,
            "folder path is not valid Unicode",
        ))
    })
}
