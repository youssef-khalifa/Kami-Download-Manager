//! The scheduler (plan Step 2, part 7): one task decides which downloads run. It starts the
//! queued downloads outside the queues at once, fills the Main queue up to its `max_active` in
//! queue order, runs what `start` names, and stops transfers for `pause`, `remove` and
//! `shutdown`. While anything runs it keeps Windows awake (B14) and sends a progress batch
//! every `progress_interval`.
//!
//! Every status change outside a transfer happens in this one task, in order, so a download
//! never runs twice and is never restarted while it is being removed. A command for a download
//! whose transfer is stopping waits until the transfer has stopped, then runs.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sluice_protocol::DownloadStatus::{self, Active, Completed, Failed, Paused, Queued};
use sluice_protocol::ui::ProgressTick;
use sluice_protocol::{ErrorBody, ErrorCode};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::{self, JoinError, JoinSet};
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use crate::blocking;
use crate::engine::EngineEvent;
use crate::error::EngineError;
use crate::media::{self, workdir::WorkDir};
use crate::model::{Download, DownloadId};
use crate::platform::KeepAwake;
use crate::store::{MAIN_QUEUE_ID, Store};
use crate::transfer::progress::{Meter, eta_secs};
use crate::transfer::{self, Ended, Live, Shared};

type Reply<T> = oneshot::Sender<Result<T, EngineError>>;

enum Command {
    /// A download was just stored.
    Added {
        id: DownloadId,
        status: DownloadStatus,
        in_queue: bool,
    },
    Start(DownloadId, Reply<Download>),
    Pause(DownloadId, Reply<Download>),
    Remove {
        id: DownloadId,
        delete_file: bool,
        reply: Reply<()>,
    },
    Shutdown(oneshot::Sender<()>),
}

/// The engine's side of the scheduler. When the last clone is gone, the scheduler stops its
/// transfers and ends.
#[derive(Clone)]
pub(crate) struct Scheduler {
    commands: mpsc::UnboundedSender<Command>,
    awake: Arc<AtomicBool>,
}

impl Scheduler {
    /// Starts the scheduler on `runtime`. Its first job is the work the last run left: the
    /// queued downloads outside the queues (Q15), then the Main queue.
    pub(crate) fn spawn(
        runtime: &Handle,
        shared: Arc<Shared>,
        store: Arc<Store>,
        events: broadcast::Sender<EngineEvent>,
    ) -> Scheduler {
        let (commands, inbox) = mpsc::unbounded_channel();
        let awake = Arc::new(AtomicBool::new(false));
        let actor = Actor {
            shared,
            store,
            events,
            inbox,
            tasks: JoinSet::new(),
            task_ids: HashMap::new(),
            running: HashMap::new(),
            awake: Arc::clone(&awake),
            guard: None,
            state: State::Running,
        };
        runtime.spawn(actor.run());
        Scheduler { commands, awake }
    }

    pub(crate) fn added(&self, download: &Download) {
        // A scheduler that has gone has nothing to start.
        let _ = self.commands.send(Command::Added {
            id: download.id,
            status: download.status,
            in_queue: download.queue_id.is_some(),
        });
    }

    pub(crate) async fn start(&self, id: DownloadId) -> Result<Download, EngineError> {
        self.ask(|reply| Command::Start(id, reply)).await
    }

    pub(crate) async fn pause(&self, id: DownloadId) -> Result<Download, EngineError> {
        self.ask(|reply| Command::Pause(id, reply)).await
    }

    pub(crate) async fn remove(
        &self,
        id: DownloadId,
        delete_file: bool,
    ) -> Result<(), EngineError> {
        self.ask(|reply| Command::Remove {
            id,
            delete_file,
            reply,
        })
        .await
    }

    pub(crate) async fn shutdown(&self) {
        let (done, finished) = oneshot::channel();
        if self.commands.send(Command::Shutdown(done)).is_ok() {
            let _ = finished.await;
        }
    }

    pub(crate) fn keeping_awake(&self) -> bool {
        self.awake.load(Ordering::SeqCst)
    }

