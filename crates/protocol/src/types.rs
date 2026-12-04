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

string_enum! {
    /// How a stream download is described. A file download has no stream kind.
    pub enum StreamKind {
        Hls => "hls",
        Dash => "dash",
    }
}

string_enum! {
    /// What a stream download holds, once its first start has chosen the tracks.
    pub enum StreamMedia {
        Video => "video",
        Audio => "audio",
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
    fn stream_values_have_their_spelling() {
        assert_eq!(StreamKind::ALL, &[StreamKind::Hls, StreamKind::Dash]);
        assert_eq!(StreamKind::parse("hls"), Some(StreamKind::Hls));
        assert_eq!(StreamKind::Dash.as_str(), "dash");
        assert_eq!(StreamMedia::ALL, &[StreamMedia::Video, StreamMedia::Audio]);
        assert_eq!(StreamMedia::parse("audio"), Some(StreamMedia::Audio));
        assert_eq!(
            serde_json::to_string(&StreamMedia::Video).unwrap(),
            "\"video\""
        );
        // A file is the absence of a stream, never a third kind.
        assert!(serde_json::from_str::<StreamKind>("\"file\"").is_err());
    }

    #[test]
    fn serde_uses_the_same_spelling() {
        let json = serde_json::to_string(&DownloadStatus::Completed).unwrap();
        assert_eq!(json, "\"completed\"");
        let mode: StartMode = serde_json::from_str("\"now\"").unwrap();
        assert_eq!(mode, StartMode::Now);
    }
}
