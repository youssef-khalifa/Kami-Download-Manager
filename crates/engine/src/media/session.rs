//! One stream download from its start to its end (media-capture plan T10; database design,
//! "Write order and crash safety"). [`run`] keeps the contract of `transfer::run`: it takes an
//! `active` stream download and ends it `Completed`, `Failed`, or `Stopped` with its progress
//! saved and its row still `active`.
//!
//! - **First start** (no plan stored): the manifests are read and the plan made, refusals
//!   first (C6, C7); the row is named (E5, Q17), the work folder created (R3), and the plan
//!   recorded (Q24).
//! - **Later start**: the work folder is the journal. An output in it is finished, and an
//!   output already in place is completed. Otherwise the stored tracks are found again in fresh
//!   manifests (E14), and only the parts the folder lacks are fetched.
//! - **Then**: each track is appended and committed (E7); FFmpeg joins or remuxes them, or the
//!   one track stays as appended (C10); the output's size is stored (Q26, E8); and the output
//!   finishes as a file does: moved without replacing, marked, the folder cleaned up, then
//!   `completed` (Q19).
//! - **A stream that changed** starts over from a new plan, at most `max_restarts` times.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use sluice_protocol::{DownloadStatus, ErrorBody, ErrorCode, StreamKind, StreamMedia};
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};
use url::Url;

use super::dash::{self, Layout, Representation};
use super::fetcher::{Document, Fetcher, Halt, Refresh, TrackParts};
use super::hls::{self, Media, Playlist};
use super::mux::{self, MuxError};
use super::plan::{self, OutputPlan, Plan, StoredPlan, TrackKey};
use super::workdir::{self, Track, TrackState, WorkDir};
use super::{MediaConfig, Part, PartFormat, unsupported};
use crate::blocking;
use crate::error::EngineError;
use crate::filename::{self, store_free_name, unique_name};
use crate::model::{Download, StreamRow};
use crate::store::StreamPlanRow;
use crate::transfer::failure::{self, Stop};
use crate::transfer::{Ended, Live, Shared, finish};

/// The tracks of a plan, in the order of its `parts` and `formats`.
const TRACKS: [Track; 2] = [Track::Main, Track::Audio];
/// How many times the first start picks another name after losing one (Q17, R3).
const NAME_TRIES: usize = 5;

impl From<EngineError> for Halt {
    fn from(error: EngineError) -> Self {
        Halt::from(Stop::from(error))
    }
}

impl From<Stop> for Halt {
    fn from(stop: Stop) -> Self {
        match stop {
            Stop::Cancelled => Halt::Cancelled,
            Stop::Fail(error) => Halt::Failed(error),
            Stop::Changed => Halt::Changed,
            // The other stops belong to a file's transfer.
            other => {
                error!(?other, "a stream stopped the way only files do");
                Halt::Failed(internal())
            }
        }
    }
}

fn internal() -> ErrorBody {
    ErrorBody::internal("Something went wrong inside Sluice")
}

/// E17: the stored plan needs FFmpeg, which is gone.
fn needs_ffmpeg() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::FfmpegMissing,
        "This download needs FFmpeg, which was not found",
    )
}

