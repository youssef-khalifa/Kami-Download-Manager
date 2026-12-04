//! Fetching a stream's parts (media-capture plan T9; API design, surface F, "Requests Sluice
//! sends for streams").
//!
//! A [`Fetcher`] makes one stream download's requests through the transfer engine's request
//! path: the same headers, host slots, redirect checks and retry rules. [`Fetcher::parts`]
//! fetches the parts the tracks are missing into a work folder, up to `max_connections` at once
//! for all tracks together (D2), and renews part addresses that expired (C8, E13).
//! [`Fetcher::document`] reads a manifest, and [`Fetcher::index`] the `sidx` box of a DASH
//! `SegmentBase` representation.
//!
//! A part streams into its `.tmp` file in the work folder and becomes its `.seg` file once it
//! is complete. A failed attempt fetches the whole part again (W32).

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use sluice_protocol::{ErrorBody, ErrorCode};
use tokio::io::AsyncWriteExt;
use tokio::task::{JoinError, JoinSet};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};
use url::Url;

use super::workdir::{Track, WorkDir};
use super::{ByteRange, Part, sidx, unsupported};
use crate::transfer::failure::{self, Attempt, Failure, Stop};
use crate::transfer::fetch::Requester;
use crate::transfer::request::{Answer, ContentRange, Step, parse_content_range, retry_after};
use crate::transfer::{Live, Shared};

/// Why a fetch ended before every part was complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Halt {
    /// Pause, remove or shutdown.
    Cancelled,
    /// The download fails with this error.
    Failed(ErrorBody),
    /// The renewed addresses describe another stream, with other tracks or other part counts
    /// (E14). The caller starts the stream over.
    Changed,
}

/// One track's parts, and the ones still to fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackParts {
    pub track: Track,
    pub parts: Vec<Part>,
    /// The indexes in `parts` of the parts not yet complete, in any order.
    pub missing: Vec<u32>,
}

/// Renews the part addresses of a running download (C8): reads the manifests again and
/// chooses the same tracks. The answer lists each track's parts in the order of the tracks
/// given to [`Fetcher::parts`]; other tracks are [`Halt::Changed`]. The fetcher compares the
/// part counts itself.
pub trait Refresh: Send + Sync {
    fn refresh(&self) -> impl Future<Output = Result<Vec<Vec<Part>>, Halt>> + Send;
}

/// A manifest, as a running download reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub body: Vec<u8>,
    /// The address that answered, after redirects: the base of the addresses inside.
    pub url: Url,
}

/// The requests of one stream download.
#[derive(Debug, Clone)]
pub struct Fetcher {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    shared: Arc<Shared>,
    requester: Requester,
    live: Arc<Live>,
    cancel: CancellationToken,
    /// The failed attempts in a row of the last fetch, for the checkpoints.
    failures: AtomicU32,
}

impl Fetcher {
    /// Requests carry `user_agent`, else Sluice's own, and the `Referer` that `referrer` gives
    /// (F, "Headers"). The bytes of parts count in `live` as they arrive, and `cancel` ends
    /// everything.
    pub fn new(
        shared: Arc<Shared>,
        user_agent: Option<&str>,
        referrer: Option<&str>,
        live: Arc<Live>,
        cancel: CancellationToken,
    ) -> Fetcher {
        let requester = Requester::new(Arc::clone(&shared), user_agent, referrer);
        Fetcher {
            inner: Arc::new(Inner {
                shared,
                requester,
                live,
                cancel,
                failures: AtomicU32::new(0),
            }),
        }
    }

    /// Fetches the missing parts of `tracks` into `work` until all are complete, the download
    /// fails, the stream changed or the cancel came. `on_part` hears of each part once it is
    /// complete: its track, index and size. Nothing of the fetch runs once this returns.
    pub async fn parts<R: Refresh>(
        &self,
        work: &WorkDir,
        tracks: Vec<TrackParts>,
        refresh: &R,
        on_part: impl FnMut(Track, u32, u64) + Send,
    ) -> Result<(), Halt> {
        let mut round = Round::new(&self.inner, work.clone(), tracks, on_part)?;
        let ended = round.run(refresh).await;
        round.stop.cancel();
        while round.running.join_next().await.is_some() {}
        ended
    }