    async fn ask<T>(&self, command: impl FnOnce(Reply<T>) -> Command) -> Result<T, EngineError> {
        let (reply, answer) = oneshot::channel();
        self.commands
            .send(command(reply))
            .map_err(|_| EngineError::Stopped)?;
        answer.await.map_err(|_| EngineError::Stopped)?
    }
}

enum State {
    Running,
    /// The transfers are saving their progress; then these callers get their answer.
    ShuttingDown(Vec<oneshot::Sender<()>>),
    Stopped,
}

/// A transfer the scheduler started and has not yet seen end.
struct Running {
    live: Arc<Live>,
    cancel: CancellationToken,
    /// A stream download: its progress counts parts, and its time left is unknown.
    stream: bool,
    meter: Meter,
    /// Commands for this download that wait until the transfer has stopped, in order.
    waiting: VecDeque<Command>,
}

struct Actor {
    shared: Arc<Shared>,
    store: Arc<Store>,
    events: broadcast::Sender<EngineEvent>,
    inbox: mpsc::UnboundedReceiver<Command>,
    tasks: JoinSet<Ended>,
    /// The download of each transfer task, known even when the task panicked.
    task_ids: HashMap<task::Id, DownloadId>,
    running: HashMap<DownloadId, Running>,
    awake: Arc<AtomicBool>,
    guard: Option<KeepAwake>,
    state: State,
}

