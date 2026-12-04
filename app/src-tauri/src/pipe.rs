//! The app's end of the browser pipe (API design, surfaces B and C). Every message is
//! untrusted: the host checked the envelope, and the app checks it again with every body.
//! At most 8 hosts at a time, each limited to 20 messages per second (burst 40), and 2 probes
//! in flight per host (E15).

use std::sync::Arc;
use std::time::Duration;

use sluice_engine::{Engine, EngineError, NewDownload};
use sluice_ipc::{FrameError, MAX_FRAME_BYTES, PipeName, PipeServer, read_frame, write_frame};
use sluice_protocol::browser::{
    ClientHello, HOST_REQUEST_ID, Hello, HostFamily, Offer, OfferResult, OfferSource, ProbeMedia,
    ServerHello, Welcome, kind,
};
use sluice_protocol::{BrowserKind, DownloadSource, Envelope, ErrorBody, ErrorCode, StartMode};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout};
use tracing::{debug, error, info, warn};

use crate::state::BrowserCount;

pub const MAX_CONNECTIONS: usize = 8;
const RATE_PER_SECOND: f64 = 20.0;
const BURST: f64 = 40.0;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// Probes in flight on one connection (E15).
const MAX_PROBES: usize = 2;
/// Replies waiting for the connection's writer.
const REPLY_QUEUE: usize = 16;
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Told the new number of connected browsers after every change.
pub type OnBrowsers = Arc<dyn Fn(u32) + Send + Sync>;

#[derive(Clone)]
pub struct Service {
    engine: Engine,
    browsers: BrowserCount,
    on_browsers: OnBrowsers,
}

/// Opens the pipe and serves it for the life of the app. A name that another process already
/// owns is logged and leaves browser capture off; the rest of the app keeps working.
pub fn start(service: Service, name: PipeName) {
    tauri::async_runtime::spawn(async move {
        match PipeServer::bind(name.clone()) {
            Ok(server) => service.serve(server).await,
            Err(problem) => error!(
                %problem,
                pipe = %name,
                "cannot open the browser pipe: another process owns the name; browsers cannot reach Sluice until it restarts"
            ),
        }
    });
}

impl Service {
    pub fn new(engine: Engine, browsers: BrowserCount, on_browsers: OnBrowsers) -> Self {
        Self {
            engine,
            browsers,
            on_browsers,
        }
    }

    async fn serve(self, mut server: PipeServer) {
        info!(pipe = %server.name(), "browser pipe open");
        let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
        loop {
            let connection = match server.accept().await {
                Ok(connection) => connection,
                Err(problem) => {
                    warn!(%problem, "pipe accept failed");
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    continue;
                }
            };
            match Arc::clone(&slots).try_acquire_owned() {
                Ok(slot) => {
                    let service = self.clone();
                    tokio::spawn(async move {
                        service.handle(connection).await;
                        drop(slot);
                    });
                }
                Err(_) => {
                    tokio::spawn(refuse(connection));
                }
            }
        }
    }

    /// One host connection: the handshake, then one reply per request until it closes. A
    /// probe runs in its own task, so other requests are answered meanwhile and its reply can
    /// come later (E4); every reply goes through the connection's one writer. A closed
    /// connection drops its probes.
    pub async fn handle<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(&self, stream: S) {
        let (mut reader, mut writer) = tokio::io::split(stream);
        let Some(mut peer) = self.handshake(&mut reader, &mut writer).await else {
            return;
        };
        (self.on_browsers)(self.browsers.connected());
        let (replies, mut outbox) = mpsc::channel::<Envelope>(REPLY_QUEUE);
        let writing = tokio::spawn(async move {
            while let Some(reply) = outbox.recv().await {
                if send(&mut writer, &reply).await.is_err() {
                    break;
                }
            }
        });
        let mut probes = JoinSet::new();
        let mut bucket = TokenBucket::new(Instant::now());
        loop {
            let frame = match read_frame(&mut reader, MAX_FRAME_BYTES).await {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(problem) => {
                    debug!(%problem, "pipe connection ended");
                    break;
                }
            };
            let reply = if bucket.take(Instant::now()) {
                match self.answer(&mut peer, &frame).await {
                    Answer::Now(reply) => reply,
                    Answer::Probe(id, request) => {
                        match self.start_probe(&mut probes, &peer, id, request, &replies) {
                            Ok(()) => continue,
                            Err(busy) => busy,
                        }
                    }
                }
            } else {
                let id = Envelope::decode(&frame)
                    .ok()
                    .and_then(|envelope| envelope.id);
                Envelope::error(
                    id,
                    &ErrorBody::new(ErrorCode::Busy, "Too many messages; slow down"),
                )
            };
            if replies.send(reply).await.is_err() {
                break;
            }
        }
        // The probes go first, so the writer ends once the last reply is out.
        drop(probes);
        drop(replies);
        let _ = writing.await;
        (self.on_browsers)(self.browsers.disconnected());
        info!(family = %peer.family, "browser host disconnected");
    }

