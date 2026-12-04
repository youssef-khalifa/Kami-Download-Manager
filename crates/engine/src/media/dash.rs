//! DASH manifests into Sluice's own model (plan T5; API design, "What Sluice reads").
//! `dash-mpd-core` parses; nothing outside this module sees its types.
//!
//! [`parse`] reads the sets and representations. A representation's parts are worked out
//! only when [`Representation::layout`] is asked, so only the chosen tracks are ever expanded,
//! and they are counted against the part limit before anything is built.

use std::time::Duration;

use dash_mpd_core::{AdaptationSet, BaseURL, Period, SegmentBase, SegmentList, SegmentTemplate};
use sluice_protocol::{ErrorBody, StreamMedia};
use url::Url;

use super::fetcher::Document;
use super::{
    ByteRange, Fetched, Part, PartFormat, address, bad_range, grouped, live, nothing_to_download,
    sidx, too_many_parts, unfetchable, unsupported,
};

/// Elements a manifest may have: the default part limit, each part an element, and room for
/// the rest. The parser spends up to 2 KB on every element, so a larger manifest is refused
/// before it is parsed (Step 10, T10-1).
pub const MAX_ELEMENTS: usize = 150_000;

/// A DASH manifest's one period: its video and audio sets.
#[derive(Debug, Clone)]
pub struct Manifest {
    /// The presentation's length, when the manifest says it.
    pub duration_ms: Option<u64>,
    /// The video and audio adaptation sets, in document order. Other sets are left out.
    pub sets: Vec<Set>,
}

#[derive(Debug, Clone)]
pub struct Set {
    pub media: StreamMedia,
    /// `Role` "main" (C6).
    pub main: bool,
    /// `ContentProtection` on the set, one of its representations, the period or the
    /// manifest (C7).
    pub protected: bool,
    pub representations: Vec<Representation>,
}

#[derive(Debug, Clone)]
pub struct Representation {
    pub id: String,
    pub bandwidth: u64,
    /// Width, then height.
    pub resolution: Option<[u32; 2]>,
    pub codecs: Option<String>,
    /// What its parts are, from its `mimeType` (API design, "Output").
    pub format: Option<PartFormat>,
    /// The `BaseURL`s resolved level by level.
    base: Url,
    /// The period's length, which a template without a timeline divides.
    period: Option<Duration>,
    segments: Segments,
}

/// Where a representation's parts come from: the parts, or the index to read first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layout {
    Parts(Vec<Part>),
    /// `SegmentBase` (D1): read `index` of `url`; [`indexed_parts`] then gives the parts.
    Indexed {
        init: Option<Part>,
        url: Url,
        index: ByteRange,
    },
}

/// A representation's segment information, from the nearest level that has it.
#[derive(Debug, Clone)]
enum Segments {
    Template(Template),
    List(List),
    Base(Base),
    /// No segment information: the representation's address is one part.
    Whole,
}

/// A `SegmentTemplate` whose every attribute comes from the nearest level that sets it.
#[derive(Debug, Clone)]
struct Template {
    media: Option<String>,
    initialization: Option<String>,
    init: Option<Init>,
    start_number: Option<u64>,
    timescale: Option<u64>,
    duration: Option<f64>,
    timeline: Option<Vec<Entry>>,
}

/// An `S` element of a `SegmentTimeline`.
#[derive(Debug, Clone, Copy)]
struct Entry {
    t: Option<u64>,
    n: Option<u64>,
    d: u64,
    r: i64,
}

/// An `Initialization` element.
#[derive(Debug, Clone)]
struct Init {
    source: Option<String>,
    range: Option<String>,
}

#[derive(Debug, Clone)]
struct List {
    init: Option<Init>,
    /// Each `SegmentURL`'s `media` and `mediaRange`.
    segments: Vec<(Option<String>, Option<String>)>,
}

#[derive(Debug, Clone)]
struct Base {
    init: Option<Init>,
    index: Option<String>,
}

/// Reads `body`, fetched from `base`, its final address after redirects. Refuses a live
/// manifest and one with several periods (C7). Being protected is not an error here: the
/// plan refuses it, and a probe reports it.
pub fn parse(body: &[u8], base: &Url) -> Result<Manifest, ErrorBody> {
    let not_dash = || unsupported("The address did not return a DASH manifest");
    let text = std::str::from_utf8(body).map_err(|_| not_dash())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if element_starts(text) > MAX_ELEMENTS {
        return Err(unsupported(format!(
            "The manifest has more than {} elements",
            grouped(MAX_ELEMENTS as u64)
        )));
    }
    // The parser reads any root element as an `MPD`, so the root is checked here.
    if !root_is_mpd(text) {
        return Err(not_dash());
    }
    let mpd = dash_mpd_core::parse(text).map_err(|_| not_dash())?;
    if mpd.mpdtype.as_deref() == Some("dynamic") {
        return Err(live());
    }
    let period = match mpd.periods.as_slice() {
        [period] => period,
        [] => return Err(nothing_to_download()),
        periods => {
            return Err(unsupported(format!(
                "The stream has {} periods. Sluice reads only single-period DASH",
                periods.len()
            )));
        }
    };
    let base = nested(&nested(base, &mpd.base_url)?, &period.BaseURL)?;
    let length = period.duration.or_else(|| {
        mpd.mediaPresentationDuration
            .map(|total| total.saturating_sub(period.start.unwrap_or_default()))
    });
    let protected_above = !mpd.ContentProtection.is_empty() || !period.ContentProtection.is_empty();
    let sets = period
        .adaptations
        .iter()
        .filter_map(|set| set_from(set, period, &base, length, protected_above).transpose())
        .collect::<Result<_, _>>()?;
    Ok(Manifest {
        duration_ms: mpd
            .mediaPresentationDuration
            .or(period.duration)
            .map(|length| u64::try_from(length.as_millis()).unwrap_or(u64::MAX)),
        sets,
    })
}

