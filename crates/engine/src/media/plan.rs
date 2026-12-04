//! The plan (API design, "Stream rules"): which tracks a stream download takes (C6), what
//! refuses it (C7, C18), and what it makes: the output, its extension, the quality label and
//! the name (C11). Pure: the session fetches the playlists, and this decides.

use serde::{Deserialize, Serialize};
use sluice_protocol::{ErrorBody, ErrorCode, StreamMedia};

use super::dash::{Manifest, Representation, Set};
use super::hls::{Master, Media, Rendition, Variant};
use super::mux::Container;
use super::{
    Part, PartFormat, grouped, live, nothing_to_download, protected, too_many_parts, unsupported,
};
use crate::filename::{self, MAX_NAME_UNITS};

/// The stored plan's version (database design, "The plan document").
const PLAN_VERSION: u8 = 1;
/// The longest text value the stored plan keeps (database design, "Size").
const MAX_KEY_BYTES: usize = 1_024;
/// Codecs that carry audio, as `CODECS` names them (RFC 6381), in lower case and without
/// their profile.
const AUDIO_CODECS: &[&str] = &[
    "mp4a", "ac-3", "ec-3", "ac-4", "opus", "flac", "alac", "mp3", "vorbis", "dtsc", "dtse",
    "dtsh", "dtsl", "dtsx",
];
/// What a locked name loses for the output's extension ("Name").
const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "m4a", "mkv", "mka", "ts", "webm", "aac", "mp3", "ac3", "ec3",
];
/// The base of a stream whose name has nothing left.
const FALLBACK_BASE: &str = "stream";

/// What a master playlist gives (C6): the variant, and the rendition whose own playlist
/// holds the audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HlsChoice<'a> {
    pub variant: &'a Variant,
    /// A separate audio track. `None` when the audio is inside the variant, or there is none.
    pub audio: Option<&'a Rendition>,
    /// Every variant is audio only, so the stream is audio.
    pub audio_only: bool,
}

impl HlsChoice<'_> {
    /// Audio when every variant is audio only; otherwise video.
    pub fn media(&self) -> StreamMedia {
        if self.audio_only {
            StreamMedia::Audio
        } else {
            StreamMedia::Video
        }
    }

    /// The quality label of the chosen variant (API design, "Quality label").
    pub fn quality(&self) -> Option<String> {
        quality_label(
            Some(self.media()),
            self.variant.resolution,
            self.variant.bandwidth,
        )
    }
}

/// What a DASH manifest gives (C6).
#[derive(Debug, Clone, Copy)]
pub struct DashChoice<'a> {
    /// The video representation, or the only one.
    pub main: &'a Representation,
    pub media: StreamMedia,
    /// A separate audio representation.
    pub audio: Option<&'a Representation>,
}

impl DashChoice<'_> {
    /// The quality label of the main representation (API design, "Quality label").
    pub fn quality(&self) -> Option<String> {
        quality_label(Some(self.media), self.main.resolution, self.main.bandwidth)
    }
}

/// How a later start finds the same track (database design, "Matching at a later start").
/// No address is stored: addresses come from fresh manifests (K6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrackKey {
    /// The offered address is itself a media playlist: nothing to choose.
    HlsMedia,
    HlsVariant {
        bandwidth: u64,
        resolution: Option<[u32; 2]>,
        codecs: Option<String>,
    },
    HlsRendition {
        group_id: String,
        name: String,
        language: Option<String>,
    },
    Dash {
        representation_id: String,
        bandwidth: u64,
    },
}

impl TrackKey {
    /// Each text value is at most 1,024 bytes, which keeps the stored plan small.
    fn check(&self) -> Result<(), ErrorBody> {
        let texts = match self {
            TrackKey::HlsMedia => [None, None, None],
            TrackKey::HlsVariant { codecs, .. } => [codecs.as_deref(), None, None],
            TrackKey::HlsRendition {
                group_id,
                name,
                language,
            } => [
                Some(group_id.as_str()),
                Some(name.as_str()),
                language.as_deref(),
            ],
            TrackKey::Dash {
                representation_id, ..
            } => [Some(representation_id.as_str()), None, None],
        };
        if texts
            .into_iter()
            .flatten()
            .any(|text| text.len() > MAX_KEY_BYTES)
        {
            return Err(unsupported(format!(
                "The manifest names a track with more than {} bytes",
                grouped(MAX_KEY_BYTES as u64)
            )));
        }
        Ok(())
    }
}

/// How the output is made (C10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputPlan {
    /// FFmpeg remuxes or joins the tracks: MP4, then Matroska.
    Ffmpeg,
    /// The one track, as appended.
    AsAppended,
}

/// The plan document a row stores (database design, `media_plan`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredPlan {
    pub version: u8,
    /// The video track, or the only track.
    pub main: TrackKey,
    /// A separate audio track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<TrackKey>,
    /// Parts per track, init sections included: `[main]` or `[main, audio]`.
    pub parts: Vec<u32>,
    /// Per track, as `parts`.
    pub formats: Vec<PartFormat>,
    pub output: OutputPlan,
}

/// A chosen track and its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub key: TrackKey,
    pub parts: Vec<Part>,
    pub format: PartFormat,
}

/// What the first start decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// `None`: a lone media playlist that cannot tell. It counts as video.
    pub media: Option<StreamMedia>,
    /// The quality label (API design, "Quality label").
    pub quality: Option<String>,
    /// The video track, or the only track.
    pub main: Track,
    /// A separate audio track, which FFmpeg joins.
    pub audio: Option<Track>,
    pub output: OutputPlan,
    /// The output's extension: the one appended, or MP4's when FFmpeg runs.
    pub extension: &'static str,
}

impl Plan {
    /// Parts of every track, init sections included: at most 200,000.
    pub fn parts_total(&self) -> u32 {
        self.tracks().map(part_count).fold(0, u32::saturating_add)
    }

    /// The document the row stores, so a later start can pick the same tracks.
    pub fn stored(&self) -> StoredPlan {
        StoredPlan {
            version: PLAN_VERSION,
            main: self.main.key.clone(),
            audio: self.audio.as_ref().map(|track| track.key.clone()),
            parts: self.tracks().map(part_count).collect(),
            formats: self.tracks().map(|track| track.format).collect(),
            output: self.output,
        }
    }

    fn tracks(&self) -> impl Iterator<Item = &Track> {
        std::iter::once(&self.main).chain(self.audio.as_ref())
    }
}

fn part_count(track: &Track) -> u32 {
    u32::try_from(track.parts.len()).unwrap_or(u32::MAX)
}

/// C6 for HLS: the variant with the highest bandwidth, then the largest resolution, then the
/// first in the document. A variant whose `CODECS` are all audio is skipped unless every one
/// is. Its `AUDIO` group gives the rendition marked `DEFAULT`, else `AUTOSELECT`, else the
/// first; a rendition without its own playlist means the audio is inside the variant.
pub fn choose_hls(master: &Master, max_variants: usize) -> Result<HlsChoice<'_>, ErrorBody> {
    check_master(master, max_variants)?;
    let all_audio = master.variants.iter().all(audio_only);
    let variant = best(
        master
            .variants
            .iter()
            .filter(|variant| all_audio || !audio_only(variant)),
        |variant| (variant.bandwidth, pixels(variant.resolution)),
    )
    .ok_or_else(nothing_to_download)?;
    let audio = variant
        .audio_group
        .as_deref()
        .and_then(|group| rendition_of(&master.audio, group))
        .filter(|rendition| rendition.url.is_some());
    Ok(HlsChoice {
        variant,
        audio,
        audio_only: all_audio,
    })
}