    /// Runs `request` in its own task, whose reply goes to `replies`, unless the connection
    /// already has [`MAX_PROBES`] in flight (E15): then the answer is `busy`, at once.
    fn start_probe(
        &self,
        probes: &mut JoinSet<()>,
        peer: &Peer,
        id: u32,
        request: ProbeMedia,
        replies: &mpsc::Sender<Envelope>,
    ) -> Result<(), Envelope> {
        while probes.try_join_next().is_some() {}
        if probes.len() >= MAX_PROBES {
            return Err(Envelope::error(
                Some(id),
                &ErrorBody::new(
                    ErrorCode::Busy,
                    format!("{MAX_PROBES} probes are already running; wait for one to finish"),
                ),
            ));
        }
        let engine = self.engine.clone();
        let user_agent = peer.user_agent.clone();
        let replies = replies.clone();
        probes.spawn(async move {
            let reply = match engine.probe_media(request, user_agent).await {
                Ok(info) => Envelope::reply(id, kind::MEDIA_INFO, &info),
                Err(problem) => {
                    if problem.is_internal() {
                        error!(%problem, "a media probe failed");
                    }
                    Envelope::error(Some(id), &problem.to_body())
                }
            };
            // A connection that closed needs no reply.
            let _ = replies.send(reply).await;
        });
        Ok(())
    }

    async fn handshake<R, W>(&self, reader: &mut R, writer: &mut W) -> Option<Peer>
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let frame = match timeout(HANDSHAKE_TIMEOUT, read_frame(reader, MAX_FRAME_BYTES)).await {
            Ok(Ok(Some(frame))) => frame,
            _ => {
                debug!("a pipe client left before the handshake");
                return None;
            }
        };
        match client_hello(&frame) {
            Ok(hello) => {
                info!(family = %hello.family, origin = %hello.origin, host_version = %hello.host_version, "browser host connected");
                let reply = ServerHello {
                    app_version: APP_VERSION.to_owned(),
                };
                send(
                    writer,
                    &Envelope::reply(HOST_REQUEST_ID, kind::SERVER_HELLO, &reply),
                )
                .await
                .ok()?;
                Some(Peer::new(hello.family))
            }
            Err(problem) => {
                warn!(%problem, "refused a pipe client that did not start with client_hello");
                let _ = send(writer, &Envelope::error(None, &problem)).await;
                None
            }
        }
    }

    async fn answer(&self, peer: &mut Peer, frame: &[u8]) -> Answer {
        let envelope = match Envelope::decode(frame) {
            Ok(envelope) => envelope,
            Err(problem) => return Answer::Now(Envelope::error(None, &problem)),
        };
        if let Err(problem) = envelope.check_version() {
            return Answer::Now(Envelope::error(envelope.id, &problem));
        }
        let id = match envelope.require_id() {
            Ok(id) => id,
            Err(problem) => return Answer::Now(Envelope::error(None, &problem)),
        };
        if envelope.kind == kind::PROBE_MEDIA {
            return match envelope.body_as::<ProbeMedia>() {
                Ok(request) => Answer::Probe(id, request),
                Err(problem) => Answer::Now(Envelope::error(Some(id), &problem)),
            };
        }
        let reply = match envelope.kind.as_str() {
            kind::HELLO => envelope
                .body_as::<Hello>()
                .and_then(|hello| hello.validate().map(|()| hello))
                .map(|hello| {
                    peer.greeted(&hello);
                    Envelope::reply(id, kind::WELCOME, &self.welcome())
                }),
            kind::PING => Ok(Envelope::reply_empty(id, kind::PONG)),
            kind::OFFER => match envelope.body_as::<Offer>().and_then(Offer::checked) {
                Ok(offer) => self
                    .offer(peer, offer)
                    .await
                    .map(|result| Envelope::reply(id, kind::OFFER_RESULT, &result)),
                Err(problem) => Err(problem),
            },
            other => Err(ErrorBody::new(
                ErrorCode::UnknownType,
                format!("unknown message type {other}"),
            )),
        };
        Answer::Now(reply.unwrap_or_else(|problem| Envelope::error(Some(id), &problem)))
    }

    fn welcome(&self) -> Welcome {
        Welcome {
            app_version: Some(APP_VERSION.to_owned()),
            app_running: true,
            capture: Some(self.engine.settings().capture()),
        }
    }

    /// Decision table of the API design. The capture settings govern automatic takeover
    /// only: an explicit "Download with Sluice" click is always accepted (plan S3, S10).
    async fn offer(&self, peer: &Peer, offer: Offer) -> Result<OfferResult, ErrorBody> {
        if offer.source == OfferSource::Download {
            let settings = self.engine.settings();
            if !settings.capture_enabled {
                return Ok(OfferResult::declined(ErrorBody::new(
                    ErrorCode::CaptureDisabled,
                    "Taking over browser downloads is turned off",
                )));
            }
            if offer.private_window && !settings.capture_private_windows {
                return Ok(OfferResult::declined(ErrorBody::new(
                    ErrorCode::PrivateWindow,
                    "Downloads from private windows are not taken over",
                )));
            }
        }
        // The original address, not `final_url`: the engine follows redirects itself and can
        // fetch a fresh link later, which an expiring signed link would not allow. A stream
        // offer starts at once too (C19), and its title names it (C11).
        let new = NewDownload {
            file_name: offer.file_name,
            start: StartMode::Now,
            browser: peer.browser,
            referrer: offer.referrer,
            user_agent: peer.user_agent.clone(),
            total_bytes_hint: offer.total_bytes,
            mime_hint: offer.mime,
            stream: offer.stream,
            title: offer.title,
            ..NewDownload::new(offer.url, DownloadSource::Browser)
        };
        match self.engine.add(new).await {
            Ok(download) => Ok(OfferResult::accepted(download.id.0)),
            Err(EngineError::Invalid(problem)) => Err(problem),
            Err(problem) => {
                if problem.is_internal() {
                    error!(%problem, "could not add a browser offer");
                }
                Ok(OfferResult::declined(problem.to_body()))
            }
        }
    }
}