/// [`parse`] through the engine's parsing gate, on a blocking thread (T10-1).
pub(crate) async fn read(document: Document) -> Result<Manifest, ErrorBody> {
    super::gated(move || parse(&document.body, &document.url)).await
}

/// The elements a document opens: each `<` that does not start an end tag, a comment, a
/// declaration or a processing instruction. Markup inside a comment counts too, which only
/// errs on the side of the limit.
fn element_starts(text: &str) -> usize {
    text.as_bytes()
        .windows(2)
        .filter(|pair| pair[0] == b'<' && !matches!(pair[1], b'/' | b'!' | b'?'))
        .count()
}

/// Whether the document's root element is `MPD`, with or without a namespace prefix.
fn root_is_mpd(mut rest: &str) -> bool {
    loop {
        rest = rest.trim_start();
        let skipped = if let Some(after) = rest.strip_prefix("<?") {
            after.split_once("?>")
        } else if let Some(after) = rest.strip_prefix("<!--") {
            after.split_once("-->")
        } else if let Some(after) = rest.strip_prefix("<!") {
            after.split_once('>')
        } else {
            break;
        };
        match skipped {
            Some((_, after)) => rest = after,
            None => return false,
        }
    }
    rest.strip_prefix('<').is_some_and(|element| {
        let name = element
            .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .next()
            .unwrap_or_default();
        name.rsplit(':').next() == Some("MPD")
    })
}

/// `base` moved on by the first of a level's `BaseURL`s; the others are alternatives.
fn nested(base: &Url, level: &[BaseURL]) -> Result<Url, ErrorBody> {
    match level.first() {
        Some(next) => base.join(next.base.trim()).map_err(|_| unfetchable()),
        None => Ok(base.clone()),
    }
}

fn set_from(
    set: &AdaptationSet,
    period: &Period,
    base: &Url,
    length: Option<Duration>,
    protected_above: bool,
) -> Result<Option<Set>, ErrorBody> {
    let Some(media) = media_of(set) else {
        return Ok(None);
    };
    let base = nested(base, &set.BaseURL)?;
    let representations = set
        .representations
        .iter()
        .map(|rep| representation_from(rep, set, period, &base, length))
        .collect::<Result<_, _>>()?;
    Ok(Some(Set {
        media,
        main: set
            .Role
            .iter()
            .any(|role| role.value.as_deref() == Some("main")),
        protected: protected_above
            || !set.ContentProtection.is_empty()
            || set
                .representations
                .iter()
                .any(|rep| !rep.ContentProtection.is_empty()),
        representations,
    }))
}

/// Video or audio, from the set's `contentType`, else its `mimeType`, else its first
/// representation's. Anything else is left out.
fn media_of(set: &AdaptationSet) -> Option<StreamMedia> {
    let first = set.representations.first();
    let named = set
        .contentType
        .as_deref()
        .or(set.mimeType.as_deref())
        .or_else(|| first.and_then(|rep| rep.contentType.as_deref()))
        .or_else(|| first.and_then(|rep| rep.mimeType.as_deref()))?;
    match named
        .split('/')
        .next()?
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "video" => Some(StreamMedia::Video),
        "audio" => Some(StreamMedia::Audio),
        _ => None,
    }
}

/// What a `mimeType` says the parts are: `*/mp4` ISO BMFF, `*/webm` WebM, `video/mp2t`
/// MPEG-TS (API design, "Output").
fn format_of(mime: &str) -> Option<PartFormat> {
    let essence = mime.split(';').next()?.trim().to_ascii_lowercase();
    if essence == "video/mp2t" {
        return Some(PartFormat::Mpegts);
    }
    match essence.split_once('/')?.1 {
        "mp4" => Some(PartFormat::IsoBmff),
        "webm" => Some(PartFormat::Webm),
        _ => None,
    }
}

fn representation_from(
    rep: &dash_mpd_core::Representation,
    set: &AdaptationSet,
    period: &Period,
    base: &Url,
    length: Option<Duration>,
) -> Result<Representation, ErrorBody> {
    let size = rep.width.or(set.width).zip(rep.height.or(set.height));
    Ok(Representation {
        id: rep.id.clone().unwrap_or_default(),
        bandwidth: rep.bandwidth.unwrap_or(0),
        resolution: size.and_then(|(width, height)| {
            Some([u32::try_from(width).ok()?, u32::try_from(height).ok()?])
        }),
        codecs: rep.codecs.clone().or_else(|| set.codecs.clone()),
        format: rep
            .mimeType
            .as_deref()
            .or(set.mimeType.as_deref())
            .and_then(format_of),
        base: nested(base, &rep.BaseURL)?,
        period: length,
        segments: segments_of(rep, set, period),
    })
}

