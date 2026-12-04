//! HLS playlists into Sluice's own model (plan T4; API design, "What Sluice reads").
//! `m3u8-rs` parses; nothing outside this module sees its types.

use sluice_protocol::ErrorBody;
use url::Url;

use super::fetcher::Document;
use super::{Fetched, Part, PartFormat, address, bad_range, byte_range, grouped, unsupported};

/// Line breaks a playlist may have: four lines for each part at the default part limit. The
/// parser spends hundreds of bytes on every line, so a longer playlist is refused before it
/// is parsed (Step 10, T10-1).
pub const MAX_LINES: usize = 400_000;

/// A playlist: a master to choose from, or one track's parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Playlist {
    Master(Master),
    Media(Media),
}

/// A master playlist: what there is to choose from (C6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Master {
    /// `#EXT-X-STREAM-INF`, in document order. I-frame variants are left out.
    pub variants: Vec<Variant>,
    /// `#EXT-X-MEDIA` with `TYPE=AUDIO`, in document order.
    pub audio: Vec<Rendition>,
    /// A key line names a method other than `NONE` (C7).
    pub protected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub url: Url,
    pub bandwidth: u64,
    /// Width, then height.
    pub resolution: Option<[u32; 2]>,
    pub codecs: Option<String>,
    /// The `AUDIO` group whose renditions go with this variant.
    pub audio_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendition {
    pub group_id: String,
    pub name: String,
    pub language: Option<String>,
    pub default: bool,
    pub autoselect: bool,
    /// Its own playlist. Without one, the audio is inside the variant.
    pub url: Option<Url>,
}

/// A media playlist: one track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Media {
    /// Each init section once, before the first segment it applies to, then the segments.
    pub parts: Vec<Part>,
    /// The segments' `#EXTINF` added up.
    pub duration_ms: u64,
    /// `#EXT-X-ENDLIST`, or a `VOD` playlist, which cannot change (C7).
    pub ended: bool,
    /// A key line names a method other than `NONE` (C7).
    pub protected: bool,
    /// What the parts are (API design, "Output").
    pub format: PartFormat,
}

/// Reads `body`, fetched from `base`, its final address after redirects. Every address in it
/// is resolved against `base` and must be one Sluice may fetch. Being protected or live is
/// not an error here: the plan refuses it, and a probe reports it.
pub fn parse(body: &[u8], base: &Url) -> Result<Playlist, ErrorBody> {
    if body.iter().filter(|&&byte| byte == b'\n').count() > MAX_LINES {
        return Err(unsupported(format!(
            "The playlist has more than {} lines",
            grouped(MAX_LINES as u64)
        )));
    }
    // The parser refuses a body whose first line is not `#EXTM3U` (RFC 8216).
    let parsed = m3u8_rs::parse_playlist_res(body)
        .map_err(|_| unsupported("The address did not return an HLS playlist"))?;
    // One text for the two checks that read the lines themselves, so that they read the same.
    let text = String::from_utf8_lossy(body);
    let protected = keyed(&text);
    match parsed {
        m3u8_rs::Playlist::MasterPlaylist(master) => {
            master_from(master, base, protected).map(Playlist::Master)
        }
        m3u8_rs::Playlist::MediaPlaylist(media) => {
            nothing_dropped(&text, &media)?;
            media_from(&media, base, protected).map(Playlist::Media)
        }
    }
}

/// [`parse`] through the engine's parsing gate, on a blocking thread (T10-1).
pub(crate) async fn read(document: Document) -> Result<Playlist, ErrorBody> {
    super::gated(move || parse(&document.body, &document.url)).await
}