/// Downloads the stream `download`, which the caller has made `active`, until it completes,
/// fails or `cancel` fires.
pub async fn run(
    shared: Arc<Shared>,
    download: Download,
    live: Arc<Live>,
    cancel: CancellationToken,
) -> Ended {
    let id = download.id;
    let host = Url::parse(&download.url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default();
    info!(%id, %host, "stream download started");
    let fetcher = Fetcher::new(
        Arc::clone(&shared),
        download.user_agent.as_deref(),
        download.referrer.as_deref(),
        Arc::clone(&live),
        cancel.clone(),
    );
    let mut session = Session {
        shared,
        download,
        live,
        cancel,
        fetcher,
        restarts: 0,
    };
    let ended = session.run().await;
    match &ended {
        Ended::Completed(done) => {
            info!(%id, bytes = done.received_bytes, "stream download completed");
        }
        Ended::Failed(failed) => warn!(
            %id,
            error = %failed.error.as_ref().map(ToString::to_string).unwrap_or_default(),
            "stream download failed"
        ),
        Ended::Stopped(stopped) => {
            info!(%id, received = stopped.received_bytes, "stream download stopped");
        }
    }
    ended
}

struct Session {
    shared: Arc<Shared>,
    /// The row as last stored.
    download: Download,
    live: Arc<Live>,
    cancel: CancellationToken,
    fetcher: Fetcher,
    /// Starts over because the stream changed (E14).
    restarts: u32,
}

/// What the steps after the plan work from: the work folder and the stored plan, which
/// governs the output (E17).
struct Job {
    work: WorkDir,
    stored: StoredPlan,
    media: Option<StreamMedia>,
}

impl Job {
    fn parts_total(&self) -> u32 {
        self.stored
            .parts
            .iter()
            .fold(0, |sum, parts| sum.saturating_add(*parts))
    }

    /// The tracks of the plan, with their part counts.
    fn tracks(&self) -> impl Iterator<Item = (Track, u32)> + '_ {
        TRACKS.into_iter().zip(self.stored.parts.iter().copied())
    }

    fn main_format(&self) -> Result<PartFormat, Halt> {
        self.stored.formats.first().copied().ok_or_else(|| {
            error!("a stored stream plan has no track");
            Halt::Failed(internal())
        })
    }
}

/// Manifests read: the plan they give, and the offered manifest's final address.
struct Read {
    plan: Plan,
    url: Url,
}

/// Complete parts and their bytes, for the checkpoints (Q25).
#[derive(Debug, Default)]
struct Progress {
    parts: AtomicU32,
    bytes: AtomicU64,
}

impl Progress {
    fn new(parts: u32, bytes: u64) -> Progress {
        Progress {
            parts: AtomicU32::new(parts),
            bytes: AtomicU64::new(bytes),
        }
    }

    fn add(&self, bytes: u64) {
        self.parts.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }
}

impl Session {
    async fn run(&mut self) -> Ended {
        let mut over = false;
        loop {
            let attempt = if over {
                self.start_over().await
            } else {
                self.start().await
            };
            match attempt {
                Ok(done) => return Ended::Completed(done),
                Err(Halt::Cancelled) => return Ended::Stopped(self.download.clone()),
                Err(Halt::Failed(error)) => return Ended::Failed(self.fail(error).await),
                Err(Halt::Changed) => {
                    self.restarts += 1;
                    if self.restarts > self.shared.media().max_restarts {
                        let error = failure::stream_kept_changing(&self.download.url);
                        return Ended::Failed(self.fail(error).await);
                    }
                    info!(
                        id = self.download.id.0,
                        restarts = self.restarts,
                        "the stream changed on the server; starting over"
                    );
                    over = true;
                }
            }
        }
    }

    fn stream(&self) -> Result<&StreamRow, Halt> {
        self.download.stream.as_ref().ok_or_else(|| {
            error!(
                id = self.download.id.0,
                "a file download reached the stream session"
            );
            Halt::Failed(internal())
        })
    }

    /// A first start while no plan is stored (E5), else a later start.
    async fn start(&mut self) -> Result<Download, Halt> {
        let stream = self.stream()?.clone();
        match (stream.media_dir, stream.plan, stream.parts_total) {
            (Some(media_dir), Some(plan), Some(_)) => self.later_start(media_dir, &plan).await,
            _ => self.first_start().await,
        }
    }

    /// Database design, "First start": read and plan, name the row, create the folder, Q24.
    async fn first_start(&mut self) -> Result<Download, Halt> {
        let ffmpeg = self.find_ffmpeg().await?.is_some();
        let read = self.read(None, ffmpeg).await?;
        let work = self.name_and_create(&read.plan).await?;
        let media_dir = workdir::media_dir_name(&self.download.file_name);
        self.record(&read, &media_dir).await?;
        let job = Job {
            work,
            stored: read.plan.stored(),
            media: read.plan.media,
        };
        self.finish_job(&job, Some(read.plan)).await
    }

