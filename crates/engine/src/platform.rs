//! The Windows calls the transfers need (plan B17): the sparse flag, rename without replace,
//! free space, Attachment Services with the zone-stream fallback, keep-awake, and the job that
//! ends FFmpeg with Sluice (media capture). The only engine module allowed `unsafe`; every
//! block says why it is sound.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{
    E_FAIL, ERROR_SHARING_VIOLATION, ERROR_VIRUS_DELETED, ERROR_VIRUS_INFECTED, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, COWAIT_DISPATCH_CALLS,
    COWAIT_DISPATCH_WINDOW_MESSAGES, CoCreateInstance, CoInitializeEx, CoUninitialize,
    CoWaitForMultipleHandles,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::FSCTL_SET_SPARSE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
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
/// lines of their own. Fails with `NotFound` when the file is gone. A file the antivirus does
/// not let anyone open is [`Scan::Blocked`]. May wait about a second while another program
/// holds the file with delete access (V9-2), so callers keep it off the async threads.
pub fn write_zone_identifier(
    path: &Path,
    host_url: &str,
    referrer: Option<&str>,
) -> io::Result<Scan> {
    write_zone_with(path, host_url, referrer, hold_patiently)
}

/// [`write_zone_identifier`], holding the file through `open`, where a test can stand in for
/// the antivirus.
fn write_zone_with(
    path: &Path,
    host_url: &str,
    referrer: Option<&str>,
    open: impl FnOnce(&Path) -> io::Result<File>,
) -> io::Result<Scan> {
    // Writing a stream of a missing file creates the file, so the file is held until the
    // write is done.
    let _file = match open(path) {
        Ok(file) => file,
        Err(error) => return verdict(error),
    };
    let one_line = |value: &str| value.replace(['\r', '\n'], "");
    let mut text = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(referrer) = referrer {
        text.push_str(&format!("ReferrerUrl={}\r\n", one_line(referrer)));
    }
    text.push_str(&format!("HostUrl={}\r\n", one_line(host_url)));
    fs::write(zone_stream(path), text)?;
    Ok(Scan::Clean)
}

/// Opens `path` without `FILE_SHARE_DELETE` (N3b). While the handle lives, nobody can delete
/// or rename the file, so a write to one of its streams cannot create it again.
fn hold(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .open(path)
}

/// How many times [`hold_patiently`] tries again, and the pause before each: about a second
/// in all.
const HOLD_RETRIES: u32 = 10;
const HOLD_PAUSE: Duration = Duration::from_millis(100);

/// [`hold`], tried again for about a second while another program has the file open with
/// delete access (V9-2). `hold` does not share delete, so such a handle makes it fail with
/// `ERROR_SHARING_VIOLATION` until the handle closes.
fn hold_patiently(path: &Path) -> io::Result<File> {
    let mut tries = 1;
    loop {
        match hold(path) {
            Err(error)
                if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0.cast_signed())
                    && tries <= HOLD_RETRIES =>
            {
                tries += 1;
                thread::sleep(HOLD_PAUSE);
            }
            held => return held,
        }
    }
}