    /// Failed attempts in a row, with no part completed, in the fetch running now or the last
    /// one (Q25 stores them).
    pub fn failures(&self) -> u32 {
        self.inner.failures.load(Ordering::Relaxed)
    }

    /// Reads the manifest at `url` under the parts' rules (F, "Retries and limits"): the same
    /// headers and host slots, checked redirects, and temporary failures retried until there
    /// are ten in a row. A body over `max_bytes` is `unsupported_stream`.
    pub async fn document(&self, url: &Url, max_bytes: u64) -> Result<Document, Halt> {
        self.read(url, None, max_bytes).await
    }

    /// Reads `range` of `url` under the same rules: the `indexRange` of a DASH `SegmentBase`
    /// representation, which holds its `sidx` box (D1). A range longer than `max_bytes` is not
    /// asked for. A server that ignores the range fails the download (E10).
    pub async fn index(
        &self,
        url: &Url,
        range: ByteRange,
        max_bytes: u64,
    ) -> Result<Vec<u8>, Halt> {
        let length = (range.last - range.first).checked_add(1);
        if range.last < range.first || length.is_none_or(|length| length > max_bytes) {
            return Err(Halt::Failed(sidx::unreadable()));
        }
        Ok(self.read(url, Some(range), max_bytes).await?.body)
    }

    async fn read(
        &self,
        url: &Url,
        range: Option<ByteRange>,
        max_bytes: u64,
    ) -> Result<Document, Halt> {
        let inner = &self.inner;
        let config = inner.shared.config();
        let mut failures = 0u32;
        loop {
            let failure = match read_document(inner, url, range, max_bytes).await {
                Ok(document) => return Ok(document),
                Err(Miss::Retry(failure)) => failure,
                // A manifest has no fresher address to ask for.
                Err(Miss::Expired(status)) => {
                    return Err(Halt::Failed(failure::status_error(status)));
                }
                Err(Miss::Fail(error)) => return Err(Halt::Failed(error)),
                Err(Miss::Cancelled) => return Err(Halt::Cancelled),
            };
            let tries = failures;
            failures = failures.saturating_add(1);
            if failures >= config.max_failures {
                return Err(Halt::Failed(failure.last(failures)));
            }
            tokio::select! {
                () = tokio::time::sleep(failure.wait(tries, config)) => {}
                () = inner.cancel.cancelled() => return Err(Halt::Cancelled),
            }
        }
    }
}

/// A part: its track's place among the tracks of the fetch, and its index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Slot {
    track: usize,
    index: u32,
}

/// A part to start, after a wait.
#[derive(Debug, Clone, Copy)]
struct Waiting {
    slot: Slot,
    wait: Duration,
}

/// Why an attempt brought no part or manifest.
#[derive(Debug)]
enum Miss {
    /// Worth another attempt.
    Retry(Failure),
    /// A 401, 403 or 410: the address may have expired (C8).
    Expired(u16),
    /// The download fails with this error.
    Fail(ErrorBody),
    Cancelled,
}

impl From<Attempt> for Miss {
    fn from(attempt: Attempt) -> Self {
        match attempt {
            Attempt::Retry(failure) => Miss::Retry(failure),
            Attempt::Stop(Stop::Fail(error)) => Miss::Fail(error),
            Attempt::Stop(Stop::Cancelled) => Miss::Cancelled,
            // A request stops only when cancelled or failed; the other stops are a file's.
            Attempt::Stop(other) => {
                error!(?other, "a stream request stopped the way only files do");
                Miss::Fail(internal())
            }
        }
    }
}

fn internal() -> ErrorBody {
    ErrorBody::internal("Something went wrong inside Sluice")
}

/// What ended the coordinator's wait.
enum Event {
    Ended(Result<(Slot, Result<u64, Miss>), JoinError>),
    HoldOver,
    Cancelled,
}