    /// A start of a row with a plan: the table "A start of a stream row whose `media_dir` is
    /// set" of the database design.
    async fn later_start(&mut self, media_dir: String, plan: &str) -> Result<Download, Halt> {
        let id = self.download.id.0;
        let stored: StoredPlan = match serde_json::from_str(plan) {
            Ok(stored) => stored,
            Err(error) => {
                warn!(id, %error, "the stored stream plan cannot be read; starting over");
                return self.start_over().await;
            }
        };
        let dir = PathBuf::from(&self.download.save_dir);
        let opened = {
            let (dir, media_dir) = (dir.clone(), media_dir.clone());
            blocking(move || {
                Ok::<_, Halt>(WorkDir::open(&dir, &media_dir).and_then(|work| {
                    let output = work.output()?;
                    Ok((work, output))
                }))
            })
            .await?
        };
        let (work, output) = match opened {
            Ok(opened) => opened,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // "Finish" removes the folder before Q19, so an output in place completes
                // with or without it (R8-1).
                if self.output_in_place().await? == Some(true) {
                    info!(id, "the stream's output is in place; completing it");
                    let job = Job {
                        work: WorkDir::at(&dir, &media_dir),
                        stored,
                        media: self.stream()?.media,
                    };
                    return self.complete(&job).await;
                }
                info!(id, "the stream's work folder is gone; starting over");
                return self.start_over().await;
            }
            Err(error) => return Err(Halt::Failed(failure::disk_error(&dir, &error))),
        };
        let job = Job {
            work,
            stored,
            media: self.stream()?.media,
        };
        // From the rename to `out.<ext>` on, the output is complete.
        if let Some(output) = output {
            return self.finish_output(&job, output).await;
        }
        match self.output_in_place().await? {
            Some(true) => {
                info!(id, "the stream's output is in place; completing it");
                self.complete(&job).await
            }
            // Lost, or the file at the target is someone else's.
            Some(false) => {
                info!(id, "the stream's output is gone; starting over");
                self.start_over().await
            }
            None => self.finish_job(&job, None).await,
        }
    }

    /// Row 2 of the resume table: once Q26 stored the output's size, whether the target holds
    /// exactly that many bytes. `None` before Q26.
    async fn output_in_place(&self) -> Result<Option<bool>, Halt> {
        let Some(total) = self.download.total_bytes else {
            return Ok(None);
        };
        let target = self.download.target_path();
        blocking(move || {
            Ok::<_, Halt>(Some(
                fs::metadata(&target).is_ok_and(|meta| meta.is_file() && meta.len() == total),
            ))
        })
        .await
    }

    /// A new plan from fresh manifests, in the row's work folder cleared of Sluice's files
    /// (E14; a lost output or folder). The name stays (E5); only the output's extension can
    /// change it.
    async fn start_over(&mut self) -> Result<Download, Halt> {
        let Some(media_dir) = self.stream()?.media_dir.clone() else {
            return self.first_start().await;
        };
        let ffmpeg = self.find_ffmpeg().await?.is_some();
        let read = self.read(None, ffmpeg).await?;
        let dir = PathBuf::from(&self.download.save_dir);
        let work = {
            let media_dir = media_dir.clone();
            blocking(move || -> Result<WorkDir, Halt> {
                let disk = |error: io::Error| Halt::Failed(failure::disk_error(&dir, &error));
                // Anything that is not Sluice's stays, with the folder (R3); the row holds the
                // folder, so it is used again.
                WorkDir::at(&dir, &media_dir).remove().map_err(disk)?;
                match WorkDir::create(&dir, &media_dir) {
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        WorkDir::open(&dir, &media_dir)
                    }
                    created => created,
                }
                .map_err(disk)
            })
            .await?
        };
        self.record(&read, &media_dir).await?;
        let job = Job {
            work,
            stored: read.plan.stored(),
            media: read.plan.media,
        };
        self.finish_job(&job, Some(read.plan)).await
    }

    /// The manifests at the offered address, read and planned: the tracks `wanted` names when
    /// given, else the ones C6 chooses.
    async fn read(&self, wanted: Option<&StoredPlan>, ffmpeg: bool) -> Result<Read, Halt> {
        let url = Url::parse(&self.download.url)
            .map_err(|_| Halt::Failed(ErrorBody::invalid("url", "url is not a valid address")))?;
        let kind = self.stream()?.kind;
        read_plan(
            &self.fetcher,
            &url,
            kind,
            self.shared.media(),
            wanted,
            ffmpeg,
        )
        .await
    }

    /// The FFmpeg the settings name, else the first on the search folders (G "Finding it").
    async fn find_ffmpeg(&self) -> Result<Option<PathBuf>, Halt> {
        let setting = self.shared.ffmpeg_path();
        let search = self.shared.media().ffmpeg_search.clone();
        blocking(move || Ok::<_, Halt>(mux::find(&setting, &search))).await
    }

    /// Names the stream once (E5; API design, "Name") and creates its work folder: Q17, then
    /// `create_dir`. A folder that appeared meanwhile is not Sluice's, so the next free name
    /// is taken (R3).
    async fn name_and_create(&mut self, plan: &Plan) -> Result<WorkDir, Halt> {
        let store = Arc::clone(self.shared.store());
        let wanted = plan::stream_name(
            &self.download.file_name,
            self.download.name_locked,
            plan.media,
            plan.quality.as_deref(),
            plan.extension,
        );
        let mut row = self.download.clone();
        let (named, work) = blocking(move || -> Result<(Download, WorkDir), Halt> {
            let dir = PathBuf::from(&row.save_dir);
            for _ in 0..NAME_TRIES {
                let named = store_free_name(
                    || unique_name(&dir, &wanted, |name| finish::name_taken(&store, &row, name)),
                    |name| store.set_file_name(row.id.0, name),
                )?
                .ok_or_else(|| EngineError::TargetInUse(dir.join(&wanted)))?;
                match WorkDir::create(&dir, &workdir::media_dir_name(&named.file_name)) {
                    Ok(work) => return Ok((named, work)),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => row = named,
                    Err(error) => return Err(Halt::Failed(failure::disk_error(&dir, &error))),
                }
            }
            Err(EngineError::TargetInUse(dir.join(&wanted)).into())
        })
        .await?;
        self.shared.emit(&named);
        self.download = named;
        Ok(work)
    }

    /// Q24: the plan, with nothing in the folder yet.
    async fn record(&mut self, read: &Read, media_dir: &str) -> Result<(), Halt> {
        let plan_json = serde_json::to_string(&read.plan.stored()).map_err(|error| {
            error!(%error, "a stream plan could not be written");
            Halt::Failed(internal())
        })?;
        let kind = self.stream()?.kind;
        let store = Arc::clone(self.shared.store());
        let id = self.download.id.0;
        let parts_total = read.plan.parts_total();
        let (media, quality) = (read.plan.media, read.plan.quality.clone());
        let (media_dir, final_url) = (media_dir.to_owned(), read.url.to_string());
        let download = blocking(move || {
            store.record_stream_plan(
                id,
                &StreamPlanRow {
                    kind,
                    media,
                    quality: quality.as_deref(),
                    parts_total,
                    parts_done: 0,
                    received_bytes: 0,
                    media_dir: &media_dir,
                    plan_json: &plan_json,
                    final_url: Some(&final_url),
                },
            )
        })
        .await?;
        self.shared.emit(&download);
        self.download = download;
        self.live.set(0, None);
        self.live.set_parts(0, Some(parts_total));
        Ok(())
    }

    /// Fetches what the folder lacks, appends the tracks, makes the output and finishes it.
    /// `fresh` is the plan just made, with its part addresses; without it, the manifests are
    /// read again only when a part is missing.
    async fn finish_job(&mut self, job: &Job, fresh: Option<Plan>) -> Result<Download, Halt> {
        // E17: before fetching more.
        let program = match job.stored.output {
            OutputPlan::Ffmpeg => Some(
                self.find_ffmpeg()
                    .await?
                    .ok_or_else(|| Halt::Failed(needs_ffmpeg()))?,
            ),
            OutputPlan::AsAppended => None,
        };
        let states = self.scan(job).await?;
        let missing = job
            .tracks()
            .zip(&states)
            .any(|((_, parts), state)| !state.committed && state.done.len() < parts as usize);
        if missing {
            let plan = match fresh {
                Some(plan) => plan,
                None => self.read_same(job).await?,
            };
            self.fetch(job, &plan, &states).await?;
        }
        self.stop_if_cancelled()?;
        self.append(job, &states).await?;
        self.stop_if_cancelled()?;
        let output = self.output(job, program).await?;
        self.finish_output(job, output).await
    }

    fn stop_if_cancelled(&self) -> Result<(), Halt> {
        if self.cancel.is_cancelled() {
            Err(Halt::Cancelled)
        } else {
            Ok(())
        }
    }

    /// The stored tracks, found again in fresh manifests with the same parts and formats;
    /// anything else is a changed stream (E14).
    async fn read_same(&self, job: &Job) -> Result<Plan, Halt> {
        let ffmpeg = job.stored.output == OutputPlan::Ffmpeg;
        let read = self.read(Some(&job.stored), ffmpeg).await?;
        if read.plan.stored() != job.stored {
            info!(
                id = self.download.id.0,
                "the stream lists other tracks or parts than its plan"
            );
            return Err(Halt::Changed);
        }
        Ok(read.plan)
    }

    /// What the folder holds (crash leftovers go), as progress.
    async fn scan(&mut self, job: &Job) -> Result<Vec<TrackState>, Halt> {
        let work = job.work.clone();
        let tracks: Vec<(Track, u32)> = job.tracks().collect();
        let states = blocking(move || -> Result<Vec<TrackState>, Halt> {
            tracks
                .into_iter()
                .map(|(track, parts)| {
                    work.scan(track, parts)
                        .map_err(|error| Halt::Failed(failure::disk_error(work.root(), &error)))
                })
                .collect()
        })
        .await?;
        let (done, bytes) = counted(job, &states);
        self.live.set(bytes, None);
        self.live.set_parts(done, Some(job.parts_total()));
        Ok(states)
    }

    /// Fetches the parts the folder lacks, with a checkpoint every `checkpoint_interval` and
    /// one at the end, however the fetch ended (Q25).
    async fn fetch(&mut self, job: &Job, plan: &Plan, states: &[TrackState]) -> Result<(), Halt> {
        let tracks: Vec<TrackParts> = parts_of(plan)
            .zip(TRACKS)
            .zip(states)
            .map(|((parts, track), state)| TrackParts {
                track,
                parts: parts.to_vec(),
                missing: if state.committed {
                    Vec::new()
                } else {
                    (0..u32::try_from(parts.len()).unwrap_or(u32::MAX))
                        .filter(|index| !state.done.contains(index))
                        .collect()
                },
            })
            .collect();
        let (done, bytes) = counted(job, states);
        let progress = Arc::new(Progress::new(done, bytes));
        let on_part = {
            let progress = Arc::clone(&progress);
            let live = Arc::clone(&self.live);
            move |_: Track, _: u32, size: u64| {
                progress.add(size);
                live.add_part();
            }
        };
        let url = Url::parse(&self.download.url)
            .map_err(|_| Halt::Failed(ErrorBody::invalid("url", "url is not a valid address")))?;
        let shared = Arc::clone(&self.shared);
        let renewal = Renewal {
            fetcher: &self.fetcher.clone(),
            url: &url,
            kind: self.stream()?.kind,
            stored: &job.stored,
            config: shared.media(),
        };
        let fetcher = self.fetcher.clone();
        let fetch = fetcher.parts(&job.work, tracks, &renewal, on_part);
        tokio::pin!(fetch);
        let mut ticks = every(self.shared.config().checkpoint_interval);
        let ended = loop {
            tokio::select! {
                ended = &mut fetch => break ended,
                _ = ticks.tick() => self.checkpoint(&progress).await,
            }
        };
        self.checkpoint(&progress).await;
        ended
    }

    /// Q25. The folder is the truth, so a checkpoint that cannot be stored only costs the
    /// display, and the fetch goes on.
    async fn checkpoint(&mut self, progress: &Progress) {
        let store = Arc::clone(self.shared.store());
        let id = self.download.id.0;
        let parts = progress.parts.load(Ordering::Relaxed);
        let bytes = progress.bytes.load(Ordering::Relaxed);
        let attempts = self.fetcher.failures();
        match blocking(move || store.stream_checkpoint(id, parts, bytes, attempts)).await {
            Ok(download) => {
                self.shared.emit(&download);
                self.download = download;
            }
            Err(error) => warn!(id, %error, "a stream checkpoint could not be stored"),
        }
    }

    /// Appends and commits each track not committed yet (E7).
    async fn append(&self, job: &Job, states: &[TrackState]) -> Result<(), Halt> {
        let work = job.work.clone();
        let todo: Vec<(Track, u32)> = job
            .tracks()
            .zip(states)
            .filter(|(_, state)| !state.committed)
            .map(|(track, _)| track)
            .collect();
        blocking(move || -> Result<(), Halt> {
            for (track, parts) in todo {
                work.append(track, parts)
                    .map_err(|error| Halt::Failed(failure::disk_error(work.root(), &error)))?;
            }
            Ok(())
        })
        .await
    }

    /// FFmpeg's output, MP4 then Matroska, or the one track as appended (C10): `out.<ext>`.
    async fn output(&self, job: &Job, program: Option<PathBuf>) -> Result<PathBuf, Halt> {
        let audio_only = job.media == Some(StreamMedia::Audio);
        let main = job.main_format()?;
        let extension = match (job.stored.output, program) {
            (OutputPlan::Ffmpeg, Some(program)) => {
                let audio = job.stored.formats.get(1).copied();
                let log_bytes = self.shared.media().ffmpeg_log_bytes;
                let container = mux::run(&program, &job.work, main, audio, &self.cancel, log_bytes)
                    .await
                    .map_err(|error| mux_halt(error, job.work.root()))?;
                Some(plan::output_extension(audio_only, container))
            }
            (OutputPlan::Ffmpeg, None) => {
                error!("a stream that needs FFmpeg reached its output without it");
                return Err(Halt::Failed(internal()));
            }
            (OutputPlan::AsAppended, _) => None,
        };
        let work = job.work.clone();
        blocking(move || -> Result<PathBuf, Halt> {
            match extension {
                Some(extension) => work.commit_output(extension),
                None => work.keep_as_appended(plan::appended_extension(main, audio_only)),
            }
            .map_err(|error| Halt::Failed(failure::disk_error(work.root(), &error)))
        })
        .await
    }

    /// The output is complete in the folder: the name takes its extension, its size is stored
    /// (Q26, E8), and it moves to the target without replacing anything.
    async fn finish_output(&mut self, job: &Job, output: PathBuf) -> Result<Download, Halt> {
        let extension = output
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default()
            .to_owned();
        self.match_extension(&extension).await?;
        let size = {
            let (output, dir) = (output.clone(), PathBuf::from(&self.download.save_dir));
            blocking(move || {
                fs::metadata(&output)
                    .map(|meta| meta.len())
                    .map_err(|error| Halt::Failed(failure::disk_error(&dir, &error)))
            })
            .await?
        };
        if self.download.total_bytes != Some(size) || self.download.received_bytes != size {
            let store = Arc::clone(self.shared.store());
            let id = self.download.id.0;
            let ready = blocking(move || store.stream_output_ready(id, size)).await?;
            self.shared.emit(&ready);
            self.download = ready;
        }
        self.download = finish::put_in_place(&self.shared, self.download.clone(), output).await?;
        self.complete(job).await
    }

    /// Step 4 of "Output": the name's extension follows the output's, as after a Matroska
    /// fallback (G), through the free-name loop (Q17). The base stays.
    async fn match_extension(&mut self, extension: &str) -> Result<(), Halt> {
        let name = &self.download.file_name;
        let (stem, current) = filename::split_extension(name);
        if current.is_some_and(|current| current.eq_ignore_ascii_case(extension)) {
            return Ok(());
        }
        let base = if current.is_some() { stem } else { name };
        let wanted = format!("{base}.{extension}");
        let store = Arc::clone(self.shared.store());
        let row = self.download.clone();
        let renamed = blocking(move || {
            let dir = PathBuf::from(&row.save_dir);
            store_free_name(
                || unique_name(&dir, &wanted, |name| finish::name_taken(&store, &row, name)),
                |name| store.set_file_name(row.id.0, name),
            )?
            .ok_or_else(|| EngineError::TargetInUse(dir.join(&wanted)))
        })
        .await?;
        info!(
            id = renamed.id.0,
            extension, "the stream's name takes its output's extension"
        );
        self.shared.emit(&renamed);
        self.download = renamed;
        Ok(())
    }

    /// The output is at the target: the mark (B10), Sluice's files leave the folder, then
    /// Q19.
    async fn complete(&mut self, job: &Job) -> Result<Download, Halt> {
        let source = self
            .download
            .final_url
            .clone()
            .unwrap_or_else(|| self.download.url.clone());
        finish::mark(
            self.download.target_path(),
            source,
            self.download.referrer.clone(),
        )
        .await?;
        let work = job.work.clone();
        if let Err(error) = blocking(move || Ok::<_, Halt>(work.remove())).await? {
            warn!(
                id = self.download.id.0,
                %error,
                "the stream's work folder could not be cleaned up"
            );
        }
        let done = finish::complete(&self.shared, &self.download).await?;
        self.download = done.clone();
        Ok(done)
    }

    /// Stores the failure; the row as it is afterwards.
    async fn fail(&mut self, error: ErrorBody) -> Download {
        let store = Arc::clone(self.shared.store());
        let id = self.download.id.0;
        let stored = error.clone();
        let failed = blocking(move || {
            store.set_status(
                id,
                &[DownloadStatus::Active],
                DownloadStatus::Failed,
                Some(&stored),
            )
        })
        .await;
        match failed {
            Ok(Some(download)) => {
                self.shared.emit(&download);
                self.download = download;
            }
            Ok(None) => {
                warn!(id, "the stream was no longer active when it failed");
                self.download.error = Some(error);
            }
            Err(store_error) => {
                error!(id, %store_error, "the failure could not be stored");
                self.download.status = DownloadStatus::Failed;
                self.download.error = Some(error);
            }
        }
        self.download.clone()
    }
}

