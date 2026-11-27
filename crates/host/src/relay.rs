//! The relay: the browser side is always on; the app side connects, polls every few seconds
//! while the app is closed, and starts the app when an offer arrives (API design, surface C).

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use sluice_ipc::{
    ConnectError, FrameError, MAX_FRAME_BYTES, PipeName, connect, read_frame, write_frame,
};
use sluice_protocol::browser::{
    AppState, ClientHello, HOST_REQUEST_ID, OfferResult, Welcome, kind,
};
use sluice_protocol::{Envelope, ErrorBody, ErrorCode};
use tokio::io::{AsyncRead, AsyncWrite, ReadHalf, WriteHalf};
use tokio::net::windows::named_pipe::NamedPipeClient;
use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, sleep};
use tracing::{debug, info, warn};

use crate::launch;
use crate::origin::Origin;

pub struct Config {
    pub pipe: PipeName,
    pub origin: Origin,
    pub app_path: PathBuf,
    /// How long to wait for the pipe after starting the app.
    pub launch_wait: Duration,
    /// How often to look for the app while it is closed.
    pub poll_every: Duration,
}

/// Something read from the app, tagged with the connection it came from.
enum AppEvent {
    Frame(Vec<u8>),
    Closed,
}

type AppWriter = WriteHalf<NamedPipeClient>;

struct Link {
    writer: AppWriter,
    generation: u64,
}

struct Relay<W> {
    config: Config,
    out: W,
    link: Option<Link>,
    generation: u64,
    app_tx: mpsc::Sender<(u64, AppEvent)>,
}

/// Runs until the browser closes `browser_in`.
pub async fn run<R, W>(config: Config, browser_in: R, browser_out: W) -> io::Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let (browser_tx, mut browser_rx) = mpsc::channel(16);
    tokio::spawn(read_browser(browser_in, browser_tx));
    let (app_tx, mut app_rx) = mpsc::channel(16);
    let mut relay = Relay {
        config,
        out: browser_out,
        link: None,
        generation: 0,
        app_tx,
    };
    relay.attach().await;

    let mut poll = tokio::time::interval(relay.config.poll_every);
    poll.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            incoming = browser_rx.recv() => match incoming {
                None => return Ok(()),
                Some(Ok(frame)) => relay.on_browser_frame(frame).await?,
                Some(Err(FrameError::TooLarge { size, limit })) => {
                    // The oversized body was not read, so the stream cannot be trusted any more.
                    let error = ErrorBody::new(ErrorCode::TooLarge, format!("message of {size} bytes is over the {limit}-byte limit"));
                    relay.send(&Envelope::error(None, &error)).await?;
                    return Ok(());
                }
                Some(Err(FrameError::Io(problem))) => {
                    debug!(%problem, "browser stream ended");
                    return Ok(());
                }
            },
            Some((generation, event)) = app_rx.recv() => relay.on_app_event(generation, event).await?,
            _ = poll.tick(), if relay.link.is_none() => {
                if relay.attach().await {
                    relay.app_state(true).await?;
                }
            }
        }
    }
}

impl<W: AsyncWrite + Unpin> Relay<W> {
    async fn on_browser_frame(&mut self, frame: Vec<u8>) -> io::Result<()> {
        let envelope = match Envelope::decode(&frame) {
            Ok(envelope) => envelope,
            Err(error) => return self.send(&Envelope::error(None, &error)).await,
        };
        if let Err(error) = envelope.check_version() {
            return self.send(&Envelope::error(envelope.id, &error)).await;
        }
        if self.forward(&frame).await? {
            return Ok(());
        }
        self.answer_locally(&envelope, &frame).await
    }

    /// Sends a browser frame to the app; false when there is no working connection.
    async fn forward(&mut self, frame: &[u8]) -> io::Result<bool> {
        let Some(link) = self.link.as_mut() else {
            return Ok(false);
        };
        match write_frame(&mut link.writer, frame, MAX_FRAME_BYTES).await {
            Ok(()) => Ok(true),
            Err(problem) => {
                warn!(%problem, "writing to the app failed");
                self.link = None;
                self.app_state(false).await?;
                Ok(false)
            }
        }
    }

