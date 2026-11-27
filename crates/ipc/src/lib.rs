//! Named-pipe transport between the Sluice host and app (Windows).
//!
//! The pipe is owned by, and open only to, the current user; remote clients are rejected;
//! the app refuses to start its pipe when another process already owns the name; clients
//! refuse a pipe owned by anyone else. Unsafe Win32 calls live only in `security` and
//! `server`.

pub mod client;
pub mod frame;
pub mod name;
#[allow(unsafe_code)]
pub mod security;
#[allow(unsafe_code)]
pub mod server;

pub use client::{ConnectError, connect};
pub use frame::{FrameError, MAX_FRAME_BYTES, read_frame, write_frame};
pub use name::PipeName;
pub use server::PipeServer;
