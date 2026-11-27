use std::io;
use std::os::windows::io::AsRawHandle;
use std::time::Duration;

use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::time::{Instant, sleep};
use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

use crate::name::PipeName;
use crate::security::{current_user_sid, owner_sid};

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("the app is not running (no pipe {0})")]
    NotRunning(String),
    #[error("the pipe {0} is owned by another user; refusing to use it")]
    WrongOwner(String),
    #[error("pipe error: {0}")]
    Io(#[from] io::Error),
}

/// Opens the app's pipe, waiting up to `busy_wait` while every instance is busy, and checks
/// that the pipe is owned by the current user (a pipe created first by another user would
/// otherwise receive this user's offers).
pub async fn connect(
    name: &PipeName,
    busy_wait: Duration,
) -> Result<NamedPipeClient, ConnectError> {
    let deadline = Instant::now() + busy_wait;
    let client = loop {
        match ClientOptions::new().open(name.as_str()) {
            Ok(client) => break client,
            Err(error)
                if error.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)
                    && Instant::now() < deadline =>
            {
                sleep(Duration::from_millis(50)).await;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(ConnectError::NotRunning(name.to_string()));
            }
            Err(error) => return Err(error.into()),
        }
    };
    if owner_sid(client.as_raw_handle())? != current_user_sid()? {
        return Err(ConnectError::WrongOwner(name.to_string()));
    }
    Ok(client)
}