    /// The app is not running: answer what the host can, start the app for an offer.
    async fn answer_locally(&mut self, envelope: &Envelope, frame: &[u8]) -> io::Result<()> {
        let Ok(id) = envelope.require_id() else {
            let error = ErrorBody::new(ErrorCode::AppUnavailable, "Sluice is not running");
            return self.send(&Envelope::error(None, &error)).await;
        };
        match envelope.kind.as_str() {
            kind::HELLO => {
                let welcome = Welcome {
                    app_version: None,
                    app_running: false,
                    capture: None,
                };
                self.send(&Envelope::reply(id, kind::WELCOME, &welcome))
                    .await
            }
            kind::PING => self.send(&Envelope::reply_empty(id, kind::PONG)).await,
            kind::OFFER => {
                if wants_app(envelope) && self.launch_and_attach().await {
                    self.app_state(true).await?;
                    if self.forward(frame).await? {
                        return Ok(());
                    }
                }
                let reason = ErrorBody::new(
                    ErrorCode::AppUnavailable,
                    "Sluice is not running and was not started",
                );
                self.send(&Envelope::reply(
                    id,
                    kind::OFFER_RESULT,
                    &OfferResult::declined(reason),
                ))
                .await
            }
            _ => {
                let error = ErrorBody::new(ErrorCode::AppUnavailable, "Sluice is not running");
                self.send(&Envelope::error(Some(id), &error)).await
            }
        }
    }

    async fn on_app_event(&mut self, generation: u64, event: AppEvent) -> io::Result<()> {
        let current = self
            .link
            .as_ref()
            .is_some_and(|link| link.generation == generation);
        if !current {
            return Ok(());
        }
        match event {
            AppEvent::Frame(frame) => {
                if is_reply_to_host(&frame) {
                    debug!("app answered the pipe handshake");
                    return Ok(());
                }
                self.send_raw(&frame).await
            }
            AppEvent::Closed => {
                info!("the app closed the pipe");
                self.link = None;
                self.app_state(false).await
            }
        }
    }

    /// Connects to a running app and sends `client_hello`; never starts the app.
    async fn attach(&mut self) -> bool {
        let client = match connect(&self.config.pipe, Duration::from_secs(1)).await {
            Ok(client) => client,
            Err(ConnectError::NotRunning(_)) => return false,
            Err(problem) => {
                warn!(%problem, "cannot use the app's pipe");
                return false;
            }
        };
        let (reader, mut writer) = tokio::io::split(client);
        let hello = ClientHello {
            host_version: env!("CARGO_PKG_VERSION").to_owned(),
            family: self.config.origin.family,
            origin: self.config.origin.origin.clone(),
        };
        let frame = Envelope::request(HOST_REQUEST_ID, kind::CLIENT_HELLO, &hello).encode();
        if let Err(problem) = write_frame(&mut writer, &frame, MAX_FRAME_BYTES).await {
            warn!(%problem, "pipe handshake failed");
            return false;
        }
        self.generation += 1;
        tokio::spawn(read_app(reader, self.app_tx.clone(), self.generation));
        self.link = Some(Link {
            writer,
            generation: self.generation,
        });
        info!("connected to the app");
        true
    }

    async fn launch_and_attach(&mut self) -> bool {
        if let Err(problem) = launch::start_app(&self.config.app_path) {
            warn!(%problem, path = %self.config.app_path.display(), "cannot start the app");
            return false;
        }
        info!("started the app for an offer");
        let deadline = Instant::now() + self.config.launch_wait;
        loop {
            if self.attach().await {
                return true;
            }
            if Instant::now() >= deadline {
                warn!("the app did not open its pipe in time");
                return false;
            }
            sleep(Duration::from_millis(200)).await;
        }
    }

    async fn app_state(&mut self, app_running: bool) -> io::Result<()> {
        self.send(&Envelope::event(kind::APP_STATE, &AppState { app_running }))
            .await
    }

