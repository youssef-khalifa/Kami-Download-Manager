//! One connection of a transfer (plan T10): it asks for piece after piece of its segment,
//! takes over another range when its own is done, and streams each body into the part file
//! without going past the range it asked for (R6).

use std::sync::Arc;

use tokio::time::Instant;

use super::failure::{self, Attempt, Failure, Stop};
use super::request::{Asked, Verdict, piece_size};
use super::session::{Session, wait_for};
use crate::limits::HostPermit;

/// An answer whose body has not been read yet, for the connection that continues with it.
#[derive(Debug)]
pub(crate) struct Opening {
    pub(crate) response: reqwest::Response,
    pub(crate) from: u64,
    /// End of the bytes the answer carries (exclusive); `None` when the size is unknown.
    pub(crate) to: Option<u64>,
}

#[derive(Debug)]
pub(crate) enum WorkerEnd {
    /// Nothing is left for this connection.
    Done,
    /// The server asked for fewer connections (429 or 503).
    SlowedDown,
    /// The transfer cannot go on.
    Stop(Stop),
}

/// Fills segment `idx` on the host slot `permit`, starting with `opening` when it has one.
pub(crate) async fn work(
    session: Arc<Session>,
    idx: u32,
    permit: HostPermit,
    opening: Option<Opening>,
) -> WorkerEnd {
    let mut worker = Worker {
        session,
        idx,
        permit: Some(permit),
        speed: 0,
        tries: 0,
    };
    let end = worker.run(opening).await;
    worker.session.map().release(worker.idx);
    end
}

struct Worker {
    session: Arc<Session>,
    idx: u32,
    permit: Option<HostPermit>,
    /// Bytes per second over the last piece, which sizes the next one.
    speed: u64,
    /// Failed attempts at the current piece.
    tries: u32,
}

impl Worker {
    async fn run(&mut self, opening: Option<Opening>) -> WorkerEnd {
        if let Some(Opening { response, from, to }) = opening {
            let received = self.receive(response, from, to).await;
            if let Some(end) = self.settle(received).await {
                return end;
            }
        }
        loop {
            if self.session.stop.is_cancelled() || self.session.ended() {
                return WorkerEnd::Done;
            }
            let Some((from, to)) = self.next_piece() else {
                return WorkerEnd::Done;
            };
            let received = self.piece(from, to).await;
            if let Some(end) = self.settle(received).await {
                return end;
            }
        }
    }

    /// The next range to ask for: more of this segment, else a range taken over from another.
    fn next_piece(&mut self) -> Option<(u64, Option<u64>)> {
        let config = self.session.config();
        let size = piece_size(
            self.speed,
            config.piece_target,
            config.piece_min_bytes,
            config.piece_max_bytes,
        );
        let mut map = self.session.map();
        if let Some(piece) = map.next_piece(self.idx, size) {
            return Some(piece);
        }
        map.release(self.idx);
        let claim = map.claim(config.min_segment_bytes);
        if map.take_split() {
            self.session.want_checkpoint();
        }
        let claim = claim?;
        self.idx = claim.idx;
        self.tries = 0;
        map.next_piece(claim.idx, size)
    }

    async fn piece(&mut self, from: u64, to: Option<u64>) -> Result<(), Attempt> {
        let session = Arc::clone(&self.session);
        let asked = Asked {
            from,
            to,
            first: false,
            known: session.identity.known(),
        };
        let fetched = session
            .requester
            .fetch(
                &session.url,
                asked,
                true,
                session.validator.as_deref(),
                &mut self.permit,
                &session.stop,
            )
            .await?;
        match fetched.verdict {
            Verdict::Piece { from, to, .. } => {
                session.confirm();
                self.receive(fetched.response, from, Some(to)).await
            }
            Verdict::Changed => Err(Stop::Changed.into()),
            Verdict::Fatal(status) => Err(self.refused(status)),
            // Only an opening request can get the other answers.
            _ => Err(Attempt::Retry(Failure::status(
                fetched.response.status().as_u16(),
                None,
                false,
            ))),
        }
    }