/// One call of [`Fetcher::parts`]: the parts waiting, the attempts running, and the counts
/// that decide when the download fails.
struct Round<'a, F> {
    inner: &'a Arc<Inner>,
    work: WorkDir,
    tracks: Vec<Track>,
    parts: Vec<Vec<Part>>,
    queue: VecDeque<Waiting>,
    running: JoinSet<(Slot, Result<u64, Miss>)>,
    /// Failed attempts at each part so far, which set its back-off.
    tries: HashMap<Slot, u32>,
    /// Failed attempts in a row with no part completed.
    failures: u32,
    /// No renewal since the last completed part, or since the start (E13).
    may_renew: bool,
    /// A part's address expired: nothing starts until the running attempts end and the
    /// addresses are renewed.
    renewing: bool,
    /// Nothing starts before this (B8).
    held_until: Option<Instant>,
    /// Ends the attempts: the fetcher's cancel, or the end of the round.
    stop: CancellationToken,
    on_part: F,
}

impl<'a, F: FnMut(Track, u32, u64)> Round<'a, F> {
    fn new(
        inner: &'a Arc<Inner>,
        work: WorkDir,
        given: Vec<TrackParts>,
        on_part: F,
    ) -> Result<Self, Halt> {
        let mut tracks = Vec::with_capacity(given.len());
        let mut parts = Vec::with_capacity(given.len());
        let mut missing = Vec::new();
        for (place, track) in given.into_iter().enumerate() {
            for index in track.missing {
                if !usize::try_from(index).is_ok_and(|index| index < track.parts.len()) {
                    error!(
                        index,
                        parts = track.parts.len(),
                        "a stream asked for a part its track does not have"
                    );
                    return Err(Halt::Failed(internal()));
                }
                missing.push(Slot {
                    track: place,
                    index,
                });
            }
            tracks.push(track.track);
            parts.push(track.parts);
        }
        // The tracks advance together: part 0 of each, then part 1 of each, and so on.
        missing.sort_by_key(|slot| (slot.index, slot.track));
        missing.dedup();
        let queue = missing
            .into_iter()
            .map(|slot| Waiting {
                slot,
                wait: Duration::ZERO,
            })
            .collect();
        inner.failures.store(0, Ordering::Relaxed);
        Ok(Round {
            inner,
            work,
            tracks,
            parts,
            queue,
            running: JoinSet::new(),
            tries: HashMap::new(),
            failures: 0,
            may_renew: true,
            renewing: false,
            held_until: None,
            stop: inner.cancel.child_token(),
            on_part,
        })
    }

    async fn run<R: Refresh>(&mut self, refresh: &R) -> Result<(), Halt> {
        loop {
            if !self.renewing && !self.held() {
                self.start_more();
            }
            if self.running.is_empty() {
                if self.renewing {
                    self.renew(refresh).await?;
                    continue;
                }
                if self.queue.is_empty() {
                    return Ok(());
                }
                // Parts wait while nothing runs: only a hold does that.
                let until = self.held_until.unwrap_or_else(Instant::now);
                tokio::select! {
                    () = tokio::time::sleep_until(until) => {}
                    () = self.stop.cancelled() => return Err(Halt::Cancelled),
                }
                continue;
            }
            let hold_ends = self
                .held_until
                .filter(|_| !self.renewing && !self.queue.is_empty());
            let event = tokio::select! {
                Some(ended) = self.running.join_next() => Event::Ended(ended),
                () = until(hold_ends) => Event::HoldOver,
                () = self.stop.cancelled() => Event::Cancelled,
            };
            match event {
                Event::Ended(Ok((slot, fetched))) => self.settle(slot, fetched)?,
                Event::Ended(Err(error)) => {
                    error!(%error, "a stream part's task failed");
                    return Err(Halt::Failed(internal()));
                }
                Event::HoldOver => {}
                Event::Cancelled => return Err(Halt::Cancelled),
            }
        }
    }

