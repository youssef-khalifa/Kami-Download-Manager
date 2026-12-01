//! The `.sluice-part` file a download writes into (plan B9, D3): sparse, sized when the size
//! is known, and written at positions by one writer thread fed through a bounded channel, so
//! connections never block on the disk.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::FileExt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use bytes::Bytes;
use tokio::sync::{mpsc, oneshot};

use crate::platform;

/// Writes that may wait for the disk before connections have to wait too.
const QUEUE_DEPTH: usize = 64;

enum Command {
    Write {
        offset: u64,
        bytes: Bytes,
    },
    Sync {
        done: oneshot::Sender<io::Result<()>>,
    },
    Close {
        done: oneshot::Sender<io::Result<()>>,
    },
}

/// A part file and its writer thread. Writes queue in order; [`sync`](Self::sync) and
/// [`close`](Self::close) answer once everything queued before them is on the disk. After the
/// first failed write the file takes nothing more, and every call returns that error.
#[derive(Debug)]
pub struct PartFile {
    commands: mpsc::Sender<Command>,
    failure: Arc<Mutex<Option<io::Error>>>,
}

impl PartFile {
    /// A new part file at `path`, sparse and sized to `total` when known. Fails with
    /// `AlreadyExists` rather than overwrite a file that is already there.
    pub fn create(path: &Path, total: Option<u64>) -> io::Result<PartFile> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        // The file is ours from here: if it cannot be used, it goes (its handle closes first).
        let created = prepare(&file, total, platform::set_sparse).and_then(|()| Self::spawn(file));
        if created.is_err()
            && let Err(error) = std::fs::remove_file(path)
        {
            tracing::warn!(%error, "a part file that could not be prepared was left behind");
        }
        created
    }

    /// The part file a resume continues, kept as it is. Fails with `NotFound` when it is gone.
    pub fn open(path: &Path, total: Option<u64>) -> io::Result<PartFile> {
        let file = OpenOptions::new().write(true).open(path)?;
        prepare(&file, total, platform::set_sparse)?;
        Self::spawn(file)
    }

    fn spawn(file: File) -> io::Result<PartFile> {
        let (commands, queue) = mpsc::channel(QUEUE_DEPTH);
        let failure = Arc::new(Mutex::new(None));
        let writer_failure = Arc::clone(&failure);
        thread::Builder::new()
            .name("sluice-part-file".into())
            .spawn(move || write_loop(file, queue, &writer_failure))?;
        Ok(PartFile { commands, failure })
    }

    /// Queues `bytes` for position `offset`, waiting while the queue is full. Fails once an
    /// earlier write has failed.
    pub async fn write(&self, offset: u64, bytes: Bytes) -> io::Result<()> {
        self.check()?;
        self.commands
            .send(Command::Write { offset, bytes })
            .await
            .map_err(|_| self.stopped())
    }

    /// Returns once every write queued before it is on the disk.
    pub async fn sync(&self) -> io::Result<()> {
        let (done, answer) = oneshot::channel();
        self.commands
            .send(Command::Sync { done })
            .await
            .map_err(|_| self.stopped())?;
        answer.await.unwrap_or_else(|_| Err(self.stopped()))
    }

    /// Syncs and closes the file. The handle is closed when this returns, so the file can be
    /// renamed; every later call fails.
    pub async fn close(&self) -> io::Result<()> {
        let (done, answer) = oneshot::channel();
        self.commands
            .send(Command::Close { done })
            .await
            .map_err(|_| self.stopped())?;
        answer.await.unwrap_or_else(|_| Err(self.stopped()))
    }

    fn check(&self) -> io::Result<()> {
        lock(&self.failure)
            .as_ref()
            .map_or(Ok(()), |error| Err(copy(error)))
    }

    /// The writer is gone: its failure, or a plain error when it stopped without one.
    fn stopped(&self) -> io::Error {
        lock(&self.failure)
            .as_ref()
            .map_or_else(|| io::Error::other("the part file writer stopped"), copy)
    }
}

/// Marks the file sparse and gives it its final length when the size is known. A volume
/// without sparse files (FAT32, exFAT) only makes far writes slower, so that failure is
/// logged and the download goes on (plan K2).
fn prepare(
    file: &File,
    total: Option<u64>,
    make_sparse: impl Fn(&File) -> io::Result<()>,
) -> io::Result<()> {
    if let Err(error) = make_sparse(file) {
        tracing::warn!(%error, "the part file cannot be sparse; gaps will be zero-filled");
    }
    if let Some(total) = total {
        file.set_len(total)?;
    }
    Ok(())
}

