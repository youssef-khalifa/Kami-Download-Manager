//! Probes (media-capture plan T11; API design, B "`probe_media`"): what a download of each
//! listed manifest would get. Each item's manifest is read and planned as a first start does
//! (C6, C7), but no part is fetched, nothing is written to the store or the disk, and nothing
//! starts.
//!
//! - **Documents.** At most 3 per item: the master and the chosen playlists. DASH needs one,
//!   and an indexed representation's index is not read. Within one probe each address is read
//!   once.
//! - **Requests.** One attempt per document, with the browser's user agent and the item's
//!   referrer, and no host slot, so a running download never holds a probe up (F).
//! - **Time.** `probe_parallel` documents at once, `probe_fetch_timeout` each, and the whole
//!   probe answers within `probe_budget`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use sluice_protocol::browser::{MediaInfo, MediaItemInfo, ProbeItem, ProbeMedia};
use sluice_protocol::{ErrorBody, ErrorCode, StreamKind};
use tokio::sync::{OnceCell, Semaphore};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tracing::{debug, error};
use url::Url;

use super::dash::{self, Layout, Representation};
use super::fetcher::{Document, PartAnswer, classify_part, too_large};
use super::hls::{self, Media, Playlist};
use super::plan;
use super::{MediaConfig, Part, mux, unsupported};
use crate::blocking;
use crate::error::EngineError;
use crate::transfer::Shared;
use crate::transfer::failure::{self, Attempt, Failure, Stop};
use crate::transfer::fetch::Requester;

/// Answers `request`: one answer per item, in its order. Fails only for a request with no
/// items or more than 20; every other problem is the item's.
pub(crate) async fn probe(
    shared: Arc<Shared>,
    request: ProbeMedia,
    user_agent: Option<String>,
) -> Result<MediaInfo, EngineError> {
    let items = request.checked().map_err(EngineError::Invalid)?;
    let config = shared.media().clone();
    let deadline = Instant::now() + config.probe_budget;
    let ffmpeg = {
        let (setting, search) = (shared.ffmpeg_path(), config.ffmpeg_search.clone());
        blocking(move || Ok::<_, EngineError>(mux::find(&setting, &search).is_some())).await?
    };
    let reader = Arc::new(Reader {
        slots: Semaphore::new(config.probe_parallel.max(1)),
        documents: Mutex::new(HashMap::new()),
        shared,
        user_agent,
        config,
    });
    let mut answers: Vec<Probed> = vec![Probed::default(); items.len()];
    let mut running = JoinSet::new();
    for (index, item) in items.into_iter().enumerate() {
        match item {
            Err(problem) => answers[index].info.problem = Some(problem),
            Ok(item) => {
                let reader = Arc::clone(&reader);
                running.spawn(async move {
                    let probed =
                        tokio::time::timeout_at(deadline, probe_item(&reader, &item, ffmpeg))
                            .await
                            .unwrap_or_else(|_| Probed::failed(no_answer(&reader.config)));
                    (index, probed)
                });
            }
        }
    }
    while let Some(joined) = running.join_next().await {
        match joined {
            Ok((index, probed)) => answers[index] = probed,
            Err(error) => error!(%error, "a probe task ended abnormally"),
        }
    }
    point_to_masters(&mut answers);
    Ok(MediaInfo {
        items: answers.into_iter().map(|probed| probed.info).collect(),
    })
}

/// One item's answer, and for an HLS item what `part_of` needs: its address, and the
/// playlists it lists when it is a master.
#[derive(Debug, Clone, Default)]
struct Probed {
    info: MediaItemInfo,
    /// An HLS item's address, without its fragment.
    hls_address: Option<String>,
    /// A master's variants and audio renditions, without their fragments.
    listed: Vec<String>,
}

impl Probed {
    fn failed(problem: ErrorBody) -> Probed {
        Probed {
            info: MediaItemInfo {
                problem: Some(problem),
                ..MediaItemInfo::default()
            },
            ..Probed::default()
        }
    }
}

/// `part_of` (E3): an HLS item that a listed master lists points to the first such master in
/// the request.
fn point_to_masters(answers: &mut [Probed]) {
    let masters: Vec<(usize, Vec<String>)> = answers
        .iter()
        .enumerate()
        .filter(|(_, probed)| !probed.listed.is_empty())
        .map(|(index, probed)| (index, probed.listed.clone()))
        .collect();
    for (index, probed) in answers.iter_mut().enumerate() {
        let Some(address) = &probed.hls_address else {
            continue;
        };
        probed.info.part_of = masters
            .iter()
            .find(|(master, listed)| *master != index && listed.contains(address))
            .and_then(|(master, _)| u32::try_from(*master).ok());
    }
}