    /// Starts waiting parts while fewer than `max_connections` attempts run (D2).
    fn start_more(&mut self) {
        let limit = usize::try_from(self.inner.shared.max_connections()).unwrap_or(usize::MAX);
        while self.running.len() < limit {
            let Some(Waiting { slot, wait }) = self.queue.pop_front() else {
                break;
            };
            let track = self.tracks[slot.track];
            let part = self.parts[slot.track][slot.index as usize].clone();
            self.running.spawn(attempt(
                Arc::clone(self.inner),
                self.work.clone(),
                track,
                slot,
                part,
                wait,
                self.stop.clone(),
            ));
        }
    }

    /// What a finished attempt means for the round.
    fn settle(&mut self, slot: Slot, fetched: Result<u64, Miss>) -> Result<(), Halt> {
        let miss = match fetched {
            Ok(bytes) => {
                self.failures = 0;
                self.inner.failures.store(0, Ordering::Relaxed);
                self.may_renew = true;
                self.tries.remove(&slot);
                (self.on_part)(self.tracks[slot.track], slot.index, bytes);
                return Ok(());
            }
            Err(miss) => miss,
        };
        match miss {
            Miss::Retry(failure) => {
                self.count(&failure)?;
                let inner = self.inner;
                let config = inner.shared.config();
                let wait = if failure.slow_down {
                    // B8: every part waits, longer as the failures add up.
                    self.hold(failure.wait(self.failures, config));
                    Duration::ZERO
                } else {
                    let tries = self.tries.entry(slot).or_default();
                    let wait = failure.wait(*tries, config);
                    *tries = tries.saturating_add(1);
                    wait
                };
                self.queue.push_front(Waiting { slot, wait });
            }
            Miss::Expired(status) => {
                // Parts that expire while a renewal waits share it.
                if !self.renewing {
                    if !self.may_renew {
                        return Err(Halt::Failed(failure::status_error(status)));
                    }
                    self.count(&Failure::status(status, None, false))?;
                    self.renewing = true;
                }
                self.queue.push_front(Waiting {
                    slot,
                    wait: Duration::ZERO,
                });
            }
            Miss::Fail(error) => return Err(Halt::Failed(error)),
            Miss::Cancelled => return Err(Halt::Cancelled),
        }
        Ok(())
    }

    /// Counts a failed attempt. Ten in a row with no part completed fail the download, with
    /// the last failure's code.
    fn count(&mut self, failure: &Failure) -> Result<(), Halt> {
        self.failures = self.failures.saturating_add(1);
        self.inner.failures.store(self.failures, Ordering::Relaxed);
        if self.failures >= self.inner.shared.config().max_failures {
            Err(Halt::Failed(failure.last(self.failures)))
        } else {
            Ok(())
        }
    }

    fn hold(&mut self, wait: Duration) {
        let until = Instant::now() + wait;
        if self.held_until.is_none_or(|held| held < until) {
            self.held_until = Some(until);
        }
    }

    /// True while a hold lasts; a hold that is over is forgotten.
    fn held(&mut self) -> bool {
        match self.held_until {
            Some(until) if Instant::now() < until => true,
            _ => {
                self.held_until = None;
                false
            }
        }
    }

    /// C8, E13: with nothing running, reads the manifests again and takes the new addresses.
    async fn renew<R: Refresh>(&mut self, refresh: &R) -> Result<(), Halt> {
        self.renewing = false;
        self.may_renew = false;
        let fresh = tokio::select! {
            fresh = refresh.refresh() => fresh,
            () = self.stop.cancelled() => Err(Halt::Cancelled),
        }?;
        let same = fresh.len() == self.parts.len()
            && fresh
                .iter()
                .zip(&self.parts)
                .all(|(fresh, parts)| fresh.len() == parts.len());
        if !same {
            info!("the stream's renewed playlist lists other parts, so the stream changed");
            return Err(Halt::Changed);
        }
        info!("the stream's part addresses were renewed");
        self.parts = fresh;
        Ok(())
    }
}

/// Sleeps until `at`, or for ever without one.
async fn until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// One attempt at one part, as a task of its own, after `wait`. When it brings no part, the
/// bytes it added to `Live` go again: the part is fetched again from its start (W32), or not
/// at all.
async fn attempt(
    inner: Arc<Inner>,
    work: WorkDir,
    track: Track,
    slot: Slot,
    part: Part,
    wait: Duration,
    stop: CancellationToken,
) -> (Slot, Result<u64, Miss>) {
    if !wait.is_zero() {
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = stop.cancelled() => return (slot, Err(Miss::Cancelled)),
        }
    }
    let mut added = 0;
    let fetched = fetch_part(&inner, &work, track, slot.index, &part, &stop, &mut added).await;
    if fetched.is_err() {
        inner.live.remove(added);
    }
    (slot, fetched)
}