/// The antivirus's verdict in an error from opening a file (N3a): Windows refuses to open a
/// file the antivirus flagged with `ERROR_VIRUS_INFECTED` or `ERROR_VIRUS_DELETED`. Other
/// errors pass through.
fn verdict(error: io::Error) -> io::Result<Scan> {
    let refused = [ERROR_VIRUS_INFECTED, ERROR_VIRUS_DELETED]
        .iter()
        .any(|code| error.raw_os_error() == Some(code.0.cast_signed()));
    if refused {
        Ok(Scan::Blocked)
    } else {
        Err(error)
    }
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
/// applies the zone policy, writes `Zone.Identifier` and runs the antivirus. Blocks until the
/// scan ends. Files go through one at a time, on the thread described at [`Service`].
///
/// An error means the service could not be used: the caller then writes the zone stream
/// itself with [`write_zone_identifier`].
pub fn attachment_save(path: &Path, source_url: &str, referrer: Option<&str>) -> io::Result<Scan> {
    let (reply, answer) = mpsc::channel();
    Service::get()?.submit(Save {
        local: wide(path.as_os_str()),
        source: wide(OsStr::new(source_url)),
        referrer: referrer.map(|referrer| wide(OsStr::new(referrer))),
        reply,
    })?;
    let scan = answer.recv().map_err(|_| stopped())??;
    match scan {
        // The antivirus may remove a file even when Save reports success.
        Scan::Clean if !path.exists() => Ok(Scan::Blocked),
        scan => Ok(scan),
    }
}

/// One finished file for Attachment Services, and where its answer goes.
struct Save {
    local: Vec<u16>,
    source: Vec<u16>,
    referrer: Option<Vec<u16>>,
    reply: mpsc::Sender<io::Result<Scan>>,
}

/// The one thread that talks to Attachment Services, started by the first save. It enters a
/// single-threaded apartment once, keeps it for the life of the process and saves the files
/// in turn. A new apartment for each file, on threads that came and went, made SHELL32 end a
/// busy process (0xC0000409) once saves overlapped. Chromium also saves from one such thread.
struct Service {
    saves: mpsc::Sender<Save>,
    /// Set after each send. Between files the thread waits on it in `CoWaitForMultipleHandles`,
    /// which dispatches COM calls and window messages meanwhile, as an apartment thread must.
    wake: Arc<OwnedHandle>,
}

impl Service {
    /// The running service. When it could not start, every save gets that error and the caller
    /// falls back to writing the zone stream.
    fn get() -> io::Result<&'static Service> {
        static SERVICE: OnceLock<Result<Service, String>> = OnceLock::new();
        SERVICE
            .get_or_init(|| Service::start().map_err(|error| error.to_string()))
            .as_ref()
            .map_err(|reason| io::Error::other(reason.clone()))
    }

    fn start() -> io::Result<Service> {
        // SAFETY: no security attributes and no name; an auto-reset event that starts unset.
        let event =
            unsafe { CreateEventW(None, false, false, PCWSTR::null()) }.map_err(io_error)?;
        // SAFETY: CreateEventW has just returned this handle and nothing else owns it.
        let wake = Arc::new(unsafe { OwnedHandle::from_raw_handle(event.0) });
        let (saves, queue) = mpsc::channel();
        let (entered, started) = mpsc::channel();
        let waiter = Arc::clone(&wake);
        thread::Builder::new()
            .name("sluice-attachment".into())
            .spawn(move || serve(&queue, &waiter, &entered))?;
        started.recv().map_err(|_| stopped())??;
        Ok(Service { saves, wake })
    }

    fn submit(&self, save: Save) -> io::Result<()> {
        self.saves.send(save).map_err(|_| stopped())?;
        // SAFETY: `wake` is an open event handle, owned by this service.
        unsafe { SetEvent(HANDLE(self.wake.as_raw_handle())) }.map_err(io_error)
    }
}

/// The service thread. It stops only when its wait fails; the saves still queued then get no
/// answer, and the ones after them no service.
fn serve(queue: &mpsc::Receiver<Save>, wake: &OwnedHandle, entered: &mpsc::Sender<io::Result<()>>) {
    // SAFETY: the thread is new and enters an apartment once. It leaves only on the way out
    // below, after every interface of a save has been released.
    let apartment =
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.ok();
    let ready = apartment.is_ok();
    let _ = entered.send(apartment.map_err(io_error));
    if !ready {
        return;
    }
    let dispatch = (COWAIT_DISPATCH_CALLS.0 | COWAIT_DISPATCH_WINDOW_MESSAGES.0).cast_unsigned();
    loop {
        match queue.try_recv() {
            Ok(save) => {
                let scan = save_with_service(&save.local, &save.source, save.referrer.as_deref())
                    .map_err(io_error);
                // A caller that went away needs no answer.
                let _ = save.reply.send(scan);
            }
            Err(mpsc::TryRecvError::Empty) => {
                // SAFETY: `wake` is open for as long as this thread holds it; the wait runs on
                // this thread's own apartment and writes only the index it returns.
                let woken = unsafe {
                    CoWaitForMultipleHandles(dispatch, INFINITE, &[HANDLE(wake.as_raw_handle())])
                };
                if woken.is_err() {
                    break;
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => break,
        }
    }
    // SAFETY: balances the CoInitializeEx above; no interface of a save is still held.
    unsafe { CoUninitialize() };
}

fn stopped() -> io::Error {
    io::Error::other("the Attachment Services thread stopped")
}

fn save_with_service(
    local: &[u16],
    source: &[u16],
    referrer: Option<&[u16]>,
) -> windows::core::Result<Scan> {
    // SAFETY: called only by `serve`, inside the single-threaded apartment the service
    // requires. `execute` is released when it drops at the end of this block, so no interface
    // outlives the save. Every string is NUL-terminated UTF-16 that outlives its call.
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
            Err(error) if blocked_by(error.code()) => Ok(Scan::Blocked),
            Err(error) => Err(error),
        }
    }
}

/// `ERROR_VIRUS_INFECTED` and `ERROR_VIRUS_DELETED` as HRESULTs.
const VIRUS_INFECTED: HRESULT = HRESULT(0x8007_00E1_u32.cast_signed());
const VIRUS_DELETED: HRESULT = HRESULT(0x8007_00E2_u32.cast_signed());