/// The parser drops an `#EXT-X-BYTERANGE` or `#EXT-X-MAP` line it cannot read without a word,
/// which would fetch a segment whole or lose its init section. So the text is read here too:
/// each segment that a range line or a map line came before (since the segment before it)
/// must have kept it (Step 10, T10-2).
fn nothing_dropped(text: &str, media: &m3u8_rs::MediaPlaylist) -> Result<(), ErrorBody> {
    let mut tagged = Vec::with_capacity(media.segments.len());
    let (mut map, mut range) = (false, false);
    for line in text.lines().map(str::trim) {
        if line.starts_with("#EXT-X-MAP") {
            map = true;
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            range = true;
        } else if !line.is_empty() && !line.starts_with('#') {
            tagged.push((map, range));
            (map, range) = (false, false);
        }
    }
    if tagged.len() != media.segments.len() {
        return Err(unsupported("The playlist has a line Sluice cannot read"));
    }
    for (segment, (map, range)) in media.segments.iter().zip(tagged) {
        if map && segment.map.is_none() {
            return Err(unsupported(
                "The playlist has an init section Sluice cannot read",
            ));
        }
        if range && segment.byte_range.is_none() {
            return Err(bad_range());
        }
    }
    Ok(())
}

fn master_from(
    master: m3u8_rs::MasterPlaylist,
    base: &Url,
    protected: bool,
) -> Result<Master, ErrorBody> {
    let variants = master
        .variants
        .into_iter()
        .filter(|variant| !variant.is_i_frame)
        .map(|variant| {
            Ok(Variant {
                url: address(base, &variant.uri, Fetched::Playlist)?,
                bandwidth: variant.bandwidth,
                resolution: variant.resolution.and_then(|size| {
                    Some([
                        u32::try_from(size.width).ok()?,
                        u32::try_from(size.height).ok()?,
                    ])
                }),
                codecs: variant.codecs,
                audio_group: variant.audio,
            })
        })
        .collect::<Result<_, ErrorBody>>()?;
    let audio = master
        .alternatives
        .into_iter()
        .filter(|media| matches!(media.media_type, m3u8_rs::AlternativeMediaType::Audio))
        .map(|media| {
            Ok(Rendition {
                url: media
                    .uri
                    .as_deref()
                    .map(|uri| address(base, uri, Fetched::Playlist))
                    .transpose()?,
                group_id: media.group_id,
                name: media.name,
                language: media.language,
                default: media.default,
                autoselect: media.autoselect,
            })
        })
        .collect::<Result<_, ErrorBody>>()?;
    Ok(Master {
        variants,
        audio,
        protected,
    })
}

fn media_from(
    media: &m3u8_rs::MediaPlaylist,
    base: &Url,
    protected: bool,
) -> Result<Media, ErrorBody> {
    let mut parts = Vec::with_capacity(media.segments.len());
    // The parser keeps an `#EXT-X-MAP` only on the segment after it; it applies until the
    // next one.
    let mut init: Option<Part> = None;
    // The last segment's address and the byte after its range, which a range without an
    // offset continues (RFC 8216, 4.3.2.2).
    let mut continued: Option<(Url, u64)> = None;
    let mut seconds = 0f64;
    for segment in &media.segments {
        if let Some(map) = &segment.map {
            let section = Part {
                url: address(base, &map.uri, Fetched::Part)?,
                // A map's range without an offset starts at the beginning.
                range: map
                    .byte_range
                    .as_ref()
                    .map(|range| byte_range(range.offset.unwrap_or(0), range.length))
                    .transpose()?,
                init: true,
            };
            if init.as_ref() != Some(&section) {
                parts.push(section.clone());
                init = Some(section);
            }
        }
        let url = address(base, &segment.uri, Fetched::Part)?;
        let range = match &segment.byte_range {
            None => None,
            Some(range) => {
                let first = match (range.offset, &continued) {
                    (Some(offset), _) => offset,
                    (None, Some((last, next))) if *last == url => *next,
                    (None, _) => return Err(bad_range()),
                };
                Some(byte_range(first, range.length)?)
            }
        };
        continued = range.and_then(|range| Some((url.clone(), range.last.checked_add(1)?)));
        seconds += f64::from(segment.duration.max(0.0));
        parts.push(Part {
            url,
            range,
            init: false,
        });
    }
    let format = if init.is_some() {
        PartFormat::IsoBmff
    } else {
        parts
            .first()
            .and_then(|first| packed_audio(&first.url))
            .unwrap_or(PartFormat::Mpegts)
    };
    let vod = matches!(media.playlist_type, Some(m3u8_rs::MediaPlaylistType::Vod));
    Ok(Media {
        parts,
        duration_ms: (seconds * 1000.0).round() as u64,
        ended: media.end_list || vod,
        protected,
        format,
    })
}