/// Fetches part `index` of `track` into its `.tmp` file in `work` and commits it as its `.seg`
/// file. Returns its size.
async fn fetch_part(
    inner: &Inner,
    work: &WorkDir,
    track: Track,
    index: u32,
    part: &Part,
    stop: &CancellationToken,
    added: &mut u64,
) -> Result<u64, Miss> {
    let range = part
        .range
        .map(|range| format!("bytes={}-{}", range.first, range.last));
    let cap = inner.shared.config().retry_after_cap;
    let mut permit = None;
    let sent = inner
        .requester
        .send(
            &part.url,
            range.as_deref(),
            None,
            &mut permit,
            stop,
            |answer| classify_part(part.range, answer, SystemTime::now(), cap),
        )
        .await?;
    let length = sent.verdict.body()?;
    let disk = |error: io::Error| Miss::Fail(failure::disk_error(work.root(), &error));
    let mut file = tokio::fs::File::create(work.part_tmp(track, index))
        .await
        .map_err(disk)?;
    let mut sink = Sink::Part {
        file: &mut file,
        live: &inner.live,
        added,
        dir: work.root(),
    };
    let received = receive(inner, sent.response, Limit::Part(length), &mut sink, stop).await?;
    // Every byte is written and the file closed before the rename commits the part.
    file.flush().await.map_err(disk)?;
    drop(file);
    let work = work.clone();
    match tokio::task::spawn_blocking(move || work.commit_part(track, index)).await {
        Ok(committed) => committed.map_err(disk)?,
        Err(error) => {
            error!(%error, "committing a stream part failed inside Sluice");
            return Err(Miss::Fail(internal()));
        }
    }
    Ok(received)
}

/// Reads one manifest, or `range` of a file: one attempt, with its redirects.
async fn read_document(
    inner: &Inner,
    url: &Url,
    range: Option<ByteRange>,
    max_bytes: u64,
) -> Result<Document, Miss> {
    let cap = inner.shared.config().retry_after_cap;
    let asked = range.map(|range| format!("bytes={}-{}", range.first, range.last));
    let mut permit = None;
    let sent = inner
        .requester
        .send(
            url,
            asked.as_deref(),
            None,
            &mut permit,
            &inner.cancel,
            |answer| classify_part(range, answer, SystemTime::now(), cap),
        )
        .await?;
    let length = sent.verdict.body()?;
    let limit = match range {
        // Exactly the bytes asked for, which the caller has bounded.
        Some(_) => Limit::Part(length),
        None if length.is_some_and(|length| length > max_bytes) => {
            return Err(Miss::Fail(too_large(max_bytes)));
        }
        None => Limit::Document { max_bytes, length },
    };
    let mut body = Vec::new();
    receive(
        inner,
        sent.response,
        limit,
        &mut Sink::Memory(&mut body),
        &inner.cancel,
    )
    .await?;
    Ok(Document {
        body,
        url: sent.url,
    })
}

/// How long a body may be.
#[derive(Debug, Clone, Copy)]
enum Limit {
    /// A part: exactly this many bytes when the answer says (R6), else to the end of the body.
    Part(Option<u64>),
    /// A manifest: at most `max_bytes`, and `length` when the answer says.
    Document { max_bytes: u64, length: Option<u64> },
}

impl Limit {
    /// Bytes past this fail the download, and are never written.
    fn most(self) -> u64 {
        match self {
            Limit::Part(length) => length.unwrap_or(u64::MAX),
            Limit::Document { max_bytes, .. } => max_bytes,
        }
    }

    /// Fewer bytes than this mean the body was cut short.
    fn expected(self) -> Option<u64> {
        match self {
            Limit::Part(length) | Limit::Document { length, .. } => length,
        }
    }