/// A later start's tracks (database design, "Matching at a later start"): the variant and the
/// rendition `stored` names, found again in a fresh master by their keys, the first match in
/// document order. `Ok(None)` when one is missing, or the rendition has no playlist of its own
/// any more: the stream changed (E14). The master's refusals and limits apply as at the first
/// start.
pub fn find_hls<'a>(
    master: &'a Master,
    stored: &StoredPlan,
    max_variants: usize,
) -> Result<Option<HlsChoice<'a>>, ErrorBody> {
    check_master(master, max_variants)?;
    let TrackKey::HlsVariant {
        bandwidth,
        resolution,
        codecs,
    } = &stored.main
    else {
        return Ok(None);
    };
    let Some(variant) = master.variants.iter().find(|variant| {
        variant.bandwidth == *bandwidth
            && variant.resolution == *resolution
            && variant.codecs == *codecs
    }) else {
        return Ok(None);
    };
    let audio = match &stored.audio {
        None => None,
        Some(TrackKey::HlsRendition {
            group_id,
            name,
            language,
        }) => {
            let found = master.audio.iter().find(|rendition| {
                rendition.group_id == *group_id
                    && rendition.name == *name
                    && rendition.language == *language
                    && rendition.url.is_some()
            });
            match found {
                Some(rendition) => Some(rendition),
                None => return Ok(None),
            }
        }
        Some(_) => return Ok(None),
    };
    // The first start chose an audio-only variant only when every variant was one.
    Ok(Some(HlsChoice {
        variant,
        audio,
        audio_only: audio_only(variant),
    }))
}

/// C7 and C18 for a master: protected, or too many variants.
fn check_master(master: &Master, max_variants: usize) -> Result<(), ErrorBody> {
    if master.protected {
        return Err(protected());
    }
    if master.variants.len() > max_variants {
        return Err(unsupported(format!(
            "The playlist lists more than {} variants",
            grouped(u64::try_from(max_variants).unwrap_or(u64::MAX))
        )));
    }
    Ok(())
}

/// A variant whose `CODECS` name only audio. Without `CODECS`, it may hold video.
fn audio_only(variant: &Variant) -> bool {
    let Some(codecs) = &variant.codecs else {
        return false;
    };
    let listed: Vec<String> = codecs
        .split(',')
        .map(|codec| codec.trim().to_ascii_lowercase())
        .filter(|codec| !codec.is_empty())
        .collect();
    !listed.is_empty()
        && listed.iter().all(|codec| {
            let family = codec.split('.').next().unwrap_or_default();
            AUDIO_CODECS.contains(&family)
        })
}

fn rendition_of<'a>(renditions: &'a [Rendition], group: &str) -> Option<&'a Rendition> {
    let listed: Vec<&Rendition> = renditions
        .iter()
        .filter(|rendition| rendition.group_id == group)
        .collect();
    listed
        .iter()
        .find(|rendition| rendition.default)
        .or_else(|| listed.iter().find(|rendition| rendition.autoselect))
        .or_else(|| listed.first())
        .copied()
}

/// C6 for DASH: the highest-bandwidth video representation of every video set (then the
/// largest resolution, then the document's order), and the audio set with `Role` "main", else
/// the first, at its highest bandwidth. Without video, the audio is the only track.
/// `ContentProtection` in a chosen set refuses the stream (C7).
pub fn choose_dash(manifest: &Manifest, max_variants: usize) -> Result<DashChoice<'_>, ErrorBody> {
    check_listed(manifest, max_variants)?;
    let rank = |(_, representation): &(&Set, &Representation)| {
        (representation.bandwidth, pixels(representation.resolution))
    };
    let in_sets = |media: StreamMedia| manifest.sets.iter().filter(move |set| set.media == media);
    let video = best(
        in_sets(StreamMedia::Video).flat_map(|set| {
            set.representations
                .iter()
                .map(move |representation| (set, representation))
        }),
        rank,
    );
    let audio_set = in_sets(StreamMedia::Audio)
        .find(|set| set.main)
        .or_else(|| in_sets(StreamMedia::Audio).next());
    let audio = audio_set.and_then(|set| {
        best(
            set.representations
                .iter()
                .map(|representation| (set, representation)),
            rank,
        )
    });
    let (main, media, audio) = match (video, audio) {
        (Some(video), audio) => (video, StreamMedia::Video, audio),
        (None, Some(audio)) => (audio, StreamMedia::Audio, None),
        (None, None) => return Err(nothing_to_download()),
    };
    if main.0.protected || audio.is_some_and(|(set, _)| set.protected) {
        return Err(protected());
    }
    Ok(DashChoice {
        main: main.1,
        media,
        audio: audio.map(|(_, representation)| representation),
    })
}

/// A later start's DASH tracks (database design, "Matching at a later start"): the
/// representations `stored` names, found again by their ids, the first match in document
/// order. `Ok(None)` when one is missing: the stream changed (E14). Protection of a found set
/// refuses the stream, as at the first start (C7).
pub fn find_dash<'a>(
    manifest: &'a Manifest,
    stored: &StoredPlan,
    max_variants: usize,
) -> Result<Option<DashChoice<'a>>, ErrorBody> {
    check_listed(manifest, max_variants)?;
    let find = |key: &TrackKey| match key {
        TrackKey::Dash {
            representation_id, ..
        } => manifest
            .sets
            .iter()
            .flat_map(|set| {
                set.representations
                    .iter()
                    .map(move |representation| (set, representation))
            })
            .find(|(_, representation)| representation.id == *representation_id),
        _ => None,
    };
    let Some(main) = find(&stored.main) else {
        return Ok(None);
    };
    let audio = match &stored.audio {
        None => None,
        Some(key) => match find(key) {
            Some(found) => Some(found),
            None => return Ok(None),
        },
    };
    if main.0.protected || audio.is_some_and(|(set, _)| set.protected) {
        return Err(protected());
    }
    Ok(Some(DashChoice {
        main: main.1,
        media: main.0.media,
        audio: audio.map(|(_, representation)| representation),
    }))
}

/// C18 for a manifest: too many representations.
fn check_listed(manifest: &Manifest, max_variants: usize) -> Result<(), ErrorBody> {
    let listed: usize = manifest
        .sets
        .iter()
        .map(|set| set.representations.len())
        .sum();
    if listed > max_variants {
        return Err(unsupported(format!(
            "The manifest lists more than {} representations",
            grouped(u64::try_from(max_variants).unwrap_or(u64::MAX))
        )));
    }
    Ok(())
}

/// The first of `items` with the highest rank: ties keep the document's order.
fn best<T>(items: impl IntoIterator<Item = T>, rank: impl Fn(&T) -> (u64, u64)) -> Option<T> {
    let mut chosen: Option<(T, (u64, u64))> = None;
    for item in items {
        let score = rank(&item);
        if chosen.as_ref().is_none_or(|(_, best)| score > *best) {
            chosen = Some((item, score));
        }
    }
    chosen.map(|(item, _)| item)
}

fn pixels(resolution: Option<[u32; 2]>) -> u64 {
    resolution.map_or(0, |[width, height]| u64::from(width) * u64::from(height))
}