impl Actor {
    async fn run(mut self) {
        self.resume_waiting_work().await;
        let period = self
            .shared
            .config()
            .progress_interval
            .max(Duration::from_millis(1));
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                command = self.inbox.recv() => match command {
                    Some(command) => self.handle(command).await,
                    None => break,
                },
                Some(joined) = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => {
                    self.ended(joined).await;
                }
                _ = ticker.tick(), if !self.running.is_empty() => self.progress(),
            }
        }
        self.abandon().await;
    }

    async fn handle(&mut self, command: Command) {
        match command {
            Command::Added {
                id,
                status,
                in_queue,
            } => self.added(id, status, in_queue).await,
            Command::Shutdown(done) => self.shutdown(done).await,
            Command::Start(id, reply) => {
                if !matches!(self.state, State::Running) {
                    let _ = reply.send(Err(EngineError::Stopped));
                } else if self.running.contains_key(&id) {
                    self.start_running(id, reply).await;
                } else {
                    let started = self.start(id).await;
                    let _ = reply.send(started);
                    self.fill().await;
                }
            }
            Command::Pause(id, reply) => {
                if matches!(self.state, State::Stopped) {
                    let _ = reply.send(Err(EngineError::Stopped));
                } else if let Some(running) = self.running.get_mut(&id) {
                    // Answered once the transfer has stopped and saved its progress.
                    running.cancel.cancel();
                    running.waiting.push_back(Command::Pause(id, reply));
                } else {
                    let paused = self.pause_idle(id).await;
                    let _ = reply.send(paused);
                    self.fill().await;
                }
            }
            Command::Remove {
                id,
                delete_file,
                reply,
            } => {
                if let Some(running) = self.running.get_mut(&id) {
                    running.cancel.cancel();
                    running.waiting.push_back(Command::Remove {
                        id,
                        delete_file,
                        reply,
                    });
                } else {
                    let removed = self.remove_now(id, delete_file).await;
                    let _ = reply.send(removed);
                    self.fill().await;
                }
            }
        }
    }

    /// The work the last run left: queued downloads outside the queues (Q15), then the Main
    /// queue.
    async fn resume_waiting_work(&mut self) {
        let store = Arc::clone(&self.store);
        match blocking(move || store.queued_outside_queues()).await {
            Ok(waiting) => {
                for download in waiting {
                    self.begin_or_log(download.id).await;
                }
            }
            Err(error) => error!(%error, "the queued downloads could not be read"),
        }
        self.fill().await;
    }

    async fn added(&mut self, id: DownloadId, status: DownloadStatus, in_queue: bool) {
        if !matches!(self.state, State::Running) || status != Queued {
            return;
        }
        if in_queue {
            self.fill().await;
        } else {
            self.begin_or_log(id).await;
        }
    }

    /// Starts queued downloads of the Main queue while it has free slots (Q23, Q7, Q6).
    async fn fill(&mut self) {
        if !matches!(self.state, State::Running) {
            return;
        }
        let store = Arc::clone(&self.store);
        let next = blocking(move || -> Result<Vec<Download>, EngineError> {
            let limit = store.queue_max_active(MAIN_QUEUE_ID)?;
            let active = store.count_active(MAIN_QUEUE_ID)?;
            if active >= limit {
                return Ok(Vec::new());
            }
            store.next_queued(MAIN_QUEUE_ID, limit - active)
        })
        .await;
        match next {
            Ok(next) => {
                for download in next {
                    self.begin_or_log(download.id).await;
                }
            }
            Err(error) => error!(%error, "the Main queue could not be read"),
        }
    }

    /// `start` of a download whose transfer runs, decided by one read of the row (N2). A row
    /// still `active` is the answer. A transfer that is ending (cancelled, or with its row stored
    /// as no longer `active` and its task not joined yet) keeps the start waiting; once the
    /// task is joined, it runs as any start does.
    async fn start_running(&mut self, id: DownloadId, reply: Reply<Download>) {
        let cancelled = self
            .running
            .get(&id)
            .is_some_and(|running| running.cancel.is_cancelled());
        if !cancelled {
            match self.stored(id).await {
                Ok(download) if download.status == Active => {
                    let _ = reply.send(Ok(download));
                    return;
                }
                Ok(_) => {}
                Err(error) => {
                    let _ = reply.send(Err(error));
                    return;
                }
            }
        }
        match self.running.get_mut(&id) {
            Some(running) => running.waiting.push_back(Command::Start(id, reply)),
            // Not reached: only this task removes transfers, and it has not since the check.
            None => {
                let started = self.start(id).await;
                let _ = reply.send(started);
            }
        }
    }

    /// `start` of a download without a transfer: at once, whatever the queue's limit (B13).
    async fn start(&mut self, id: DownloadId) -> Result<Download, EngineError> {
        self.forget_bad_bytes(id).await?;
        if let Some(download) = self.begin(id, &[Queued, Paused, Failed]).await? {
            return Ok(download);
        }
        let download = self.stored(id).await?;
        match download.status {
            // Active without a transfer, left so by a status write that failed: give it one.
            Active => {
                self.launch(download.clone()).await;
                Ok(download)
            }
            status => Err(EngineError::WrongStatus { id, status }),
        }
    }

    /// A download that failed its checksum keeps every byte as received (B11), so resuming
    /// it would check the same bytes again. Before it starts, it goes back to byte 0 (Q20)
    /// and its part file goes, as a restart does.
    async fn forget_bad_bytes(&self, id: DownloadId) -> Result<(), EngineError> {
        let store = Arc::clone(&self.store);
        type Forgot = (Download, Result<(), EngineError>);
        let forgot = blocking(move || -> Result<Option<Forgot>, EngineError> {
            let Some(download) = store.get_download(id.0)? else {
                return Ok(None);
            };
            let mismatch = download.status == Failed
                && download
                    .error
                    .as_ref()
                    .is_some_and(|error| error.code == ErrorCode::ChecksumMismatch);
            if !mismatch {
                return Ok(None);
            }
            let reset = store.reset_progress(id.0)?;
            let removed = remove_file_if_present(&download.part_path());
            Ok(Some((reset, removed)))
        })
        .await?;
        let Some((download, removed)) = forgot else {
            return Ok(());
        };
        // The row is back at byte 0 whether or not the part file went, so its event goes out
        // first (N6).
        self.emit(EngineEvent::Upserted(Arc::new(download)));
        match removed {
            Ok(()) => {
                info!(%id, "the checksum did not match; downloading again from byte 0");
                Ok(())
            }
            Err(error) => {
                warn!(%id, %error, "the part file of a checksum mismatch could not be deleted");
                Err(error)
            }
        }
    }

    /// `pause` of a download without a transfer, or whose transfer has stopped.
    async fn pause_idle(&mut self, id: DownloadId) -> Result<Download, EngineError> {
        if let Some(download) = self.change(id, &[Queued, Active], Paused).await? {
            return Ok(download);
        }
        let download = self.stored(id).await?;
        match download.status {
            Paused => Ok(download),
            status => Err(EngineError::WrongStatus { id, status }),
        }
    }

    /// Deletes the part file of an unfinished download, or Sluice's files in the work folder
    /// of an unfinished stream (R3), or with `delete_file` the finished file when no other
    /// download points at it (R5); then the row.
    async fn remove_now(&mut self, id: DownloadId, delete_file: bool) -> Result<(), EngineError> {
        let store = Arc::clone(&self.store);
        blocking(move || {
            let download = store.get_download(id.0)?.ok_or(EngineError::NotFound(id))?;
            if download.status == Completed {
                if delete_file
                    && !store.other_rows_with_target(
                        id.0,
                        &download.save_dir,
                        &download.file_name,
                    )?
                {
                    remove_file_if_present(&download.target_path())?;
                }
            } else if let Some(stream) = &download.stream {
                if let Some(media_dir) = &stream.media_dir {
                    WorkDir::at(Path::new(&download.save_dir), media_dir).remove()?;
                }
            } else {
                remove_file_if_present(&download.part_path())?;
            }
            if store.delete_download(id.0)? {
                Ok(())
            } else {
                Err(EngineError::NotFound(id))
            }
        })
        .await?;
        info!(%id, delete_file, "download removed");
        self.emit(EngineEvent::Removed(id));
        Ok(())
    }

    async fn shutdown(&mut self, done: oneshot::Sender<()>) {
        if let State::ShuttingDown(waiting) = &mut self.state {
            waiting.push(done);
            return;
        }
        if matches!(self.state, State::Stopped) {
            let _ = done.send(());
            return;
        }
        info!(transfers = self.running.len(), "stopping the transfers");
        for running in self.running.values() {
            running.cancel.cancel();
        }
        self.state = State::ShuttingDown(vec![done]);
        self.finish_shutdown().await;
    }

    /// After the last transfer of a shutdown has stopped: Q21 for any row still active, the
    /// keep-awake request goes, and every `shutdown` caller gets its answer.
    async fn finish_shutdown(&mut self) {
        if !self.running.is_empty() || !matches!(self.state, State::ShuttingDown(_)) {
            return;
        }
        let State::ShuttingDown(waiting) = std::mem::replace(&mut self.state, State::Stopped)
        else {
            return;
        };
        let store = Arc::clone(&self.store);
        match blocking(move || store.requeue_active()).await {
            Ok(0) => {}
            Ok(count) => warn!(count, "active downloads without a transfer were requeued"),
            Err(error) => error!(
                %error,
                "active downloads could not be requeued; the next start pauses them"
            ),
        }
        self.update_awake().await;
        info!("every transfer has stopped");
        for done in waiting {
            let _ = done.send(());
        }
    }

    async fn ended(&mut self, joined: Result<(task::Id, Ended), JoinError>) {
        let (task, ended) = match joined {
            Ok((task, ended)) => (task, Some(ended)),
            Err(error) => {
                error!(%error, "a transfer task ended abnormally");
                (error.id(), None)
            }
        };
        let Some(id) = self.task_ids.remove(&task) else {
            return;
        };
        let Some(running) = self.running.remove(&id) else {
            return;
        };
        // Before any answer, so a pause returns with the keep-awake request released.
        self.update_awake().await;
        match ended {
            Some(Ended::Stopped(_)) if running.waiting.is_empty() => self.stopped_alone(id).await,
            // A completed or failed row was stored and sent by its transfer.
            Some(_) => {}
            None => self.crashed(id).await,
        }
        for command in running.waiting {
            self.handle(command).await;
        }
        self.fill().await;
        self.finish_shutdown().await;
    }

    /// A transfer stopped with no command waiting for it, which only `shutdown` does: the row
    /// waits as `queued` and continues at the next start (D1).
    async fn stopped_alone(&mut self, id: DownloadId) {
        let to = if matches!(self.state, State::Running) {
            Paused
        } else {
            Queued
        };
        if let Err(error) = self.change(id, &[Active], to).await {
            error!(%id, %error, "a stopped download kept its status");
        }
    }

    /// A transfer task that panicked leaves its row failed, not active for good.
    async fn crashed(&mut self, id: DownloadId) {
        let store = Arc::clone(&self.store);
        let failure = ErrorBody::internal("Something went wrong inside Sluice");
        let failed =
            blocking(move || store.set_status(id.0, &[Active], Failed, Some(&failure))).await;
        match failed {
            Ok(Some(download)) => self.emit(EngineEvent::Upserted(Arc::new(download))),
            Ok(None) => {}
            Err(error) => error!(%id, %error, "a crashed transfer could not be stored as failed"),
        }
    }

    /// Every engine handle has gone: the transfers stop and save their progress. Their rows
    /// stay `active`, so the next open pauses them, as after a crash (Q14).
    async fn abandon(&mut self) {
        for running in self.running.values() {
            running.cancel.cancel();
        }
        while self.tasks.join_next().await.is_some() {}
        self.running.clear();
        self.update_awake().await;
    }

    async fn begin_or_log(&mut self, id: DownloadId) {
        if let Err(error) = self.begin(id, &[Queued]).await {
            error!(%id, %error, "a queued download could not start");
        }
    }

    /// Makes the download active when it is in one of `from`, and starts its transfer.
    async fn begin(
        &mut self,
        id: DownloadId,
        from: &'static [DownloadStatus],
    ) -> Result<Option<Download>, EngineError> {
        let store = Arc::clone(&self.store);
        let started = blocking(move || store.set_status(id.0, from, Active, None)).await?;
        if let Some(download) = &started {
            self.launch(download.clone()).await;
        }
        Ok(started)
    }

    /// Runs the transfer of an `active` download: a file's, or a stream's.
    async fn launch(&mut self, download: Download) {
        let id = download.id;
        let stream = download.stream.is_some();
        let live = Arc::new(Live::new());
        let cancel = CancellationToken::new();
        // Sent before the transfer can send anything of its own.
        self.emit(EngineEvent::Upserted(Arc::new(download.clone())));
        let (shared, transfer_live) = (Arc::clone(&self.shared), Arc::clone(&live));
        let task = if stream {
            self.tasks
                .spawn(media::run(shared, download, transfer_live, cancel.clone()))
        } else {
            self.tasks.spawn(transfer::run(
                shared,
                download,
                transfer_live,
                cancel.clone(),
            ))
        };
        self.task_ids.insert(task.id(), id);
        self.running.insert(
            id,
            Running {
                live,
                cancel,
                stream,
                meter: Meter::new(self.shared.config().speed_window),
                waiting: VecDeque::new(),
            },
        );
        self.update_awake().await;
    }

    /// Q18 without an error, then the event.
    async fn change(
        &self,
        id: DownloadId,
        from: &'static [DownloadStatus],
        to: DownloadStatus,
    ) -> Result<Option<Download>, EngineError> {
        let store = Arc::clone(&self.store);
        let changed = blocking(move || store.set_status(id.0, from, to, None)).await?;
        if let Some(download) = &changed {
            self.emit(EngineEvent::Upserted(Arc::new(download.clone())));
        }
        Ok(changed)
    }

    async fn stored(&self, id: DownloadId) -> Result<Download, EngineError> {
        let store = Arc::clone(&self.store);
        blocking(move || store.get_download(id.0))
            .await?
            .ok_or(EngineError::NotFound(id))
    }

    /// One batch with every running transfer, by id.
    fn progress(&mut self) {
        let now = Instant::now();
        let mut ticks: Vec<ProgressTick> = self
            .running
            .iter_mut()
            .map(|(id, running)| {
                let received = running.live.received();
                let total = running.live.total();
                let speed = running.meter.speed(now, received);
                // A stream's size is known only once its output is (API design, "Progress").
                let (eta, parts_done, parts_total) = if running.stream {
                    let (done, total) = running.live.parts();
                    (None, Some(done), total)
                } else {
                    (eta_secs(received, total, speed), None, None)
                };
                ProgressTick {
                    id: id.0,
                    received_bytes: received,
                    total_bytes: total,
                    speed_bps: speed,
                    eta_secs: eta,
                    parts_done,
                    parts_total,
                }
            })
            .collect();
        if ticks.is_empty() {
            return;
        }
        ticks.sort_unstable_by_key(|tick| tick.id);
        self.emit(EngineEvent::Progress(Arc::new(ticks)));
    }

    /// B14: the keep-awake request is held exactly while a transfer runs.
    async fn update_awake(&mut self) {
        if self.running.is_empty() {
            if let Some(guard) = self.guard.take() {
                self.awake.store(false, Ordering::SeqCst);
                // Dropping it joins the thread that holds the request.
                tokio::task::spawn_blocking(move || drop(guard));
            }
        } else if self.guard.is_none() {
            match blocking(|| KeepAwake::take().map_err(EngineError::from)).await {
                Ok(guard) => {
                    self.guard = Some(guard);
                    self.awake.store(true, Ordering::SeqCst);
                }
                Err(error) => warn!(%error, "Windows may sleep during the downloads"),
            }
        }
    }

    fn emit(&self, event: EngineEvent) {
        // No subscriber (no window, no host) is normal.
        let _ = self.events.send(event);
    }
}