/// The segment information of the nearest level: a template wins over a list, and a list
/// over a base.
fn segments_of(
    rep: &dash_mpd_core::Representation,
    set: &AdaptationSet,
    period: &Period,
) -> Segments {
    let templates: Vec<&SegmentTemplate> = [
        &rep.SegmentTemplate,
        &set.SegmentTemplate,
        &period.SegmentTemplate,
    ]
    .into_iter()
    .flatten()
    .collect();
    if !templates.is_empty() {
        return Segments::Template(Template::nearest(&templates));
    }
    let lists: Vec<&SegmentList> = [&rep.SegmentList, &set.SegmentList, &period.SegmentList]
        .into_iter()
        .flatten()
        .collect();
    if !lists.is_empty() {
        return Segments::List(List {
            init: lists
                .iter()
                .find_map(|list| list.Initialization.as_ref().map(Init::from)),
            segments: lists
                .iter()
                .find(|list| !list.segment_urls.is_empty())
                .map(|list| {
                    list.segment_urls
                        .iter()
                        .map(|url| (url.media.clone(), url.mediaRange.clone()))
                        .collect()
                })
                .unwrap_or_default(),
        });
    }
    let bases: Vec<&SegmentBase> = [&rep.SegmentBase, &set.SegmentBase, &period.SegmentBase]
        .into_iter()
        .flatten()
        .collect();
    if !bases.is_empty() {
        return Segments::Base(Base {
            init: bases
                .iter()
                .find_map(|base| base.Initialization.as_ref().map(Init::from)),
            index: bases.iter().find_map(|base| base.indexRange.clone()),
        });
    }
    Segments::Whole
}

impl From<&dash_mpd_core::Initialization> for Init {
    fn from(init: &dash_mpd_core::Initialization) -> Init {
        Init {
            source: init.sourceURL.clone(),
            range: init.range.clone(),
        }
    }
}

impl Init {
    fn part(&self, base: &Url) -> Result<Part, ErrorBody> {
        Ok(Part {
            url: address(
                base,
                self.source.as_deref().unwrap_or_default(),
                Fetched::Part,
            )?,
            range: self.range.as_deref().map(range_of).transpose()?,
            init: true,
        })
    }
}

impl Representation {
    /// The parts of this representation, at most `max_parts` of them, init sections
    /// included; they are counted before any is built. A `SegmentBase` representation gives
    /// the index to read first.
    pub fn layout(&self, max_parts: u32) -> Result<Layout, ErrorBody> {
        match &self.segments {
            Segments::Template(template) => template.parts(self, max_parts).map(Layout::Parts),
            Segments::List(list) => list.parts(&self.base, max_parts).map(Layout::Parts),
            Segments::Base(base) => base.layout(&self.base),
            Segments::Whole => Ok(Layout::Parts(vec![Part {
                url: address(&self.base, "", Fetched::Part)?,
                range: None,
                init: false,
            }])),
        }
    }
}

/// The parts of a [`Layout::Indexed`] representation: its init section, then the segments
/// of the `sidx` box read at `index` (D1), at most `max_parts` in all.
pub fn indexed_parts(
    init: Option<Part>,
    url: &Url,
    index: ByteRange,
    sidx: &[u8],
    max_parts: u32,
) -> Result<Vec<Part>, ErrorBody> {
    let ranges = sidx::segments(sidx, index)?;
    let total = ranges.len() + usize::from(init.is_some());
    if total > usize::try_from(max_parts).unwrap_or(usize::MAX) {
        return Err(too_many_parts(max_parts));
    }
    Ok(init
        .into_iter()
        .chain(ranges.into_iter().map(|range| Part {
            url: url.clone(),
            range: Some(range),
            init: false,
        }))
        .collect())
}

impl Template {
    fn nearest(levels: &[&SegmentTemplate]) -> Template {
        Template {
            media: levels.iter().find_map(|level| level.media.clone()),
            initialization: levels.iter().find_map(|level| level.initialization.clone()),
            init: levels
                .iter()
                .find_map(|level| level.Initialization.as_ref().map(Init::from)),
            start_number: levels.iter().find_map(|level| level.startNumber),
            timescale: levels.iter().find_map(|level| level.timescale),
            duration: levels.iter().find_map(|level| level.duration),
            timeline: levels.iter().find_map(|level| {
                level.SegmentTimeline.as_ref().map(|timeline| {
                    timeline
                        .segments
                        .iter()
                        .map(|s| Entry {
                            t: s.t,
                            n: s.n,
                            d: s.d,
                            r: s.r.unwrap_or(0),
                        })
                        .collect()
                })
            }),
        }
    }

    /// The duration of each part in timescale units, when it is a whole positive number.
    fn whole_duration(&self) -> Option<u64> {
        self.duration
            .filter(|duration| duration.is_finite() && *duration >= 1.0)
            .map(|duration| duration.round() as u64)
    }

    /// How many segments there are, before any is built. A count too large to hold is
    /// `u64::MAX`, which the part limit refuses.
    fn count(&self, period: Option<Duration>, timescale: u64) -> Result<u64, ErrorBody> {
        match &self.timeline {
            Some(entries) => entries.iter().try_fold(0u64, |sum, entry| {
                // r="-1" repeats until the period ends (C7).
                let repeats = u64::try_from(entry.r).map_err(|_| no_end())?;
                Ok(sum.saturating_add(repeats.saturating_add(1)))
            }),
            None => {
                let duration = self.whole_duration().ok_or_else(no_end)?;
                let length = period.ok_or_else(no_end)?;
                let units = length.as_nanos().saturating_mul(u128::from(timescale));
                let count = units.div_ceil(u128::from(duration) * 1_000_000_000);
                Ok(u64::try_from(count).unwrap_or(u64::MAX))
            }
        }
    }