/// Complete parts and their bytes in `states`: a committed track counts all its parts.
fn counted(job: &Job, states: &[TrackState]) -> (u32, u64) {
    job.tracks()
        .zip(states)
        .fold((0u32, 0u64), |(done, bytes), ((_, parts), state)| {
            let complete = if state.committed {
                parts
            } else {
                u32::try_from(state.done.len()).unwrap_or(u32::MAX)
            };
            (
                done.saturating_add(complete),
                bytes.saturating_add(state.bytes),
            )
        })
}

/// Each track's parts, the main track first.
fn parts_of(plan: &Plan) -> impl Iterator<Item = &[Part]> {
    std::iter::once(plan.main.parts.as_slice())
        .chain(plan.audio.as_ref().map(|track| track.parts.as_slice()))
}

fn mux_halt(error: MuxError, dir: &Path) -> Halt {
    match error {
        MuxError::Cancelled => Halt::Cancelled,
        MuxError::Io(error) => Halt::Failed(failure::disk_error(dir, &error)),
        other => {
            warn!(%other, "FFmpeg left no output");
            Halt::Failed(other.failure().unwrap_or_else(internal))
        }
    }
}

fn every(period: Duration) -> Interval {
    let mut interval = tokio::time::interval_at(Instant::now() + period, period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}

/// C8: the manifests read again, and the same tracks found, for their new part addresses.
/// Other tracks, parts or formats are a changed stream (E14).
struct Renewal<'a> {
    fetcher: &'a Fetcher,
    url: &'a Url,
    kind: StreamKind,
    stored: &'a StoredPlan,
    config: &'a MediaConfig,
}