/// What a request gets: a reply now, or a probe to run in its own task.
enum Answer {
    Now(Envelope),
    Probe(u32, ProbeMedia),
}

fn client_hello(frame: &[u8]) -> Result<ClientHello, ErrorBody> {
    let envelope = Envelope::decode(frame)?;
    envelope.check_version()?;
    if envelope.kind != kind::CLIENT_HELLO || envelope.id != Some(HOST_REQUEST_ID) {
        return Err(ErrorBody::invalid(
            "type",
            "the first message must be client_hello with id 0",
        ));
    }
    let hello: ClientHello = envelope.body_as()?;
    hello.validate()?;
    Ok(hello)
}

/// What the app knows about one connected browser.
struct Peer {
    family: HostFamily,
    browser: Option<BrowserKind>,
    user_agent: Option<String>,
}

impl Peer {
    fn new(family: HostFamily) -> Self {
        Self {
            family,
            browser: (family == HostFamily::Firefox).then_some(BrowserKind::Firefox),
            user_agent: None,
        }
    }

    fn greeted(&mut self, hello: &Hello) {
        info!(browser = %hello.browser, extension_version = %hello.extension_version, "extension said hello");
        self.browser = Some(hello.browser);
        self.user_agent.clone_from(&hello.user_agent);
    }
}

async fn send<W: AsyncWrite + Unpin>(
    writer: &mut W,
    envelope: &Envelope,
) -> Result<(), FrameError> {
    write_frame(writer, &envelope.encode(), MAX_FRAME_BYTES).await
}

async fn refuse<S: AsyncWrite + Unpin>(mut stream: S) {
    warn!("refused a browser host: {MAX_CONNECTIONS} are already connected");
    let busy = ErrorBody::new(ErrorCode::Busy, "Too many browser connections");
    let _ = send(&mut stream, &Envelope::error(None, &busy)).await;
}

/// 20 messages per second with bursts of 40.
struct TokenBucket {
    tokens: f64,
    last: Instant,
}

impl TokenBucket {
    fn new(now: Instant) -> Self {
        Self {
            tokens: BURST,
            last: now,
        }
    }