    /// A final status for a later piece. A signed address that a redirect gave can expire
    /// during a long download (P1). So when the session's address came from a redirect, a 401,
    /// 403 or 410 ends the session, to resume from the added address with a fresh redirect.
    /// That counts as a failed attempt, so a server that keeps refusing still fails the
    /// download. Any other final status fails it at once.
    fn refused(&self, status: u16) -> Attempt {
        if !(self.session.redirected && matches!(status, 401 | 403 | 410)) {
            return Stop::Fail(failure::status_error(status)).into();
        }
        match self.session.count(&Failure::status(status, None, false)) {
            Ok(()) => Stop::Refresh.into(),
            Err(stop) => stop.into(),
        }
    }

    /// After an attempt: go on, wait and try again, or end this connection.
    async fn settle(&mut self, received: Result<(), Attempt>) -> Option<WorkerEnd> {
        let failure = match received {
            Ok(()) => {
                self.tries = 0;
                return None;
            }
            Err(Attempt::Stop(stop)) => return Some(WorkerEnd::Stop(stop)),
            Err(Attempt::Retry(failure)) => failure,
        };
        if let Err(stop) = self.session.count(&failure) {
            return Some(WorkerEnd::Stop(stop));
        }
        // A busy server's wait grows with the download's failures, since this connection
        // leaves and the next one starts counting afresh.
        let tries = if failure.slow_down {
            self.session.attempts()
        } else {
            self.tries
        };
        let wait = wait_for(&failure, tries, self.session.config());
        self.tries = self.tries.saturating_add(1);
        if !self.session.resumable {
            return Some(WorkerEnd::Stop(Stop::Lost(wait)));
        }
        if failure.slow_down {
            self.session.hold(wait);
            return Some(WorkerEnd::SlowedDown);
        }
        tokio::select! {
            () = tokio::time::sleep(wait) => None,
            () = self.session.stop.cancelled() => Some(WorkerEnd::Done),
        }
    }

    /// Streams a body into the part file from `from`. Bytes past `to` are never written and
    /// fail the download (R6); a stall, an error or a body cut short is a failed attempt.
    async fn receive(
        &mut self,
        mut response: reqwest::Response,
        from: u64,
        to: Option<u64>,
    ) -> Result<(), Attempt> {
        let session = Arc::clone(&self.session);
        let config = session.config();
        let url = response.url().clone();
        let started = Instant::now();
        let mut position = from;
        let mut window_end = started + config.stall_window;
        let mut window_bytes = 0;
        loop {
            let next = tokio::select! {
                next = response.chunk() => next,
                () = tokio::time::sleep_until(window_end) => {
                    if window_bytes < config.stall_min_bytes {
                        return Err(Attempt::Retry(Failure::network(&url, "the connection stalled")));
                    }
                    window_end = Instant::now() + config.stall_window;
                    window_bytes = 0;
                    continue;
                }
                () = session.stop.cancelled() => return Err(Stop::Cancelled.into()),
            };
            let chunk = match next {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(error) => {
                    return Err(Attempt::Retry(Failure::network(
                        &url,
                        failure::describe(&error),
                    )));
                }
            };
            let room = to.map_or(u64::MAX, |to| to.saturating_sub(position));
            let take = usize::try_from(room).unwrap_or(usize::MAX).min(chunk.len());
            if take > 0 {
                // Time spent held back by the speed limit or the disk is not a stall.
                let held_since = Instant::now();
                tokio::select! {
                    () = session.shared.speed.acquire(take as u64) => {}
                    () = session.stop.cancelled() => return Err(Stop::Cancelled.into()),
                }
                session
                    .part
                    .write(position, chunk.slice(..take))
                    .await
                    .map_err(|error| failure::disk(&session.dir, &error))?;
                // Recorded only once queued, so a checkpoint's sync covers it.
                session
                    .map()
                    .advance(self.idx, take as u64)
                    .map_err(Stop::from)?;
                position += take as u64;
                window_bytes += take as u64;
                window_end += held_since.elapsed();
                session.progressed(take as u64);
            }
            if take < chunk.len() {
                return Err(Stop::Fail(failure::overrun()).into());
            }
        }
        let millis = started.elapsed().as_millis().max(1);
        self.speed = u64::try_from(u128::from(position - from) * 1000 / millis).unwrap_or(u64::MAX);
        match to {
            Some(to) if position < to => Err(Attempt::Retry(Failure::network(
                &url,
                "the connection broke",
            ))),
            Some(_) => Ok(()),
            None => {
                session.end_of_body();
                Ok(())
            }
        }
    }
}