/// HLS packed audio, known by the extension of the first part's path (API design, "Output").
fn packed_audio(url: &Url) -> Option<PartFormat> {
    let name = url.path().rsplit('/').next()?;
    let (_, extension) = name.rsplit_once('.')?;
    match extension.to_ascii_lowercase().as_str() {
        "aac" => Some(PartFormat::Aac),
        "mp3" => Some(PartFormat::Mp3),
        "ac3" => Some(PartFormat::Ac3),
        "ec3" => Some(PartFormat::Eac3),
        _ => None,
    }
}

/// Whether a key line (`#EXT-X-KEY`, `#EXT-X-SESSION-KEY`) names a method other than `NONE`
/// (C7). The lines are read here rather than from the parser, which keeps a key only on the
/// segment after it and drops one after the last segment. A key line without a method counts
/// as protected.
fn keyed(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        line.strip_prefix("#EXT-X-KEY:")
            .or_else(|| line.strip_prefix("#EXT-X-SESSION-KEY:"))
            .is_some_and(|list| attribute(list, "METHOD") != Some("NONE"))
    })
}

/// The value of `name` in an attribute list (`NAME=value,NAME="quoted, value"`), without
/// its quotes.
fn attribute<'a>(list: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = list;
    loop {
        let (key, after) = rest.split_once('=')?;
        let (value, next) = match after.strip_prefix('"') {
            Some(quoted) => {
                let (value, after_quote) = quoted.split_once('"')?;
                (
                    value,
                    after_quote.split_once(',').map_or("", |(_, next)| next),
                )
            }
            None => after.split_once(',').unwrap_or((after, "")),
        };
        if key.trim() == name {
            return Some(value);
        }
        if next.is_empty() {
            return None;
        }
        rest = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{ByteRange, Part, PartFormat};
    use sluice_protocol::ErrorCode;

    fn base() -> Url {
        Url::parse("https://cdn.example.org/v/media.m3u8?token=1").unwrap()
    }

    fn media_of(text: &str) -> Media {
        match parse(text.as_bytes(), &base()).unwrap() {
            Playlist::Media(media) => media,
            Playlist::Master(_) => panic!("a media playlist was read as a master"),
        }
    }

    fn master_of(text: &str) -> Master {
        match parse(text.as_bytes(), &base()).unwrap() {
            Playlist::Master(master) => master,
            Playlist::Media(_) => panic!("a master playlist was read as a media playlist"),
        }
    }

    fn refusal(text: &str) -> ErrorBody {
        parse(text.as_bytes(), &base()).unwrap_err()
    }

    fn part(url: &str, range: Option<(u64, u64)>, init: bool) -> Part {
        Part {
            url: Url::parse(url).unwrap(),
            range: range.map(|(first, last)| ByteRange { first, last }),
            init,
        }
    }

    fn segment(url: &str) -> Part {
        part(url, None, false)
    }

    /// A media playlist of the given segment lines, ended.
    fn playlist(lines: &str) -> String {
        format!("#EXTM3U\n#EXT-X-TARGETDURATION:4\n{lines}#EXT-X-ENDLIST\n")
    }

    const TS: &str = concat!(
        "#EXTM3U\n",
        "#EXT-X-VERSION:3\n",
        "#EXT-X-TARGETDURATION:4\n",
        "#EXTINF:4.0,\n",
        "seg0.ts\n",
        "#EXTINF:4.0,\n",
        "/abs/seg1.ts\n",
        "#EXTINF:2.5,\n",
        "https://other.example.org/seg2.ts?sig=a\n",
        "#EXT-X-ENDLIST\n",
    );

    /// Addresses resolve against the playlist's final address (API design, "Further rules").
    #[test]
    fn a_ts_playlist_gives_its_segments_at_absolute_addresses() {
        let media = media_of(TS);
        assert_eq!(
            media.parts,
            [
                segment("https://cdn.example.org/v/seg0.ts"),
                segment("https://cdn.example.org/abs/seg1.ts"),
                segment("https://other.example.org/seg2.ts?sig=a"),
            ]
        );
        assert_eq!(media.duration_ms, 10_500);
        assert!(media.ended);
        assert!(!media.protected);
        assert_eq!(media.format, PartFormat::Mpegts);
        assert_eq!(media_of(&TS.replace('\n', "\r\n")), media, "CRLF lines");
    }

    /// API design, "Parts": each init section counts once, before the first segment it
    /// applies to, and applies until the next one.
    #[test]
    fn an_init_section_comes_once_before_the_segments_it_applies_to() {
        let media = media_of(&playlist(concat!(
            "#EXT-X-MAP:URI=\"init.mp4\"\n",
            "#EXTINF:4,\ns1.m4s\n",
            "#EXTINF:4,\ns2.m4s\n",
            "#EXT-X-DISCONTINUITY\n",
            "#EXT-X-MAP:URI=\"init2.mp4\"\n",
            "#EXTINF:4,\ns3.m4s\n",
            "#EXT-X-MAP:URI=\"init2.mp4\"\n",
            "#EXTINF:4,\ns4.m4s\n",
        )));
        let at = |name: &str| format!("https://cdn.example.org/v/{name}");
        assert_eq!(
            media.parts,
            [
                part(&at("init.mp4"), None, true),
                segment(&at("s1.m4s")),
                segment(&at("s2.m4s")),
                part(&at("init2.mp4"), None, true),
                segment(&at("s3.m4s")),
                segment(&at("s4.m4s")),
            ]
        );
        assert_eq!(media.format, PartFormat::IsoBmff);
    }

    /// `#EXT-X-BYTERANGE` without an offset continues after the previous range of the same
    /// address; the map's range without an offset starts at 0.
    #[test]
    fn byte_ranges_resolve_and_a_range_without_offset_continues_the_last() {
        let media = media_of(&playlist(concat!(
            "#EXT-X-MAP:URI=\"main.mp4\",BYTERANGE=\"720\"\n",
            "#EXTINF:4,\n#EXT-X-BYTERANGE:1000@720\nmain.mp4\n",
            "#EXTINF:4,\n#EXT-X-BYTERANGE:500\nmain.mp4\n",
            "#EXTINF:4,\n#EXT-X-BYTERANGE:300@5000\nmain.mp4\n",
        )));
        let main = "https://cdn.example.org/v/main.mp4";
        assert_eq!(
            media.parts,
            [
                part(main, Some((0, 719)), true),
                part(main, Some((720, 1719)), false),
                part(main, Some((1720, 2219)), false),
                part(main, Some((5000, 5299)), false),
            ]
        );
    }

    #[test]
    fn a_byte_range_with_nothing_to_continue_or_no_bytes_is_refused() {
        let cases = [
            // The first segment has no previous range.
            "#EXTINF:4,\n#EXT-X-BYTERANGE:500\na.ts\n",
            // The previous range was of another address.
            "#EXTINF:4,\n#EXT-X-BYTERANGE:500@0\na.ts\n#EXTINF:4,\n#EXT-X-BYTERANGE:500\nb.ts\n",
            // The previous segment had no range.
            "#EXTINF:4,\na.ts\n#EXTINF:4,\n#EXT-X-BYTERANGE:500\na.ts\n",
            // No bytes.
            "#EXTINF:4,\n#EXT-X-BYTERANGE:0@0\na.ts\n",
            // Past the last byte an offset can name.
            "#EXTINF:4,\n#EXT-X-BYTERANGE:2@18446744073709551615\na.ts\n",
        ];
        for lines in cases {
            let error = refusal(&playlist(lines));
            assert_eq!(
                (error.code, error.message.as_str()),
                (
                    ErrorCode::UnsupportedStream,
                    "The playlist has a byte range Sluice cannot read"
                ),
                "{lines}"
            );
        }
    }

    const MASTER: &str = concat!(
        "#EXTM3U\n",
        "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"English\",LANGUAGE=\"en\",",
        "DEFAULT=YES,AUTOSELECT=YES,URI=\"audio/en.m3u8\"\n",
        "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"aud\",NAME=\"Commentary\",AUTOSELECT=NO\n",
        "#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",URI=\"subs/en.m3u8\"\n",
        "#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,",
        "CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"aud\"\n",
        "1080/index.m3u8\n",
        "#EXT-X-STREAM-INF:BANDWIDTH=128000,CODECS=\"mp4a.40.2\"\n",
        "https://audio.example.org/only.m3u8\n",
        "#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=90000,URI=\"iframes.m3u8\"\n",
    );

    /// API design, "What Sluice reads": variants and audio renditions; I-frame variants and
    /// subtitle renditions are left out.
    #[test]
    fn a_master_lists_its_variants_and_audio_renditions() {
        let master = master_of(MASTER);
        assert_eq!(
            master.variants,
            [
                Variant {
                    url: Url::parse("https://cdn.example.org/v/1080/index.m3u8").unwrap(),
                    bandwidth: 5_000_000,
                    resolution: Some([1920, 1080]),
                    codecs: Some("avc1.640028,mp4a.40.2".to_owned()),
                    audio_group: Some("aud".to_owned()),
                },
                Variant {
                    url: Url::parse("https://audio.example.org/only.m3u8").unwrap(),
                    bandwidth: 128_000,
                    resolution: None,
                    codecs: Some("mp4a.40.2".to_owned()),
                    audio_group: None,
                },
            ]
        );
        assert_eq!(
            master.audio,
            [
                Rendition {
                    group_id: "aud".to_owned(),
                    name: "English".to_owned(),
                    language: Some("en".to_owned()),
                    default: true,
                    autoselect: true,
                    url: Some(Url::parse("https://cdn.example.org/v/audio/en.m3u8").unwrap()),
                },
                Rendition {
                    group_id: "aud".to_owned(),
                    name: "Commentary".to_owned(),
                    language: None,
                    default: false,
                    autoselect: false,
                    url: None,
                },
            ]
        );
        assert!(!master.protected);
    }

    /// C7: any key method but `NONE` marks the playlist protected, wherever the key line is:
    /// before the first segment, before the last only, or after it.
    #[test]
    fn every_key_method_but_none_marks_the_playlist_protected() {
        let key = |line: &str| playlist(&format!("{line}\n#EXTINF:4,\na.ts\n"));
        assert!(!media_of(&key("#EXT-X-KEY:METHOD=NONE")).protected);
        for line in [
            "#EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.example.org/k\"",
            "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://key\",KEYFORMAT=\"com.apple.streamingkeydelivery\"",
            "#EXT-X-KEY:METHOD=SAMPLE-AES-CTR,URI=\"data:text/plain;base64,AAAA\"",
            "#EXT-X-KEY:URI=\"https://keys.example.org/k\",METHOD=SOMETHING-NEW",
            "#EXT-X-KEY:URI=\"https://keys.example.org/k,METHOD=NONE\"",
            "#EXT-X-KEY:METHOD=none",
        ] {
            assert!(media_of(&key(line)).protected, "{line}");
        }
        let last_only =
            playlist("#EXTINF:4,\na.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\nb.ts\n");
        assert!(
            media_of(&last_only).protected,
            "before the last segment only"
        );
        let after = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n\
                     #EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXT-X-ENDLIST\n";
        assert!(media_of(after).protected, "after the last segment");
        let session = MASTER.replace(
            "#EXT-X-MEDIA:TYPE=SUBTITLES",
            "#EXT-X-SESSION-KEY:METHOD=SAMPLE-AES,URI=\"skd://k\"\n#EXT-X-MEDIA:TYPE=SUBTITLES",
        );
        assert!(master_of(&session).protected, "a session key in the master");
    }

    /// C7: a media playlist without `#EXT-X-ENDLIST` has not ended, unless its type says it
    /// cannot change (`VOD`).
    #[test]
    fn a_playlist_without_endlist_is_live_unless_it_is_vod() {
        let open = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n";
        assert!(!media_of(open).ended);
        let event = open.replace("#EXTINF", "#EXT-X-PLAYLIST-TYPE:EVENT\n#EXTINF");
        assert!(!media_of(&event).ended);
        let vod = open.replace("#EXTINF", "#EXT-X-PLAYLIST-TYPE:VOD\n#EXTINF");
        assert!(media_of(&vod).ended);
        let event_ended = format!("{event}#EXT-X-ENDLIST\n");
        assert!(media_of(&event_ended).ended);
    }

    /// C7: a part address over 8,192 bytes is an explicit error; 8,192 is fine.
    #[test]
    fn a_part_address_over_8192_bytes_is_refused() {
        // `https://cdn.example.org/v/` is 26 bytes.
        let named = |length: usize| playlist(&format!("#EXTINF:4,\n{}\n", "a".repeat(length - 26)));
        let fits = media_of(&named(8192));
        assert_eq!(fits.parts[0].url.as_str().len(), 8192);
        let error = refusal(&named(8193));
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "A part's address is longer than 8,192 bytes"
            )
        );
        let long_map = playlist(&format!(
            "#EXT-X-MAP:URI=\"{}\"\n#EXTINF:4,\na.m4s\n",
            "m".repeat(8193 - 26)
        ));
        assert_eq!(
            refusal(&long_map).message,
            "A part's address is longer than 8,192 bytes"
        );
        let long_variant = format!(
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n{}\n",
            "p".repeat(8193 - 26)
        );
        assert_eq!(
            refusal(&long_variant).message,
            "A playlist's address is longer than 8,192 bytes"
        );
    }

    /// Only http and https addresses with a host and no credentials are ever fetched: a
    /// playlist cannot point Sluice at a local file or another scheme.
    #[test]
    fn an_address_sluice_cannot_fetch_is_refused() {
        for address in [
            "file:///C:/Windows/win.ini",
            "ftp://files.example.org/a.ts",
            "data:video/mp2t;base64,AAAA",
            "https://user:secret@cdn.example.org/a.ts",
            "http://[::1/a.ts",
        ] {
            for text in [
                playlist(&format!("#EXTINF:4,\n{address}\n")),
                playlist(&format!(
                    "#EXT-X-MAP:URI=\"{address}\"\n#EXTINF:4,\na.m4s\n"
                )),
                format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\n{address}\n"),
                format!(
                    "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"x\",URI=\"{address}\"\n\
                     #EXT-X-STREAM-INF:BANDWIDTH=1,AUDIO=\"a\"\nv.m3u8\n"
                ),
            ] {
                let error = refusal(&text);
                assert_eq!(
                    (error.code, error.message.as_str()),
                    (
                        ErrorCode::UnsupportedStream,
                        "The playlist has an address Sluice cannot fetch"
                    ),
                    "{text}"
                );
            }
        }
    }

    /// API design, "Output": packed audio is named by the first part's path, in any case and
    /// whatever its query; anything else without a map is MPEG-TS.
    #[test]
    fn packed_audio_is_known_by_the_first_parts_extension() {
        for (name, format) in [
            ("a.aac", PartFormat::Aac),
            ("a.AAC?x=1.ts", PartFormat::Aac),
            ("a.mp3", PartFormat::Mp3),
            ("a.ac3", PartFormat::Ac3),
            ("a.ec3", PartFormat::Eac3),
            ("a.ts", PartFormat::Mpegts),
            ("a", PartFormat::Mpegts),
            ("aac/a.ts", PartFormat::Mpegts),
        ] {
            let media = media_of(&playlist(&format!(
                "#EXTINF:4,\n{name}\n#EXTINF:4,\nb.ts\n"
            )));
            assert_eq!(media.format, format, "{name}");
        }
    }

    #[test]
    fn a_body_that_is_not_a_playlist_is_refused() {
        for body in [
            "<!doctype html><html></html>",
            "",
            "EXTM3U\n#EXTINF:4,\na.ts\n",
        ] {
            let error = refusal(body);
            assert_eq!(
                (error.code, error.message.as_str()),
                (
                    ErrorCode::UnsupportedStream,
                    "The address did not return an HLS playlist"
                ),
                "{body:?}"
            );
        }
    }

    /// Step 10, T10-1: the parser spends hundreds of bytes on every line (1.7 GB for 16 MiB
    /// of the shortest segments), so a playlist of more than 400,000 lines is refused before
    /// the parser sees it, and at once. 400,000 lines fit.
    #[test]
    fn a_playlist_over_400000_lines_is_refused_before_it_is_parsed() {
        let head = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n#EXT-X-ENDLIST\n";
        let fits = format!("{head}{}", "#c\n".repeat(400_000 - 5));
        assert_eq!(fits.matches('\n').count(), 400_000);
        assert_eq!(media_of(&fits).parts.len(), 1);

        let over = format!("{fits}\n");
        let started = std::time::Instant::now();
        let error = refusal(&over);
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "The playlist has more than 400,000 lines"
            )
        );
        assert!(
            started.elapsed() < std::time::Duration::from_millis(500),
            "{:?}",
            started.elapsed()
        );
    }

    /// Step 10, T10-2: the parser drops an `#EXT-X-BYTERANGE` or `#EXT-X-MAP` line it cannot
    /// read without a word. Taken as it is, the segment would be fetched whole, or without its
    /// init section, and the output would be broken, so the playlist is refused. A map after
    /// the last segment, a lower-case tag (not a tag under RFC 8216) and lines the parser reads
    /// change nothing.
    #[test]
    fn a_range_or_init_section_the_parser_drops_is_refused() {
        for line in [
            "#EXT-X-BYTERANGE:-1@0",
            "#EXT-X-BYTERANGE:18446744073709551616@0",
            "#EXT-X-BYTERANGE:abc",
            "#EXT-X-BYTERANGE:",
        ] {
            let error = refusal(&playlist(&format!("#EXTINF:4,\n{line}\na.ts\n")));
            assert_eq!(
                (error.code, error.message.as_str()),
                (
                    ErrorCode::UnsupportedStream,
                    "The playlist has a byte range Sluice cannot read"
                ),
                "{line}"
            );
        }
        for line in [
            "#EXT-X-MAP:URI=\"i.mp4\",BYTERANGE=\"-1@0\"",
            "#EXT-X-MAP:URI=\"i.mp4\",BYTERANGE=\"abc\"",
            "#EXT-X-MAP:BYTERANGE=\"5@0\"",
            "#EXT-X-MAP:",
        ] {
            let error = refusal(&playlist(&format!(
                "{line}\n#EXTINF:4,\na.m4s\n#EXTINF:4,\nb.m4s\n"
            )));
            assert_eq!(
                (error.code, error.message.as_str()),
                (
                    ErrorCode::UnsupportedStream,
                    "The playlist has an init section Sluice cannot read"
                ),
                "{line}"
            );
        }
        // The parser drops a segment whose address is not UTF-8; the count of segments tells.
        let error = parse(
            b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na\xff.ts\n#EXTINF:4,\nb.ts\n\
              #EXT-X-ENDLIST\n",
            &base(),
        )
        .unwrap_err();
        assert_eq!(
            (error.code, error.message.as_str()),
            (
                ErrorCode::UnsupportedStream,
                "The playlist has a line Sluice cannot read"
            )
        );

        let read = media_of(&playlist(concat!(
            "#EXT-X-MAP:URI=\"i.mp4\"\n",
            "#EXTINF:4,\n",
            "#EXT-X-BYTERANGE:5@0\n",
            "a.m4s\n",
            "  #EXTINF:4,\n",
            "#ext-x-byterange:5@5\n",
            "b.m4s\n",
            "#EXT-X-MAP:URI=\"late.mp4\"\n",
        )));
        assert_eq!(
            read.parts,
            vec![
                part("https://cdn.example.org/v/i.mp4", None, true),
                part("https://cdn.example.org/v/a.m4s", Some((0, 4)), false),
                segment("https://cdn.example.org/v/b.m4s"),
            ]
        );
    }
}