/// The plan of a master's choice, from its fetched playlists: the variant's, and the
/// rendition's when the audio is separate. Each is refused when protected, live, empty or
/// longer than `max_parts` (C7, C18).
pub fn plan_hls(
    choice: &HlsChoice<'_>,
    main: Media,
    audio: Option<Media>,
    ffmpeg: bool,
    max_parts: u32,
) -> Result<Plan, ErrorBody> {
    let variant = choice.variant;
    let main = hls_track(
        TrackKey::HlsVariant {
            bandwidth: variant.bandwidth,
            resolution: variant.resolution,
            codecs: variant.codecs.clone(),
        },
        main,
        max_parts,
    )?;
    let audio = match (choice.audio, audio) {
        (Some(rendition), Some(playlist)) => Some(hls_track(
            TrackKey::HlsRendition {
                group_id: rendition.group_id.clone(),
                name: rendition.name.clone(),
                language: rendition.language.clone(),
            },
            playlist,
            max_parts,
        )?),
        (None, None) => None,
        _ => return Err(mismatch()),
    };
    finish(Some(choice.media()), choice.quality(), main, audio, ffmpeg)
}

/// What a lone media playlist's parts tell of its media: audio when they are packed audio,
/// otherwise nothing (it counts as video).
pub fn lone_playlist_media(playlist: &Media) -> Option<StreamMedia> {
    matches!(
        playlist.format,
        PartFormat::Aac | PartFormat::Mp3 | PartFormat::Ac3 | PartFormat::Eac3
    )
    .then_some(StreamMedia::Audio)
}

/// The plan of an offered address that is itself a media playlist: nothing to choose, and
/// nothing to tell its quality. Its media is [`lone_playlist_media`].
pub fn plan_hls_media(playlist: Media, ffmpeg: bool, max_parts: u32) -> Result<Plan, ErrorBody> {
    let media = lone_playlist_media(&playlist);
    let main = hls_track(TrackKey::HlsMedia, playlist, max_parts)?;
    finish(media, None, main, None, ffmpeg)
}

/// The plan of a DASH choice, from the parts of its representations (`Representation::layout`
/// and, for an indexed one, `indexed_parts`).
pub fn plan_dash(
    choice: &DashChoice<'_>,
    main: Vec<Part>,
    audio: Option<Vec<Part>>,
    ffmpeg: bool,
    max_parts: u32,
) -> Result<Plan, ErrorBody> {
    let main = dash_track(choice.main, main, max_parts)?;
    let audio = match (choice.audio, audio) {
        (Some(representation), Some(parts)) => Some(dash_track(representation, parts, max_parts)?),
        (None, None) => None,
        _ => return Err(mismatch()),
    };
    finish(Some(choice.media), choice.quality(), main, audio, ffmpeg)
}

fn hls_track(key: TrackKey, playlist: Media, max_parts: u32) -> Result<Track, ErrorBody> {
    if playlist.protected {
        return Err(protected());
    }
    if !playlist.ended {
        return Err(live());
    }
    track(key, playlist.parts, playlist.format, max_parts)
}

fn dash_track(
    representation: &Representation,
    parts: Vec<Part>,
    max_parts: u32,
) -> Result<Track, ErrorBody> {
    let format = representation
        .format
        .ok_or_else(|| unsupported("The stream's parts are in a format Sluice cannot read"))?;
    let key = TrackKey::Dash {
        representation_id: representation.id.clone(),
        bandwidth: representation.bandwidth,
    };
    track(key, parts, format, max_parts)
}

fn track(
    key: TrackKey,
    parts: Vec<Part>,
    format: PartFormat,
    max_parts: u32,
) -> Result<Track, ErrorBody> {
    if parts.is_empty() {
        return Err(nothing_to_download());
    }
    if parts.len() > usize::try_from(max_parts).unwrap_or(usize::MAX) {
        return Err(too_many_parts(max_parts));
    }
    key.check()?;
    Ok(Track { key, parts, format })
}

/// A caller gave an audio playlist for no rendition, or none for one.
fn mismatch() -> ErrorBody {
    ErrorBody::new(
        ErrorCode::Internal,
        "The audio track does not match the plan's choice",
    )
}

/// The output (API design, "Output"): with FFmpeg every stream is remuxed, MP4 first.
/// Without it, one track stays as appended, and separate video and audio are refused (C7).
fn finish(
    media: Option<StreamMedia>,
    quality: Option<String>,
    main: Track,
    audio: Option<Track>,
    ffmpeg: bool,
) -> Result<Plan, ErrorBody> {
    let audio_only = media == Some(StreamMedia::Audio);
    let (output, extension) = if ffmpeg {
        (
            OutputPlan::Ffmpeg,
            output_extension(audio_only, Container::Mp4),
        )
    } else if audio.is_some() {
        return Err(ErrorBody::new(
            ErrorCode::FfmpegMissing,
            "This stream has separate video and audio. Joining them needs FFmpeg, which was not found",
        ));
    } else {
        (
            OutputPlan::AsAppended,
            appended_extension(main.format, audio_only),
        )
    };
    Ok(Plan {
        media,
        quality,
        main,
        audio,
        output,
        extension,
    })
}

/// The extension of FFmpeg's output in `container`.
pub fn output_extension(audio_only: bool, container: Container) -> &'static str {
    match (container, audio_only) {
        (Container::Mp4, false) => "mp4",
        (Container::Mp4, true) => "m4a",
        (Container::Matroska, false) => "mkv",
        (Container::Matroska, true) => "mka",
    }
}

/// The extension of the one track kept as appended, without FFmpeg (API design, "Output").
pub fn appended_extension(format: PartFormat, audio_only: bool) -> &'static str {
    match format {
        PartFormat::Mpegts => "ts",
        PartFormat::IsoBmff if audio_only => "m4a",
        PartFormat::IsoBmff => "mp4",
        PartFormat::Webm => "webm",
        PartFormat::Aac => "aac",
        PartFormat::Mp3 => "mp3",
        PartFormat::Ac3 => "ac3",
        PartFormat::Eac3 => "ec3",
    }
}

/// API design, "Quality label": the smaller side of a video's resolution, then `p`;
/// otherwise the bandwidth in kb/s, rounded.
pub fn quality_label(
    media: Option<StreamMedia>,
    resolution: Option<[u32; 2]>,
    bandwidth: u64,
) -> Option<String> {
    let side = resolution
        .map(|[width, height]| width.min(height))
        .filter(|side| *side > 0);
    match (media, side) {
        (Some(StreamMedia::Audio), _) | (_, None) => {
            let kbps = bandwidth.saturating_add(500) / 1000;
            (kbps > 0).then(|| format!("{kbps} kb/s"))
        }
        (_, Some(side)) => Some(format!("{side}p")),
    }
}

/// API design, "Name": the name a stream takes at its first start, before the free-name check.
/// Unlocked, video or unknown media with a label: `<base> (<label>).<ext>`; otherwise
/// `<base>.<ext>`, `<base>` being the current name's stem without that label, so the label is
/// never there twice. A locked name keeps its base and loses only a media extension. The base
/// is cut first, so the label and the extension survive the length limit.
pub fn stream_name(
    current: &str,
    locked: bool,
    media: Option<StreamMedia>,
    quality: Option<&str>,
    extension: &str,
) -> String {
    let (stem, old) = filename::split_extension(current);
    if locked {
        let replaced =
            old.is_some_and(|old| MEDIA_EXTENSIONS.contains(&old.to_ascii_lowercase().as_str()));
        return fit(if replaced { stem } else { current }, "", extension);
    }
    let label = match (media, quality) {
        (Some(StreamMedia::Audio), _) | (_, None) => String::new(),
        // A name cannot hold "/".
        (_, Some(quality)) => format!(" ({})", quality.replace("kb/s", "kbps")),
    };
    // A first start that runs again, after a failure before its plan was stored, finds the
    // label in the name already.
    let stem = stem.strip_suffix(label.as_str()).unwrap_or(stem);
    fit(stem, &label, extension)
}