    fn exceeded(self) -> ErrorBody {
        match self {
            Limit::Part(_) => failure::overrun(),
            Limit::Document { max_bytes, .. } => too_large(max_bytes),
        }
    }
}

/// Where a body goes.
enum Sink<'a> {
    /// A part's `.tmp` file. The bytes count in `Live` once written, and in `added` for the
    /// attempt that brought them.
    Part {
        file: &'a mut tokio::fs::File,
        live: &'a Live,
        added: &'a mut u64,
        /// The work folder, which a disk error names.
        dir: &'a Path,
    },
    /// A manifest, whole in memory.
    Memory(&'a mut Vec<u8>),
}

impl Sink<'_> {
    async fn put(&mut self, bytes: &[u8]) -> Result<(), Miss> {
        match self {
            Sink::Part {
                file,
                live,
                added,
                dir,
            } => {
                file.write_all(bytes)
                    .await
                    .map_err(|error| Miss::Fail(failure::disk_error(dir, &error)))?;
                let count = bytes.len() as u64;
                live.add(count);
                **added += count;
            }
            Sink::Memory(body) => body.extend_from_slice(bytes),
        }
        Ok(())
    }
}

/// Reads a body into `sink`, drawing on the speed limit as the bytes arrive. Bytes past the
/// limit fail the download and are never written (R6). A stall (under `stall_min_bytes` in a
/// `stall_window`), a broken connection or a body cut short is worth another attempt.
/// Returns the bytes read.
async fn receive(
    inner: &Inner,
    mut response: reqwest::Response,
    limit: Limit,
    sink: &mut Sink<'_>,
    stop: &CancellationToken,
) -> Result<u64, Miss> {
    let config = inner.shared.config();
    let url = response.url().clone();
    let most = limit.most();
    let mut position = 0u64;
    let mut window_end = Instant::now() + config.stall_window;
    let mut window_bytes = 0;
    loop {
        let next = tokio::select! {
            next = response.chunk() => next,
            () = tokio::time::sleep_until(window_end) => {
                if window_bytes < config.stall_min_bytes {
                    return Err(Miss::Retry(Failure::network(&url, "the connection stalled")));
                }
                window_end = Instant::now() + config.stall_window;
                window_bytes = 0;
                continue;
            }
            () = stop.cancelled() => return Err(Miss::Cancelled),
        };
        let chunk = match next {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(error) => {
                return Err(Miss::Retry(Failure::network(
                    &url,
                    failure::describe(&error),
                )));
            }
        };
        let room = most - position;
        let take = usize::try_from(room).unwrap_or(usize::MAX).min(chunk.len());
        if take > 0 {
            // Time held back by the speed limit or the disk is not a stall.
            let held_since = Instant::now();
            tokio::select! {
                () = inner.shared.speed().acquire(take as u64) => {}
                () = stop.cancelled() => return Err(Miss::Cancelled),
            }
            sink.put(&chunk[..take]).await?;
            position += take as u64;
            window_bytes += take as u64;
            window_end += held_since.elapsed();
        }
        if take < chunk.len() {
            return Err(Miss::Fail(limit.exceeded()));
        }
    }
    if limit.expected().is_some_and(|expected| position < expected) {
        return Err(Miss::Retry(Failure::network(&url, "the connection broke")));
    }
    Ok(position)
}

/// What an answer to a part's request holds, once redirects and retries are dealt with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PartAnswer {
    /// The body is the part: `length` bytes, when the answer says.
    Body { length: Option<u64> },
    /// A 401, 403 or 410: the address may have expired (C8).
    Expired(u16),
    /// A 200 to a ranged part (E10).
    IgnoresRanges,
    /// The download fails with `http_status`.
    Fatal(u16),
}

impl PartAnswer {
    /// The announced length of a body worth reading, or why there is none.
    fn body(self) -> Result<Option<u64>, Miss> {
        match self {
            PartAnswer::Body { length } => Ok(length),
            PartAnswer::Expired(status) => Err(Miss::Expired(status)),
            PartAnswer::IgnoresRanges => Err(Miss::Fail(ignores_ranges())),
            PartAnswer::Fatal(status) => Err(Miss::Fail(failure::status_error(status))),
        }
    }
}