impl Refresh for Renewal<'_> {
    async fn refresh(&self) -> Result<Vec<Vec<Part>>, Halt> {
        let ffmpeg = self.stored.output == OutputPlan::Ffmpeg;
        let read = read_plan(
            self.fetcher,
            self.url,
            self.kind,
            self.config,
            Some(self.stored),
            ffmpeg,
        )
        .await?;
        if read.plan.stored() != *self.stored {
            return Err(Halt::Changed);
        }
        Ok(parts_of(&read.plan).map(<[Part]>::to_vec).collect())
    }
}

/// Reads the manifest at `url` and the playlists or index it needs, and plans the download:
/// the tracks `wanted` names when given, else the ones C6 chooses. Refusals come before any
/// part is asked for (C7).
async fn read_plan(
    fetcher: &Fetcher,
    url: &Url,
    kind: StreamKind,
    config: &MediaConfig,
    wanted: Option<&StoredPlan>,
    ffmpeg: bool,
) -> Result<Read, Halt> {
    let document = fetcher.document(url, config.max_manifest_bytes).await?;
    let url = document.url.clone();
    let plan = match kind {
        StreamKind::Hls => hls_plan(fetcher, document, config, wanted, ffmpeg).await?,
        StreamKind::Dash => dash_plan(fetcher, document, config, wanted, ffmpeg).await?,
    };
    Ok(Read { plan, url })
}