    fn take(&mut self, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * RATE_PER_SECOND).min(BURST);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use sluice_engine::{EngineConfig, ListQuery, MediaConfig, TransferConfig};
    use sluice_protocol::SettingsPatch;
    use std::sync::atomic::{AtomicU32, Ordering};
    use tokio::io::DuplexStream;

    struct Harness {
        engine: Engine,
        last_count: Arc<AtomicU32>,
        _dir: tempfile::TempDir,
    }

    /// An accepted offer starts its transfer at once, so the offers in these tests point at a
    /// closed port on this machine: no test reaches the internet.
    fn harness() -> (Harness, Service) {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(EngineConfig {
            data_dir: dir.path().join("data"),
            default_download_dir: dir.path().join("downloads"),
            transfer: TransferConfig::default(),
            media: MediaConfig::default(),
            runtime: tokio::runtime::Handle::current(),
        })
        .unwrap();
        let last_count = Arc::new(AtomicU32::new(u32::MAX));
        let seen = Arc::clone(&last_count);
        let service = Service::new(
            engine.clone(),
            BrowserCount::default(),
            Arc::new(move |count| seen.store(count, Ordering::SeqCst)),
        );
        (
            Harness {
                engine,
                last_count,
                _dir: dir,
            },
            service,
        )
    }

    fn connect(service: &Service) -> DuplexStream {
        let (client, server) = tokio::io::duplex(1 << 16);
        let service = service.clone();
        tokio::spawn(async move { service.handle(server).await });
        client
    }

    async fn send_json(stream: &mut DuplexStream, message: Value) {
        write_frame(
            stream,
            &serde_json::to_vec(&message).unwrap(),
            MAX_FRAME_BYTES,
        )
        .await
        .unwrap();
    }

    async fn receive(stream: &mut DuplexStream) -> Option<Value> {
        read_frame(stream, MAX_FRAME_BYTES)
            .await
            .unwrap()
            .map(|frame| serde_json::from_slice(&frame).unwrap())
    }

    async fn exchange(stream: &mut DuplexStream, message: Value) -> Value {
        send_json(stream, message).await;
        receive(stream).await.unwrap()
    }

    async fn greeted(service: &Service) -> DuplexStream {
        let mut stream = connect(service);
        let reply = exchange(&mut stream, json!({ "v": 1, "id": 0, "type": "client_hello",
            "body": { "host_version": "0.1.0", "family": "chromium", "origin": "chrome-extension://abcdefghijklmnopabcdefghijklmnop/" } }))
        .await;
        assert_eq!(reply["type"], "server_hello");
        assert_eq!(reply["re"], 0);
        stream
    }