/// What an answer to a part's request means (F, "Answers"). `range` is what the request asked
/// for; `now` and `retry_cap` read `Retry-After`. A manifest is read under the same rules,
/// without a range.
pub(crate) fn classify_part(
    range: Option<ByteRange>,
    answer: &Answer<'_>,
    now: SystemTime,
    retry_cap: Duration,
) -> Step<PartAnswer> {
    let after = || {
        answer
            .retry_after
            .and_then(|value| retry_after(value, now, retry_cap))
    };
    let retry = Step::Retry {
        after: None,
        slow_down: false,
    };
    match (answer.status, range) {
        (200, None) => Step::Answer(PartAnswer::Body {
            length: answer.content_length,
        }),
        // E10: every part would be the whole file.
        (200, Some(_)) => Step::Answer(PartAnswer::IgnoresRanges),
        (206, Some(asked)) => match answer.content_range.and_then(parse_content_range) {
            Some(ContentRange::Range { first, last, .. })
                if first == asked.first && last == asked.last =>
            {
                match (last - first).checked_add(1) {
                    Some(length) => Step::Answer(PartAnswer::Body {
                        length: Some(length),
                    }),
                    None => retry,
                }
            }
            _ => retry,
        },
        // A range nobody asked for.
        (206, None) => retry,
        (301 | 302 | 303 | 307 | 308, _) => match answer.location {
            Some(location) => Step::Redirect(location.to_owned()),
            None => Step::Answer(PartAnswer::Fatal(answer.status)),
        },
        (401 | 403 | 410, _) => Step::Answer(PartAnswer::Expired(answer.status)),
        (408 | 500 | 502 | 504, _) => Step::Retry {
            after: after(),
            slow_down: false,
        },
        (429 | 503, _) => Step::Retry {
            after: after(),
            slow_down: true,
        },
        (status, _) => Step::Answer(PartAnswer::Fatal(status)),
    }
}

/// E10.
fn ignores_ranges() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::HttpStatus,
        "The server ignores byte ranges, which this stream needs",
    )
}

/// A manifest longer than `max_bytes` (C18).
pub(crate) fn too_large(max_bytes: u64) -> ErrorBody {
    unsupported(format!(
        "The playlist is larger than {}",
        size_limit(max_bytes)
    ))
}