async fn hls_plan(
    fetcher: &Fetcher,
    document: Document,
    config: &MediaConfig,
    wanted: Option<&StoredPlan>,
    ffmpeg: bool,
) -> Result<Plan, Halt> {
    let max_parts = config.max_parts_per_track;
    match hls::read(document).await.map_err(Halt::Failed)? {
        Playlist::Master(master) => {
            let choice = match wanted {
                None => plan::choose_hls(&master, config.max_variants).map_err(Halt::Failed)?,
                Some(stored) => plan::find_hls(&master, stored, config.max_variants)
                    .map_err(Halt::Failed)?
                    .ok_or(Halt::Changed)?,
            };
            let main = media_playlist(fetcher, &choice.variant.url, config).await?;
            let audio = match choice.audio.and_then(|rendition| rendition.url.as_ref()) {
                Some(url) => Some(media_playlist(fetcher, url, config).await?),
                None => None,
            };
            plan::plan_hls(&choice, main, audio, ffmpeg, max_parts).map_err(Halt::Failed)
        }
        Playlist::Media(media) => {
            if wanted.is_some_and(|stored| stored.main != TrackKey::HlsMedia) {
                return Err(Halt::Changed);
            }
            plan::plan_hls_media(media, ffmpeg, max_parts).map_err(Halt::Failed)
        }
    }
}