fn write_loop(file: File, mut queue: mpsc::Receiver<Command>, failure: &Mutex<Option<io::Error>>) {
    while let Some(command) = queue.blocking_recv() {
        match command {
            Command::Write { offset, bytes } => {
                let failed_before = lock(failure).is_some();
                if !failed_before && let Err(error) = write_all_at(&file, &bytes, offset) {
                    tracing::warn!(%error, offset, "a part file write failed");
                    *lock(failure) = Some(error);
                }
            }
            Command::Sync { done } => {
                let _ = done.send(flush(&file, failure));
            }
            Command::Close { done } => {
                let flushed = flush(&file, failure);
                drop(file);
                let _ = done.send(flushed);
                return;
            }
        }
    }
}

/// The first failure if there was one, else `sync_data` (whose failure becomes the first).
fn flush(file: &File, failure: &Mutex<Option<io::Error>>) -> io::Result<()> {
    let mut failure = lock(failure);
    if let Some(error) = failure.as_ref() {
        return Err(copy(error));
    }
    file.sync_data()
        .inspect_err(|error| *failure = Some(copy(error)))
}

fn write_all_at(file: &File, mut bytes: &[u8], mut offset: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        match file.seek_write(bytes, offset) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => {
                bytes = &bytes[written..];
                offset += written as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// `io::Error` is not `Clone`. The OS code survives, so a full disk still reads as one.
fn copy(error: &io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(code) => io::Error::from_raw_os_error(code),
        None => io::Error::new(error.kind(), error.to_string()),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::windows::fs::MetadataExt;

    const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;

    #[tokio::test]
    async fn out_of_order_writes_land_where_they_belong() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin.sluice-part");
        let part = PartFile::create(&path, Some(10)).unwrap();
        assert_ne!(
            fs::metadata(&path).unwrap().file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE,
            0,
            "a fresh part file is sparse"
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 10, "and has its size");
        part.write(6, Bytes::from_static(b"6789")).await.unwrap();
        part.write(0, Bytes::from_static(b"012")).await.unwrap();
        part.write(3, Bytes::from_static(b"345")).await.unwrap();
        part.close().await.unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"0123456789");
    }

    #[tokio::test]
    async fn sync_returns_after_every_earlier_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin.sluice-part");
        let part = PartFile::create(&path, None).unwrap();
        let chunk = Bytes::from(vec![7u8; 64 * 1024]);
        for index in 0..32u64 {
            part.write(index * 64 * 1024, chunk.clone()).await.unwrap();
        }
        part.sync().await.unwrap();
        // Another handle sees every byte once sync has returned.
        let written = fs::read(&path).unwrap();
        assert_eq!(written.len(), 32 * 64 * 1024);
        assert!(written.iter().all(|&byte| byte == 7));
        part.close().await.unwrap();
    }

    #[test]
    fn a_part_file_that_cannot_be_sized_is_not_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("huge.iso.sluice-part");
        // Past what any volume can hold, as a 5 GiB file is on FAT32.
        assert!(PartFile::create(&path, Some(u64::MAX)).is_err());
        assert!(
            !path.exists(),
            "the next start would take it for someone else's"
        );
    }

    #[test]
    fn a_fresh_part_file_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin.sluice-part");
        fs::write(&path, b"someone else's").unwrap();
        let error = PartFile::create(&path, Some(4)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"someone else's");
    }

    #[tokio::test]
    async fn a_resume_keeps_what_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin.sluice-part");
        let first = PartFile::create(&path, Some(6)).unwrap();
        first.write(0, Bytes::from_static(b"abc")).await.unwrap();
        first.close().await.unwrap();

        let resumed = PartFile::open(&path, Some(6)).unwrap();
        resumed.write(3, Bytes::from_static(b"def")).await.unwrap();
        resumed.close().await.unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"abcdef");

        let missing = dir.path().join("gone.bin.sluice-part");
        assert_eq!(
            PartFile::open(&missing, Some(6)).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(!missing.exists(), "a resume never creates the file");
    }

    #[tokio::test]
    async fn a_write_error_comes_back_as_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin.sluice-part");
        let part = PartFile::create(&path, None).unwrap();
        // Far beyond the largest file NTFS allows.
        part.write(1 << 62, Bytes::from_static(b"x")).await.unwrap();
        assert!(part.sync().await.is_err());
        assert!(
            part.write(0, Bytes::from_static(b"y")).await.is_err(),
            "later writes are refused"
        );
        assert!(part.close().await.is_err());
    }

    #[test]
    fn without_sparse_files_the_part_file_still_gets_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.bin.sluice-part");
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        prepare(&file, Some(4096), |_| {
            Err(io::Error::other("this volume has no sparse files"))
        })
        .unwrap();
        assert_eq!(file.metadata().unwrap().len(), 4096);
    }
}
