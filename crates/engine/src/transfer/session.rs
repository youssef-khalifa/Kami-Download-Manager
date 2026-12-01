//! One download's transfer from start to end (plan T10, T11): the first answer or the resume,
//! the connection budget and ramp, checkpoints, the finish, and every way it can stop.
//!
//! Write order (database design): a fresh start renames the row (Q17), creates the part file
//! that must be new, then stores the first answer (Q16). A checkpoint syncs the part file
//! before it stores the segment rows (Q9). A restart resets the row (Q20) before it deletes
//! the part file.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use reqwest::header::{self, HeaderMap, HeaderName};
use sluice_protocol::{DownloadStatus, ErrorBody};
use tokio::sync::Notify;
use tokio::task::JoinSet;
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};
use url::Url;

use super::failure::{self, Attempt, Failure, Stop};
use super::fetch::Requester;
use super::part_file::PartFile;
use super::request::{Asked, Identity, Known, Verdict, backoff, if_range};
use super::segments::SegmentMap;
use super::worker::{self, Opening, WorkerEnd};
use super::{Ended, Live, Shared, TransferConfig, finish};
use crate::disposition::server_name;
use crate::error::EngineError;
use crate::filename::{store_free_name, unique_name};
use crate::limits::{HostPermit, host_key};
use crate::model::{Download, FirstAnswer, SegmentRow};
use crate::{blocking, platform};

/// Restarts from byte 0 because the file changed, before the download fails.
const MAX_RESTARTS: u32 = 3;

pub(super) async fn run(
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
    info!(%id, %host, "transfer started");
    let mut transfer = Transfer {
        shared,
        download,
        live,
        cancel,
        failures: Arc::new(AtomicU32::new(0)),
        restarts: 0,
    };
    let ended = transfer.run().await;
    match &ended {
        Ended::Completed(done) => info!(%id, bytes = done.received_bytes, "download completed"),
        Ended::Failed(failed) => warn!(
            %id,
            error = %failed.error.as_ref().map(ToString::to_string).unwrap_or_default(),
            "download failed"
        ),
        Ended::Stopped(stopped) => {
            info!(%id, received = stopped.received_bytes, "transfer stopped")
        }
    }
    ended
}

/// Counts a failed attempt; the download fails after `max_failures` in a row without a new
/// byte.
fn count(failures: &AtomicU32, config: &TransferConfig, failure: &Failure) -> Result<(), Stop> {
    let attempts = failures.fetch_add(1, Ordering::Relaxed).saturating_add(1);
    if attempts >= config.max_failures {
        Err(Stop::Fail(failure.last(attempts)))
    } else {
        Ok(())
    }
}