/// A playlist a master lists, which must be a media playlist.
async fn media_playlist(fetcher: &Fetcher, url: &Url, config: &MediaConfig) -> Result<Media, Halt> {
    let document = fetcher.document(url, config.max_manifest_bytes).await?;
    match hls::read(document).await.map_err(Halt::Failed)? {
        Playlist::Media(media) => Ok(media),
        Playlist::Master(_) => Err(Halt::Failed(unsupported(
            "A playlist the master lists is not a media playlist",
        ))),
    }
}

async fn dash_plan(
    fetcher: &Fetcher,
    document: Document,
    config: &MediaConfig,
    wanted: Option<&StoredPlan>,
    ffmpeg: bool,
) -> Result<Plan, Halt> {
    let manifest = dash::read(document).await.map_err(Halt::Failed)?;
    let choice = match wanted {
        None => plan::choose_dash(&manifest, config.max_variants).map_err(Halt::Failed)?,
        Some(stored) => plan::find_dash(&manifest, stored, config.max_variants)
            .map_err(Halt::Failed)?
            .ok_or(Halt::Changed)?,
    };
    let main = dash_parts(fetcher, choice.main, config).await?;
    let audio = match choice.audio {
        Some(representation) => Some(dash_parts(fetcher, representation, config).await?),
        None => None,
    };
    plan::plan_dash(&choice, main, audio, ffmpeg, config.max_parts_per_track).map_err(Halt::Failed)
}

/// A representation's parts; a `SegmentBase` one reads its index first (D1).
async fn dash_parts(
    fetcher: &Fetcher,
    representation: &Representation,
    config: &MediaConfig,
) -> Result<Vec<Part>, Halt> {
    let max_parts = config.max_parts_per_track;
    match representation.layout(max_parts).map_err(Halt::Failed)? {
        Layout::Parts(parts) => Ok(parts),
        Layout::Indexed { init, url, index } => {
            let sidx = fetcher
                .index(&url, index, config.max_manifest_bytes)
                .await?;
            dash::indexed_parts(init, &url, index, &sidx, max_parts).map_err(Halt::Failed)
        }
    }
}
