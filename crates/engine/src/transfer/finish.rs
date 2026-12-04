//! The end of a transfer (plan T11): the checksum, the final name without replacing anything
//! (R5), the Windows security mark (B10), then `completed` (Q19). Stream downloads finish the
//! same way, from their output in the work folder (media-capture plan T10).

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use tracing::warn;

use super::Shared;
use super::failure::{self, Stop};
use crate::error::EngineError;
use crate::filename::{store_free_name, unique_name};
use crate::media::workdir;
use crate::model::Download;
use crate::platform::{self, Scan};
use crate::store::Store;
use crate::{blocking, now_ms};

/// The SHA-256 of `path`, the download's part file or its finished file, against
/// `expected_sha256`, when one is given. A mismatch keeps the file.
pub(super) async fn verify(download: &Download, path: PathBuf) -> Result<(), Stop> {
    let Some(expected) = download.expected_sha256.clone() else {
        return Ok(());
    };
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

/// Renames `source`, the part file or a stream's output, to the target, never over a file that
/// is there (R5): a file that appeared at the target meanwhile gives the download the next
/// free name.
pub(crate) async fn put_in_place(
    shared: &Shared,
    download: Download,
    source: PathBuf,
) -> Result<Download, Stop> {
    let store = Arc::clone(&shared.store);
    blocking(move || -> Result<Download, Stop> {
        let mut download = download;
        let id = download.id.0;
        let dir = PathBuf::from(&download.save_dir);
        loop {
            match platform::rename_no_replace(&source, &download.target_path()) {
                Ok(()) => return Ok(download),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let wanted = download.file_name.clone();
                    let row = download.clone();
                    download = store_free_name(
                        || unique_name(&dir, &wanted, |name| name_taken(&store, &row, name)),
                        |name| store.set_file_name(id, name),
                    )?
                    .ok_or_else(|| EngineError::TargetInUse(download.target_path()))?;
                }
                Err(error) => return Err(failure::disk(&dir, &error)),
            }
        }
    })
    .await
}

/// Whether `candidate` is taken for `download`, beyond the files on disk that
/// [`unique_name`] checks: another unfinished download's target (Q17) and, for a stream, a
/// `<candidate>.sluice-media` folder on disk or another row's work folder of that name (Q27;
/// API design, "Name"). Looks at the disk: callers keep it off the async threads.
pub(crate) fn name_taken(
    store: &Store,
    download: &Download,
    candidate: &str,
) -> Result<bool, EngineError> {
    let (id, save_dir) = (download.id.0, download.save_dir.as_str());
    if store.target_taken_by_other(id, save_dir, candidate)? {
        return Ok(true);
    }
    if download.stream.is_none() {
        return Ok(false);
    }
    Ok(!workdir::folder_free(Path::new(save_dir), candidate)
        || store.media_dir_taken_by_other(id, save_dir, &workdir::media_dir_name(candidate))?)
}

/// Hands the file to Windows' attachment services, which mark it as downloaded and let the
/// antivirus scan it (B10). When they cannot run, the mark is written directly. A file they
/// block or remove fails the download with `blocked`, whatever the calls reported.
pub(crate) async fn mark(
    target: PathBuf,
    source: String,
    referrer: Option<String>,
) -> Result<(), Stop> {
    let marked = blocking(move || {
        let saved =
            platform::attachment_save(&target, &source, referrer.as_deref()).or_else(|error| {
                warn!(%error, "attachment services unavailable; writing the mark directly");
                platform::write_zone_identifier(&target, &source, referrer.as_deref())
            });
        let saved = match saved {
            Ok(Scan::Clean) | Err(_) if !target.exists() => Ok(Scan::Blocked),
            saved => saved,
        };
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
pub(crate) async fn complete(shared: &Shared, download: &Download) -> Result<Download, Stop> {
    let store = Arc::clone(&shared.store);
    let (id, name) = (download.id.0, download.file_name.clone());
    let done = blocking(move || store.complete(id, &name, now_ms())).await?;
    shared.emit(&done);
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sluice_protocol::ErrorCode;

    /// R8-2: a file the antivirus removed before or during the scan fails as `blocked`, and
    /// nothing puts an empty file in its place.
    #[tokio::test]
    async fn a_file_gone_before_its_mark_is_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone.txt");
        let marked = mark(gone.clone(), "https://example.org/gone.txt".into(), None).await;
        assert!(
            matches!(&marked, Err(Stop::Fail(error)) if error.code == ErrorCode::Blocked),
            "{marked:?}"
        );
        assert!(!gone.exists(), "an empty file took its place");
    }
}
