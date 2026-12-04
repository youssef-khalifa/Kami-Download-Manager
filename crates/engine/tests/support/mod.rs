//! A small HTTP/1.1 server for the engine's tests (plan B16): single ranges, `If-Range`,
//! keep-alive, a request log, and faults switched on per file.
//!
//! Hand-written on Tokio TCP instead of hyper (a deviation from D4): a correct server library
//! refuses to send a body longer than its headers announce, and the R6 test needs exactly
//! that.

// Each test crate that includes this module uses a different part of it.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

const CHUNK: usize = 16 * 1024;
/// How long a stalled answer waits for `release` before it closes the connection.
const STALL_LIMIT: Duration = Duration::from_secs(60);

/// Deterministic bytes for content checks: the same `seed` gives the same bytes.
pub fn pattern(len: usize, seed: u64) -> Vec<u8> {
    let mut bytes = vec![0; len];
    fastrand::Rng::with_seed(seed).fill(&mut bytes);
    bytes
}

/// A misbehaviour for one request; faults queue per path and each serves one request.
#[derive(Debug, Clone)]
pub enum Fault {
    /// Answer with this status (and `Retry-After`) instead of the file.
    Status {
        status: u16,
        retry_after: Option<String>,
    },
    /// Send this many body bytes, then close the connection.
    DropAfter(u64),
    /// Send this many body bytes, then nothing more until [`Server::release`] or the client
    /// leaves.
    StallAfter(u64),
    /// Send this many bytes more than the range says; `Content-Length` counts them.
    Overrun(u64),
    /// Read the request and answer nothing until [`Server::release`] or the client leaves.
    Silent,
    /// Answer with the range one byte further on than asked, and say so.
    WrongRange,
}

#[derive(Debug, Clone)]
enum Body {
    Bytes(Arc<Vec<u8>>),
    /// Zeros of this length, never held in memory.
    Zeros(u64),
}

/// A file the server offers.
#[derive(Debug, Clone)]
pub struct Resource {
    body: Body,
    etag: Option<String>,
    last_modified: Option<String>,
    content_disposition: Option<String>,
    content_type: Option<String>,
    ranges: bool,
    lying: bool,
    rate: Option<u64>,
    /// `If-Range` with another version gets the whole file.
    if_range: bool,
    /// `Content-Length` is sent; without it a body ends when the connection closes.
    length: bool,
    /// Every request gets a new ETag, `"v<n>"` for the path's n-th request.
    changing: bool,
    /// Every answer gets its own Last-Modified; the ETag stays.
    restamped: bool,
}

impl Resource {
    /// Ranges supported, ETag `"v1"`, a fixed Last-Modified.
    pub fn new(body: Vec<u8>) -> Self {
        Self::with_body(Body::Bytes(Arc::new(body)))
    }

    /// `len` zero bytes, for sizes no disk has room for.
    pub fn zeros(len: u64) -> Self {
        Self::with_body(Body::Zeros(len))
    }

    fn with_body(body: Body) -> Self {
        Self {
            body,
            etag: Some("\"v1\"".into()),
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT".into()),
            content_disposition: None,
            content_type: Some("application/octet-stream".into()),
            ranges: true,
            lying: false,
            rate: None,
            if_range: true,
            length: true,
            changing: false,
            restamped: false,
        }
    }

    /// Sends this `Content-Type`, or none.
    pub fn content_type(mut self, value: Option<&str>) -> Self {
        self.content_type = value.map(str::to_owned);
        self
    }

    /// Serves the range asked for even when `If-Range` names another version, as some
    /// servers do.
    pub fn ignoring_if_range(mut self) -> Self {
        self.if_range = false;
        self
    }

    /// Sends no `Content-Length`: the body ends when the server closes the connection.
    pub fn without_length(mut self) -> Self {
        self.length = false;
        self
    }

    /// Gives every request a new ETag, as if the file were replaced each time.
    pub fn changing(mut self) -> Self {
        self.changing = true;
        self
    }

    /// Stamps every answer with its own Last-Modified while the ETag stays the same, as servers
    /// of generated files do with the time of each answer.
    pub fn restamped(mut self) -> Self {
        self.restamped = true;
        self
    }

    pub fn etag(mut self, etag: Option<&str>) -> Self {
        self.etag = etag.map(str::to_owned);
        self
    }