    #[tokio::test]
    async fn hello_ping_and_a_context_menu_offer() {
        let (harness, service) = harness();
        let mut stream = greeted(&service).await;

        let welcome = exchange(&mut stream, json!({ "v": 1, "id": 1, "type": "hello",
            "body": { "extension_version": "0.1.0", "browser": "edge", "user_agent": "Test/1.0" } }))
        .await;
        assert_eq!(welcome["re"], 1);
        assert_eq!(welcome["body"]["app_running"], true);
        assert_eq!(welcome["body"]["capture"]["enabled"], true);

        let pong = exchange(&mut stream, json!({ "v": 1, "id": 2, "type": "ping" })).await;
        assert_eq!(pong, json!({ "v": 1, "re": 2, "type": "pong" }));

        let result = exchange(&mut stream, json!({ "v": 1, "id": 3, "type": "offer",
            "body": { "url": "http://127.0.0.1:9/files/tool.zip", "referrer": "https://example.org/", "source": "context_menu" } }))
        .await;
        assert_eq!(result["body"]["decision"], "accepted", "{result}");
        let id = result["body"]["download_id"].as_i64().unwrap();
        let download = harness
            .engine
            .get(sluice_engine::DownloadId(id))
            .await
            .unwrap();
        assert_eq!(download.source, DownloadSource::Browser);
        assert_eq!(download.browser, Some(BrowserKind::Edge));
        assert_eq!(download.user_agent.as_deref(), Some("Test/1.0"));
        assert_eq!(download.file_name, "tool.zip");
        assert_eq!(harness.last_count.load(Ordering::SeqCst), 1);

        drop(stream);
        for _ in 0..50 {
            if harness.last_count.load(Ordering::SeqCst) == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the disconnect was not counted");
    }

    #[tokio::test]
    async fn capture_settings_decide_automatic_offers_only() {
        let (harness, service) = harness();
        harness
            .engine
            .update_settings(SettingsPatch {
                capture_enabled: Some(false),
                ..Default::default()
            })
            .await
            .unwrap();
        let mut stream = greeted(&service).await;

        let automatic = exchange(
            &mut stream,
            json!({ "v": 1, "id": 1, "type": "offer",
            "body": { "url": "http://127.0.0.1:9/a.zip", "source": "download" } }),
        )
        .await;
        assert_eq!(automatic["body"]["decision"], "declined");
        assert_eq!(automatic["body"]["reason"]["code"], "capture_disabled");

        let explicit = exchange(&mut stream, json!({ "v": 1, "id": 2, "type": "offer",
            "body": { "url": "http://127.0.0.1:9/a.zip", "source": "context_menu", "private_window": true } }))
        .await;
        assert_eq!(explicit["body"]["decision"], "accepted");

        harness
            .engine
            .update_settings(SettingsPatch {
                capture_enabled: Some(true),
                ..Default::default()
            })
            .await
            .unwrap();
        let private = exchange(&mut stream, json!({ "v": 1, "id": 3, "type": "offer",
            "body": { "url": "http://127.0.0.1:9/b.zip", "source": "download", "private_window": true } }))
        .await;
        assert_eq!(private["body"]["reason"]["code"], "private_window");

        let listed = harness
            .engine
            .list(ListQuery {
                statuses: Vec::new(),
                before_id: None,
                limit: 10,
            })
            .await
            .unwrap();
        assert_eq!(listed.items.len(), 1, "only the explicit offer was added");
    }

    #[tokio::test]
    async fn bad_messages_get_errors_not_downloads() {
        let (_harness, service) = harness();
        let mut stream = greeted(&service).await;

        let scheme = exchange(
            &mut stream,
            json!({ "v": 1, "id": 1, "type": "offer",
            "body": { "url": "ftp://example.org/a.zip", "source": "context_menu" } }),
        )
        .await;
        assert_eq!(
            (scheme["type"].as_str(), scheme["body"]["code"].as_str()),
            (Some("error"), Some("unsupported_scheme"))
        );

        let unknown = exchange(
            &mut stream,
            json!({ "v": 1, "id": 2, "type": "launch_missiles" }),
        )
        .await;
        assert_eq!(unknown["body"]["code"], "unknown_type");

        let no_id = exchange(&mut stream, json!({ "v": 1, "type": "ping" })).await;
        assert_eq!(no_id["body"]["code"], "invalid_request");

        let version = exchange(&mut stream, json!({ "v": 2, "id": 3, "type": "ping" })).await;
        assert_eq!(version["body"]["code"], "version_mismatch");
    }

    #[tokio::test]
    async fn the_first_message_must_be_client_hello() {
        let (harness, service) = harness();
        let mut stream = connect(&service);
        let refused = exchange(
            &mut stream,
            json!({ "v": 1, "id": 1, "type": "hello",
            "body": { "extension_version": "0.1.0", "browser": "chrome" } }),
        )
        .await;
        assert_eq!(refused["type"], "error");
        assert_eq!(receive(&mut stream).await, None, "the app hangs up");
        assert_eq!(
            harness.last_count.load(Ordering::SeqCst),
            u32::MAX,
            "never counted as a browser"
        );
    }

    // -----------------------------------------------------------------------------------
    // Media capture (plan T12): stream offers and probes.

    /// A playlist server on this machine for probes. Every request gets `body`, or, while
    /// `hold` is set, no answer until the client leaves. It keeps each request's head and
    /// counts the connections that a client closed.
    struct Playlists {
        address: std::net::SocketAddr,
        heads: Arc<std::sync::Mutex<Vec<String>>>,
        closed: Arc<AtomicU32>,
    }

    impl Playlists {
        async fn start(body: &'static str, hold: bool) -> Playlists {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let heads = Arc::new(std::sync::Mutex::new(Vec::new()));
            let closed = Arc::new(AtomicU32::new(0));
            let (seen, ended) = (Arc::clone(&heads), Arc::clone(&closed));
            tokio::spawn(async move {
                while let Ok((mut socket, _)) = listener.accept().await {
                    let (seen, ended) = (Arc::clone(&seen), Arc::clone(&ended));
                    tokio::spawn(async move {
                        let mut head = Vec::new();
                        let mut byte = [0u8; 1];
                        while !head.ends_with(b"\r\n\r\n") {
                            if !matches!(socket.read(&mut byte).await, Ok(1)) {
                                ended.fetch_add(1, Ordering::SeqCst);
                                return;
                            }
                            head.push(byte[0]);
                        }
                        seen.lock()
                            .unwrap()
                            .push(String::from_utf8_lossy(&head).into_owned());
                        if hold {
                            let mut rest = [0u8; 256];
                            while matches!(socket.read(&mut rest).await, Ok(read) if read > 0) {}
                            ended.fetch_add(1, Ordering::SeqCst);
                            return;
                        }
                        let reply = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = socket.write_all(reply.as_bytes()).await;
                    });
                }
            });
            Playlists {
                address,
                heads,
                closed,
            }
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{path}", self.address)
        }

        fn heads(&self) -> Vec<String> {
            self.heads.lock().unwrap().clone()
        }
    }

    const PLAYLIST: &str = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\na.ts\n#EXTINF:4.0,\nb.ts\n#EXT-X-ENDLIST\n";

    async fn list_all(engine: &Engine) -> Vec<sluice_engine::Download> {
        engine
            .list(ListQuery {
                statuses: Vec::new(),
                before_id: None,
                limit: 50,
            })
            .await
            .unwrap()
            .items
    }

    #[tokio::test]
    async fn a_popup_stream_offer_adds_a_stream_named_by_its_title_and_started_at_once() {
        let (harness, service) = harness();
        // The popup is an explicit click: the capture settings do not apply (B).
        harness
            .engine
            .update_settings(SettingsPatch {
                capture_enabled: Some(false),
                ..Default::default()
            })
            .await
            .unwrap();
        let mut stream = greeted(&service).await;
        let result = exchange(&mut stream, json!({ "v": 1, "id": 1, "type": "offer",
            "body": { "url": "http://127.0.0.1:9/talks/42/master.m3u8", "referrer": "https://video.example.org/",
                "title": "Rust at scale", "mime": "application/vnd.apple.mpegurl", "stream": "hls",
                "source": "popup", "start_app": true } }))
        .await;
        assert_eq!(result["body"]["decision"], "accepted", "{result}");
        let id = sluice_engine::DownloadId(result["body"]["download_id"].as_i64().unwrap());
        let download = harness.engine.get(id).await.unwrap();
        assert_eq!(
            download.stream.as_ref().map(|stream| stream.kind),
            Some(sluice_protocol::StreamKind::Hls)
        );
        assert_eq!(download.file_name, "Rust at scale.mp4");
        assert!(!download.name_locked);
        assert_eq!(
            download.referrer.as_deref(),
            Some("https://video.example.org/")
        );
        // C19: started at once, with no start command. The closed port then fails it.
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut row = download;
        while row.status == sluice_protocol::DownloadStatus::Queued {
            assert!(Instant::now() < deadline, "the stream never started");
            tokio::time::sleep(Duration::from_millis(10)).await;
            row = harness.engine.get(id).await.unwrap();
        }
        assert_ne!(row.status, sluice_protocol::DownloadStatus::Paused);

        // The offer's kind wins over the path; a file offer at a manifest path is a stream.
        let dash = exchange(&mut stream, json!({ "v": 1, "id": 2, "type": "offer",
            "body": { "url": "http://127.0.0.1:9/b/index.m3u8", "stream": "dash", "source": "popup" } }))
        .await;
        let by_path = exchange(
            &mut stream,
            json!({ "v": 1, "id": 3, "type": "offer",
            "body": { "url": "http://127.0.0.1:9/c/show.mpd", "source": "context_menu" } }),
        )
        .await;
        let kinds: Vec<_> = list_all(&harness.engine)
            .await
            .into_iter()
            .map(|download| (download.id.0, download.stream.map(|stream| stream.kind)))
            .collect();
        let kind_of = |reply: &Value| {
            let id = reply["body"]["download_id"].as_i64().unwrap();
            kinds.iter().find(|(row, _)| *row == id).unwrap().1
        };
        assert_eq!(kind_of(&dash), Some(sluice_protocol::StreamKind::Dash));
        assert_eq!(kind_of(&by_path), Some(sluice_protocol::StreamKind::Dash));
    }

    #[tokio::test]
    async fn probe_media_is_answered_with_media_info_using_the_browsers_user_agent() {
        let (_harness, service) = harness();
        let playlists = Playlists::start(PLAYLIST, false).await;
        let mut stream = greeted(&service).await;
        exchange(&mut stream, json!({ "v": 1, "id": 1, "type": "hello",
            "body": { "extension_version": "0.1.0", "browser": "chrome", "user_agent": "Browser/9" } }))
        .await;

        let info = exchange(
            &mut stream,
            json!({ "v": 1, "id": 2, "type": "probe_media",
            "body": { "items": [
                { "url": playlists.url("/a/index.m3u8"), "stream": "hls" },
                { "url": "ftp://example.org/b.m3u8", "stream": "hls" } ] } }),
        )
        .await;
        assert_eq!(info["type"], "media_info", "{info}");
        assert_eq!(info["re"], 2);
        let items = info["body"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], json!({ "duration_ms": 8000 }));
        assert_eq!(items[1]["problem"]["code"], "unsupported_scheme");
        let heads = playlists.heads();
        assert_eq!(heads.len(), 1);
        assert!(
            heads[0]
                .to_ascii_lowercase()
                .contains("user-agent: browser/9\r\n"),
            "{}",
            heads[0]
        );

        // A probe that answered no longer counts toward the two in flight.
        for id in 3..6 {
            let again = exchange(&mut stream, json!({ "v": 1, "id": id, "type": "probe_media",
                "body": { "items": [ { "url": playlists.url("/a/index.m3u8"), "stream": "hls" } ] } }))
            .await;
            assert_eq!(again["type"], "media_info", "{again}");
        }
    }