/// The wait before the next attempt: what the server asked for, else the back-off.
pub(super) fn wait_for(failure: &Failure, tries: u32, config: &TransferConfig) -> Duration {
    failure.after.unwrap_or_else(|| {
        backoff(
            tries,
            config.backoff_base,
            config.backoff_cap,
            fastrand::f64(),
        )
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the connections of one session share. A session lasts from a first answer (or a
/// resume) to the end, or to a restart from byte 0.
#[derive(Debug)]
pub(super) struct Session {
    pub(super) shared: Arc<Shared>,
    pub(super) requester: Requester,
    pub(super) id: i64,
    /// The download folder, for disk error messages.
    pub(super) dir: PathBuf,
    /// Where requests go: the last address of the first answer's redirects.
    pub(super) url: Url,
    /// `url` came from a redirect, so a fresh one may replace it (P1).
    pub(super) redirected: bool,
    host: String,
    /// The `If-Range` value.
    pub(super) validator: Option<String>,
    /// What the first answer said about the file, which every later answer must match (B6).
    pub(super) identity: Identity,
    pub(super) resumable: bool,
    pub(super) part: PartFile,
    live: Arc<Live>,
    /// Ends every connection: the caller's cancel, or the session's own end.
    pub(super) stop: CancellationToken,
    map: Mutex<SegmentMap>,
    failures: Arc<AtomicU32>,
    /// No new connection before this (B8).
    hold_until: Mutex<Option<Instant>>,
    /// A 206 proved ranges work, so the ramp may add connections.
    confirmed: AtomicBool,
    /// The body of a download of unknown size has ended.
    ended: AtomicBool,
    /// A split asked for a checkpoint (B10, Q11); splits close together share one.
    checkpoint_wanted: Notify,
}

impl Session {
    /// After a split: the session's loop checkpoints on its next turn.
    pub(super) fn want_checkpoint(&self) {
        self.checkpoint_wanted.notify_one();
    }

    pub(super) fn config(&self) -> &TransferConfig {
        &self.shared.config
    }

    pub(super) fn map(&self) -> MutexGuard<'_, SegmentMap> {
        lock(&self.map)
    }

    pub(super) fn count(&self, failure: &Failure) -> Result<(), Stop> {
        count(&self.failures, self.config(), failure)
    }

    /// Failed attempts in a row so far.
    pub(super) fn attempts(&self) -> u32 {
        self.failures.load(Ordering::Relaxed)
    }

    /// `bytes` new bytes are in the part file. Without ranges they may be bytes a restart
    /// fetches again, so only a resumable download counts them as progress against failures.
    pub(super) fn progressed(&self, bytes: u64) {
        self.live.add(bytes);
        if self.resumable {
            self.failures.store(0, Ordering::Relaxed);
        }
    }

    pub(super) fn hold(&self, wait: Duration) {
        let until = Instant::now() + wait;
        let mut held = lock(&self.hold_until);
        if held.is_none_or(|current| current < until) {
            *held = Some(until);
        }
    }

    fn held(&self) -> bool {
        lock(&self.hold_until).is_some_and(|until| Instant::now() < until)
    }

    pub(super) fn confirm(&self) {
        self.confirmed.store(true, Ordering::Relaxed);
    }

    fn confirmed(&self) -> bool {
        self.confirmed.load(Ordering::Relaxed)
    }

    pub(super) fn end_of_body(&self) {
        self.ended.store(true, Ordering::Relaxed);
    }

    pub(super) fn ended(&self) -> bool {
        self.ended.load(Ordering::Relaxed)
    }

    fn finished(&self) -> bool {
        self.ended() || self.map().is_complete()
    }
}

/// A session and, unless nothing is left to fetch, the connection that has an answer already.
struct Begun {
    session: Arc<Session>,
    first: Option<First>,
}

struct First {
    idx: u32,
    permit: HostPermit,
    opening: Opening,
}

/// What a session is made of beyond what the transfer gives every session.
struct Parts {
    requester: Requester,
    url: Url,
    validator: Option<String>,
    /// The first answer's validators and type; the total comes from the map.
    identity: Identity,
    map: SegmentMap,
    part: PartFile,
    confirmed: bool,
}

struct Transfer {
    shared: Arc<Shared>,
    /// The row as last stored.
    download: Download,
    live: Arc<Live>,
    cancel: CancellationToken,
    /// Failed attempts in a row without a new byte, across connections and restarts.
    failures: Arc<AtomicU32>,
    restarts: u32,
}

impl Transfer {
    async fn run(&mut self) -> Ended {
        loop {
            let stop = match self.attempt().await {
                Ok(done) => return Ended::Completed(done),
                Err(stop) => stop,
            };
            let wait = match stop {
                Stop::Cancelled => return Ended::Stopped(self.download.clone()),
                Stop::Fail(error) => return Ended::Failed(self.fail(error).await),
                Stop::Changed => {
                    self.restarts += 1;
                    if self.restarts > MAX_RESTARTS {
                        let error = failure::kept_changing(&self.download.url);
                        return Ended::Failed(self.fail(error).await);
                    }
                    info!(
                        id = self.download.id.0,
                        restarts = self.restarts,
                        "the file changed on the server; starting again from byte 0"
                    );
                    Duration::ZERO
                }
                Stop::Lost(wait) => wait,
                // The progress stays: the next session resumes it from the added address.
                Stop::Refresh => {
                    info!(
                        id = self.download.id.0,
                        "the redirected address was refused; asking the added address again"
                    );
                    continue;
                }
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.cancel.cancelled() => return Ended::Stopped(self.download.clone()),
            }
            match self.reset().await {
                Ok(()) => {}
                Err(Stop::Fail(error)) => return Ended::Failed(self.fail(error).await),
                Err(_) => return Ended::Stopped(self.download.clone()),
            }
        }
    }

    /// One session: begin, drive the connections, then finish or clean up.
    async fn attempt(&mut self) -> Result<Download, Stop> {
        let Some(Begun { session, first }) = self.begin().await? else {
            return self.finish_placed().await;
        };
        match self.drive(&session, first).await {
            Ok(()) => self.finish(&session).await,
            Err(stop) => {
                if matches!(stop, Stop::Cancelled | Stop::Fail(_) | Stop::Refresh)
                    && let Err(error) = self.checkpoint(&session).await
                {
                    warn!(id = session.id, ?error, "the last checkpoint failed");
                }
                if let Err(error) = session.part.close().await {
                    warn!(id = session.id, %error, "the part file did not close cleanly");
                }
                Err(stop)
            }
        }
    }

    /// A session to run, or `None` when the finished file is in place already.
    async fn begin(&mut self) -> Result<Option<Begun>, Stop> {
        let id = self.download.id.0;
        let store = Arc::clone(&self.shared.store);
        let rows = blocking(move || store.segments(id)).await?;
        // An empty file has no rows and no bytes; its stored first answer (Q16) shows it began.
        let empty = self.download.total_bytes == Some(0) && self.download.final_url.is_some();
        if !rows.is_empty() || self.download.received_bytes > 0 || empty {
            if self.placed(&rows).await? {
                return Ok(None);
            }
            // Without ranges, only a part file that holds every byte can be continued (P4).
            if (self.download.resumable || self.every_byte_stored(&rows))
                && let Some(begun) = self.resume(&rows).await?
            {
                return Ok(Some(begun));
            }
            // Progress that cannot be continued: start over.
            self.reset().await?;
        }
        self.fresh().await.map(Some)
    }

    /// Whether the part file was already renamed to the target when the app last stopped,
    /// before Q19 (a quit during the antivirus scan): every byte of a known size is stored as
    /// received, the part file is gone, and the target holds exactly that many bytes. A
    /// download of unknown size stores its size only at its last checkpoint, before the rename
    /// (N7), so a paused one never counts as placed. Only a part file known to be gone counts
    /// as gone (P7): one that cannot be looked at is left to the resume, which reports why.
    async fn placed(&self, rows: &[SegmentRow]) -> Result<bool, Stop> {
        if !self.every_byte_stored(rows) {
            return Ok(false);
        }
        let received = self.download.received_bytes;
        let (part, target) = (self.download.part_path(), self.download.target_path());
        Ok(blocking(move || {
            Ok::<_, EngineError>(
                matches!(part.try_exists(), Ok(false))
                    && fs::metadata(&target)
                        .is_ok_and(|meta| meta.is_file() && meta.len() == received),
            )
        })
        .await?)
    }

    /// Every byte of a known size is stored as received.
    fn every_byte_stored(&self, rows: &[SegmentRow]) -> bool {
        self.download.total_bytes.is_some_and(|total| {
            self.download.received_bytes == total
                && SegmentMap::from_rows(Some(total), self.download.resumable, rows)
                    .is_ok_and(|map| map.is_complete())
        })
    }

    /// The last two steps of T11 for a file that is in place already: the mark, then Q19.
    async fn finish_placed(&mut self) -> Result<Download, Stop> {
        info!(
            id = self.download.id.0,
            "the finished file is in place; completing it"
        );
        let source = self
            .download
            .final_url
            .clone()
            .unwrap_or_else(|| self.download.url.clone());
        // V9-1: the bytes were checked before the rename, but the scan that the quit cut short
        // may have changed them. They sit under their final name, so they get the mark anyway.
        // A mismatch leaves them there (N9): they are no longer what Sluice wrote, so they may
        // be someone else's, and the next start takes the next free name.
        let verified = finish::verify(&self.download, self.download.target_path()).await;
        finish::mark(
            self.download.target_path(),
            source,
            self.download.referrer.clone(),
        )
        .await?;
        verified?;
        let done = finish::complete(&self.shared, &self.download).await?;
        self.download = done.clone();
        Ok(done)
    }

    fn requester(&self) -> Requester {
        Requester::new(
            Arc::clone(&self.shared),
            self.download.user_agent.as_deref(),
            self.download.referrer.as_deref(),
        )
    }

    fn session(&self, parts: Parts) -> Arc<Session> {
        Arc::new(Session {
            shared: Arc::clone(&self.shared),
            requester: parts.requester,
            id: self.download.id.0,
            dir: PathBuf::from(&self.download.save_dir),
            host: host_key(&parts.url),
            redirected: Url::parse(&self.download.url).map_or(true, |added| added != parts.url),
            url: parts.url,
            validator: parts.validator,
            identity: Identity {
                total: parts.map.total(),
                ..parts.identity
            },
            resumable: parts.map.resumable(),
            part: parts.part,
            live: Arc::clone(&self.live),
            stop: self.cancel.child_token(),
            map: Mutex::new(parts.map),
            failures: Arc::clone(&self.failures),
            hold_until: Mutex::new(None),
            confirmed: AtomicBool::new(parts.confirmed),
            ended: AtomicBool::new(false),
            checkpoint_wanted: Notify::new(),
        })
    }

    /// Counts a failed attempt of the first request and waits before the next.
    async fn retry_wait(&self, failure: &Failure, tries: &mut u32) -> Result<(), Stop> {
        count(&self.failures, &self.shared.config, failure)?;
        let wait = wait_for(failure, *tries, &self.shared.config);
        *tries = tries.saturating_add(1);
        tokio::select! {
            () = tokio::time::sleep(wait) => Ok(()),
            () = self.cancel.cancelled() => Err(Stop::Cancelled),
        }
    }

    /// From byte 0: the opening request finds out the size, whether ranges work and the name.
    async fn fresh(&mut self) -> Result<Begun, Stop> {
        let config = self.shared.config.clone();
        let requester = self.requester();
        let start = Url::parse(&self.download.url)
            .map_err(|_| Stop::Fail(ErrorBody::invalid("url", "url is not a valid address")))?;
        let mut permit = None;
        let mut ranged = true;
        let mut tries = 0;
        let fetched = loop {
            let asked = Asked {
                from: 0,
                to: ranged.then_some(config.piece_min_bytes),
                first: true,
                known: Known::default(),
            };
            match requester
                .fetch(&start, asked, ranged, None, &mut permit, &self.cancel)
                .await
            {
                // Ranges cannot be trusted: one connection, the whole file without `Range`.
                Ok(fetched) if ranged && fetched.verdict == Verdict::NoRanges => ranged = false,
                Ok(fetched) => break fetched,
                Err(Attempt::Stop(stop)) => return Err(stop),
                Err(Attempt::Retry(failure)) => self.retry_wait(&failure, &mut tries).await?,
            }
        };
        let status = fetched.response.status().as_u16();
        // `end` bounds the opening body (R6).
        let (total, resumable, end) = match fetched.verdict {
            Verdict::Piece { from: 0, to, total } if ranged => (total, true, Some(to)),
            Verdict::Piece {
                from: 0,
                to,
                total: Some(total),
            } if to == total => (Some(total), false, Some(total)),
            Verdict::WholeBody { total } => (total, false, total),
            Verdict::Empty => (Some(0), false, Some(0)),
            _ => return Err(Stop::Fail(failure::status_error(status))),
        };
        let headers = fetched.response.headers();
        // Kept whole for the session, even a value too long to be stored.
        let identity = Identity {
            total,
            etag: text(headers, header::ETAG),
            last_modified: text(headers, header::LAST_MODIFIED),
            content_type: text(headers, header::CONTENT_TYPE),
        };
        let answer = FirstAnswer {
            final_url: Some(fetched.url.to_string()),
            total_bytes: total,
            resumable,
            etag: identity.etag.clone(),
            last_modified: identity.last_modified.clone(),
            content_type: identity.content_type.clone(),
        };
        let disposition = text(headers, header::CONTENT_DISPOSITION);
        let part = self.prepare(&fetched.url, disposition, total).await?;
        let map = SegmentMap::new(total, resumable);
        let store = Arc::clone(&self.shared.store);
        let (id, rows) = (self.download.id.0, map.to_rows());
        let recorded = blocking(move || store.record_first_answer(id, &answer, &rows)).await;
        match recorded {
            Ok(download) => {
                self.shared.emit(&download);
                self.download = download;
            }
            Err(error) => {
                // The part file was made for this answer (R3), so it goes with it (P3).
                let path = self.download.part_path();
                let _ = part.close().await;
                let removed = blocking(move || fs::remove_file(&path).map_err(EngineError::from));
                if let Err(remove_error) = removed.await {
                    warn!(error = %remove_error, "the part file of an answer that was not stored stays");
                }
                return Err(error.into());
            }
        }
        self.live.set(0, total);
        let session = self.session(Parts {
            requester,
            url: fetched.url,
            validator: if_range(identity.etag.as_deref(), identity.last_modified.as_deref()),
            identity,
            map,
            part,
            confirmed: resumable,
        });
        if total == Some(0) {
            return Ok(Begun {
                session,
                first: None,
            });
        }
        let claimed = {
            let mut map = session.map();
            let claim = map.claim(config.min_segment_bytes);
            if let Some(claim) = claim {
                // Marks the opening piece as in flight, so a split never cuts inside it.
                map.next_piece(claim.idx, config.piece_min_bytes);
            }
            claim
        };
        let (Some(claim), Some(permit)) = (claimed, permit) else {
            let _ = session.part.close().await;
            return Err(Stop::Fail(ErrorBody::internal(
                "Something went wrong inside Sluice",
            )));
        };
        Ok(Begun {
            first: Some(First {
                idx: claim.idx,
                permit,
                opening: Opening {
                    response: fetched.response,
                    from: 0,
                    to: end,
                },
            }),
            session,
        })
    }

    /// Before any byte is written: the server's name for a download nobody named (Q17),
    /// enough free space (R1), and a part file that is new (R3).
    async fn prepare(
        &mut self,
        final_url: &Url,
        disposition: Option<String>,
        total: Option<u64>,
    ) -> Result<PartFile, Stop> {
        let store = Arc::clone(&self.shared.store);
        let download = self.download.clone();
        let final_url = final_url.clone();
        let (download, part) = blocking(move || -> Result<(Download, PartFile), Stop> {
            let mut download = download;
            let id = download.id.0;
            let save_dir = download.save_dir.clone();
            let dir = PathBuf::from(&save_dir);
            let taken = |candidate: &str| store.target_taken_by_other(id, &save_dir, candidate);
            let rename = |name: &str| store.set_file_name(id, name);
            if let Some(name) =
                server_name(download.name_locked, disposition.as_deref(), &final_url)
                && name != download.file_name
                && let Some(renamed) = store_free_name(|| unique_name(&dir, &name, taken), rename)?
            {
                download = renamed;
            }
            if let Some(needed) = total.filter(|&needed| needed > 0) {
                match platform::free_space(&dir) {
                    Ok(free) if free < needed => {
                        return Err(Stop::Fail(failure::not_enough_space(&dir, needed, free)));
                    }
                    Ok(_) => {}
                    Err(error) => warn!(%error, "free space unknown; the download goes on"),
                }
            }
            loop {
                match PartFile::create(&download.part_path(), total) {
                    Ok(part) => return Ok((download, part)),
                    // Someone else's file: leave it and take the next free name.
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        download = store_free_name(
                            || unique_name(&dir, &download.file_name, taken),
                            rename,
                        )?
                        .ok_or_else(|| EngineError::TargetInUse(download.target_path()))?;
                    }
                    Err(error) => return Err(failure::disk(&dir, &error)),
                }
            }
        })
        .await?;
        self.download = download;
        Ok(part)
    }

    /// Continues from the last checkpoint. `None` when that cannot work (the part file is
    /// gone, or the saved map does not fit the file): the caller starts over.
    async fn resume(&mut self, rows: &[SegmentRow]) -> Result<Option<Begun>, Stop> {
        let config = self.shared.config.clone();
        let id = self.download.id.0;
        let total = self.download.total_bytes;
        let mut map = match SegmentMap::from_rows(total, true, rows) {
            Ok(map) => map,
            Err(error) => {
                warn!(id, %error, "the saved progress does not fit the file; starting over");
                return Ok(None);
            }
        };
        let path = self.download.part_path();
        let dir = PathBuf::from(&self.download.save_dir);
        let part =
            match blocking(move || Ok::<_, EngineError>(PartFile::open(&path, total))).await? {
                Ok(part) => part,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    warn!(id, "the part file is gone; starting over");
                    return Ok(None);
                }
                Err(error) => return Err(failure::disk(&dir, &error)),
            };
        self.live.set(map.received(), total);
        let requester = self.requester();
        let validator = if_range(
            self.download.etag.as_deref(),
            self.download.last_modified.as_deref(),
        );
        let identity = Identity {
            total,
            etag: self.download.etag.clone(),
            last_modified: self.download.last_modified.clone(),
            content_type: self.download.content_type.clone(),
        };
        // Requests begin again at `url`, so a signed redirect is a fresh one.
        let Ok(start) = Url::parse(&self.download.url) else {
            let _ = part.close().await;
            return Ok(None);
        };
        let piece = map.claim(config.min_segment_bytes).and_then(|claim| {
            map.next_piece(claim.idx, config.piece_min_bytes)
                .map(|(from, to)| (claim.idx, from, to))
        });
        let Some((idx, from, to)) = piece else {
            // Every byte is there already. The mark names the address they came from (P6).
            let url = self
                .download
                .final_url
                .as_deref()
                .and_then(|url| Url::parse(url).ok())
                .unwrap_or(start);
            let session = self.session(Parts {
                requester,
                url,
                validator,
                identity,
                map,
                part,
                confirmed: true,
            });
            return Ok(Some(Begun {
                session,
                first: None,
            }));
        };
        let mut permit = None;
        let mut tries = 0;
        let asked = Asked {
            from,
            to,
            first: false,
            known: identity.known(),
        };
        let opened = loop {
            let failure = match requester
                .fetch(
                    &start,
                    asked,
                    true,
                    validator.as_deref(),
                    &mut permit,
                    &self.cancel,
                )
                .await
            {
                Ok(fetched) => match fetched.verdict {
                    Verdict::Piece { from, to, .. } => break Ok((fetched, from, to)),
                    Verdict::Changed => break Err(Stop::Changed),
                    Verdict::Fatal(status) => break Err(Stop::Fail(failure::status_error(status))),
                    _ => Failure::status(fetched.response.status().as_u16(), None, false),
                },
                Err(Attempt::Stop(stop)) => break Err(stop),
                Err(Attempt::Retry(failure)) => failure,
            };
            if let Err(stop) = self.retry_wait(&failure, &mut tries).await {
                break Err(stop);
            }
        };
        let (fetched, from, to, permit) = match (opened, permit) {
            (Ok((fetched, from, to)), Some(permit)) => (fetched, from, to, permit),
            (Ok(_), None) => {
                let _ = part.close().await;
                return Err(Stop::Fail(ErrorBody::internal(
                    "Something went wrong inside Sluice",
                )));
            }
            (Err(stop), _) => {
                let _ = part.close().await;
                return Err(stop);
            }
        };
        let session = self.session(Parts {
            requester,
            url: fetched.url,
            validator,
            identity,
            map,
            part,
            confirmed: true,
        });
        Ok(Some(Begun {
            session,
            first: Some(First {
                idx,
                permit,
                opening: Opening {
                    response: fetched.response,
                    from,
                    to: Some(to),
                },
            }),
        }))
    }

    /// Runs the connections until every byte is in, or something stops the session; the
    /// connections have all ended when it returns.
    async fn drive(&mut self, session: &Arc<Session>, first: Option<First>) -> Result<(), Stop> {
        let mut workers = JoinSet::new();
        if let Some(First {
            idx,
            permit,
            opening,
        }) = first
        {
            workers.spawn(worker::work(
                Arc::clone(session),
                idx,
                permit,
                Some(opening),
            ));
        }
        let mut ramp = every(session.config().ramp_interval);
        let mut checkpoints = every(session.config().checkpoint_interval);
        let mut ramp_cap = 1u32;
        let result = loop {
            if session.finished() {
                break Ok(());
            }
            fill(session, &mut workers, ramp_cap);
            tokio::select! {
                () = session.stop.cancelled() => break Err(Stop::Cancelled),
                Some(joined) = workers.join_next() => match joined {
                    Ok(WorkerEnd::Done) => {}
                    // The server is busy: back to the connections still running.
                    Ok(WorkerEnd::SlowedDown) => ramp_cap = running(&workers).max(1),
                    Ok(WorkerEnd::Stop(stop)) => break Err(stop),
                    Err(error) => {
                        tracing::error!(%error, "a connection task failed");
                        break Err(Stop::Fail(ErrorBody::internal("Something went wrong inside Sluice")));
                    }
                },
                _ = ramp.tick() => {
                    if session.confirmed() && !session.held() {
                        ramp_cap = ramp_cap.saturating_mul(2);
                    }
                }
                _ = checkpoints.tick() => {
                    if let Err(stop) = self.checkpoint(session).await {
                        break Err(stop);
                    }
                }
                () = session.checkpoint_wanted.notified() => {
                    if let Err(stop) = self.checkpoint(session).await {
                        break Err(stop);
                    }
                }
            }
        };
        session.stop.cancel();
        while workers.join_next().await.is_some() {}
        result
    }

    /// Q9: the part file is synced before the rows that describe it are stored.
    async fn checkpoint(&mut self, session: &Session) -> Result<(), Stop> {
        let (rows, size) = {
            let map = session.map();
            (map.to_rows(), map.total())
        };
        session
            .part
            .sync()
            .await
            .map_err(|error| failure::disk(&session.dir, &error))?;
        let store = Arc::clone(&self.shared.store);
        let (id, attempts) = (session.id, session.attempts());
        let download = blocking(move || store.checkpoint(id, &rows, attempts, size)).await?;
        self.shared.emit(&download);
        self.download = download;
        Ok(())
    }

    /// T11: the last checkpoint, the checksum, the final name, the security mark, then Q19.
    async fn finish(&mut self, session: &Session) -> Result<Download, Stop> {
        // The body has ended. A download of unknown size stores its size with this last
        // checkpoint, before the rename, so a later start can tell the finished file from a
        // paused one (N7).
        session.map().close_open_ended();
        self.checkpoint(session).await?;
        session
            .part
            .close()
            .await
            .map_err(|error| failure::disk(&session.dir, &error))?;
        finish::verify(&self.download, self.download.part_path()).await?;
        self.download = finish::put_in_place(&self.shared, self.download.clone()).await?;
        finish::mark(
            self.download.target_path(),
            session.url.to_string(),
            self.download.referrer.clone(),
        )
        .await?;
        let done = finish::complete(&self.shared, &self.download).await?;
        self.download = done.clone();
        Ok(done)
    }

    /// Stores the failure; the row as it is afterwards.
    async fn fail(&mut self, error: ErrorBody) -> Download {
        let store = Arc::clone(&self.shared.store);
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
                warn!(id, "the download was no longer active when it failed");
                self.download.error = Some(error);
            }
            Err(store_error) => {
                tracing::error!(id, %store_error, "the failure could not be stored");
                self.download.status = DownloadStatus::Failed;
                self.download.error = Some(error);
            }
        }
        self.download.clone()
    }

    /// Back to byte 0: Q20, then the old part file goes.
    async fn reset(&mut self) -> Result<(), Stop> {
        let store = Arc::clone(&self.shared.store);
        let id = self.download.id.0;
        let part = self.download.part_path();
        let dir = PathBuf::from(&self.download.save_dir);
        let download = blocking(move || -> Result<Download, Stop> {
            let download = store.reset_progress(id)?;
            match fs::remove_file(&part) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(failure::disk(&dir, &error)),
            }
            Ok(download)
        })
        .await?;
        self.shared.emit(&download);
        self.download = download;
        self.live.set(0, None);
        Ok(())
    }
}