    fn parts(&self, rep: &Representation, max_parts: u32) -> Result<Vec<Part>, ErrorBody> {
        let media = self.media.as_deref().ok_or_else(bad_template)?;
        let timescale = self.timescale.unwrap_or(1);
        if timescale == 0 {
            return Err(bad_template());
        }
        let start = self.start_number.unwrap_or(1);
        let init = self.init_part(rep, start)?;
        let count = self.count(rep.period, timescale)?;
        let total = count.saturating_add(u64::from(init.is_some()));
        if total > u64::from(max_parts) {
            return Err(too_many_parts(max_parts));
        }
        let mut parts = Vec::with_capacity(usize::try_from(total).unwrap_or_default());
        parts.extend(init);
        let mut segment = |number: u64, time: u64| -> Result<(), ErrorBody> {
            let name = expand(media, &rep.id, rep.bandwidth, number, time)?;
            parts.push(Part {
                url: address(&rep.base, &name, Fetched::Part)?,
                range: None,
                init: false,
            });
            Ok(())
        };
        match &self.timeline {
            Some(entries) => {
                let (mut number, mut time) = (start, 0u64);
                for entry in entries {
                    time = entry.t.unwrap_or(time);
                    number = entry.n.unwrap_or(number);
                    // `count` refused a negative repeat.
                    for _ in 0..=entry.r.unsigned_abs() {
                        segment(number, time)?;
                        number = number.checked_add(1).ok_or_else(bad_template)?;
                        time = time.checked_add(entry.d).ok_or_else(bad_template)?;
                    }
                }
            }
            None => {
                let duration = self.whole_duration().ok_or_else(no_end)?;
                for at in 0..count {
                    let number = start.checked_add(at).ok_or_else(bad_template)?;
                    let time = at.checked_mul(duration).ok_or_else(bad_template)?;
                    segment(number, time)?;
                }
            }
        }
        Ok(parts)
    }

    /// The init section: the `initialization` template, else an `Initialization` element.
    fn init_part(&self, rep: &Representation, start: u64) -> Result<Option<Part>, ErrorBody> {
        if let Some(template) = &self.initialization {
            let name = expand(template, &rep.id, rep.bandwidth, start, 0)?;
            return Ok(Some(Part {
                url: address(&rep.base, &name, Fetched::Part)?,
                range: None,
                init: true,
            }));
        }
        self.init
            .as_ref()
            .map(|init| init.part(&rep.base))
            .transpose()
    }
}

impl List {
    fn parts(&self, base: &Url, max_parts: u32) -> Result<Vec<Part>, ErrorBody> {
        let total = self.segments.len() + usize::from(self.init.is_some());
        if total > usize::try_from(max_parts).unwrap_or(usize::MAX) {
            return Err(too_many_parts(max_parts));
        }
        let mut parts = Vec::with_capacity(total);
        if let Some(init) = &self.init {
            parts.push(init.part(base)?);
        }
        for (media, range) in &self.segments {
            parts.push(Part {
                url: address(base, media.as_deref().unwrap_or_default(), Fetched::Part)?,
                range: range.as_deref().map(range_of).transpose()?,
                init: false,
            });
        }
        Ok(parts)
    }
}

impl Base {
    fn layout(&self, base: &Url) -> Result<Layout, ErrorBody> {
        let url = address(base, "", Fetched::Part)?;
        match &self.index {
            // Without an index the file is one part.
            None => Ok(Layout::Parts(vec![Part {
                url,
                range: None,
                init: false,
            }])),
            Some(index) => Ok(Layout::Indexed {
                init: self.init.as_ref().map(|init| init.part(base)).transpose()?,
                url,
                index: range_of(index)?,
            }),
        }
    }
}

/// `template` with its identifiers replaced (API design, "Template identifiers"):
/// `$RepresentationID$`, `$Number$`, `$Time$` and `$Bandwidth$`, the last three with an
/// optional `%0<width>d`, and `$$`.
fn expand(
    template: &str,
    id: &str,
    bandwidth: u64,
    number: u64,
    time: u64,
) -> Result<String, ErrorBody> {
    let mut text = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('$') {
        text.push_str(&rest[..start]);
        let (token, after) = rest[start + 1..].split_once('$').ok_or_else(bad_template)?;
        rest = after;
        let (name, width) = match token.split_once('%') {
            None => (token, None),
            Some((name, format)) => {
                let width = format
                    .strip_prefix('0')
                    .and_then(|format| format.strip_suffix('d'))
                    .and_then(|width| width.parse::<usize>().ok())
                    // A width is a few digits; a huge one would only waste memory.
                    .filter(|width| *width <= 32)
                    .ok_or_else(bad_template)?;
                (name, Some(width))
            }
        };
        let value = match (name, width) {
            ("", None) => "$".to_owned(),
            ("RepresentationID", None) => id.to_owned(),
            ("Number", width) => format!("{number:0width$}", width = width.unwrap_or(0)),
            ("Time", width) => format!("{time:0width$}", width = width.unwrap_or(0)),
            ("Bandwidth", width) => format!("{bandwidth:0width$}", width = width.unwrap_or(0)),
            _ => return Err(bad_template()),
        };
        text.push_str(&value);
    }
    text.push_str(rest);
    Ok(text)
}

/// A `first-last` byte range, as `mediaRange`, `range` and `indexRange` write it.
fn range_of(text: &str) -> Result<ByteRange, ErrorBody> {
    let (first, last) = text.trim().split_once('-').ok_or_else(bad_range)?;
    let first: u64 = first.parse().map_err(|_| bad_range())?;
    let last: u64 = last.parse().map_err(|_| bad_range())?;
    if first > last {
        return Err(bad_range());
    }
    Ok(ByteRange { first, last })
}

fn no_end() -> ErrorBody {
    unsupported("The stream's timeline has no end")
}

