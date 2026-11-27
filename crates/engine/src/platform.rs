//! The Windows calls the transfers need (plan B17): the sparse flag, rename without replace,
//! free space, Attachment Services with the zone-stream fallback, and keep-awake. The only
//! engine module allowed `unsafe`; every block says why it is sound.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{E_FAIL, HANDLE};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::FSCTL_SET_SPARSE;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::UI::Shell::{AttachmentServices, IAttachmentExecute};
use windows::core::{GUID, HRESULT, PCWSTR};

/// Identifies Sluice to Attachment Services, which keeps per-client state under it.
const CLIENT_GUID: GUID = GUID::from_u128(0xfd8f14b9_f61c_4a86_b317_bffd9136fe69);

/// What `IAttachmentExecute::Save` returns when a policy blocks the file. `E_FAIL` means the
/// antivirus found something (Chromium reads both the same way).
const INET_E_SECURITY_PROBLEM: HRESULT = HRESULT(0x800C_000E_u32.cast_signed());

/// Marks `file` sparse, so NTFS does not zero-fill the gap before a far write. Fails on file
/// systems without sparse files (FAT32, exFAT) and on a handle without write access.
pub fn set_sparse(file: &File) -> io::Result<()> {
    let mut returned = 0u32;
    // SAFETY: the handle belongs to `file`, which outlives the call. Without an input buffer
    // FSCTL_SET_SPARSE means "make sparse"; it writes only the byte count, into `returned`.
    // std opens handles without FILE_FLAG_OVERLAPPED, so the call completes before it returns.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_SET_SPARSE,
            None,
            0,
            None,
            0,
            Some(&raw mut returned),
            None,
        )
    }
    .map_err(io_error)
}

/// Moves `from` to `to` in the same folder or volume, failing with `AlreadyExists` instead of
/// replacing a file at `to`.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (verbatim(from)?, verbatim(to)?);
    // SAFETY: both are NUL-terminated UTF-16 buffers that live until the call returns.
    unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(io_error)
}

/// Bytes this user may still write on the volume that holds the folder `dir` (disk quotas
/// included).
pub fn free_space(dir: &Path) -> io::Result<u64> {
    let mut dir = fs::canonicalize(dir)?.into_os_string();
    if !dir.as_encoded_bytes().ends_with(b"\\") {
        dir.push("\\");
    }
    let dir = wide(&dir);
    let mut available = 0u64;
    // SAFETY: `dir` is NUL-terminated UTF-16 that outlives the call; Windows writes one u64
    // into `available` and nothing through the two null outputs.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(dir.as_ptr()), Some(&raw mut available), None, None) }
        .map_err(io_error)?;
    Ok(available)
}

/// The `Zone.Identifier` stream of `path`, where Windows records where a file came from.
pub fn zone_stream(path: &Path) -> PathBuf {
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    PathBuf::from(stream)
}

/// Writes the internet-zone mark (`ZoneId=3`) as Attachment Services does, for when the
/// service cannot be used. Line breaks are dropped from the addresses so that they cannot add
/// lines of their own.
pub fn write_zone_identifier(
    path: &Path,
    host_url: &str,
    referrer: Option<&str>,
) -> io::Result<()> {
    let one_line = |value: &str| value.replace(['\r', '\n'], "");
    let mut text = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(referrer) = referrer {
        text.push_str(&format!("ReferrerUrl={}\r\n", one_line(referrer)));
    }
    text.push_str(&format!("HostUrl={}\r\n", one_line(host_url)));
    fs::write(zone_stream(path), text)
}

/// What Attachment Services made of a finished file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    /// Marked and scanned, and the file is still there.
    Clean,
    /// A policy or the antivirus refused the file; it may be gone.
    Blocked,
}

/// Hands a finished file to Windows Attachment Services (`IAttachmentExecute::Save`), which
/// applies the zone policy, writes `Zone.Identifier` and runs the antivirus. Runs in a
/// single-threaded COM apartment of its own and blocks until the scan ends.
///
/// An error means the service could not be used: the caller then writes the zone stream
/// itself with [`write_zone_identifier`].
pub fn attachment_save(path: &Path, source_url: &str, referrer: Option<&str>) -> io::Result<Scan> {
    let local = wide(path.as_os_str());
    let source = wide(OsStr::new(source_url));
    let referrer = referrer.map(|referrer| wide(OsStr::new(referrer)));
    let outcome = thread::Builder::new()
        .name("sluice-attachment".into())
        .spawn(move || save_in_apartment(&local, &source, referrer.as_deref()))?
        .join()
        .map_err(|_| io::Error::other("the Attachment Services thread panicked"))?;
    match outcome.map_err(io_error)? {
        // The antivirus may remove a file even when Save reports success.
        Scan::Clean if !path.exists() => Ok(Scan::Blocked),
        scan => Ok(scan),
    }
}

