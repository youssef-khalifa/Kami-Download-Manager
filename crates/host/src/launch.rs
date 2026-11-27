//! Starting the app in the tray when an offer arrives while it is closed.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
const ERROR_ACCESS_DENIED: i32 = 5;

/// The app is installed next to the host.
pub fn app_path_next_to(host: &Path) -> PathBuf {
    host.with_file_name("sluice.exe")
}

/// Starts `sluice.exe --background`. The child never inherits the host's stdin and stdout
/// (they are the browser's pipes) and leaves the browser's job object when the job allows
/// it, so closing the browser does not close the app.
pub fn start_app(path: &Path) -> io::Result<()> {
    let spawn = |flags: u32| {
        Command::new(path)
            .arg("--background")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
    };
    match spawn(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB) {
        Ok(_) => Ok(()),
        Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED) => {
            spawn(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP).map(drop)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_sits_next_to_the_host() {
        assert_eq!(
            app_path_next_to(Path::new(r"C:\Programs\Sluice\sluice-host.exe")),
            PathBuf::from(r"C:\Programs\Sluice\sluice.exe")
        );
    }

    #[test]
    fn a_missing_app_is_an_error() {
        assert!(start_app(Path::new(r"C:\definitely\not\here\sluice.exe")).is_err());
    }
}