fn bad_template() -> ErrorBody {
    unsupported("The stream's segment template cannot be read")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::sidx::tests::sidx_box;
    use crate::media::{ByteRange, Part, PartFormat};
    use sluice_protocol::{ErrorCode, StreamMedia};

    const MAX: u32 = 100_000;
    const TEMPLATE: &str = include_str!("../../tests/fixtures/media/template.mpd");

    fn base() -> Url {
        Url::parse("https://cdn.example.org/show/manifest.mpd?sig=1").unwrap()
    }

    fn manifest_of(xml: &str) -> Manifest {
        parse(xml.as_bytes(), &base()).unwrap()
    }

    fn refusal(xml: &str) -> ErrorBody {
        parse(xml.as_bytes(), &base()).unwrap_err()
    }

    fn parts_of(representation: &Representation) -> Vec<Part> {
        match representation.layout(MAX).unwrap() {
            Layout::Parts(parts) => parts,
            Layout::Indexed { .. } => panic!("a listed representation needs an index"),
        }
    }

    fn urls(parts: &[Part]) -> Vec<String> {
        parts.iter().map(|part| part.url.to_string()).collect()
    }

    fn layout_error(xml: &str) -> ErrorBody {
        manifest_of(xml).sets[0].representations[0]
            .layout(MAX)
            .unwrap_err()
    }

    /// A static MPD of 10.5 s with one period holding `sets`.
    fn mpd(sets: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?>\
             <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
             mediaPresentationDuration=\"PT10.5S\"><Period>{sets}</Period></MPD>"
        )
    }

    /// One video set holding `inside` and one representation `v`.
    fn video_set(inside: &str) -> String {
        mpd(&format!(
            "<AdaptationSet mimeType=\"video/mp4\">{inside}\
             <Representation id=\"v\" bandwidth=\"1\"/></AdaptationSet>"
        ))
    }

    /// T5: a number template counts its parts as the period's length divided by its
    /// duration, rounded up (API design, "Further rules").
    #[test]
    fn a_number_template_counts_its_parts_from_the_duration() {
        let manifest = manifest_of(TEMPLATE);
        assert_eq!(manifest.duration_ms, Some(10_500));
        assert_eq!(manifest.sets.len(), 2);
        let video = &manifest.sets[0];
        assert_eq!(
            (video.media, video.main, video.protected),
            (StreamMedia::Video, false, false)
        );
        let described: Vec<_> = video
            .representations
            .iter()
            .map(|rep| {
                (
                    rep.id.as_str(),
                    rep.bandwidth,
                    rep.resolution,
                    rep.codecs.as_deref(),
                    rep.format,
                )
            })
            .collect();
        assert_eq!(
            described,
            [
                (
                    "v720",
                    2_500_000,
                    Some([1280, 720]),
                    Some("avc1.64001f"),
                    Some(PartFormat::IsoBmff)
                ),
                (
                    "v1080",
                    5_000_000,
                    Some([1920, 1080]),
                    Some("avc1.640028"),
                    Some(PartFormat::IsoBmff)
                ),
            ]
        );
        let at = |path: &str| format!("https://cdn.example.org/show/video/v1080/{path}");
        let parts = parts_of(&video.representations[1]);
        // 10.5 s in parts of 4 s: three, the last one short.
        assert_eq!(
            urls(&parts),
            [
                at("init.mp4"),
                at("seg-00001.m4s"),
                at("seg-00002.m4s"),
                at("seg-00003.m4s")
            ]
        );
        assert_eq!(
            parts.iter().map(|part| part.init).collect::<Vec<_>>(),
            [true, false, false, false]
        );
        let audio = &manifest.sets[1];
        assert_eq!((audio.media, audio.main), (StreamMedia::Audio, true));
        assert_eq!(audio.representations[0].id, "a128");
    }

    /// T5: `$Time$` follows the timeline, `r` repeats an entry, an entry without `t` follows
    /// the one before, and `$Bandwidth$`, `$Number%03d$` and `$$` expand.
    #[test]
    fn a_time_template_follows_its_timeline() {
        let manifest = manifest_of(&mpd(r#"
            <AdaptationSet mimeType="video/mp4">
              <SegmentTemplate timescale="90000" startNumber="5"
                  initialization="$RepresentationID$/$Bandwidth$/init.mp4"
                  media="$RepresentationID$/t$Time$-n$Number%03d$-$$.m4s">
                <SegmentTimeline>
                  <S t="1000" d="180000" r="2"/>
                  <S d="90000"/>
                  <S t="900000" d="180000"/>
                </SegmentTimeline>
              </SegmentTemplate>
              <Representation id="hd" bandwidth="3000000"/>
            </AdaptationSet>"#));
        let at = |path: &str| format!("https://cdn.example.org/show/hd/{path}");
        assert_eq!(
            urls(&parts_of(&manifest.sets[0].representations[0])),
            [
                at("3000000/init.mp4"),
                at("t1000-n005-$.m4s"),
                at("t181000-n006-$.m4s"),
                at("t361000-n007-$.m4s"),
                at("t541000-n008-$.m4s"),
                at("t900000-n009-$.m4s"),
            ]
        );
    }

    /// T5: a representation's template overrides only the attributes it sets.
    #[test]
    fn template_attributes_come_from_the_nearest_level() {
        let manifest = manifest_of(&mpd(r#"
            <AdaptationSet mimeType="video/mp4">
              <SegmentTemplate timescale="1000" duration="4000"
                  media="$RepresentationID$/$Number$.m4s"
                  initialization="$RepresentationID$/init.mp4"/>
              <Representation id="a" bandwidth="1"><SegmentTemplate startNumber="10"/></Representation>
            </AdaptationSet>"#));
        let at = |path: &str| format!("https://cdn.example.org/show/a/{path}");
        assert_eq!(
            urls(&parts_of(&manifest.sets[0].representations[0])),
            [at("init.mp4"), at("10.m4s"), at("11.m4s"), at("12.m4s")]
        );
    }

    /// C7: `r="-1"` repeats until the period ends, and a template with neither a timeline
    /// nor a duration has no count; both are refused. A duration needs a length to divide.
    #[test]
    fn a_timeline_without_an_end_is_refused() {
        for template in [
            r#"<SegmentTemplate media="$Time$.m4s"><SegmentTimeline><S t="0" d="2000" r="-1"/></SegmentTimeline></SegmentTemplate>"#,
            r#"<SegmentTemplate media="$Number$.m4s"/>"#,
        ] {
            let error = layout_error(&video_set(template));
            assert_eq!(
                (error.code, error.message.as_str()),
                (
                    ErrorCode::UnsupportedStream,
                    "The stream's timeline has no end"
                ),
                "{template}"
            );
        }
        let no_length = "<MPD type=\"static\"><Period><AdaptationSet mimeType=\"video/mp4\">\
             <SegmentTemplate duration=\"4\" media=\"$Number$.m4s\"/>\
             <Representation id=\"v\" bandwidth=\"1\"/></AdaptationSet></Period></MPD>";
        assert_eq!(
            layout_error(no_length).message,
            "The stream's timeline has no end"
        );
        // The period's own duration counts: 8 s in parts of 4 s.
        let period_length = no_length.replace("<Period>", "<Period duration=\"PT8S\">");
        assert_eq!(
            parts_of(&manifest_of(&period_length).sets[0].representations[0]).len(),
            2
        );
    }

    /// C7: Sluice reads only single-period DASH.
    #[test]
    fn several_periods_are_refused() {
        let two = "<MPD type=\"static\" mediaPresentationDuration=\"PT20S\">\
             <Period id=\"a\" duration=\"PT10S\"/><Period id=\"b\" duration=\"PT10S\"/></MPD>";
        let error = refusal(two);
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "The stream has 2 periods. Sluice reads only single-period DASH"
            )
        );
    }

    /// C7: a `dynamic` manifest has not ended.
    #[test]
    fn a_dynamic_manifest_is_a_live_stream() {
        let live = "<MPD type=\"dynamic\" availabilityStartTime=\"2026-12-02T00:00:00Z\" \
             minimumUpdatePeriod=\"PT2S\"><Period start=\"PT0S\">\
             <AdaptationSet mimeType=\"video/mp4\"><SegmentTemplate media=\"$Number$.m4s\" \
             duration=\"2\"/><Representation id=\"v\" bandwidth=\"1\"/></AdaptationSet>\
             </Period></MPD>";
        let error = refusal(live);
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::LiveStream,
                "This is a live stream. Sluice downloads only streams that have ended"
            )
        );
    }

    /// C7: `ContentProtection` on the set, one of its representations, the period or the
    /// manifest marks the set protected. A clear set next to a protected one stays clear.
    #[test]
    fn content_protection_marks_the_set_protected_wherever_it_is() {
        const PROTECTION: &str =
            r#"<ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>"#;
        let video = |in_set: &str, in_rep: &str| {
            format!(
                "<AdaptationSet mimeType=\"video/mp4\">{in_set}\
                 <SegmentTemplate media=\"$Number$.m4s\" duration=\"2\"/>\
                 <Representation id=\"v\" bandwidth=\"1\">{in_rep}</Representation>\
                 </AdaptationSet>"
            )
        };
        let audio = "<AdaptationSet mimeType=\"audio/mp4\">\
             <SegmentTemplate media=\"a$Number$.m4s\" duration=\"2\"/>\
             <Representation id=\"a\" bandwidth=\"1\"/></AdaptationSet>";
        let protection = |xml: &str| {
            manifest_of(xml)
                .sets
                .iter()
                .map(|set| set.protected)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            protection(&mpd(&format!("{}{audio}", video("", "")))),
            [false, false]
        );
        assert_eq!(
            protection(&mpd(&format!("{}{audio}", video(PROTECTION, "")))),
            [true, false]
        );
        assert_eq!(
            protection(&mpd(&format!("{}{audio}", video("", PROTECTION)))),
            [true, false]
        );
        assert_eq!(
            protection(&mpd(&format!("{PROTECTION}{}{audio}", video("", "")))),
            [true, true]
        );
        let on_manifest = format!(
            "<MPD type=\"static\" mediaPresentationDuration=\"PT10S\">{PROTECTION}\
             <Period>{}{audio}</Period></MPD>",
            video("", "")
        );
        assert_eq!(protection(&on_manifest), [true, true]);
    }

    /// T5: `SegmentList`, with its init section and ranges; a `SegmentURL` without `media`
    /// is a range of the representation's own address.
    #[test]
    fn a_segment_list_gives_its_parts_in_order() {
        let manifest = manifest_of(&mpd(r#"
            <AdaptationSet mimeType="video/mp2t">
              <Representation id="ts" bandwidth="1000000">
                <BaseURL>media/all.ts</BaseURL>
                <SegmentList duration="10">
                  <Initialization sourceURL="init.ts" range="0-187"/>
                  <SegmentURL media="one.ts"/>
                  <SegmentURL media="two.ts" mediaRange="100-199"/>
                  <SegmentURL mediaRange="2000-2999"/>
                </SegmentList>
              </Representation>
            </AdaptationSet>"#));
        let representation = &manifest.sets[0].representations[0];
        assert_eq!(representation.format, Some(PartFormat::Mpegts));
        let at =
            |path: &str| Url::parse(&format!("https://cdn.example.org/show/media/{path}")).unwrap();
        let range = |first, last| Some(ByteRange { first, last });
        assert_eq!(
            parts_of(representation),
            [
                Part {
                    url: at("init.ts"),
                    range: range(0, 187),
                    init: true
                },
                Part {
                    url: at("one.ts"),
                    range: None,
                    init: false
                },
                Part {
                    url: at("two.ts"),
                    range: range(100, 199),
                    init: false
                },
                Part {
                    url: at("all.ts"),
                    range: range(2000, 2999),
                    init: false
                },
            ]
        );
    }

    /// D1: `SegmentBase` is read through its `sidx`: the layout names the index to read, and
    /// the box read there gives the parts.
    #[test]
    fn a_segment_base_is_read_through_its_index() {
        let sidx = sidx_box(0, 0, &[1000, 2000, 500]);
        let last = 862 + u64::try_from(sidx.len()).unwrap() - 1;
        let manifest = manifest_of(&mpd(&format!(
            "<AdaptationSet mimeType=\"audio/mp4\"><Representation id=\"a\" bandwidth=\"128000\">\
             <BaseURL>audio.mp4</BaseURL><SegmentBase indexRange=\"862-{last}\">\
             <Initialization range=\"0-861\"/></SegmentBase></Representation></AdaptationSet>"
        )));
        let url = Url::parse("https://cdn.example.org/show/audio.mp4").unwrap();
        let init = Part {
            url: url.clone(),
            range: Some(ByteRange {
                first: 0,
                last: 861,
            }),
            init: true,
        };
        let index = ByteRange { first: 862, last };
        assert_eq!(
            manifest.sets[0].representations[0].layout(MAX).unwrap(),
            Layout::Indexed {
                init: Some(init.clone()),
                url: url.clone(),
                index
            }
        );
        let after = last + 1;
        let segment = |first, last| Part {
            url: url.clone(),
            range: Some(ByteRange { first, last }),
            init: false,
        };
        assert_eq!(
            indexed_parts(Some(init.clone()), &url, index, &sidx, MAX).unwrap(),
            [
                init,
                segment(after, after + 999),
                segment(after + 1000, after + 2999),
                segment(after + 3000, after + 3499)
            ]
        );
        let error = indexed_parts(None, &url, index, &sidx, 2).unwrap_err();
        assert_eq!(error.message, "A track has more than 2 parts");
    }

    /// Without segment information, or a `SegmentBase` without an index, the representation's
    /// address is one part.
    #[test]
    fn a_representation_without_segments_is_one_part() {
        for inside in [
            "",
            "<SegmentBase><Initialization range=\"0-99\"/></SegmentBase>",
        ] {
            let manifest = manifest_of(&mpd(&format!(
                "<AdaptationSet mimeType=\"video/webm\"><Representation id=\"w\" bandwidth=\"1\">\
                 <BaseURL>whole.webm</BaseURL>{inside}</Representation></AdaptationSet>"
            )));
            assert_eq!(
                urls(&parts_of(&manifest.sets[0].representations[0])),
                ["https://cdn.example.org/show/whole.webm"],
                "{inside}"
            );
        }
    }

    /// API design, "Further rules": `BaseURL`s resolve level by level, and an absolute one
    /// starts over.
    #[test]
    fn base_urls_resolve_level_by_level() {
        let xml = r#"<MPD type="static" mediaPresentationDuration="PT4S">
            <BaseURL>https://cdn2.example.org/root/</BaseURL>
            <Period><BaseURL>period/</BaseURL>
              <AdaptationSet mimeType="video/mp4"><BaseURL>set/</BaseURL>
                <SegmentTemplate media="seg-$Number$.m4s" duration="4"/>
                <Representation id="a" bandwidth="1"><BaseURL>rep/</BaseURL></Representation>
                <Representation id="b" bandwidth="2"><BaseURL>https://other.example.org/b/</BaseURL></Representation>
                <Representation id="c" bandwidth="3"/>
              </AdaptationSet>
            </Period></MPD>"#;
        let manifest = manifest_of(xml);
        let reps = &manifest.sets[0].representations;
        assert_eq!(
            urls(&parts_of(&reps[0])),
            ["https://cdn2.example.org/root/period/set/rep/seg-1.m4s"]
        );
        assert_eq!(
            urls(&parts_of(&reps[1])),
            ["https://other.example.org/b/seg-1.m4s"]
        );
        assert_eq!(
            urls(&parts_of(&reps[2])),
            ["https://cdn2.example.org/root/period/set/seg-1.m4s"]
        );
    }

    /// C18: a track over the part limit (init sections included) is refused, counted before
    /// anything is expanded.
    #[test]
    fn a_track_over_the_part_limit_is_refused_before_it_is_expanded() {
        let long = |seconds: u64| {
            format!(
                "<MPD type=\"static\" mediaPresentationDuration=\"PT{seconds}S\"><Period>\
                 <AdaptationSet mimeType=\"video/mp4\"><SegmentTemplate media=\"$Number$.m4s\" \
                 initialization=\"init.mp4\" duration=\"1\"/>\
                 <Representation id=\"v\" bandwidth=\"1\"/></AdaptationSet></Period></MPD>"
            )
        };
        // 99,999 segments and the init section: 100,000 parts.
        assert_eq!(
            parts_of(&manifest_of(&long(99_999)).sets[0].representations[0]).len(),
            100_000
        );
        let error = layout_error(&long(100_000));
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "A track has more than 100,000 parts"
            )
        );
        let started = std::time::Instant::now();
        assert_eq!(
            layout_error(&long(1_000_000_000)).message,
            "A track has more than 100,000 parts"
        );
        let repeated = video_set(
            "<SegmentTemplate media=\"$Number$.m4s\"><SegmentTimeline>\
             <S d=\"1\" r=\"1000000000000\"/></SegmentTimeline></SegmentTemplate>",
        );
        assert_eq!(
            layout_error(&repeated).message,
            "A track has more than 100,000 parts"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        let short = manifest_of(&long(3));
        assert_eq!(
            short.sets[0].representations[0]
                .layout(3)
                .unwrap_err()
                .message,
            "A track has more than 3 parts"
        );
    }

    /// A set is video or audio by its `contentType`, else its `mimeType`, else its first
    /// representation's; anything else is left out. The parts' format follows the type.
    #[test]
    fn only_video_and_audio_sets_are_kept() {
        let manifest = manifest_of(&mpd(r#"
            <AdaptationSet contentType="text" mimeType="application/ttml+xml"><Representation id="t" bandwidth="1"/></AdaptationSet>
            <AdaptationSet><Representation id="v" bandwidth="1" mimeType="video/webm"/></AdaptationSet>
            <AdaptationSet contentType="audio"><Representation id="a" bandwidth="1" mimeType="audio/webm"/></AdaptationSet>
            <AdaptationSet mimeType="image/jpeg"><Representation id="i" bandwidth="1"/></AdaptationSet>
            <AdaptationSet mimeType="video/quicktime"><Representation id="q" bandwidth="1"/></AdaptationSet>
            <AdaptationSet mimeType="audio/mp4; codecs=&quot;mp4a.40.2&quot;"><Representation id="m" bandwidth="1"/></AdaptationSet>"#));
        let kinds: Vec<_> = manifest
            .sets
            .iter()
            .map(|set| {
                let rep = &set.representations[0];
                (set.media, rep.id.as_str(), rep.format)
            })
            .collect();
        assert_eq!(
            kinds,
            [
                (StreamMedia::Video, "v", Some(PartFormat::Webm)),
                (StreamMedia::Audio, "a", Some(PartFormat::Webm)),
                (StreamMedia::Video, "q", None),
                (StreamMedia::Audio, "m", Some(PartFormat::IsoBmff)),
            ]
        );
    }

    /// Only http and https addresses with a host and no credentials are fetched, and none
    /// over 8,192 bytes.
    #[test]
    fn an_address_sluice_cannot_fetch_is_refused() {
        for base_url in [
            "file:///C:/Windows/",
            "data:text/plain,",
            "ftp://files.example.org/",
        ] {
            let xml = mpd(&format!(
                "<AdaptationSet mimeType=\"video/mp4\"><SegmentTemplate media=\"$Number$.m4s\" \
                 duration=\"4\"/><Representation id=\"v\" bandwidth=\"1\"><BaseURL>{base_url}\
                 </BaseURL></Representation></AdaptationSet>"
            ));
            let error = parse(xml.as_bytes(), &base())
                .and_then(|manifest| manifest.sets[0].representations[0].layout(MAX))
                .unwrap_err();
            assert_eq!(
                (error.code, error.message.as_str()),
                (
                    ErrorCode::UnsupportedStream,
                    "The playlist has an address Sluice cannot fetch"
                ),
                "{base_url}"
            );
        }
        let long = video_set(&format!(
            "<SegmentTemplate media=\"{}$Number$.m4s\" duration=\"4\"/>",
            "a".repeat(8192)
        ));
        assert_eq!(
            layout_error(&long).message,
            "A part's address is longer than 8,192 bytes"
        );
    }

    #[test]
    fn a_template_or_range_sluice_cannot_read_is_refused() {
        for media in [
            "$Foo$.m4s",
            "$Number.m4s",
            "$RepresentationID%05d$.m4s",
            "$Number%5d$.m4s",
        ] {
            let xml = video_set(&format!(
                "<SegmentTemplate media=\"{media}\" duration=\"4\"/>"
            ));
            assert_eq!(
                layout_error(&xml).message,
                "The stream's segment template cannot be read",
                "{media}"
            );
        }
        for range in ["5-2", "abc", "-5", "1-", ""] {
            let xml = mpd(&format!(
                "<AdaptationSet mimeType=\"video/mp2t\"><Representation id=\"r\" bandwidth=\"1\">\
                 <SegmentList><SegmentURL media=\"a.ts\" mediaRange=\"{range}\"/></SegmentList>\
                 </Representation></AdaptationSet>"
            ));
            assert_eq!(
                layout_error(&xml).message,
                "The playlist has a byte range Sluice cannot read",
                "{range:?}"
            );
        }
    }

    #[test]
    fn a_body_that_is_not_a_manifest_is_refused() {
        for body in [
            &b"#EXTM3U\n"[..],
            b"<html><body>Not here</body></html>",
            b"",
            b"\xff\xfe<MPD/>",
        ] {
            let error = parse(body, &base()).unwrap_err();
            assert_eq!(
                (error.code, error.message.as_str()),
                (
                    ErrorCode::UnsupportedStream,
                    "The address did not return a DASH manifest"
                ),
                "{body:?}"
            );
        }
    }

    /// Step 10, T10-1: the parser spends up to 2 KB on every element (3 GB for 16 MiB of
    /// `<Period/>`), so a manifest of more than 150,000 elements is refused before the parser
    /// sees it, and at once. 150,000 fit; end tags, comments and the declaration do not count.
    #[test]
    fn a_manifest_over_150000_elements_is_refused_before_it_is_parsed() {
        let manifest = |segments: usize| {
            format!(
                "<?xml version=\"1.0\"?><!-- a comment -->\
                 <MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\" type=\"static\" \
                 mediaPresentationDuration=\"PT8S\"><Period>\
                 <AdaptationSet contentType=\"video\" mimeType=\"video/mp4\">\
                 <Representation id=\"v\" bandwidth=\"1\"><SegmentList duration=\"1\">{}\
                 </SegmentList></Representation></AdaptationSet></Period></MPD>",
                "<SegmentURL media=\"a\"></SegmentURL>".repeat(segments)
            )
        };
        // `MPD`, `Period`, `AdaptationSet`, `Representation` and `SegmentList`: five more.
        assert!(parse(manifest(150_000 - 5).as_bytes(), &base()).is_ok());

        let started = std::time::Instant::now();
        let error = refusal(&manifest(150_000 - 4));
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "The manifest has more than 150,000 elements"
            )
        );
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "{:?}",
            started.elapsed()
        );
    }
}