fn save_in_apartment(
    local: &[u16],
    source: &[u16],
    referrer: Option<&[u16]>,
) -> windows::core::Result<Scan> {
    // SAFETY: this thread is new and enters an apartment once; the CoUninitialize below,
    // reached only after a successful CoInitializeEx, ends it.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok()?;
    let outcome = save_with_service(local, source, referrer);
    // SAFETY: balances the CoInitializeEx above; `save_with_service` has released every
    // interface it held.
    unsafe { CoUninitialize() };
    outcome
}

fn save_with_service(
    local: &[u16],
    source: &[u16],
    referrer: Option<&[u16]>,
) -> windows::core::Result<Scan> {
    // SAFETY: COM is initialised on this thread, a single-threaded apartment as the service
    // requires. `execute` is released when it drops at the end of this block, before the
    // caller's CoUninitialize. Every string is NUL-terminated UTF-16 that outlives its call.
    unsafe {
        let execute: IAttachmentExecute =
            CoCreateInstance(&AttachmentServices, None, CLSCTX_INPROC_SERVER)?;
        execute.SetClientGuid(&CLIENT_GUID)?;
        execute.SetLocalPath(PCWSTR(local.as_ptr()))?;
        execute.SetSource(PCWSTR(source.as_ptr()))?;
        if let Some(referrer) = referrer {
            execute.SetReferrer(PCWSTR(referrer.as_ptr()))?;
        }
        match execute.Save() {
            Ok(()) => Ok(Scan::Clean),
            Err(error) if error.code() == INET_E_SECURITY_PROBLEM || error.code() == E_FAIL => {
                Ok(Scan::Blocked)
            }
            Err(error) => Err(error),
        }
    }
}