/// Starts connections up to the budget: the ramp, the download's and the host's caps, and
/// none while the server asked to wait.
fn fill(session: &Arc<Session>, workers: &mut JoinSet<WorkerEnd>, ramp_cap: u32) {
    if session.held() || session.ended() {
        return;
    }
    let config = session.config();
    loop {
        let running = running(workers);
        let slots = running.saturating_add(session.shared.hosts.free(&session.host));
        let budget = session
            .map()
            .budget(
                session.shared.max_connections(),
                slots,
                config.min_segment_bytes,
            )
            .min(ramp_cap);
        if running >= budget {
            return;
        }
        let Some(permit) = session.shared.hosts.try_acquire(&session.host) else {
            return;
        };
        let (claim, split) = {
            let mut map = session.map();
            let claim = map.claim(config.min_segment_bytes);
            (claim, map.take_split())
        };
        if split {
            session.want_checkpoint();
        }
        let Some(claim) = claim else {
            return;
        };
        workers.spawn(worker::work(Arc::clone(session), claim.idx, permit, None));
    }
}

fn running(workers: &JoinSet<WorkerEnd>) -> u32 {
    u32::try_from(workers.len()).unwrap_or(u32::MAX)
}

fn every(period: Duration) -> Interval {
    let mut interval = tokio::time::interval_at(Instant::now() + period, period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}

fn text(headers: &HeaderMap, name: HeaderName) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}