    pub fn last_modified(mut self, date: Option<&str>) -> Self {
        self.last_modified = date.map(str::to_owned);
        self
    }

    pub fn content_disposition(mut self, value: &str) -> Self {
        self.content_disposition = Some(value.to_owned());
        self
    }

    /// Ignores `Range` and always sends the whole file, without `Accept-Ranges`.
    pub fn without_ranges(mut self) -> Self {
        self.ranges = false;
        self
    }

    /// Answers every range with the range one byte further on, and says so.
    pub fn lying_about_ranges(mut self) -> Self {
        self.lying = true;
        self
    }

    /// Sends bodies at this many bytes per second.
    pub fn rate(mut self, bytes_per_sec: u64) -> Self {
        self.rate = Some(bytes_per_sec);
        self
    }

    fn len(&self) -> u64 {
        match &self.body {
            Body::Bytes(bytes) => bytes.len() as u64,
            Body::Zeros(len) => *len,
        }
    }

    /// `len` bytes from `offset`, zeros past the end (an overrun sends those).
    fn chunk(&self, offset: u64, len: usize) -> Vec<u8> {
        let mut chunk = vec![0; len];
        if let Body::Bytes(bytes) = &self.body
            && let Ok(start) = usize::try_from(offset)
            && start < bytes.len()
        {
            let end = bytes.len().min(start + len);
            chunk[..end - start].copy_from_slice(&bytes[start..end]);
        }
        chunk
    }

    fn validator_matches(&self, if_range: &str) -> bool {
        if if_range.starts_with('"') {
            self.etag.as_deref() == Some(if_range)
        } else {
            self.last_modified.as_deref() == Some(if_range)
        }
    }
}

enum Route {
    File {
        resource: Resource,
        faults: VecDeque<Fault>,
        /// Faults for one request each, by its number (1 = the first request to the path).
        nth: HashMap<usize, Fault>,
        /// Requests to the path so far.
        served: usize,
    },
    Redirect {
        status: u16,
        location: String,
    },
    /// Every request gets this status and no body, as an address that expired does.
    Refused(u16),
}

/// One request as the server saw it.
#[derive(Debug, Clone)]
pub struct Logged {
    /// Starts at 1, in the order connections were accepted.
    pub connection: usize,
    pub at: Instant,
    pub method: String,
    /// The request target, query included.
    pub target: String,
    pub status: u16,
    /// When the answer was sent, or the connection ended before it was.
    pub finished: Option<Instant>,
    pub range: Option<String>,
    pub if_range: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    pub cookie: Option<String>,
    pub authorization: Option<String>,
    pub accept_encoding: Option<String>,
}

#[derive(Default)]
struct State {
    routes: HashMap<String, Route>,
    log: Vec<Logged>,
    opened: Vec<Instant>,
    open: usize,
    max_open: usize,
    in_flight: usize,
    max_in_flight: usize,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    released: Notify,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The request logged at `index` has had its answer.
    fn finished(&self, index: usize) {
        let mut state = self.state();
        state.in_flight -= 1;
        state.log[index].finished = Some(Instant::now());
    }
}

/// The server, listening on 127.0.0.1 until dropped.
pub struct Server {
    addr: SocketAddr,
    shared: Arc<Shared>,
    accept: JoinHandle<()>,
}