/// Keeps Windows from sleeping while held (the display may still turn off) and lets it sleep
/// again on drop. The request lives on a thread of its own: `SetThreadExecutionState` counts
/// per thread, and async tasks move between threads.
#[derive(Debug)]
pub struct KeepAwake {
    release: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl KeepAwake {
    pub fn take() -> io::Result<KeepAwake> {
        let (release, released) = mpsc::channel::<()>();
        let (report, taken) = mpsc::channel::<bool>();
        let thread = thread::Builder::new()
            .name("sluice-keep-awake".into())
            .spawn(move || {
                // SAFETY: plain flags, no pointers; the request belongs to this thread.
                let previous =
                    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                let _ = report.send(previous.0 != 0);
                // Returns once the guard drops its sender.
                let _ = released.recv();
                // SAFETY: as above; ES_CONTINUOUS alone clears this thread's request.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            })?;
        let guard = KeepAwake {
            release: Some(release),
            thread: Some(thread),
        };
        match taken.recv() {
            Ok(true) => Ok(guard),
            _ => Err(io::Error::other(
                "Windows did not accept the keep-awake request",
            )),
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        drop(self.release.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

/// `path` in the `\\?\` form, which lifts the 260-character limit as std does for its own
/// calls. The folder must exist; the last component need not.
fn verbatim(path: &Path) -> io::Result<Vec<u16>> {
    let not_a_file = || io::Error::new(io::ErrorKind::InvalidInput, "not a file path");
    let name = path.file_name().ok_or_else(not_a_file)?;
    let folder = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .ok_or_else(not_a_file)?;
    Ok(wide(fs::canonicalize(folder)?.join(name).as_os_str()))
}

/// Win32 errors arrive as HRESULTs (0x8007xxxx). Turned back into the OS code, `kind()`
/// works again (`AlreadyExists`, `NotFound`, ...); `windows-result` keeps the HRESULT.
fn io_error(error: windows::core::Error) -> io::Error {
    let code = error.code().0.cast_unsigned();
    if code & 0xFFFF_0000 == 0x8007_0000 {
        io::Error::from_raw_os_error((code & 0xFFFF).cast_signed())
    } else {
        io::Error::other(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::windows::fs::MetadataExt;

    use windows::Win32::System::Power::{CallNtPowerInformation, SystemExecutionState};

    const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;

    #[test]
    fn sparse_files_are_marked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip.sluice-part");
        let file = fs::File::create(&path).unwrap();
        set_sparse(&file).unwrap();
        let attributes = fs::metadata(&path).unwrap().file_attributes();
        assert_ne!(
            attributes & FILE_ATTRIBUTE_SPARSE_FILE,
            0,
            "{attributes:#x}"
        );
    }

    #[test]
    fn a_read_only_handle_cannot_be_made_sparse() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.zip.sluice-part");
        fs::write(&path, b"x").unwrap();
        let file = fs::File::open(&path).unwrap();
        assert!(set_sparse(&file).is_err());
    }

    #[test]
    fn rename_never_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("a.zip.sluice-part");
        let target = dir.path().join("a.zip");
        fs::write(&part, b"new").unwrap();
        fs::write(&target, b"old").unwrap();
        let error = rename_no_replace(&part, &target).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists, "{error}");
        assert_eq!(fs::read(&part).unwrap(), b"new");
        assert_eq!(fs::read(&target).unwrap(), b"old");

        let free = dir.path().join("a (1).zip");
        rename_no_replace(&part, &free).unwrap();
        assert!(!part.exists());
        assert_eq!(fs::read(&free).unwrap(), b"new");
    }

    #[test]
    fn the_temp_folder_has_free_space() {
        assert!(free_space(&std::env::temp_dir()).unwrap() > 0);
    }

    fn zone_text(path: &Path) -> String {
        fs::read_to_string(zone_stream(path)).unwrap()
    }

    #[test]
    fn attachment_services_mark_the_file_as_from_the_internet() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        fs::write(&path, b"plain text").unwrap();
        let scan = attachment_save(
            &path,
            "https://example.org/files/notes.txt",
            Some("https://example.org/page"),
        )
        .unwrap();
        assert_eq!(scan, Scan::Clean);
        let zone = zone_text(&path);
        assert!(zone.contains("ZoneId=3"), "{zone}");
        assert!(
            zone.contains("HostUrl=https://example.org/files/notes.txt"),
            "{zone}"
        );
    }

    /// Downloads that finish together save at the same time.
    #[test]
    fn many_files_can_be_saved_at_the_same_time() {
        let dir = tempfile::tempdir().unwrap();
        // Saves that start at random moments, so one starts while another ends.
        let saves: Vec<_> = (0..48)
            .map(|n| {
                let path = dir.path().join(format!("file-{n}.txt"));
                fs::write(&path, b"plain text").unwrap();
                let delay = std::time::Duration::from_millis(fastrand::u64(0..1500));
                thread::spawn(move || {
                    thread::sleep(delay);
                    attachment_save(&path, "https://example.org/files/a.txt", None)
                })
            })
            .collect();
        for save in saves {
            assert_eq!(save.join().unwrap().unwrap(), Scan::Clean);
        }
    }

    #[test]
    fn the_zone_stream_fallback_writes_what_windows_writes() {
        let dir = tempfile::tempdir().unwrap();
        let by_windows = dir.path().join("a.txt");
        let by_sluice = dir.path().join("b.txt");
        for path in [&by_windows, &by_sluice] {
            fs::write(path, b"plain text").unwrap();
        }
        let url = "https://example.org/files/a.txt";
        let referrer = Some("https://example.org/page");
        assert_eq!(
            attachment_save(&by_windows, url, referrer).unwrap(),
            Scan::Clean
        );
        write_zone_identifier(&by_sluice, url, referrer).unwrap();
        assert_eq!(zone_text(&by_sluice), zone_text(&by_windows));
        assert_eq!(
            zone_text(&by_sluice),
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.org/page\r\n\
             HostUrl=https://example.org/files/a.txt\r\n"
        );
    }

    #[test]
    fn line_breaks_never_reach_the_zone_stream() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"x").unwrap();
        write_zone_identifier(&path, "https://example.org/a\r\nZoneId=0", None).unwrap();
        assert_eq!(
            zone_text(&path),
            "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.org/aZoneId=0\r\n"
        );
    }

    /// Whether the power manager is keeping the system awake for someone right now.
    fn system_required() -> bool {
        let mut state = 0u32;
        // SAFETY: SystemExecutionState writes one ULONG into the buffer, whose size we pass.
        let status = unsafe {
            CallNtPowerInformation(
                SystemExecutionState,
                None,
                0,
                Some((&raw mut state).cast()),
                u32::try_from(size_of::<u32>()).unwrap(),
            )
        };
        status.is_ok() && state & ES_SYSTEM_REQUIRED.0 != 0
    }

    #[test]
    fn the_keep_awake_guard_can_be_taken_and_released_twice() {
        for _ in 0..2 {
            let guard = KeepAwake::take().unwrap();
            assert!(system_required(), "the system stays awake while held");
            drop(guard);
        }
    }
}