fn remove_file_if_present(path: &Path) -> Result<(), EngineError> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::MediaConfig;
    use crate::store::NewRow;
    use crate::transfer::TransferConfig;
    use sluice_protocol::{DownloadSource, Settings, StartMode};

    /// ST-21: a transfer task that panics leaves its row `failed` with `internal`, with its
    /// event, instead of `active` for good. No transfer can be made to panic from outside, so
    /// the actor is given a task that does.
    #[tokio::test]
    async fn a_transfer_that_panics_leaves_its_row_failed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(&dir.path().join("sluice.db")).unwrap());
        let (events, mut sent) = broadcast::channel(16);
        let shared = Shared::new(
            Arc::clone(&store),
            events.clone(),
            TransferConfig::default(),
            MediaConfig::default(),
            &Settings::default(),
        )
        .unwrap();
        let row = store
            .insert_download(&NewRow {
                url: "https://example.org/a.bin".into(),
                referrer: None,
                user_agent: None,
                file_name: "a.bin".into(),
                save_dir: dir.path().to_str().unwrap().to_owned(),
                start: StartMode::Now,
                source: DownloadSource::Manual,
                browser: None,
                total_bytes: None,
                content_type: None,
                expected_sha256: None,
                name_locked: true,
                stream: None,
            })
            .unwrap();
        store.set_status(row.id.0, &[Queued], Active, None).unwrap();
        let (_commands, inbox) = mpsc::unbounded_channel();
        let mut actor = Actor {
            shared,
            store: Arc::clone(&store),
            events,
            inbox,
            tasks: JoinSet::new(),
            task_ids: HashMap::new(),
            running: HashMap::new(),
            awake: Arc::new(AtomicBool::new(false)),
            guard: None,
            state: State::Running,
        };
        let task = actor
            .tasks
            .spawn(async { panic!("a bug inside a transfer") });
        actor.task_ids.insert(task.id(), row.id);
        actor.running.insert(
            row.id,
            Running {
                live: Arc::new(Live::new()),
                cancel: CancellationToken::new(),
                stream: false,
                meter: Meter::new(Duration::from_secs(1)),
                waiting: VecDeque::new(),
            },
        );

        let joined = actor.tasks.join_next_with_id().await.unwrap();
        actor.ended(joined).await;
        let stored = store.get_download(row.id.0).unwrap().unwrap();
        assert_eq!(stored.status, Failed);
        assert_eq!(
            stored.error.map(|error| error.code),
            Some(ErrorCode::Internal)
        );
        assert!(actor.running.is_empty());
        match sent.try_recv() {
            Ok(EngineEvent::Upserted(download)) => assert_eq!(download.status, Failed),
            other => panic!("the failed row is sent: {other:?}"),
        }
    }
}