/// `network` once the probe's time is up.
fn no_answer(config: &MediaConfig) -> ErrorBody {
    let seconds = config.probe_budget.as_secs_f64().ceil().max(1.0) as u64;
    let unit = if seconds == 1 { "second" } else { "seconds" };
    ErrorBody::new(
        ErrorCode::Network,
        format!("No answer within {seconds} {unit}"),
    )
}

fn without_fragment(url: &Url) -> String {
    let mut url = url.clone();
    url.set_fragment(None);
    url.into()
}

async fn probe_item(reader: &Reader, item: &ProbeItem, ffmpeg: bool) -> Probed {
    let Ok(url) = Url::parse(&item.url) else {
        // `ProbeItem::checked` has parsed it already.
        return Probed::failed(ErrorBody::invalid("url", "url is not a valid address"));
    };
    let mut probed = Probed::default();
    let read = match item.stream {
        StreamKind::Hls => {
            probed.hls_address = Some(without_fragment(&url));
            probe_hls(reader, &url, item.referrer.as_deref(), ffmpeg, &mut probed).await
        }
        StreamKind::Dash => {
            probe_dash(
                reader,
                &url,
                item.referrer.as_deref(),
                ffmpeg,
                &mut probed.info,
            )
            .await
        }
    };
    if let Err(problem) = read {
        debug!(code = %problem.code, "a probed stream has a problem");
        probed.info.problem = Some(problem);
    }
    probed
}

/// A master: its choice, the chosen playlists' refusals, and the length of the chosen video
/// playlist. A media playlist: its own. What is known before a refusal stays in `probed`.
async fn probe_hls(
    reader: &Reader,
    url: &Url,
    referrer: Option<&str>,
    ffmpeg: bool,
    probed: &mut Probed,
) -> Result<(), ErrorBody> {
    let config = &reader.config;
    let document = reader.document(url, referrer).await?;
    match hls::read(document).await? {
        Playlist::Master(master) => {
            probed.listed = master
                .variants
                .iter()
                .map(|variant| &variant.url)
                .chain(
                    master
                        .audio
                        .iter()
                        .filter_map(|rendition| rendition.url.as_ref()),
                )
                .map(without_fragment)
                .collect();
            let choice = plan::choose_hls(&master, config.max_variants)?;
            probed.info.media = Some(choice.media());
            probed.info.quality = choice.quality();
            let main = media_playlist(reader, &choice.variant.url, referrer).await?;
            probed.info.duration_ms = length(&main);
            let audio = match choice.audio.and_then(|rendition| rendition.url.as_ref()) {
                Some(audio) => Some(media_playlist(reader, audio, referrer).await?),
                None => None,
            };
            plan::plan_hls(&choice, main, audio, ffmpeg, config.max_parts_per_track)?;
        }
        Playlist::Media(media) => {
            probed.info.duration_ms = length(&media);
            probed.info.media = plan::lone_playlist_media(&media);
            plan::plan_hls_media(media, ffmpeg, config.max_parts_per_track)?;
        }
    }
    Ok(())
}

/// The sum of the playlist's durations, for a stream that has ended.
fn length(playlist: &Media) -> Option<u64> {
    playlist.ended.then_some(playlist.duration_ms)
}

/// A playlist a master lists, which must be a media playlist.
async fn media_playlist(
    reader: &Reader,
    url: &Url,
    referrer: Option<&str>,
) -> Result<Media, ErrorBody> {
    let document = reader.document(url, referrer).await?;
    match hls::read(document).await? {
        Playlist::Media(media) => Ok(media),
        Playlist::Master(_) => Err(unsupported(
            "A playlist the master lists is not a media playlist",
        )),
    }
}

