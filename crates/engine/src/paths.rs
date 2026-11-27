//! Where Sluice keeps its data.

use std::io;
use std::path::{Path, PathBuf};

/// Name of the per-user data folder under `%LOCALAPPDATA%`.
pub const APP_FOLDER: &str = "Sluice";

/// The data folder and the files inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirs {
    root: PathBuf,
}

impl DataDirs {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `%LOCALAPPDATA%\Sluice`, when Windows reports a local application-data folder.
    pub fn default_root() -> Option<PathBuf> {
        dirs::data_local_dir().map(|dir| dir.join(APP_FOLDER))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn database(&self) -> PathBuf {
        self.root.join("sluice.db")
    }

    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// Creates the data and log folders when missing.
    pub fn ensure(&self) -> io::Result<()> {
        std::fs::create_dir_all(self.logs())
    }
}

/// The Windows Downloads folder of the current user.
pub fn default_download_dir() -> Option<PathBuf> {
    dirs::download_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_live_under_the_root() {
        let dirs = DataDirs::new(r"C:\data\Sluice");
        assert_eq!(dirs.database(), PathBuf::from(r"C:\data\Sluice\sluice.db"));
        assert_eq!(dirs.logs(), PathBuf::from(r"C:\data\Sluice\logs"));
    }
}