fn fit(base: &str, label: &str, extension: &str) -> String {
    let tail = format!("{label}.{extension}");
    let room = MAX_NAME_UNITS.saturating_sub(filename::utf16_units(&tail));
    let base = filename::take_utf16_units(base, room).trim_end_matches(['.', ' ']);
    let base = if base.is_empty() { FALLBACK_BASE } else { base };
    let name = format!("{base}{tail}");
    filename::sanitize(&name).unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::dash;
    use crate::media::hls::{Master, Media, Rendition, Variant};
    use crate::media::mux::Container;
    use crate::media::{Part, PartFormat};
    use serde_json::json;
    use sluice_protocol::{ErrorCode, StreamMedia};
    use url::Url;

    const MAX_VARIANTS: usize = 1_000;
    const MAX_PARTS: u32 = 100_000;

    fn url(path: &str) -> Url {
        Url::parse("https://cdn.example.org/show/")
            .unwrap()
            .join(path)
            .unwrap()
    }

    fn variant(
        path: &str,
        bandwidth: u64,
        resolution: Option<[u32; 2]>,
        codecs: Option<&str>,
        audio_group: Option<&str>,
    ) -> Variant {
        Variant {
            url: url(path),
            bandwidth,
            resolution,
            codecs: codecs.map(str::to_owned),
            audio_group: audio_group.map(str::to_owned),
        }
    }

    fn rendition(
        group: &str,
        name: &str,
        default: bool,
        autoselect: bool,
        path: Option<&str>,
    ) -> Rendition {
        Rendition {
            group_id: group.to_owned(),
            name: name.to_owned(),
            language: Some("en".to_owned()),
            default,
            autoselect,
            url: path.map(url),
        }
    }

    fn master(variants: Vec<Variant>, audio: Vec<Rendition>) -> Master {
        Master {
            variants,
            audio,
            protected: false,
        }
    }

    /// An ended media playlist of `count` segments.
    fn media(count: usize, format: PartFormat) -> Media {
        let segment = url("seg.bin");
        Media {
            parts: (0..count)
                .map(|_| Part {
                    url: segment.clone(),
                    range: None,
                    init: false,
                })
                .collect(),
            duration_ms: count as u64 * 4_000,
            ended: true,
            protected: false,
            format,
        }
    }

    fn one_variant(resolution: Option<[u32; 2]>, codecs: Option<&str>) -> Master {
        master(
            vec![variant("v.m3u8", 5_000_000, resolution, codecs, None)],
            vec![],
        )
    }

    /// C6: the highest `BANDWIDTH`, then the largest resolution, then the document's order.
    #[test]
    fn the_highest_bandwidth_wins_and_a_tie_goes_to_the_larger_resolution() {
        let variants = vec![
            // The largest picture, but not the highest bandwidth.
            variant("low.m3u8", 1_000_000, Some([3840, 2160]), None, None),
            variant("wide.m3u8", 5_000_000, Some([1280, 720]), None, None),
            variant("tall.m3u8", 5_000_000, Some([1920, 1080]), None, None),
            variant("same.m3u8", 5_000_000, Some([1920, 1080]), None, None),
            variant("none.m3u8", 5_000_000, None, None, None),
        ];
        let listed = master(variants, vec![]);
        let chosen = choose_hls(&listed, MAX_VARIANTS).unwrap();
        assert_eq!(
            chosen.variant.url,
            url("tall.m3u8"),
            "ties keep the document's order"
        );
        assert_eq!(chosen.audio, None);
        assert!(!chosen.audio_only);
    }

    /// C6: a variant whose `CODECS` are all audio is skipped, unless the master has nothing
    /// else. Without `CODECS` a variant may hold video.
    #[test]
    fn an_audio_only_variant_is_skipped_unless_there_is_nothing_else() {
        let audio = variant("audio.m3u8", 9_000_000, None, Some("mp4a.40.2"), None);
        let video = variant(
            "video.m3u8",
            2_000_000,
            Some([1280, 720]),
            Some("avc1.64001f,mp4a.40.2"),
            None,
        );
        let unknown = variant("unknown.m3u8", 1_000, None, None, None);

        let listed = master(vec![audio.clone(), video], vec![]);
        let chosen = choose_hls(&listed, MAX_VARIANTS).unwrap();
        assert_eq!(chosen.variant.url, url("video.m3u8"));
        assert!(!chosen.audio_only);

        let listed = master(vec![audio.clone(), unknown], vec![]);
        assert_eq!(
            choose_hls(&listed, MAX_VARIANTS).unwrap().variant.url,
            url("unknown.m3u8")
        );

        let low = variant("low.m3u8", 64_000, None, Some("MP4A.40.5, ec-3"), None);
        let listed = master(vec![low, audio], vec![]);
        let chosen = choose_hls(&listed, MAX_VARIANTS).unwrap();
        assert_eq!(chosen.variant.url, url("audio.m3u8"));
        assert!(chosen.audio_only);
    }

    /// C6: the variant's `AUDIO` group gives the rendition marked `DEFAULT=YES`, else
    /// `AUTOSELECT=YES`, else the first. One without a playlist is inside the variant.
    #[test]
    fn the_audio_groups_default_wins_then_autoselect_then_the_first() {
        let video = variant("v.m3u8", 5_000_000, Some([1920, 1080]), None, Some("aud"));
        let elsewhere = rendition("other", "Elsewhere", true, true, Some("elsewhere.m3u8"));
        let first = rendition("aud", "First", false, false, Some("first.m3u8"));
        let auto = rendition("aud", "Auto", false, true, Some("auto.m3u8"));
        let default = rendition("aud", "Default", true, false, Some("default.m3u8"));
        let pick = |renditions: Vec<Rendition>| {
            let listed = master(vec![video.clone()], renditions);
            choose_hls(&listed, MAX_VARIANTS)
                .unwrap()
                .audio
                .map(|chosen| chosen.name.clone())
        };
        assert_eq!(
            pick(vec![
                elsewhere.clone(),
                first.clone(),
                auto.clone(),
                default
            ])
            .as_deref(),
            Some("Default")
        );
        assert_eq!(
            pick(vec![elsewhere.clone(), first.clone(), auto]).as_deref(),
            Some("Auto")
        );
        assert_eq!(
            pick(vec![elsewhere.clone(), first.clone()]).as_deref(),
            Some("First")
        );
        assert_eq!(
            pick(vec![elsewhere]),
            None,
            "another group's audio is not this variant's"
        );
        let inside = rendition("aud", "Inside", true, true, None);
        assert_eq!(
            pick(vec![inside, first]),
            None,
            "the audio is inside the variant"
        );
    }

    /// C7, C18: a protected master, one with more than 1,000 variants, and an empty one.
    #[test]
    fn a_master_is_refused_when_protected_too_large_or_empty() {
        let one = variant("v.m3u8", 1, None, None, None);
        let mut protected = master(vec![one.clone()], vec![]);
        protected.protected = true;
        assert_eq!(
            choose_hls(&protected, MAX_VARIANTS).unwrap_err().code,
            ErrorCode::Protected
        );

        let many = master(vec![one.clone(); 1_001], vec![]);
        let refused = choose_hls(&many, MAX_VARIANTS).unwrap_err();
        assert_eq!(refused.code, ErrorCode::UnsupportedStream);
        assert_eq!(
            refused.message,
            "The playlist lists more than 1,000 variants"
        );
        assert!(choose_hls(&master(vec![one; 1_000], vec![]), MAX_VARIANTS).is_ok());

        let empty = master(vec![], vec![]);
        assert_eq!(
            choose_hls(&empty, MAX_VARIANTS).unwrap_err().code,
            ErrorCode::UnsupportedStream
        );
    }

    /// C7, C18: each chosen playlist is checked, the audio one too.
    #[test]
    fn a_chosen_playlist_is_refused_when_protected_live_empty_or_too_long() {
        let listed = one_variant(Some([1280, 720]), None);
        let choice = choose_hls(&listed, MAX_VARIANTS).unwrap();
        let refused =
            |playlist: Media| plan_hls(&choice, playlist, None, true, MAX_PARTS).unwrap_err();

        let mut protected = media(3, PartFormat::Mpegts);
        protected.protected = true;
        assert_eq!(refused(protected).code, ErrorCode::Protected);

        let mut live = media(3, PartFormat::Mpegts);
        live.ended = false;
        assert_eq!(refused(live).code, ErrorCode::LiveStream);

        assert_eq!(
            refused(media(0, PartFormat::Mpegts)).code,
            ErrorCode::UnsupportedStream
        );

        let long = refused(media(100_001, PartFormat::Mpegts));
        assert_eq!(long.code, ErrorCode::UnsupportedStream);
        assert_eq!(long.message, "A track has more than 100,000 parts");
        assert!(
            plan_hls(
                &choice,
                media(100_000, PartFormat::Mpegts),
                None,
                true,
                MAX_PARTS
            )
            .is_ok()
        );

        let joined = master(
            vec![variant("v.m3u8", 5_000_000, None, None, Some("aud"))],
            vec![rendition("aud", "English", true, true, Some("en.m3u8"))],
        );
        let choice = choose_hls(&joined, MAX_VARIANTS).unwrap();
        let mut audio = media(3, PartFormat::IsoBmff);
        audio.protected = true;
        let refused = plan_hls(
            &choice,
            media(3, PartFormat::IsoBmff),
            Some(audio),
            true,
            MAX_PARTS,
        );
        assert_eq!(refused.unwrap_err().code, ErrorCode::Protected);
    }

    /// API design, "Output": TS without FFmpeg stays as appended; with FFmpeg it becomes MP4.
    #[test]
    fn ts_without_ffmpeg_gives_ts_and_with_ffmpeg_mp4() {
        let listed = one_variant(Some([1920, 1080]), None);
        let choice = choose_hls(&listed, MAX_VARIANTS).unwrap();
        let plan = plan_hls(
            &choice,
            media(3, PartFormat::Mpegts),
            None,
            false,
            MAX_PARTS,
        )
        .unwrap();
        assert_eq!(plan.output, OutputPlan::AsAppended);
        assert_eq!(plan.extension, "ts");
        assert_eq!(plan.media, Some(StreamMedia::Video));
        assert_eq!(plan.quality.as_deref(), Some("1080p"));
        assert_eq!(plan.audio, None);

        let plan = plan_hls(&choice, media(3, PartFormat::Mpegts), None, true, MAX_PARTS).unwrap();
        assert_eq!(plan.output, OutputPlan::Ffmpeg);
        assert_eq!(plan.extension, "mp4");
    }

    /// C7: separate video and audio need FFmpeg to join them, so without it the stream is
    /// refused before any part is fetched.
    #[test]
    fn a_join_without_ffmpeg_is_refused() {
        let listed = master(
            vec![variant(
                "v.m3u8",
                5_000_000,
                Some([1920, 1080]),
                None,
                Some("aud"),
            )],
            vec![rendition("aud", "English", true, true, Some("en.m3u8"))],
        );
        let choice = choose_hls(&listed, MAX_VARIANTS).unwrap();
        let refused = plan_hls(
            &choice,
            media(3, PartFormat::IsoBmff),
            Some(media(3, PartFormat::IsoBmff)),
            false,
            MAX_PARTS,
        )
        .unwrap_err();
        assert_eq!(refused.code, ErrorCode::FfmpegMissing);
        assert_eq!(
            refused.message,
            "This stream has separate video and audio. Joining them needs FFmpeg, which was not found"
        );

        let joined = plan_hls(
            &choice,
            media(3, PartFormat::IsoBmff),
            Some(media(2, PartFormat::IsoBmff)),
            true,
            MAX_PARTS,
        )
        .unwrap();
        assert_eq!(joined.output, OutputPlan::Ffmpeg);
        assert_eq!(joined.extension, "mp4");
        assert_eq!(joined.media, Some(StreamMedia::Video));
        assert_eq!(
            joined.audio.as_ref().map(|track| track.parts.len()),
            Some(2)
        );
        assert_eq!(joined.parts_total(), 5);
    }

    /// An audio playlist goes with the chosen rendition, and only with it.
    #[test]
    fn an_audio_track_must_match_the_choice() {
        let alone = one_variant(Some([1920, 1080]), None);
        let choice = choose_hls(&alone, MAX_VARIANTS).unwrap();
        let extra = plan_hls(
            &choice,
            media(3, PartFormat::Mpegts),
            Some(media(3, PartFormat::Mpegts)),
            true,
            MAX_PARTS,
        );
        assert_eq!(extra.unwrap_err().code, ErrorCode::Internal);

        let joined = master(
            vec![variant("v.m3u8", 5_000_000, None, None, Some("aud"))],
            vec![rendition("aud", "English", true, true, Some("en.m3u8"))],
        );
        let choice = choose_hls(&joined, MAX_VARIANTS).unwrap();
        let missing = plan_hls(&choice, media(3, PartFormat::Mpegts), None, true, MAX_PARTS);
        assert_eq!(missing.unwrap_err().code, ErrorCode::Internal);
    }

    /// API design, "Output": every row of the table, and "What the parts are".
    #[test]
    fn each_output_has_its_extension() {
        let lone = |format: PartFormat, ffmpeg: bool| {
            let plan = plan_hls_media(media(2, format), ffmpeg, MAX_PARTS).unwrap();
            (plan.extension, plan.media, plan.output)
        };
        use OutputPlan::{AsAppended, Ffmpeg};
        use StreamMedia::Audio;
        // A lone media playlist counts as video, unless its parts are packed audio.
        assert_eq!(lone(PartFormat::Mpegts, false), ("ts", None, AsAppended));
        assert_eq!(lone(PartFormat::IsoBmff, false), ("mp4", None, AsAppended));
        assert_eq!(lone(PartFormat::Webm, false), ("webm", None, AsAppended));
        assert_eq!(lone(PartFormat::Mpegts, true), ("mp4", None, Ffmpeg));
        assert_eq!(
            lone(PartFormat::Aac, false),
            ("aac", Some(Audio), AsAppended)
        );
        assert_eq!(
            lone(PartFormat::Mp3, false),
            ("mp3", Some(Audio), AsAppended)
        );
        assert_eq!(
            lone(PartFormat::Ac3, false),
            ("ac3", Some(Audio), AsAppended)
        );
        assert_eq!(
            lone(PartFormat::Eac3, false),
            ("ec3", Some(Audio), AsAppended)
        );
        assert_eq!(lone(PartFormat::Aac, true), ("m4a", Some(Audio), Ffmpeg));

        let audio_only = master(
            vec![variant("a.m3u8", 128_000, None, Some("mp4a.40.2"), None)],
            vec![],
        );
        let choice = choose_hls(&audio_only, MAX_VARIANTS).unwrap();
        let plan = |format: PartFormat, ffmpeg: bool| {
            let plan = plan_hls(&choice, media(2, format), None, ffmpeg, MAX_PARTS).unwrap();
            (plan.extension, plan.media, plan.quality)
        };
        let label = Some("128 kb/s".to_owned());
        assert_eq!(
            plan(PartFormat::IsoBmff, false),
            ("m4a", Some(Audio), label.clone())
        );
        assert_eq!(
            plan(PartFormat::Mpegts, false),
            ("ts", Some(Audio), label.clone())
        );
        assert_eq!(
            plan(PartFormat::Webm, false),
            ("webm", Some(Audio), label.clone())
        );
        assert_eq!(plan(PartFormat::Mpegts, true), ("m4a", Some(Audio), label));

        // The Matroska fallback changes only the extension.
        assert_eq!(output_extension(false, Container::Mp4), "mp4");
        assert_eq!(output_extension(false, Container::Matroska), "mkv");
        assert_eq!(output_extension(true, Container::Mp4), "m4a");
        assert_eq!(output_extension(true, Container::Matroska), "mka");
    }

    /// API design, "Quality label".
    #[test]
    fn the_quality_label_is_the_smaller_side_or_the_bandwidth() {
        use StreamMedia::{Audio, Video};
        let label = |media, resolution, bandwidth| quality_label(media, resolution, bandwidth);
        assert_eq!(
            label(Some(Video), Some([1920, 1080]), 5_000_000).as_deref(),
            Some("1080p")
        );
        assert_eq!(
            label(Some(Video), Some([1080, 1920]), 5_000_000).as_deref(),
            Some("1080p")
        );
        assert_eq!(label(None, Some([1280, 720]), 0).as_deref(), Some("720p"));
        assert_eq!(
            label(Some(Video), None, 2_500_000).as_deref(),
            Some("2500 kb/s")
        );
        assert_eq!(
            label(Some(Video), None, 2_499_600).as_deref(),
            Some("2500 kb/s")
        );
        assert_eq!(
            label(Some(Audio), Some([1920, 1080]), 128_000).as_deref(),
            Some("128 kb/s")
        );
        assert_eq!(label(Some(Video), None, 0), None);
        assert_eq!(label(Some(Audio), None, 0), None);

        let plan = plan_hls_media(media(2, PartFormat::Mpegts), true, MAX_PARTS).unwrap();
        assert_eq!(
            plan.quality, None,
            "a lone playlist says nothing of its quality"
        );
    }

    /// API design, "Name": the label and the extension go on the current name's base.
    #[test]
    fn the_label_and_the_extension_name_the_stream() {
        use StreamMedia::{Audio, Video};
        assert_eq!(
            stream_name("Talk.mp4", false, Some(Video), Some("1080p"), "mp4"),
            "Talk (1080p).mp4"
        );
        assert_eq!(
            stream_name("Talk.mp4", false, None, Some("720p"), "ts"),
            "Talk (720p).ts"
        );
        assert_eq!(
            stream_name("Talk.mp4", false, Some(Video), None, "ts"),
            "Talk.ts"
        );
        assert_eq!(
            stream_name("Podcast.mp4", false, Some(Audio), Some("128 kb/s"), "m4a"),
            "Podcast.m4a"
        );
        // A name cannot hold "/".
        assert_eq!(
            stream_name("Talk.mp4", false, Some(Video), Some("2500 kb/s"), "mp4"),
            "Talk (2500 kbps).mp4"
        );
        // A locked name keeps its base; a media extension gives way to the output's.
        assert_eq!(
            stream_name("My clip.MKV", true, Some(Video), Some("1080p"), "mp4"),
            "My clip.mp4"
        );
        assert_eq!(
            stream_name("My clip.ts", true, Some(Video), None, "mkv"),
            "My clip.mkv"
        );
        assert_eq!(
            stream_name("notes.txt", true, Some(Video), None, "mp4"),
            "notes.txt.mp4"
        );
        assert_eq!(stream_name("clip", true, None, None, "ts"), "clip.ts");
        // Nothing left of the base.
        assert_eq!(
            stream_name("..mp4", false, Some(Video), Some("1080p"), "mp4"),
            "stream (1080p).mp4"
        );
        // A first start that runs again, after a failure before its plan was stored, keeps the
        // label once.
        assert_eq!(
            stream_name("Talk (1080p).ts", false, Some(Video), Some("1080p"), "ts"),
            "Talk (1080p).ts"
        );
        assert_eq!(
            stream_name(
                "Talk (2500 kbps).mp4",
                false,
                None,
                Some("2500 kb/s"),
                "mp4"
            ),
            "Talk (2500 kbps).mp4"
        );
        assert_eq!(
            stream_name("Talk (720p).mp4", false, Some(Video), Some("1080p"), "mp4"),
            "Talk (720p) (1080p).mp4",
            "another label is part of the title"
        );
    }

    /// The handoff's naming note: shortening cuts the title, never the label.
    #[test]
    fn a_long_title_is_cut_before_the_label() {
        let long = format!("{}.mp4", "Very long title ".repeat(30));
        let name = stream_name(&long, false, Some(StreamMedia::Video), Some("1080p"), "mp4");
        assert!(
            name.ends_with("title (1080p).mp4") || name.ends_with(" (1080p).mp4"),
            "{name}"
        );
        assert!(
            name.encode_utf16().count() <= crate::filename::MAX_NAME_UNITS,
            "{name}"
        );
        assert!(name.starts_with("Very long title"), "{name}");
        assert!(
            !name.contains("  ("),
            "no space is left before the label: {name}"
        );
    }

    /// Database design, "The plan document": the stored JSON, and back.
    #[test]
    fn the_stored_plan_is_the_documented_json() {
        let listed = master(
            vec![variant(
                "v.m3u8",
                5_000_000,
                Some([1920, 1080]),
                Some("avc1.640028"),
                Some("aud"),
            )],
            vec![rendition("aud", "English", true, true, Some("en.m3u8"))],
        );
        let choice = choose_hls(&listed, MAX_VARIANTS).unwrap();
        let plan = plan_hls(
            &choice,
            media(286, PartFormat::IsoBmff),
            Some(media(285, PartFormat::IsoBmff)),
            true,
            MAX_PARTS,
        )
        .unwrap();
        assert_eq!(plan.parts_total(), 571);
        let stored = plan.stored();
        let json = serde_json::to_value(&stored).unwrap();
        assert_eq!(
            json,
            json!({ "version": 1,
              "main": { "type": "hls_variant", "bandwidth": 5000000, "resolution": [1920, 1080], "codecs": "avc1.640028" },
              "audio": { "type": "hls_rendition", "group_id": "aud", "name": "English", "language": "en" },
              "parts": [286, 285], "formats": ["iso_bmff", "iso_bmff"], "output": "ffmpeg" })
        );
        assert_eq!(serde_json::from_value::<StoredPlan>(json).unwrap(), stored);

        let lone = plan_hls_media(media(3, PartFormat::Mpegts), false, MAX_PARTS).unwrap();
        assert_eq!(
            serde_json::to_value(lone.stored()).unwrap(),
            json!({ "version": 1, "main": { "type": "hls_media" }, "parts": [3],
                    "formats": ["mpegts"], "output": "as_appended" })
        );
    }

    /// Database design, "Size": each text value of the stored plan is at most 1,024 bytes.
    #[test]
    fn a_name_in_the_manifest_over_1024_bytes_fails_the_plan() {
        let plan_with = |codecs: &str| {
            let listed = one_variant(None, Some(codecs));
            let choice = choose_hls(&listed, MAX_VARIANTS).unwrap();
            plan_hls(&choice, media(1, PartFormat::Mpegts), None, true, MAX_PARTS)
        };
        assert!(plan_with(&"x".repeat(1_024)).is_ok());
        assert_eq!(
            plan_with(&"x".repeat(1_025)).unwrap_err().code,
            ErrorCode::UnsupportedStream
        );
    }

    /// A static MPD of 8 s with one period holding `sets`.
    fn manifest(sets: &[String]) -> dash::Manifest {
        let xml = format!(
            "<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
             mediaPresentationDuration=\"PT8S\"><Period>{}</Period></MPD>",
            sets.concat()
        );
        dash::parse(xml.as_bytes(), &url("manifest.mpd")).unwrap()
    }

    fn video_set(representations: &[(&str, u64, u32, u32)], inside: &str) -> String {
        let listed: String = representations
            .iter()
            .map(|(id, bandwidth, width, height)| {
                format!("<Representation id=\"{id}\" bandwidth=\"{bandwidth}\" width=\"{width}\" height=\"{height}\"/>")
            })
            .collect();
        format!("<AdaptationSet mimeType=\"video/mp4\">{inside}{listed}</AdaptationSet>")
    }

    fn audio_set(representations: &[(&str, u64)], inside: &str) -> String {
        let listed: String = representations
            .iter()
            .map(|(id, bandwidth)| {
                format!("<Representation id=\"{id}\" bandwidth=\"{bandwidth}\"/>")
            })
            .collect();
        format!("<AdaptationSet mimeType=\"audio/mp4\">{inside}{listed}</AdaptationSet>")
    }

    const MAIN: &str = r#"<Role schemeIdUri="urn:mpeg:dash:role:2011" value="main"/>"#;
    const PROTECTION: &str =
        r#"<ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>"#;

    /// C6: the highest-bandwidth video representation of every video set, and the audio set
    /// with `Role` "main" at its highest bandwidth.
    #[test]
    fn dash_takes_the_best_video_and_the_main_audio() {
        let listed = manifest(&[
            video_set(
                &[("v1", 1_000_000, 1280, 720), ("v2", 3_000_000, 1920, 1080)],
                "",
            ),
            video_set(&[("v3", 3_000_000, 3840, 2160)], ""),
            audio_set(&[("a1", 64_000), ("a2", 128_000)], ""),
            audio_set(&[("a3", 96_000), ("a4", 96_000)], MAIN),
        ]);
        let choice = choose_dash(&listed, MAX_VARIANTS).unwrap();
        assert_eq!(choice.main.id, "v3", "a tie goes to the larger resolution");
        assert_eq!(choice.media, StreamMedia::Video);
        assert_eq!(
            choice.audio.map(|chosen| chosen.id.as_str()),
            Some("a3"),
            "ties keep the order"
        );

        let listed = manifest(&[
            video_set(&[("v1", 1_000_000, 1280, 720)], ""),
            audio_set(&[("a1", 64_000), ("a2", 128_000)], ""),
            audio_set(&[("a3", 256_000)], ""),
        ]);
        let choice = choose_dash(&listed, MAX_VARIANTS).unwrap();
        assert_eq!(
            choice.audio.map(|chosen| chosen.id.as_str()),
            Some("a2"),
            "without a main role, the first set"
        );
    }

    #[test]
    fn an_audio_only_manifest_is_one_audio_track() {
        let listed = manifest(&[audio_set(&[("a1", 64_000), ("a2", 128_000)], "")]);
        let choice = choose_dash(&listed, MAX_VARIANTS).unwrap();
        assert_eq!(choice.main.id, "a2");
        assert_eq!(choice.media, StreamMedia::Audio);
        assert!(choice.audio.is_none());
        let plan = plan_dash(&choice, vec![dash_part()], None, false, MAX_PARTS).unwrap();
        assert_eq!(
            (plan.extension, plan.media, plan.quality.as_deref()),
            ("m4a", Some(StreamMedia::Audio), Some("128 kb/s"))
        );
        assert_eq!(
            plan.stored().main,
            TrackKey::Dash {
                representation_id: "a2".into(),
                bandwidth: 128_000
            }
        );
    }

    fn dash_part() -> Part {
        Part {
            url: url("chunk.m4s"),
            range: None,
            init: false,
        }
    }

    /// C7: `ContentProtection` in a chosen set refuses the stream; in a set not chosen, it
    /// does not.
    #[test]
    fn a_protected_chosen_set_refuses_the_stream_and_another_set_does_not() {
        let listed = manifest(&[
            video_set(&[("v1", 1_000_000, 1280, 720)], PROTECTION),
            audio_set(&[("a1", 64_000)], ""),
        ]);
        assert_eq!(
            choose_dash(&listed, MAX_VARIANTS).unwrap_err().code,
            ErrorCode::Protected
        );
        let listed = manifest(&[
            video_set(&[("v1", 1_000_000, 1280, 720)], ""),
            audio_set(&[("a1", 64_000)], PROTECTION),
            audio_set(&[("a2", 64_000)], MAIN),
        ]);
        assert!(choose_dash(&listed, MAX_VARIANTS).is_ok());
        let listed = manifest(&[
            video_set(&[("v1", 1_000_000, 1280, 720)], ""),
            audio_set(&[("a1", 64_000)], PROTECTION),
        ]);
        assert_eq!(
            choose_dash(&listed, MAX_VARIANTS).unwrap_err().code,
            ErrorCode::Protected
        );
    }

    /// C18 and C7 for DASH: more than 1,000 representations, nothing to play, and parts of a
    /// format Sluice cannot name.
    #[test]
    fn dash_refuses_too_many_representations_nothing_to_play_and_unknown_parts() {
        let many: Vec<(String, u64)> = (0..1_001).map(|n| (format!("a{n}"), 64_000)).collect();
        let many: Vec<(&str, u64)> = many
            .iter()
            .map(|(id, bandwidth)| (id.as_str(), *bandwidth))
            .collect();
        let refused = choose_dash(&manifest(&[audio_set(&many, "")]), MAX_VARIANTS).unwrap_err();
        assert_eq!(refused.code, ErrorCode::UnsupportedStream);
        assert_eq!(
            refused.message,
            "The manifest lists more than 1,000 representations"
        );
        assert!(choose_dash(&manifest(&[audio_set(&many[..1_000], "")]), MAX_VARIANTS).is_ok());

        let empty = manifest(&["<AdaptationSet mimeType=\"text/vtt\"><Representation id=\"t\" bandwidth=\"1\"/></AdaptationSet>".to_owned()]);
        assert_eq!(
            choose_dash(&empty, MAX_VARIANTS).unwrap_err().code,
            ErrorCode::UnsupportedStream
        );

        let unknown = manifest(&[
            "<AdaptationSet mimeType=\"video/x-unknown\"><Representation id=\"v\" bandwidth=\"1\"/></AdaptationSet>".to_owned(),
        ]);
        let choice = choose_dash(&unknown, MAX_VARIANTS).unwrap();
        let refused = plan_dash(&choice, vec![dash_part()], None, true, MAX_PARTS).unwrap_err();
        assert_eq!(refused.code, ErrorCode::UnsupportedStream);
    }

    /// A DASH join without FFmpeg is refused too, and a WebM track stays as appended.
    #[test]
    fn dash_outputs_follow_the_same_table() {
        let listed = manifest(&[
            video_set(&[("v1", 2_500_000, 0, 0)], ""),
            audio_set(&[("a1", 64_000)], ""),
        ]);
        let choice = choose_dash(&listed, MAX_VARIANTS).unwrap();
        let refused = plan_dash(
            &choice,
            vec![dash_part()],
            Some(vec![dash_part()]),
            false,
            MAX_PARTS,
        );
        assert_eq!(refused.unwrap_err().code, ErrorCode::FfmpegMissing);
        let plan = plan_dash(
            &choice,
            vec![dash_part()],
            Some(vec![dash_part()]),
            true,
            MAX_PARTS,
        )
        .unwrap();
        assert_eq!((plan.extension, plan.output), ("mp4", OutputPlan::Ffmpeg));
        assert_eq!(
            plan.quality.as_deref(),
            Some("2500 kb/s"),
            "no usable resolution"
        );

        let webm = manifest(&[
            "<AdaptationSet mimeType=\"video/webm\"><Representation id=\"w\" bandwidth=\"1000000\" width=\"854\" height=\"480\"/></AdaptationSet>".to_owned(),
        ]);
        let choice = choose_dash(&webm, MAX_VARIANTS).unwrap();
        let plan = plan_dash(&choice, vec![dash_part()], None, false, MAX_PARTS).unwrap();
        assert_eq!(
            (plan.extension, plan.quality.as_deref()),
            ("webm", Some("480p"))
        );
    }

    /// Database design, "Matching at a later start": the stored variant and rendition are
    /// found again by their keys, the first match in document order, wherever they moved.
    #[test]
    fn a_later_start_finds_the_stored_hls_tracks() {
        let english = rendition("aud", "English", true, true, Some("en.m3u8"));
        let german = rendition("aud", "Deutsch", false, false, Some("de.m3u8"));
        let high = |path| {
            variant(
                path,
                5_000_000,
                Some([1920, 1080]),
                Some("avc1"),
                Some("aud"),
            )
        };
        let low = variant(
            "low.m3u8",
            1_000_000,
            Some([640, 360]),
            Some("avc1"),
            Some("aud"),
        );
        let first = master(vec![low.clone(), high("high.m3u8")], vec![english.clone()]);
        let choice = choose_hls(&first, MAX_VARIANTS).unwrap();
        let stored = plan_hls(
            &choice,
            media(2, PartFormat::IsoBmff),
            Some(media(2, PartFormat::IsoBmff)),
            true,
            MAX_PARTS,
        )
        .unwrap()
        .stored();

        // A better variant now comes first; the stored one is still taken.
        let better = variant(
            "best.m3u8",
            9_000_000,
            Some([3840, 2160]),
            Some("avc1"),
            Some("aud"),
        );
        let fresh = master(
            vec![better, high("moved.m3u8"), high("again.m3u8"), low.clone()],
            vec![german.clone(), english.clone()],
        );
        let found = find_hls(&fresh, &stored, MAX_VARIANTS).unwrap().unwrap();
        assert_eq!(found.variant.url, url("moved.m3u8"));
        assert_eq!(found.audio.unwrap().url, Some(url("en.m3u8")));
        assert!(!found.audio_only);

        // Gone, or without its own playlist: the stream changed.
        let without_variant = master(vec![low.clone()], vec![english.clone()]);
        assert_eq!(
            find_hls(&without_variant, &stored, MAX_VARIANTS).unwrap(),
            None
        );
        let without_audio = master(vec![high("high.m3u8")], vec![german.clone()]);
        assert_eq!(
            find_hls(&without_audio, &stored, MAX_VARIANTS).unwrap(),
            None
        );
        let inside = rendition("aud", "English", true, true, None);
        let muxed = master(vec![high("high.m3u8")], vec![inside]);
        assert_eq!(find_hls(&muxed, &stored, MAX_VARIANTS).unwrap(), None);

        // A plan of a lone media playlist finds nothing in a master.
        let lone = plan_hls_media(media(2, PartFormat::Mpegts), false, MAX_PARTS)
            .unwrap()
            .stored();
        assert_eq!(find_hls(&first, &lone, MAX_VARIANTS).unwrap(), None);
        // A plan without separate audio takes the variant alone.
        let alone = StoredPlan {
            audio: None,
            ..stored.clone()
        };
        let found = find_hls(&fresh, &alone, MAX_VARIANTS).unwrap().unwrap();
        assert_eq!(
            (found.variant.url.clone(), found.audio),
            (url("moved.m3u8"), None)
        );

        // The master's refusals and limits still apply.
        let mut locked = fresh.clone();
        locked.protected = true;
        assert_eq!(
            find_hls(&locked, &stored, MAX_VARIANTS).unwrap_err().code,
            ErrorCode::Protected
        );
        assert_eq!(
            find_hls(&fresh, &stored, 3).unwrap_err().code,
            ErrorCode::UnsupportedStream
        );
    }

    /// Database design, "Matching at a later start": a DASH representation is found again by
    /// its id alone, and its set says what the stream is.
    #[test]
    fn a_later_start_finds_the_stored_dash_tracks() {
        let dash = |id: &str, bandwidth| TrackKey::Dash {
            representation_id: id.to_owned(),
            bandwidth,
        };
        let stored = StoredPlan {
            version: 1,
            main: dash("v1", 2_500_000),
            audio: Some(dash("a1", 64_000)),
            parts: vec![1, 1],
            formats: vec![PartFormat::IsoBmff, PartFormat::IsoBmff],
            output: OutputPlan::Ffmpeg,
        };
        let listed = manifest(&[
            video_set(
                &[("v1", 3_000_000, 1280, 720), ("v2", 5_000_000, 1920, 1080)],
                "",
            ),
            audio_set(&[("a0", 128_000), ("a1", 64_000)], MAIN),
        ]);
        let found = find_dash(&listed, &stored, MAX_VARIANTS).unwrap().unwrap();
        assert_eq!(found.main.id, "v1", "the stored one, not the best now");
        assert_eq!(found.audio.unwrap().id, "a1");
        assert_eq!(found.media, StreamMedia::Video);

        let audio_only = StoredPlan {
            main: dash("a1", 64_000),
            audio: None,
            ..stored.clone()
        };
        let found = find_dash(&listed, &audio_only, MAX_VARIANTS)
            .unwrap()
            .unwrap();
        assert_eq!(
            (found.main.id.as_str(), found.media),
            ("a1", StreamMedia::Audio)
        );
        assert!(found.audio.is_none());

        let without_audio = manifest(&[video_set(&[("v1", 3_000_000, 1280, 720)], "")]);
        assert!(
            find_dash(&without_audio, &stored, MAX_VARIANTS)
                .unwrap()
                .is_none()
        );
        let without_video = manifest(&[audio_set(&[("a1", 64_000)], "")]);
        assert!(
            find_dash(&without_video, &stored, MAX_VARIANTS)
                .unwrap()
                .is_none()
        );
        let hls_plan = StoredPlan {
            main: TrackKey::HlsMedia,
            audio: None,
            ..stored.clone()
        };
        assert!(
            find_dash(&listed, &hls_plan, MAX_VARIANTS)
                .unwrap()
                .is_none()
        );

        let protected_audio = manifest(&[
            video_set(&[("v1", 3_000_000, 1280, 720)], ""),
            audio_set(&[("a1", 64_000)], PROTECTION),
        ]);
        assert_eq!(
            find_dash(&protected_audio, &stored, MAX_VARIANTS)
                .unwrap_err()
                .code,
            ErrorCode::Protected
        );
        assert_eq!(
            find_dash(&listed, &stored, 3).unwrap_err().code,
            ErrorCode::UnsupportedStream
        );
    }
}