    async fn send(&mut self, envelope: &Envelope) -> io::Result<()> {
        self.send_raw(&envelope.encode()).await
    }

    async fn send_raw(&mut self, frame: &[u8]) -> io::Result<()> {
        match write_frame(&mut self.out, frame, MAX_FRAME_BYTES).await {
            Ok(()) => Ok(()),
            Err(FrameError::Io(problem)) => Err(problem),
            Err(FrameError::TooLarge { size, .. }) => {
                warn!(
                    size,
                    "dropped an app message that is too large for the browser"
                );
                Ok(())
            }
        }
    }
}

/// `start_app` of an offer, true unless the body says otherwise.
fn wants_app(envelope: &Envelope) -> bool {
    #[derive(Deserialize)]
    struct StartApp {
        #[serde(default = "yes")]
        start_app: bool,
    }
    fn yes() -> bool {
        true
    }
    envelope
        .body_as::<StartApp>()
        .map(|body| body.start_app)
        .unwrap_or(true)
}

/// Replies to the host's own requests (`re` 0) are consumed, not forwarded.
fn is_reply_to_host(frame: &[u8]) -> bool {
    Envelope::decode(frame).is_ok_and(|envelope| envelope.re == Some(HOST_REQUEST_ID))
}

async fn read_browser<R: AsyncRead + Unpin>(
    mut input: R,
    tx: mpsc::Sender<Result<Vec<u8>, FrameError>>,
) {
    loop {
        match read_frame(&mut input, MAX_FRAME_BYTES).await {
            Ok(Some(frame)) => {
                if tx.send(Ok(frame)).await.is_err() {
                    return;
                }
            }
            Ok(None) => return,
            Err(problem) => {
                let _ = tx.send(Err(problem)).await;
                return;
            }
        }
    }
}

