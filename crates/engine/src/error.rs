use std::path::PathBuf;

use sluice_protocol::{DownloadStatus, ErrorBody, ErrorCode};

use crate::model::DownloadId;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Input failed validation; carries the code (`invalid_request`, `unsupported_scheme`,
    /// `too_large`) and the field.
    #[error("{0}")]
    Invalid(ErrorBody),
    #[error("download {0} not found")]
    NotFound(DownloadId),
    #[error("another unfinished download already writes {0}")]
    TargetInUse(PathBuf),
    /// The action does not fit the download's status (start a completed one, and so on).
    #[error("download {id} is {status}")]
    WrongStatus {
        id: DownloadId,
        status: DownloadStatus,
    },
    /// `start` or `pause` after `shutdown`.
    #[error("Sluice is shutting down")]
    Stopped,
    /// A rule between rows or values was about to break, for example a segment map that does
    /// not cover the file; nothing was written.
    #[error("inconsistent download state: {0}")]
    Inconsistent(String),
    #[error(
        "the database was written by a newer Sluice (schema {found}, this build knows {known})"
    )]
    DatabaseTooNew { found: u32, known: u32 },
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("disk error: {0}")]
    Io(#[from] std::io::Error),
    #[error("HTTP client error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("background task failed: {0}")]
    Task(String),
}

impl EngineError {
    pub fn code(&self) -> ErrorCode {
        match self {
            EngineError::Invalid(body) => body.code,
            EngineError::NotFound(_) => ErrorCode::NotFound,
            EngineError::TargetInUse(_) | EngineError::WrongStatus { .. } => ErrorCode::Conflict,
            EngineError::Stopped => ErrorCode::AppUnavailable,
            EngineError::DatabaseTooNew { .. } | EngineError::Database(_) => ErrorCode::Database,
            EngineError::Io(_) => ErrorCode::Io,
            EngineError::Http(_) | EngineError::Task(_) | EngineError::Inconsistent(_) => {
                ErrorCode::Internal
            }
        }
    }

    /// The wire form. Database, HTTP-client and task errors get a generic message; the
    /// details belong in the log, not in the interface or the browser.
    pub fn to_body(&self) -> ErrorBody {
        match self {
            EngineError::Invalid(body) => body.clone(),
            EngineError::NotFound(_) | EngineError::WrongStatus { .. } => {
                ErrorBody::new(self.code(), self.to_string()).with_field("id")
            }
            EngineError::TargetInUse(_)
            | EngineError::Stopped
            | EngineError::DatabaseTooNew { .. }
            | EngineError::Io(_) => ErrorBody::new(self.code(), self.to_string()),
            EngineError::Database(_) => ErrorBody::new(
                ErrorCode::Database,
                "The download database could not be read or written",
            ),
            EngineError::Http(_) | EngineError::Task(_) | EngineError::Inconsistent(_) => {
                ErrorBody::internal("Something went wrong inside Sluice")
            }
        }
    }

    /// True for errors that point at a bug or a broken machine rather than at the input.
    pub fn is_internal(&self) -> bool {
        matches!(
            self,
            EngineError::Database(_)
                | EngineError::Http(_)
                | EngineError::Task(_)
                | EngineError::Inconsistent(_)
                | EngineError::DatabaseTooNew { .. }
        )
    }
}

impl From<ErrorBody> for EngineError {
    fn from(body: ErrorBody) -> Self {
        EngineError::Invalid(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-03: a broken invariant is `internal`, and its details stay in the log.
    #[test]
    fn an_inconsistent_state_is_internal_and_keeps_its_details_out_of_the_answer() {
        let error = EngineError::Inconsistent("segment 3 overlaps segment 4".into());
        assert_eq!(error.code(), ErrorCode::Internal);
        assert!(error.is_internal());
        let body = error.to_body();
        assert_eq!(body.code, ErrorCode::Internal);
        assert_eq!(body.message, "Something went wrong inside Sluice");
    }
}
