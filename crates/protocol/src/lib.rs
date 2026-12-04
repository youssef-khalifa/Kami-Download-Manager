//! Wire vocabulary shared by the Sluice app, the native-messaging host and the interface.
//!
//! Everything here is plain data with serde derives, so the crate also builds for
//! `wasm32-unknown-unknown`. JSON field names are snake_case, unknown fields are ignored,
//! and every error on every surface is an [`ErrorBody`].

#[macro_use]
mod macros;

pub mod browser;
pub mod envelope;
pub mod error;
pub mod settings;
pub mod types;
pub mod ui;
pub mod validate;

pub use envelope::Envelope;
pub use error::{ErrorBody, ErrorCode};
pub use settings::{Settings, SettingsPatch};
pub use types::{BrowserKind, DownloadSource, DownloadStatus, StartMode, StreamKind, StreamMedia};

/// Version of the browser and pipe protocol: the `v` field of every envelope.
pub const PROTOCOL_VERSION: u16 = 1;