impl Server {
    pub async fn start() -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shared = Arc::new(Shared::default());
        let accept_shared = Arc::clone(&shared);
        let accept = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve_connection(stream, Arc::clone(&accept_shared)));
            }
        });
        Server {
            addr,
            shared,
            accept,
        }
    }

    pub fn url(&self, target: &str) -> String {
        format!("http://{}{target}", self.addr)
    }

    /// `127.0.0.1:<port>`, the key the engine's host limit counts by.
    pub fn host(&self) -> String {
        self.addr.to_string()
    }

    /// Offers `resource` at `path`, replacing what was there and its queued faults.
    pub fn serve(&self, path: &str, resource: Resource) {
        self.shared.state().routes.insert(
            path.to_owned(),
            Route::File {
                resource,
                faults: VecDeque::new(),
                nth: HashMap::new(),
                served: 0,
            },
        );
    }

    pub fn redirect(&self, path: &str, status: u16, location: &str) {
        self.shared.state().routes.insert(
            path.to_owned(),
            Route::Redirect {
                status,
                location: location.to_owned(),
            },
        );
    }

    /// Answers every request to `path` with `status`, replacing what was there: a signed
    /// address that expired answers 401, 403 or 410.
    pub fn refuse(&self, path: &str, status: u16) {
        self.shared
            .state()
            .routes
            .insert(path.to_owned(), Route::Refused(status));
    }

    /// Queues `fault` for the next request to `path` that has none queued before it.
    pub fn fault(&self, path: &str, fault: Fault) {
        if let Some(Route::File { faults, .. }) = self.shared.state().routes.get_mut(path) {
            faults.push_back(fault);
        } else {
            panic!("no file is served at {path}");
        }
    }

    /// `fault` for request number `n` to `path` (1 = the first), however many came before
    /// it; that request takes no fault from the queue.
    pub fn fault_nth(&self, path: &str, n: usize, fault: Fault) {
        if let Some(Route::File { nth, .. }) = self.shared.state().routes.get_mut(path) {
            nth.insert(n, fault);
        } else {
            panic!("no file is served at {path}");
        }
    }

    /// Changes the speed of answers that start from now on.
    pub fn set_rate(&self, path: &str, bytes_per_sec: Option<u64>) {
        if let Some(Route::File { resource, .. }) = self.shared.state().routes.get_mut(path) {
            resource.rate = bytes_per_sec;
        }
    }

    /// Lets stalled answers end (they close their connections).
    pub fn release(&self) {
        self.shared.released.notify_waiters();
    }

    pub fn log(&self) -> Vec<Logged> {
        self.shared.state().log.clone()
    }

    /// Requests whose path (query left out) is `path`.
    pub fn requests_to(&self, path: &str) -> Vec<Logged> {
        self.log()
            .into_iter()
            .filter(|logged| path_of(&logged.target) == path)
            .collect()
    }

    /// When each connection was accepted; index `n - 1` for connection `n`.
    pub fn opened(&self) -> Vec<Instant> {
        self.shared.state().opened.clone()
    }

    /// Most connections open at the same time so far. An HTTP client's pool may open a
    /// connection it never uses, so this can exceed the requests a client had going at once.
    pub fn max_open(&self) -> usize {
        self.shared.state().max_open
    }

    /// Most requests being answered at the same time so far: a request counts from when its
    /// head was read until its answer was sent or its connection ended.
    pub fn max_in_flight(&self) -> usize {
        self.shared.state().max_in_flight
    }

    /// Most requests being answered at the same moment within `window`, counted the same way.
    pub fn most_in_flight(&self, window: Range<Instant>) -> usize {
        let mut changes: Vec<(Instant, i32)> = Vec::new();
        for request in self.log() {
            let start = request.at.max(window.start);
            let end = request.finished.unwrap_or(window.end).min(window.end);
            if start < end {
                changes.push((start, 1));
                changes.push((end, -1));
            }
        }
        // At the same instant an end (-1) sorts before a start, so back-to-back requests on
        // one connection never count twice.
        changes.sort();
        let (mut now, mut most) = (0, 0);
        for (_, change) in changes {
            now += change;
            most = most.max(now);
        }
        usize::try_from(most).unwrap_or(0)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

fn path_of(target: &str) -> &str {
    target.split('?').next().unwrap_or(target)
}

struct Request {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What to send back, decided under the lock and sent outside it.
enum Plan {
    Empty {
        status: u16,
        headers: Vec<(&'static str, String)>,
    },
    Body {
        status: u16,
        headers: Vec<(&'static str, String)>,
        resource: Resource,
        from: u64,
        len: u64,
        cut: Option<Cut>,
    },
    /// No answer at all ([`Fault::Silent`]).
    Silent,
}

#[derive(Clone, Copy)]
enum Cut {
    Drop(u64),
    Stall(u64),
}

async fn serve_connection(stream: TcpStream, shared: Arc<Shared>) {
    let connection = {
        let mut state = shared.state();
        state.opened.push(Instant::now());
        state.open += 1;
        state.max_open = state.max_open.max(state.open);
        state.opened.len()
    };
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read);
    while let Some(request) = read_request(&mut reader).await {
        let (plan, index) = decide(&shared, &request, connection);
        if !send(plan, &shared, index, &mut reader, &mut write).await {
            break;
        }
    }
    shared.state().open -= 1;
}

async fn read_request(reader: &mut BufReader<OwnedReadHalf>) -> Option<Request> {
    let mut line = String::new();
    if reader.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    let mut words = line.split_whitespace();
    let method = words.next()?.to_owned();
    let target = words.next()?.to_owned();
    let mut headers = Vec::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await.ok()? == 0 {
            return None;
        }
        let header = line.trim_end();
        if header.is_empty() {
            break;
        }
        let (name, value) = header.split_once(':')?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    Some(Request {
        method,
        target,
        headers,
    })
}

/// The answer to `request`, and where it is in the log.
fn decide(shared: &Shared, request: &Request, connection: usize) -> (Plan, usize) {
    let mut state = shared.state();
    let plan = match state.routes.get_mut(path_of(&request.target)) {
        None => Plan::Empty {
            status: 404,
            headers: Vec::new(),
        },
        Some(Route::Redirect { status, location }) => Plan::Empty {
            status: *status,
            headers: vec![("Location", location.clone())],
        },
        Some(Route::Refused(status)) => Plan::Empty {
            status: *status,
            headers: Vec::new(),
        },
        Some(Route::File {
            resource,
            faults,
            nth,
            served,
        }) => {
            *served += 1;
            let fault = nth.remove(&*served).or_else(|| faults.pop_front());
            let mut resource = resource.clone();
            if resource.changing {
                resource.etag = Some(format!("\"v{served}\""));
            }
            if resource.restamped {
                let n = *served;
                resource.last_modified = Some(format!(
                    "Wed, 21 Oct 2015 {:02}:{:02}:{:02} GMT",
                    n / 3600 % 24,
                    n / 60 % 60,
                    n % 60
                ));
            }
            file_plan(&resource, fault, request)
        }
    };
    let status = match &plan {
        Plan::Empty { status, .. } | Plan::Body { status, .. } => *status,
        Plan::Silent => 0,
    };
    let header = |name: &str| request.header(name).map(str::to_owned);
    state.log.push(Logged {
        connection,
        at: Instant::now(),
        method: request.method.clone(),
        target: request.target.clone(),
        status,
        finished: None,
        range: header("range"),
        if_range: header("if-range"),
        user_agent: header("user-agent"),
        referer: header("referer"),
        cookie: header("cookie"),
        authorization: header("authorization"),
        accept_encoding: header("accept-encoding"),
    });
    state.in_flight += 1;
    state.max_in_flight = state.max_in_flight.max(state.in_flight);
    (plan, state.log.len() - 1)
}

fn file_plan(resource: &Resource, fault: Option<Fault>, request: &Request) -> Plan {
    if let Some(Fault::Status {
        status,
        retry_after,
    }) = &fault
    {
        let headers = retry_after
            .iter()
            .map(|value| ("Retry-After", value.clone()))
            .collect();
        return Plan::Empty {
            status: *status,
            headers,
        };
    }
    if matches!(fault, Some(Fault::Silent)) {
        return Plan::Silent;
    }
    let lying = resource.lying || matches!(fault, Some(Fault::WrongRange));
    let total = resource.len();
    let wanted = request
        .header("range")
        .filter(|_| resource.ranges)
        .filter(|_| {
            !resource.if_range
                || request
                    .header("if-range")
                    .is_none_or(|validator| resource.validator_matches(validator))
        })
        .and_then(|range| parse_range(range, total));
    let mut headers = Vec::new();
    if resource.ranges {
        headers.push(("Accept-Ranges", "bytes".to_owned()));
    }
    for (name, value) in [
        ("Content-Type", &resource.content_type),
        ("ETag", &resource.etag),
        ("Last-Modified", &resource.last_modified),
        ("Content-Disposition", &resource.content_disposition),
    ] {
        if let Some(value) = value {
            headers.push((name, value.clone()));
        }
    }
    let (status, from, len) = match wanted {
        Some(Err(Unsatisfiable)) => {
            return Plan::Empty {
                status: 416,
                headers: vec![("Content-Range", format!("bytes */{total}"))],
            };
        }
        Some(Ok((first, last))) => {
            let (first, last) = if lying {
                if last + 1 < total {
                    (first + 1, last + 1)
                } else {
                    (first.saturating_sub(1), last.saturating_sub(1))
                }
            } else {
                (first, last)
            };
            headers.push(("Content-Range", format!("bytes {first}-{last}/{total}")));
            (206, first, last - first + 1)
        }
        None => (200, 0, total),
    };
    let (len, cut) = match fault {
        Some(Fault::Overrun(extra)) => (len + extra, None),
        Some(Fault::DropAfter(after)) => (len, Some(Cut::Drop(after))),
        Some(Fault::StallAfter(after)) => (len, Some(Cut::Stall(after))),
        _ => (len, None),
    };
    if resource.length {
        headers.push(("Content-Length", len.to_string()));
    } else {
        headers.push(("Connection", "close".to_owned()));
    }
    Plan::Body {
        status,
        headers,
        resource: resource.clone(),
        from,
        len,
        cut,
    }
}

struct Unsatisfiable;

/// A single `bytes=` range: `Some(Ok)` to serve, `Some(Err)` for 416, `None` to ignore the
/// header (unsupported or malformed), as RFC 9110 allows.
fn parse_range(value: &str, total: u64) -> Option<Result<(u64, u64), Unsatisfiable>> {
    let spec = value.strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (first, last) = spec.split_once('-')?;
    if first.is_empty() {
        let suffix: u64 = last.parse().ok()?;
        if suffix == 0 || total == 0 {
            return Some(Err(Unsatisfiable));
        }
        return Some(Ok((total.saturating_sub(suffix), total - 1)));
    }
    let first: u64 = first.parse().ok()?;
    let last: u64 = if last.is_empty() {
        u64::MAX
    } else {
        last.parse().ok()?
    };
    if last < first {
        return None;
    }
    if first >= total {
        return Some(Err(Unsatisfiable));
    }
    Some(Ok((first, last.min(total - 1))))
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        410 => "Gone",
        416 => "Range Not Satisfiable",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

/// Sends the answer; false when the connection must close. The request is marked finished
/// just before its last bytes leave (or before the connection closes), so a client that saw
/// the end and sent its next request never overlaps the two.
async fn send(
    plan: Plan,
    shared: &Shared,
    index: usize,
    reader: &mut BufReader<OwnedReadHalf>,
    write: &mut OwnedWriteHalf,
) -> bool {
    let mut marked = false;
    let mut finish = || {
        if !std::mem::replace(&mut marked, true) {
            shared.finished(index);
        }
    };
    let (status, mut headers, body) = match plan {
        Plan::Empty { status, headers } => (status, headers, None),
        Plan::Body {
            status,
            headers,
            resource,
            from,
            len,
            cut,
        } => (status, headers, Some((resource, from, len, cut))),
        Plan::Silent => {
            let mut probe = [0u8; 1];
            tokio::select! {
                _ = tokio::time::timeout(STALL_LIMIT, shared.released.notified()) => {}
                _ = reader.read(&mut probe) => {}
            }
            finish();
            return false;
        }
    };
    if body.is_none() {
        headers.push(("Content-Length", "0".to_owned()));
    }
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (name, value) in &headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let body_len = body.as_ref().map_or(0, |(_, _, len, _)| *len);
    if body_len == 0 {
        finish();
    }
    if write.write_all(head.as_bytes()).await.is_err() {
        finish();
        return false;
    }
    let Some((resource, from, len, cut)) = body else {
        return true;
    };
    let limit = match cut {
        Some(Cut::Drop(after) | Cut::Stall(after)) => after.min(len),
        None => len,
    };
    let started = Instant::now();
    let mut sent = 0u64;
    while sent < limit {
        let size = usize::try_from(limit - sent).unwrap_or(CHUNK).min(CHUNK);
        // A chunk leaves once the rate has earned it, so the average is exactly the rate.
        if let Some(rate) = resource.rate.filter(|&rate| rate > 0) {
            let earned = (sent + size as u64) as f64 / rate as f64;
            tokio::time::sleep_until((started + Duration::from_secs_f64(earned)).into()).await;
        }
        if sent + size as u64 == len {
            finish();
        }
        if write
            .write_all(&resource.chunk(from + sent, size))
            .await
            .is_err()
        {
            finish();
            return false;
        }
        sent += size as u64;
    }
    let keep_open = match cut {
        Some(Cut::Drop(after)) if after < len => false,
        Some(Cut::Stall(after)) if after < len => {
            let mut probe = [0u8; 1];
            tokio::select! {
                _ = tokio::time::timeout(STALL_LIMIT, shared.released.notified()) => {}
                _ = reader.read(&mut probe) => {}
            }
            false
        }
        // Without Content-Length, closing the connection is what ends the body.
        _ => resource.length,
    };
    finish();
    keep_open
}
