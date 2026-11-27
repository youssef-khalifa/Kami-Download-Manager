//! Small value types shared by the wire format and the engine's database rows.

string_enum! {
    /// Stored status of a download (see the database design for the meaning of each).
    pub enum DownloadStatus {
        Queued => "queued",
        Active => "active",
        Paused => "paused",
        Completed => "completed",
        Failed => "failed",
    }
}

string_enum! {
    /// Where a download came from.
    pub enum DownloadSource {
        Manual => "manual",
        Browser => "browser",
        CommandLine => "command_line",
    }
}

string_enum! {
    /// Which browser an offer came from.
    pub enum BrowserKind {
        Chrome => "chrome",
        Edge => "edge",
        Firefox => "firefox",
        Other => "other",
    }
}

string_enum! {
    /// How a new download starts: at the end of the Main queue, at once outside the
    /// queues, or paused outside the queues.
    #[derive(Default)]
    pub enum StartMode {
        #[default]
        Queue => "queue",
        Now => "now",
        Paused => "paused",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_parse_back() {
        for status in DownloadStatus::ALL {
            assert_eq!(DownloadStatus::parse(status.as_str()), Some(*status));
        }
        assert_eq!(DownloadSource::CommandLine.as_str(), "command_line");
        assert_eq!(BrowserKind::parse("edge"), Some(BrowserKind::Edge));
        assert_eq!(BrowserKind::parse("Edge"), None);
        assert_eq!(StartMode::default(), StartMode::Queue);
    }

    #[test]
    fn serde_uses_the_same_spelling() {
        let json = serde_json::to_string(&DownloadStatus::Completed).unwrap();
        assert_eq!(json, "\"completed\"");
        let mode: StartMode = serde_json::from_str("\"now\"").unwrap();
        assert_eq!(mode, StartMode::Now);
    }
}