    #[tokio::test]
    async fn a_probe_of_no_or_over_20_addresses_gets_invalid_request() {
        let (_harness, service) = harness();
        let mut stream = greeted(&service).await;
        for (id, count) in [(1, 0), (2, 21)] {
            let items: Vec<Value> = (0..count)
                .map(|n| json!({ "url": format!("http://127.0.0.1:9/{n}.m3u8"), "stream": "hls" }))
                .collect();
            let reply = exchange(
                &mut stream,
                json!({ "v": 1, "id": id, "type": "probe_media", "body": { "items": items } }),
            )
            .await;
            assert_eq!(reply["type"], "error", "{reply}");
            assert_eq!(reply["re"], id);
            assert_eq!(reply["body"]["code"], "invalid_request");
            assert_eq!(reply["body"]["field"], "items");
        }
    }

    #[tokio::test]
    async fn probes_run_beside_other_requests_at_most_two_at_a_time() {
        let (_harness, service) = harness();
        let held = Playlists::start(PLAYLIST, true).await;
        let mut stream = greeted(&service).await;
        let probe = |id: u32| {
            json!({ "v": 1, "id": id, "type": "probe_media",
                "body": { "items": [ { "url": held.url(&format!("/{id}.m3u8")), "stream": "hls" } ] } })
        };
        send_json(&mut stream, probe(1)).await;
        send_json(&mut stream, probe(2)).await;
        // E15: a third probe while two are in flight is busy, at once.
        let busy = exchange(&mut stream, probe(3)).await;
        assert_eq!(busy["re"], 3, "{busy}");
        assert_eq!(busy["body"]["code"], "busy");
        // E4: other requests are answered while the probes wait.
        let pong = exchange(&mut stream, json!({ "v": 1, "id": 4, "type": "ping" })).await;
        assert_eq!(pong, json!({ "v": 1, "re": 4, "type": "pong" }));
        let deadline = Instant::now() + Duration::from_secs(5);
        while held.heads().len() < 2 {
            assert!(Instant::now() < deadline, "the two probes never asked");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(held.heads().len(), 2, "the busy probe asked for nothing");

        // A closed connection drops its probes, which close their requests.
        drop(stream);
        while held.closed.load(Ordering::SeqCst) < 2 {
            assert!(
                Instant::now() < deadline,
                "the probes outlived their connection"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[test]
    fn the_rate_limit_allows_bursts_then_refills() {
        let start = Instant::now();
        let mut bucket = TokenBucket::new(start);
        assert!((0..40).all(|_| bucket.take(start)));
        assert!(!bucket.take(start));
        let later = start + Duration::from_millis(500);
        assert!((0..10).all(|_| bucket.take(later)));
        assert!(!bucket.take(later));
    }
}
