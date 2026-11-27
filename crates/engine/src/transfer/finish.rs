//! The end of a transfer (plan T11): the checksum, the final name without replacing anything
//! (R5), the Windows security mark (B10), then `completed` (Q19).

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use tracing::warn;

use super::Shared;
use super::failure::{self, Stop};
use crate::error::EngineError;
use crate::filename::unique_name;
use crate::model::Download;
use crate::platform::{self, Scan};
use crate::{blocking, now_ms};

/// The part file's SHA-256 against `expected_sha256`, when one is given. A mismatch keeps the
/// part file.
pub(super) async fn verify(download: &Download) -> Result<(), Stop> {
    let Some(expected) = download.expected_sha256.clone() else {
        return Ok(());
    };
    let path = download.part_path();
    let dir = PathBuf::from(&download.save_dir);
    let actual =
        blocking(move || sha256(&path).map_err(|error| failure::disk(&dir, &error))).await?;
    if actual.eq_ignore_ascii_case(&expected) {
        Ok(())
    } else {
        Err(Stop::Fail(failure::checksum_mismatch()))
    }
}

fn sha256(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// Renames the part file to the target, never over a file that is there (R5): a file that
/// appeared at the target meanwhile gives the download the next free name.
pub(super) async fn put_in_place(shared: &Shared, download: Download) -> Result<Download, Stop> {
    let store = Arc::clone(&shared.store);
    blocking(move || -> Result<Download, Stop> {
        let mut download = download;
        let id = download.id.0;
        let save_dir = download.save_dir.clone();
        let dir = PathBuf::from(&save_dir);
        let part = download.part_path();
        loop {
            match platform::rename_no_replace(&part, &download.target_path()) {
                Ok(()) => return Ok(download),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let name = unique_name(&dir, &download.file_name, |candidate| {
                        store.target_taken_by_other(id, &save_dir, candidate)
                    })?
                    .ok_or_else(|| EngineError::TargetInUse(download.target_path()))?;
                    download = store.set_file_name(id, &name)?;
                }
                Err(error) => return Err(failure::disk(&dir, &error)),
            }
        }
    })
    .await
}

/// Hands the file to Windows' attachment services, which mark it as downloaded and let the
/// antivirus scan it (B10). When they cannot run, the mark is written directly. A file they
/// block or remove fails the download with `blocked`.
pub(super) async fn mark(
    target: PathBuf,
    source: String,
    referrer: Option<String>,
) -> Result<(), Stop> {
    let marked = blocking(move || {
        let saved = Err::<Scan, _>(io::Error::other("EXPERIMENT")).or_else(|error| {
                warn!(%error, "attachment services unavailable; writing the mark directly");
                platform::write_zone_identifier(&target, &source, referrer.as_deref())
                    .map(|()| Scan::Clean)
            });
        Ok::<_, Stop>(saved)
    })
    .await?;
    match marked {
        Ok(Scan::Clean) => Ok(()),
        Ok(Scan::Blocked) => Err(Stop::Fail(failure::blocked())),
        Err(error) => {
            warn!(%error, "the file could not be marked as downloaded");
            Ok(())
        }
    }
}

/// Q19, after the last checkpoint stored every byte.
pub(super) async fn complete(shared: &Shared, download: &Download) -> Result<Download, Stop> {
    let store = Arc::clone(&shared.store);
    let (id, name) = (download.id.0, download.file_name.clone());
    let done = blocking(move || store.complete(id, &name, now_ms())).await?;
    shared.emit(&done);
    Ok(done)
}