async fn read_app(
    mut reader: ReadHalf<NamedPipeClient>,
    tx: mpsc::Sender<(u64, AppEvent)>,
    generation: u64,
) {
    loop {
        match read_frame(&mut reader, MAX_FRAME_BYTES).await {
            Ok(Some(frame)) => {
                if tx.send((generation, AppEvent::Frame(frame))).await.is_err() {
                    return;
                }
            }
            Ok(None) | Err(_) => {
                let _ = tx.send((generation, AppEvent::Closed)).await;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sluice_ipc::PipeServer;
    use sluice_protocol::browser::HostFamily;
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio::io::DuplexStream;

    fn unique(tag: &str) -> PipeName {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        PipeName::new(format!(
            r"\\.\pipe\sluice-host-test-{tag}-{}-{nanos}",
            std::process::id()
        ))
        .unwrap()
    }

    fn config(pipe: PipeName) -> Config {
        Config {
            pipe,
            origin: Origin {
                family: HostFamily::Chromium,
                origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop/".into(),
            },
            app_path: PathBuf::from(r"C:\definitely\not\here\sluice.exe"),
            launch_wait: Duration::from_millis(300),
            poll_every: Duration::from_secs(60),
        }
    }

    /// Starts the relay on an in-memory "stdin/stdout" and returns the browser's end.
    fn start(config: Config) -> DuplexStream {
        let (browser, host) = tokio::io::duplex(1 << 16);
        let (host_in, host_out) = tokio::io::split(host);
        tokio::spawn(async move { run(config, host_in, host_out).await.unwrap() });
        browser
    }

    async fn exchange(browser: &mut DuplexStream, message: serde_json::Value) -> serde_json::Value {
        write_frame(
            browser,
            &serde_json::to_vec(&message).unwrap(),
            MAX_FRAME_BYTES,
        )
        .await
        .unwrap();
        let frame = read_frame(browser, MAX_FRAME_BYTES).await.unwrap().unwrap();
        serde_json::from_slice(&frame).unwrap()
    }

    #[tokio::test]
    async fn answers_for_a_closed_app() {
        let mut browser = start(config(unique("closed")));

        let welcome = exchange(
            &mut browser,
            json!({ "v": 1, "id": 1, "type": "hello",
            "body": { "extension_version": "0.1.0", "browser": "chrome" } }),
        )
        .await;
        assert_eq!(
            welcome,
            json!({ "v": 1, "re": 1, "type": "welcome", "body": { "app_running": false } })
        );

        let pong = exchange(&mut browser, json!({ "v": 1, "id": 2, "type": "ping" })).await;
        assert_eq!(pong, json!({ "v": 1, "re": 2, "type": "pong" }));

        let declined = exchange(&mut browser, json!({ "v": 1, "id": 3, "type": "offer",
            "body": { "url": "https://example.org/a.zip", "source": "download", "start_app": false } })).await;
        assert_eq!(declined["re"], 3);
        assert_eq!(declined["body"]["decision"], "declined");
        assert_eq!(declined["body"]["reason"]["code"], "app_unavailable");

        let version = exchange(&mut browser, json!({ "v": 9, "id": 4, "type": "ping" })).await;
        assert_eq!(version["type"], "error");
        assert_eq!(version["body"]["code"], "version_mismatch");

        let garbage = exchange(&mut browser, json!(["not", "an", "envelope"])).await;
        assert_eq!(garbage["body"]["code"], "invalid_request");
    }

    #[tokio::test]
    async fn an_offer_tries_to_start_the_app_and_declines_when_it_cannot() {
        let mut browser = start(config(unique("launch")));
        let declined = exchange(
            &mut browser,
            json!({ "v": 1, "id": 5, "type": "offer",
            "body": { "url": "https://example.org/a.zip", "source": "context_menu" } }),
        )
        .await;
        assert_eq!(declined["re"], 5);
        assert_eq!(declined["body"]["reason"]["code"], "app_unavailable");
    }

    #[tokio::test]
    async fn relays_to_a_running_app_and_hides_the_handshake() {
        let name = unique("running");
        let mut server = PipeServer::bind(name.clone()).unwrap();
        let app = tokio::spawn(async move {
            let mut conn = server.accept().await.unwrap();
            let hello = Envelope::decode(
                &read_frame(&mut conn, MAX_FRAME_BYTES)
                    .await
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(
                (hello.kind.as_str(), hello.id),
                (kind::CLIENT_HELLO, Some(HOST_REQUEST_ID))
            );
            let client: ClientHello = hello.body_as().unwrap();
            assert_eq!(client.family, HostFamily::Chromium);
            let server_hello = Envelope::reply(
                HOST_REQUEST_ID,
                kind::SERVER_HELLO,
                &json!({ "app_version": "0.1.0" }),
            );
            write_frame(&mut conn, &server_hello.encode(), MAX_FRAME_BYTES)
                .await
                .unwrap();

            let request = Envelope::decode(
                &read_frame(&mut conn, MAX_FRAME_BYTES)
                    .await
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(request.kind, kind::HELLO);
            let welcome = Welcome {
                app_version: Some("0.1.0".into()),
                app_running: true,
                capture: None,
            };
            write_frame(
                &mut conn,
                &Envelope::reply(request.id.unwrap(), kind::WELCOME, &welcome).encode(),
                MAX_FRAME_BYTES,
            )
            .await
            .unwrap();
            conn
        });

        let mut browser = start(config(name));
        let welcome = exchange(
            &mut browser,
            json!({ "v": 1, "id": 1, "type": "hello",
            "body": { "extension_version": "0.1.0", "browser": "edge" } }),
        )
        .await;
        assert_eq!(
            welcome["type"], "welcome",
            "the server_hello must not reach the browser"
        );
        assert_eq!(welcome["body"]["app_running"], true);

        drop(app.await.unwrap());
        let state = read_frame(&mut browser, MAX_FRAME_BYTES)
            .await
            .unwrap()
            .unwrap();
        let state: serde_json::Value = serde_json::from_slice(&state).unwrap();
        assert_eq!(
            state,
            json!({ "v": 1, "type": "app_state", "body": { "app_running": false } })
        );
    }
}