/// Whether a `Save` failure is the policy's or the antivirus's verdict on the file.
fn blocked_by(code: HRESULT) -> bool {
    [
        INET_E_SECURITY_PROBLEM,
        E_FAIL,
        VIRUS_INFECTED,
        VIRUS_DELETED,
    ]
    .contains(&code)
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

/// A job object that ends every process in it when its last handle closes. Windows closes
/// the handles of a process that ends, so a job Sluice holds ends its processes with Sluice,
/// however Sluice ends (media capture, G "Crash").
#[derive(Debug)]
pub struct KillJob(OwnedHandle);

impl KillJob {
    pub fn new() -> io::Result<KillJob> {
        // SAFETY: no security attributes and no name: a new job no other process can open.
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(io_error)?;
        // SAFETY: CreateJobObjectW has just returned this handle and nothing else owns it.
        let job = KillJob(unsafe { OwnedHandle::from_raw_handle(job.0) });
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = u32::try_from(size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
            .map_err(io::Error::other)?;
        // SAFETY: the job handle is open. Windows reads `size` bytes from `limits`, which is
        // that large and lives until the call returns, and writes nothing.
        unsafe {
            SetInformationJobObject(
                HANDLE(job.0.as_raw_handle()),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size,
            )
        }
        .map_err(io_error)?;
        Ok(job)
    }

    /// Puts the process `process` in the job. It must be an open handle of a live process with
    /// `PROCESS_SET_QUOTA` and `PROCESS_TERMINATE` access, as the handle of a child Sluice
    /// started is; Windows refuses anything else.
    pub fn assign(&self, process: RawHandle) -> io::Result<()> {
        // SAFETY: the job handle is open, and Windows checks `process` before it uses it.
        unsafe { AssignProcessToJobObject(HANDLE(self.0.as_raw_handle()), HANDLE(process)) }
            .map_err(io_error)
    }
}

/// Puts `process`, a child Sluice started, in the job that ends it when Sluice ends (see
/// [`KillJob::assign`] for the handle). The first call makes the job, which stays open for
/// the life of the process.
pub fn end_with_sluice(process: RawHandle) -> io::Result<()> {
    static JOB: OnceLock<Result<KillJob, String>> = OnceLock::new();
    JOB.get_or_init(|| KillJob::new().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|reason| io::Error::other(reason.clone()))?
        .assign(process)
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
/// works again (`AlreadyExists`, `NotFound`, ...). Other errors keep only their text and
/// code: a `windows` error can hold the thread's COM error object, which must not leave its
/// apartment.
fn io_error(error: windows::core::Error) -> io::Error {
    let code = error.code().0.cast_unsigned();
    if code & 0xFFFF_0000 == 0x8007_0000 {
        io::Error::from_raw_os_error((code & 0xFFFF).cast_signed())
    } else {
        io::Error::other(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::windows::fs::MetadataExt;
    use std::time::Instant;

    use windows::Win32::Storage::FileSystem::{DELETE, FILE_SHARE_DELETE};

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

    /// Downloads that finish together queue for the one service thread: each file still gets
    /// its own answer and its own mark.
    #[test]
    fn many_files_can_be_saved_at_the_same_time() {
        let dir = tempfile::tempdir().unwrap();
        // Saves that start at random moments, so one arrives while another runs.
        let saves: Vec<_> = (0..48)
            .map(|n| {
                let path = dir.path().join(format!("file-{n}.txt"));
                fs::write(&path, b"plain text").unwrap();
                let delay = std::time::Duration::from_millis(fastrand::u64(0..800));
                thread::spawn(move || {
                    thread::sleep(delay);
                    let url = format!("https://example.org/files/{n}.txt");
                    let scan = attachment_save(&path, &url, None).unwrap();
                    (scan, zone_text(&path), url)
                })
            })
            .collect();
        for save in saves {
            let (scan, zone, url) = save.join().unwrap();
            assert_eq!(scan, Scan::Clean);
            assert!(zone.contains(&format!("HostUrl={url}\r\n")), "{zone}");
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

    /// R8-2: on NTFS, writing a stream of a missing file creates the file. The fallback must
    /// not bring back, empty, a file the antivirus removed.
    #[test]
    fn the_zone_stream_fallback_never_brings_back_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone.txt");
        let error = write_zone_identifier(&gone, "https://example.org/gone.txt", None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
        assert!(!gone.exists(), "the fallback created the file");
    }

    /// Step 8 re-review N3b: while the fallback holds the file, nobody can delete it, so the
    /// stream write cannot create it again under the same name.
    #[test]
    fn a_held_file_cannot_be_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"x").unwrap();
        let held = hold(&path).unwrap();
        let removed = fs::remove_file(&path);
        assert!(removed.is_err(), "deleted while held");
        assert!(path.exists());
        drop(held);
        fs::remove_file(&path).unwrap();
    }

    /// Step 8 re-review N3a: when the antivirus refuses to open the file, that is its verdict,
    /// not a failure to mark the file.
    #[test]
    fn an_open_the_antivirus_refuses_counts_as_blocked() {
        // ERROR_VIRUS_INFECTED and ERROR_VIRUS_DELETED.
        for code in [225, 226] {
            let scan = verdict(io::Error::from_raw_os_error(code));
            assert!(matches!(scan, Ok(Scan::Blocked)), "{code}: {scan:?}");
        }
        let denied = verdict(io::Error::from_raw_os_error(5)).unwrap_err();
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
        let gone = verdict(io::Error::from(io::ErrorKind::NotFound)).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
    }

    /// Step 8 third review, N3a's wiring: when the antivirus refuses the fallback's open, the
    /// fallback reports that verdict, and it writes nothing.
    #[test]
    fn the_fallback_reports_an_open_the_antivirus_refuses_as_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"x").unwrap();
        // ERROR_VIRUS_INFECTED and ERROR_VIRUS_DELETED.
        for code in [225, 226] {
            let scan = write_zone_with(&path, "https://example.org/a.txt", None, |_| {
                Err(io::Error::from_raw_os_error(code))
            });
            assert!(matches!(scan, Ok(Scan::Blocked)), "{code}: {scan:?}");
        }
        assert!(
            fs::read_to_string(zone_stream(&path)).is_err(),
            "marked a file it never held"
        );
    }

    /// The file open with delete access, sharing everything, as a program that may move or
    /// delete it holds it.
    fn with_delete_access(path: &Path) -> File {
        fs::OpenOptions::new()
            .access_mode(DELETE.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
            .open(path)
            .unwrap()
    }

    /// Step 9 V9-2: `hold` does not share delete (N3b), so while another program has the file
    /// open with delete access it fails with a sharing violation. The fallback tries again for
    /// about a second instead of leaving the file unmarked.
    #[test]
    fn the_fallback_waits_for_a_program_that_holds_the_file_with_delete_access() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"x").unwrap();
        let other = with_delete_access(&path);
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            drop(other);
        });
        let scan = write_zone_identifier(&path, "https://example.org/a.txt", None);
        release.join().unwrap();
        assert!(matches!(scan, Ok(Scan::Clean)), "{scan:?}");
        assert_eq!(
            zone_text(&path),
            "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.org/a.txt\r\n"
        );
    }

    /// Step 10 on the third rework: V9-2 waits only out a sharing violation. A file that is
    /// gone is reported at once.
    #[test]
    fn the_fallback_reports_a_missing_file_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone.txt");
        let started = Instant::now();
        let error = write_zone_identifier(&gone, "https://example.org/gone.txt", None).unwrap_err();
        let waited = started.elapsed();
        assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
        assert!(waited < HOLD_PAUSE, "{waited:?}");
    }

    /// V9-2's wait ends: a handle that stays open leaves the file unmarked after about a
    /// second, with the sharing violation.
    #[test]
    fn the_fallback_gives_up_on_a_file_held_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"x").unwrap();
        let _other = with_delete_access(&path);
        let started = Instant::now();
        let error = write_zone_identifier(&path, "https://example.org/a.txt", None).unwrap_err();
        let waited = started.elapsed();
        assert_eq!(error.raw_os_error(), Some(32), "{error}");
        assert!(
            (Duration::from_secs(1)..Duration::from_secs(5)).contains(&waited),
            "{waited:?}"
        );
    }

    #[test]
    fn the_antivirus_answers_count_as_blocked() {
        const ERROR_VIRUS_INFECTED: HRESULT = HRESULT(0x8007_00E1_u32.cast_signed());
        const ERROR_VIRUS_DELETED: HRESULT = HRESULT(0x8007_00E2_u32.cast_signed());
        for code in [
            INET_E_SECURITY_PROBLEM,
            E_FAIL,
            ERROR_VIRUS_INFECTED,
            ERROR_VIRUS_DELETED,
        ] {
            assert!(blocked_by(code), "{code:?}");
        }
        // Not a verdict: the caller looks at whether the file is still there.
        let file_not_found = HRESULT(0x8007_0002_u32.cast_signed());
        assert!(!blocked_by(file_not_found));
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

    /// A process that runs for half a minute unless something ends it.
    fn long_ping() -> std::process::Child {
        std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap()
    }

    /// Media capture, G "Running it": a process in a kill-on-close job ends when the job's
    /// last handle closes, as it does when Sluice ends, however it ends.
    #[test]
    fn a_process_in_the_job_ends_when_the_job_closes() {
        let mut child = long_ping();
        let job = KillJob::new().unwrap();
        job.assign(child.as_raw_handle()).unwrap();
        let started = Instant::now();
        drop(job);
        child.wait().unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_child_is_tied_to_sluice() {
        let mut child = long_ping();
        end_with_sluice(child.as_raw_handle()).unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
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