/// `16 MiB`, `64 KiB` or `1500 bytes`: the largest unit the limit is a whole number of.
fn size_limit(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MiB", bytes / MIB)
    } else if bytes >= KIB && bytes.is_multiple_of(KIB) {
        format!("{} KiB", bytes / KIB)
    } else {
        format!("{bytes} bytes")
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;
    use crate::transfer::request::{Answer, Step};

    const CAP: Duration = Duration::from_secs(600);
    const RANGE: ByteRange = ByteRange {
        first: 1000,
        last: 1999,
    };
    const RETRY: Step<PartAnswer> = Step::Retry {
        after: None,
        slow_down: false,
    };

    fn answer(status: u16) -> Answer<'static> {
        Answer {
            status,
            content_range: None,
            content_length: None,
            location: None,
            retry_after: None,
            etag: None,
            last_modified: None,
            content_type: None,
        }
    }

    fn classify(range: Option<ByteRange>, answer: &Answer<'_>) -> Step<PartAnswer> {
        classify_part(range, answer, SystemTime::now(), CAP)
    }

    #[test]
    fn a_200_to_a_part_without_a_range_is_the_part() {
        let announced = Answer {
            content_length: Some(4096),
            ..answer(200)
        };
        assert_eq!(
            classify(None, &announced),
            Step::Answer(PartAnswer::Body { length: Some(4096) })
        );
        assert_eq!(
            classify(None, &answer(200)),
            Step::Answer(PartAnswer::Body { length: None })
        );
    }

    /// Any total, `*` included: only the range has to be the one asked for.
    #[test]
    fn a_206_with_exactly_the_range_asked_is_the_part() {
        for content_range in ["bytes 1000-1999/5000", "bytes 1000-1999/*"] {
            let piece = Answer {
                content_range: Some(content_range),
                ..answer(206)
            };
            assert_eq!(
                classify(Some(RANGE), &piece),
                Step::Answer(PartAnswer::Body { length: Some(1000) }),
                "{content_range}"
            );
        }
    }

    #[test]
    fn a_206_with_another_range_is_retried() {
        for content_range in [
            "bytes 1001-2000/5000",
            "bytes 1000-1998/5000",
            "bytes 1000-2000/5000",
            "bytes 0-999/5000",
            "bytes 1000-1999/1500",
            "bytes */5000",
            "items 1000-1999/5000",
        ] {
            let other = Answer {
                content_range: Some(content_range),
                ..answer(206)
            };
            assert_eq!(classify(Some(RANGE), &other), RETRY, "{content_range}");
        }
        assert_eq!(
            classify(Some(RANGE), &answer(206)),
            RETRY,
            "no Content-Range"
        );
        let unasked = Answer {
            content_range: Some("bytes 0-99/100"),
            ..answer(206)
        };
        assert_eq!(classify(None, &unasked), RETRY, "a range nobody asked for");
    }

    /// E10.
    #[test]
    fn a_200_to_a_ranged_part_means_the_server_ignores_ranges() {
        let whole = Answer {
            content_length: Some(5000),
            ..answer(200)
        };
        assert_eq!(
            classify(Some(RANGE), &whole),
            Step::Answer(PartAnswer::IgnoresRanges)
        );
    }

    /// C8, E13.
    #[test]
    fn a_401_403_or_410_may_be_an_address_that_expired() {
        for status in [401, 403, 410] {
            for range in [None, Some(RANGE)] {
                assert_eq!(
                    classify(range, &answer(status)),
                    Step::Answer(PartAnswer::Expired(status)),
                    "{status} {range:?}"
                );
            }
        }
    }

    #[test]
    fn temporary_statuses_are_retried_and_busy_ones_slow_down() {
        for status in [408, 500, 502, 504] {
            assert_eq!(classify(None, &answer(status)), RETRY, "{status}");
        }
        for status in [429, 503] {
            assert_eq!(
                classify(Some(RANGE), &answer(status)),
                Step::Retry {
                    after: None,
                    slow_down: true
                },
                "{status}"
            );
        }
        let busy = Answer {
            retry_after: Some("2"),
            ..answer(503)
        };
        assert_eq!(
            classify(None, &busy),
            Step::Retry {
                after: Some(Duration::from_secs(2)),
                slow_down: true
            }
        );
        let a_day = Answer {
            retry_after: Some("86400"),
            ..answer(429)
        };
        assert_eq!(
            classify(None, &a_day),
            Step::Retry {
                after: Some(CAP),
                slow_down: true
            },
            "at most the cap"
        );
    }

    #[test]
    fn redirects_are_followed_and_other_answers_fail() {
        for status in [301, 302, 303, 307, 308] {
            let moved = Answer {
                location: Some("/cdn/0.ts"),
                ..answer(status)
            };
            assert_eq!(
                classify(Some(RANGE), &moved),
                Step::Redirect("/cdn/0.ts".into()),
                "{status}"
            );
        }
        assert_eq!(
            classify(None, &answer(302)),
            Step::Answer(PartAnswer::Fatal(302)),
            "a redirect without Location"
        );
        for status in [201, 204, 300, 304, 400, 404, 416, 501, 505] {
            for range in [None, Some(RANGE)] {
                assert_eq!(
                    classify(range, &answer(status)),
                    Step::Answer(PartAnswer::Fatal(status)),
                    "{status} {range:?}"
                );
            }
        }
    }

    #[test]
    fn limits_read_in_the_largest_whole_unit() {
        assert_eq!(size_limit(16 * 1024 * 1024), "16 MiB");
        assert_eq!(size_limit(1024), "1 KiB");
        assert_eq!(size_limit(1500), "1500 bytes");
        assert_eq!(
            too_large(16 * 1024 * 1024).message,
            "The playlist is larger than 16 MiB"
        );
    }
}