/// One document: the manifest's length, its choice and the refusals of its plan.
async fn probe_dash(
    reader: &Reader,
    url: &Url,
    referrer: Option<&str>,
    ffmpeg: bool,
    info: &mut MediaItemInfo,
) -> Result<(), ErrorBody> {
    let config = &reader.config;
    let document = reader.document(url, referrer).await?;
    let manifest = dash::read(document).await?;
    info.duration_ms = manifest.duration_ms;
    let choice = plan::choose_dash(&manifest, config.max_variants)?;
    info.media = Some(choice.media);
    info.quality = choice.quality();
    let max_parts = config.max_parts_per_track;
    let main = parts_without_index(choice.main, max_parts)?;
    let audio = choice
        .audio
        .map(|audio| parts_without_index(audio, max_parts))
        .transpose()?;
    plan::plan_dash(&choice, main, audio, ffmpeg, max_parts)?;
    Ok(())
}

/// A representation's parts, except that an indexed one counts as its init section and one
/// part: a probe reads no index, so it cannot count them.
fn parts_without_index(
    representation: &Representation,
    max_parts: u32,
) -> Result<Vec<Part>, ErrorBody> {
    Ok(match representation.layout(max_parts)? {
        Layout::Parts(parts) => parts,
        Layout::Indexed { init, url, .. } => init
            .into_iter()
            .chain([Part {
                url,
                range: None,
                init: false,
            }])
            .collect(),
    })
}

type Cell = Arc<OnceCell<Result<Document, ErrorBody>>>;

/// The documents of one probe, each read once.
struct Reader {
    shared: Arc<Shared>,
    config: MediaConfig,
    user_agent: Option<String>,
    /// Documents being read at once.
    slots: Semaphore,
    /// By address without its fragment.
    documents: Mutex<HashMap<String, Cell>>,
}

impl Reader {
    /// The document at `url`, read once for the whole probe: the first item to ask reads it,
    /// with its referrer, and the others wait for the same answer.
    async fn document(&self, url: &Url, referrer: Option<&str>) -> Result<Document, ErrorBody> {
        let cell = Arc::clone(
            self.documents
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(without_fragment(url))
                .or_default(),
        );
        cell.get_or_init(|| self.read(url, referrer)).await.clone()
    }

    async fn read(&self, url: &Url, referrer: Option<&str>) -> Result<Document, ErrorBody> {
        let Ok(_slot) = self.slots.acquire().await else {
            error!("the probe's document slots were closed");
            return Err(ErrorBody::internal("Something went wrong inside Sluice"));
        };
        let requester = Requester::without_host_slots(
            Arc::clone(&self.shared),
            self.user_agent.as_deref(),
            referrer,
        );
        tokio::time::timeout(
            self.config.probe_fetch_timeout,
            self.read_once(&requester, url),
        )
        .await
        .unwrap_or_else(|_| Err(Failure::network(url, "no answer").error))
    }

    /// One attempt, with its redirects: a temporary failure is the answer too.
    async fn read_once(&self, requester: &Requester, url: &Url) -> Result<Document, ErrorBody> {
        let cap = self.shared.config().retry_after_cap;
        let max_bytes = self.config.max_manifest_bytes;
        let never = CancellationToken::new();
        let mut no_slot = None;
        let sent = requester
            .send(url, None, None, &mut no_slot, &never, |answer| {
                classify_part(None, answer, SystemTime::now(), cap)
            })
            .await
            .map_err(|attempt| match attempt {
                Attempt::Retry(failure) => failure.error,
                Attempt::Stop(Stop::Fail(error)) => error,
                Attempt::Stop(other) => {
                    error!(
                        ?other,
                        "a probe's request stopped the way only downloads do"
                    );
                    ErrorBody::internal("Something went wrong inside Sluice")
                }
            })?;
        let length = match sent.verdict {
            PartAnswer::Body { length } => length,
            PartAnswer::Expired(status) | PartAnswer::Fatal(status) => {
                return Err(failure::status_error(status));
            }
            // Not reached: a manifest is asked for without a range.
            PartAnswer::IgnoresRanges => return Err(failure::status_error(200)),
        };
        if length.is_some_and(|length| length > max_bytes) {
            return Err(too_large(max_bytes));
        }
        let mut response = sent.response;
        let mut body = Vec::new();
        loop {
            let chunk = response
                .chunk()
                .await
                .map_err(|error| Failure::network(&sent.url, failure::describe(&error)).error)?;
            let Some(chunk) = chunk else { break };
            if body.len() as u64 + chunk.len() as u64 > max_bytes {
                return Err(too_large(max_bytes));
            }
            body.extend_from_slice(&chunk);
        }
        // A body cut short of its `Content-Length` is already an error from `chunk`.
        Ok(Document {
            body,
            url: sent.url,
        })
    }
}
