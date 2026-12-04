//! One request and its redirects (API design, surface F): the headers, a host slot for each
//! hop, `check_url` on every redirect target, and what the answer means. Files and stream
//! parts share it; each brings its own rules for the answers.

use std::sync::Arc;
use std::time::SystemTime;

use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use sluice_protocol::ErrorBody;
use sluice_protocol::validate::check_url;
use tokio_util::sync::CancellationToken;
use url::Url;

use super::Shared;
use super::failure::{self, Attempt, Failure, Stop};
use super::request::{self, Answer, Asked, Step, Verdict};
use crate::http;
use crate::limits::{HostPermit, host_key};

/// An answer worth reading, after any redirects, with what it means.
#[derive(Debug)]
pub(crate) struct Fetched<V = Verdict> {
    pub(crate) response: reqwest::Response,
    pub(crate) verdict: V,
    /// The address that answered.
    pub(crate) url: Url,
}

/// What every request of one download carries.
#[derive(Debug)]
pub(crate) struct Requester {
    shared: Arc<Shared>,
    user_agent: HeaderValue,
    referrer: Option<Url>,
    /// Each hop waits for a slot on its host (`max_connections_per_host`).
    host_slots: bool,
}

impl Requester {
    /// The download's stored user agent and referrer; a user agent that is not a valid header
    /// value gives way to Sluice's own.
    pub(crate) fn new(
        shared: Arc<Shared>,
        user_agent: Option<&str>,
        referrer: Option<&str>,
    ) -> Self {
        let user_agent = user_agent
            .and_then(|value| HeaderValue::from_str(value).ok())
            .or_else(|| HeaderValue::from_str(&http::default_user_agent()).ok())
            .unwrap_or_else(|| HeaderValue::from_static("Sluice"));
        Self {
            shared,
            user_agent,
            referrer: referrer.and_then(|value| Url::parse(value).ok()),
            host_slots: true,
        }
    }

    /// The same, for a probe: it takes no host slot, so a running download never holds it up
    /// (API design, F "Retries and limits").
    pub(crate) fn without_host_slots(
        shared: Arc<Shared>,
        user_agent: Option<&str>,
        referrer: Option<&str>,
    ) -> Self {
        Self {
            host_slots: false,
            ..Self::new(shared, user_agent, referrer)
        }
    }

    /// Sends `asked` to `start` and follows redirects. `ranged` adds `Range`, and `If-Range`
    /// with `validator`. `permit` ends up holding a slot on the host that answered.
    pub(crate) async fn fetch(
        &self,
        start: &Url,
        asked: Asked<'_>,
        ranged: bool,
        validator: Option<&str>,
        permit: &mut Option<HostPermit>,
        stop: &CancellationToken,
    ) -> Result<Fetched, Attempt> {
        let range = ranged.then(|| request::range_header(asked.from, asked.to));
        let cap = self.shared.config.retry_after_cap;
        self.send(
            start,
            range.as_deref(),
            validator,
            permit,
            stop,
            |answer| match request::classify(&asked, answer, SystemTime::now(), cap) {
                Verdict::Redirect(location) => Step::Redirect(location),
                Verdict::Retry { after, slow_down } => Step::Retry { after, slow_down },
                verdict => Step::Answer(verdict),
            },
        )
        .await
    }

    /// Sends a GET to `start` and follows redirects: a host slot for each hop (unless made
    /// [`without_host_slots`](Self::without_host_slots)), and the checks of an added address on
    /// every target (R2). `range` is the `Range` value, and `if_range` goes with it. `classify`
    /// says what each answer means. `permit` ends up holding a slot on the host that answered.
    pub(crate) async fn send<V>(
        &self,
        start: &Url,
        range: Option<&str>,
        if_range: Option<&str>,
        permit: &mut Option<HostPermit>,
        stop: &CancellationToken,
        classify: impl Fn(&Answer<'_>) -> Step<V>,
    ) -> Result<Fetched<V>, Attempt> {
        let config = &self.shared.config;
        let mut url = start.clone();
        let mut hops = 0;
        loop {
            let host = host_key(&url);
            if self.host_slots && permit.as_ref().map(HostPermit::host) != Some(host.as_str()) {
                // The old slot goes before the wait, so two transfers never wait on each other.
                *permit = None;
                *permit = Some(tokio::select! {
                    permit = self.shared.hosts.acquire(&host) => permit,
                    () = stop.cancelled() => return Err(Stop::Cancelled.into()),
                });
            }
            let sent = self.request(&url, range, if_range).send();
            let response = tokio::select! {
                sent = tokio::time::timeout(config.stall_window, sent) => match sent {
                    Ok(Ok(response)) => response,
                    Ok(Err(error)) => {
                        return Err(Attempt::Retry(Failure::network(&url, failure::describe(&error))));
                    }
                    Err(_) => return Err(Attempt::Retry(Failure::network(&url, "no answer"))),
                },
                () = stop.cancelled() => return Err(Stop::Cancelled.into()),
            };
            let status = response.status().as_u16();
            match classify(&answer(&response)) {
                Step::Redirect(location) => {
                    hops += 1;
                    if hops > config.max_redirects {
                        return Err(
                            Stop::Fail(failure::too_many_redirects(config.max_redirects)).into(),
                        );
                    }
                    let next = url
                        .join(&location)
                        .map_err(|_| Stop::Fail(failure::bad_redirect()))?;
                    // R2: the same checks as an address that is added.
                    url = check_url("url", next.as_str()).map_err(|error| {
                        Stop::Fail(ErrorBody {
                            field: None,
                            ..error
                        })
                    })?;
                }
                Step::Retry { after, slow_down } => {
                    return Err(Attempt::Retry(Failure::status(status, after, slow_down)));
                }
                // A final status goes back too: the caller knows whether a fresh address
                // could help (P1, C8).
                Step::Answer(verdict) => {
                    return Ok(Fetched {
                        response,
                        verdict,
                        url,
                    });
                }
            }
        }
    }

    fn request(
        &self,
        url: &Url,
        range: Option<&str>,
        if_range: Option<&str>,
    ) -> reqwest::RequestBuilder {
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, self.user_agent.clone());
        headers.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
        // Byte offsets are file offsets.
        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("identity"),
        );
        if let Some(range) = range {
            insert(&mut headers, header::RANGE, range);
            if let Some(validator) = if_range {
                insert(&mut headers, header::IF_RANGE, validator);
            }
        }
        if let Some(referer) = self
            .referrer
            .as_ref()
            .and_then(|referrer| request::referer_for(referrer, url))
        {
            insert(&mut headers, header::REFERER, &referer);
        }
        self.shared
            .client_for(url)
            .get(url.clone())
            .headers(headers)
    }
}

fn insert(headers: &mut HeaderMap, name: HeaderName, value: &str) {
    if let Ok(value) = HeaderValue::from_str(value) {
        headers.insert(name, value);
    }
}

fn answer(response: &reqwest::Response) -> Answer<'_> {
    let text = |name: HeaderName| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    };
    Answer {
        status: response.status().as_u16(),
        content_range: text(header::CONTENT_RANGE),
        content_length: response.content_length(),
        location: text(header::LOCATION),
        retry_after: text(header::RETRY_AFTER),
        etag: text(header::ETAG),
        last_modified: text(header::LAST_MODIFIED),
        content_type: text(header::CONTENT_TYPE),
    }
}
