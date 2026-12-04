//! What each request carries and what each answer means (API design, surface F). No I/O.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use url::Url;

/// What a request asked for, as [`classify`] needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asked<'a> {
    /// First byte asked for.
    pub from: u64,
    /// End of the range (exclusive); `None` for the rest of the file.
    pub to: Option<u64>,
    /// True for the opening request of a download with no stored progress, the one that
    /// finds out whether the server supports ranges at all.
    pub first: bool,
    /// What the download's first answer said about the file; empty before there is one.
    pub known: Known<'a>,
}

/// What the first answer said about the file (B6). Every later 206 must agree with it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Known<'a> {
    pub total: Option<u64>,
    pub etag: Option<&'a str>,
    pub last_modified: Option<&'a str>,
    pub content_type: Option<&'a str>,
}

/// [`Known`], owned: what a session keeps of the first answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    pub total: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_type: Option<String>,
}

impl Identity {
    pub fn known(&self) -> Known<'_> {
        Known {
            total: self.total,
            etag: self.etag.as_deref(),
            last_modified: self.last_modified.as_deref(),
            content_type: self.content_type.as_deref(),
        }
    }
}

impl Known<'_> {
    /// True when `answer` describes another file than the first answer did (B6).
    ///
    /// When both carry a strong ETag, the ETags decide alone (N1): they are what `If-Range`
    /// carries, and a server may stamp Last-Modified with the time of each answer. Otherwise a
    /// difference in ETag (compared weakly) or in Last-Modified, where both carry one, means
    /// another file. When no validator can be compared, so does another media type. A value
    /// the answer leaves out proves nothing.
    fn contradicted_by(&self, answer: &Answer<'_>) -> bool {
        let etags = self.etag.zip(answer.etag);
        let tags_differ = etags.is_some_and(|(known, now)| opaque_tag(known) != opaque_tag(now));
        if etags.is_some_and(|(known, now)| is_strong(known.trim()) && is_strong(now.trim())) {
            return tags_differ;
        }
        let dates = self.last_modified.zip(answer.last_modified);
        if etags.is_none() && dates.is_none() {
            return self
                .content_type
                .zip(answer.content_type)
                .is_some_and(|(known, now)| media_type(known) != media_type(now));
        }
        tags_differ || dates.is_some_and(|(known, now)| !same_date(known, now))
    }
}

/// An ETag without its weak marker, for the weak comparison of RFC 9110, section 8.8.3.2.
fn opaque_tag(etag: &str) -> &str {
    let etag = etag.trim();
    etag.strip_prefix("W/").unwrap_or(etag)
}

/// The same instant in any HTTP date form, else the same text.
fn same_date(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    // Two-digit years only need to be read the same way on both sides.
    match (parse_http_date(a, 2000), parse_http_date(b, 2000)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// `type/subtype` in lower case, without parameters.
fn media_type(value: &str) -> String {
    value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// The parts of an answer that decide what happens next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer<'a> {
    pub status: u16,
    pub content_range: Option<&'a str>,
    pub content_length: Option<u64>,
    pub location: Option<&'a str>,
    pub retry_after: Option<&'a str>,
    pub etag: Option<&'a str>,
    pub last_modified: Option<&'a str>,
    pub content_type: Option<&'a str>,
}

/// What an answer means for the transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// A 206 for the bytes `from..to` (exclusive): what was asked, or a shorter piece from the
    /// same start whose rest is asked for next.
    Piece {
        from: u64,
        to: u64,
        total: Option<u64>,
    },
    /// A 200 to the opening request: the server sends the whole file and ignores ranges.
    WholeBody { total: Option<u64> },
    /// The file is no longer the one the stored bytes came from: start again from byte 0.
    Changed,
    /// A 416 with `bytes */0` to the opening request: the file is empty.
    Empty,
    /// The opening request got a range answer that cannot be trusted: download on one
    /// connection without ranges.
    NoRanges,
    /// A redirect to this `Location`, not yet resolved or checked.
    Redirect(String),
    /// Try again, after `after` (from `Retry-After`) or else the back-off. `slow_down` (429
    /// and 503) also holds back new connections to the host until then.
    Retry {
        after: Option<Duration>,
        slow_down: bool,
    },
    /// The download fails with `http_status`.
    Fatal(u16),
}

/// What an answer means to the request loop, which follows redirects and hands retries back
/// to the caller. [`classify`] decides it for files; stream parts have their own rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step<V> {
    /// A redirect to this `Location`, not yet resolved or checked.
    Redirect(String),
    /// Try again, after `after` (from `Retry-After`) or else the back-off. `slow_down` (429
    /// and 503) also holds back new requests until then.
    Retry {
        after: Option<Duration>,
        slow_down: bool,
    },
    /// An answer for the caller to read.
    Answer(V),
}

/// A `Content-Range` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentRange {
    /// `bytes first-last/total`, inclusive; `total` is `None` for `*`.
    Range {
        first: u64,
        last: u64,
        total: Option<u64>,
    },
    /// `bytes */total`, which comes with a 416.
    Unsatisfied { total: u64 },
}

/// The `Range` value for the bytes from `from` up to `to` (exclusive), or to the end.
pub fn range_header(from: u64, to: Option<u64>) -> String {
    match to {
        Some(to) => format!("bytes={from}-{}", to.saturating_sub(1)),
        None => format!("bytes={from}-"),
    }
}

/// The `If-Range` value: a strong ETag, else `Last-Modified`. Never a weak ETag, which a
/// server must not match for ranges.
pub fn if_range(etag: Option<&str>, last_modified: Option<&str>) -> Option<String> {
    etag.filter(|tag| is_strong(tag))
        .or(last_modified.filter(|date| !date.is_empty()))
        .map(str::to_owned)
}

fn is_strong(etag: &str) -> bool {
    etag.len() >= 2 && etag.starts_with('"') && etag.ends_with('"')
}

/// Parses `bytes first-last/total`, `bytes first-last/*` and `bytes */total`. Refuses other
/// units, a `last` before `first` and a range past the total.
pub fn parse_content_range(value: &str) -> Option<ContentRange> {
    let (unit, rest) = value.trim().split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (range, total) = rest.trim_start().split_once('/')?;
    let total = match total {
        "*" => None,
        digits => Some(digits_u64(digits)?),
    };
    if range == "*" {
        return Some(ContentRange::Unsatisfied { total: total? });
    }
    let (first, last) = range.split_once('-')?;
    let (first, last) = (digits_u64(first)?, digits_u64(last)?);
    if last < first || total.is_some_and(|total| last >= total) {
        return None;
    }
    Some(ContentRange::Range { first, last, total })
}

/// `str::parse` accepts a leading `+`; header numbers are digits only.
fn digits_u64(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// What an answer means (API design, surface F, "Answers"). `now` and `retry_cap` read
/// `Retry-After`.
pub fn classify(
    asked: &Asked<'_>,
    answer: &Answer<'_>,
    now: SystemTime,
    retry_cap: Duration,
) -> Verdict {
    let after = || {
        answer
            .retry_after
            .and_then(|value| retry_after(value, now, retry_cap))
    };
    match answer.status {
        200 if asked.first => Verdict::WholeBody {
            total: answer.content_length,
        },
        200 => Verdict::Changed,
        206 => piece(asked, answer),
        301 | 302 | 303 | 307 | 308 => match answer.location {
            Some(location) => Verdict::Redirect(location.to_owned()),
            None => Verdict::Fatal(answer.status),
        },
        416 if asked.first => match answer.content_range.and_then(parse_content_range) {
            Some(ContentRange::Unsatisfied { total: 0 }) => Verdict::Empty,
            _ => Verdict::NoRanges,
        },
        416 => Verdict::Changed,
        408 | 500 | 502 | 504 => Verdict::Retry {
            after: after(),
            slow_down: false,
        },
        429 | 503 => Verdict::Retry {
            after: after(),
            slow_down: true,
        },
        status => Verdict::Fatal(status),
    }
}

/// A 206 counts only when its range starts where asked, ends no later and has a size. On the
/// opening request anything else means ranges cannot be trusted; later, it is retried. A later
/// 206 that contradicts the first answer (another size, validator or type) is a changed file.
fn piece(asked: &Asked<'_>, answer: &Answer<'_>) -> Verdict {
    if !asked.first && asked.known.contradicted_by(answer) {
        return Verdict::Changed;
    }
    let mismatch = if asked.first {
        Verdict::NoRanges
    } else {
        Verdict::Retry {
            after: None,
            slow_down: false,
        }
    };
    let Some(ContentRange::Range { first, last, total }) =
        answer.content_range.and_then(parse_content_range)
    else {
        return mismatch;
    };
    match (asked.known.total, total) {
        (Some(known), Some(total)) if known != total => return Verdict::Changed,
        (None, None) => return mismatch,
        _ => {}
    }
    let Some(to) = last.checked_add(1) else {
        return mismatch;
    };
    if first != asked.from || asked.to.is_some_and(|asked_to| to > asked_to) {
        return mismatch;
    }
    Verdict::Piece {
        from: first,
        to,
        total,
    }
}

/// The wait a `Retry-After` value asks for, in seconds or as an HTTP date, at most `cap`.
/// A date in the past means no wait; an unreadable value gives `None`.
pub fn retry_after(value: &str, now: SystemTime, cap: Duration) -> Option<Duration> {
    let value = value.trim();
    let wait = if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
        Duration::from_secs(value.parse().unwrap_or(u64::MAX))
    } else {
        let now_secs = i64::try_from(now.duration_since(UNIX_EPOCH).ok()?.as_secs()).ok()?;
        let at = parse_http_date(value, year_of(now_secs))?;
        let at = UNIX_EPOCH + Duration::from_secs(u64::try_from(at).unwrap_or(0));
        at.duration_since(now).unwrap_or(Duration::ZERO)
    };
    Some(wait.min(cap))
}

/// Full-jitter back-off: `random` (in [0, 1)) times min(`cap`, `base` · 2^`failures`).
pub fn backoff(failures: u32, base: Duration, cap: Duration, random: f64) -> Duration {
    let ceiling = cap.min(base.saturating_mul(2u32.saturating_pow(failures)));
    let random = if random.is_finite() {
        random.clamp(0.0, 1.0)
    } else {
        0.0
    };
    Duration::try_from_secs_f64(ceiling.as_secs_f64() * random).unwrap_or(ceiling)
}

/// Bytes per request: what `speed_bps` brings in `target`, kept within `min` and `max`.
pub fn piece_size(speed_bps: u64, target: Duration, min: u64, max: u64) -> u64 {
    let wanted = u128::from(speed_bps).saturating_mul(target.as_millis()) / 1000;
    u64::try_from(wanted).unwrap_or(u64::MAX).min(max).max(min)
}

/// The `Referer` for a request to `target` from the page at `referrer`, the way browsers do
/// it by default (strict-origin-when-cross-origin): the whole address without its fragment
/// to the same origin, only the origin to another origin, nothing from https to http.
pub fn referer_for(referrer: &Url, target: &Url) -> Option<String> {
    if !matches!(referrer.scheme(), "http" | "https") {
        return None;
    }
    if referrer.scheme() == "https" && target.scheme() != "https" {
        return None;
    }
    if referrer.origin() == target.origin() {
        let mut full = referrer.clone();
        full.set_fragment(None);
        // Never fails for http and https addresses.
        let _ = full.set_username("");
        let _ = full.set_password(None);
        Some(full.into())
    } else {
        Some(format!("{}/", referrer.origin().ascii_serialization()))
    }
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Seconds since the Unix epoch for an HTTP date (RFC 9110, section 5.6.7): IMF-fixdate, the
/// obsolete RFC 850 form and asctime. A two-digit year lands at most 50 years after
/// `now_year`, as that section requires.
fn parse_http_date(value: &str, now_year: i64) -> Option<i64> {
    let (year, month, day, time) = if let Some((_weekday, rest)) = value.split_once(',') {
        match rest.split_ascii_whitespace().collect::<Vec<_>>().as_slice() {
            [day, month, year, time, "GMT"] => (
                number(year, 4)?,
                month_number(month)?,
                day_number(day)?,
                *time,
            ),
            [date, time, "GMT"] => {
                let mut fields = date.split('-');
                let (Some(day), Some(month), Some(year), None) =
                    (fields.next(), fields.next(), fields.next(), fields.next())
                else {
                    return None;
                };
                let year = full_year(number(year, 2)?, now_year);
                (year, month_number(month)?, day_number(day)?, *time)
            }
            _ => return None,
        }
    } else {
        match value
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .as_slice()
        {
            [_weekday, month, day, time, year] => (
                number(year, 4)?,
                month_number(month)?,
                day_number(day)?,
                *time,
            ),
            _ => return None,
        }
    };
    if day > days_in_month(year, month) {
        return None;
    }
    let mut clock = time.split(':');
    let (Some(hour), Some(minute), Some(second), None) =
        (clock.next(), clock.next(), clock.next(), clock.next())
    else {
        return None;
    };
    let (hour, minute, second) = (number(hour, 2)?, number(minute, 2)?, number(second, 2)?);
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    Some(days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second)
}

/// Exactly `digits` ASCII digits.
fn number(text: &str, digits: usize) -> Option<i64> {
    (text.len() == digits && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// One or two digits, 1 to 31 (asctime pads single digits with a space).
fn day_number(text: &str) -> Option<i64> {
    let day = number(text, 2).or_else(|| number(text, 1))?;
    (1..=31).contains(&day).then_some(day)
}

fn month_number(name: &str) -> Option<i64> {
    let index = MONTHS
        .iter()
        .position(|month| month.eq_ignore_ascii_case(name))?;
    i64::try_from(index + 1).ok()
}

fn full_year(two_digits: i64, now_year: i64) -> i64 {
    let year = now_year - now_year.rem_euclid(100) + two_digits;
    if year > now_year + 50 {
        year - 100
    } else {
        year
    }
}

fn days_in_month(year: i64, month: i64) -> i64 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date (H. Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The calendar year of a Unix time (the year part of H. Hinnant's `civil_from_days`).
fn year_of(unix_secs: i64) -> i64 {
    let days = unix_secs.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let year = year_of_era + era * 400;
    // January and February belong to the next calendar year.
    if month_from_march >= 10 {
        year + 1
    } else {
        year
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use url::Url;

    const MIB: u64 = 1024 * 1024;
    const CAP: Duration = Duration::from_secs(600);

    fn asked(from: u64, to: Option<u64>, first: bool, known_total: Option<u64>) -> Asked<'static> {
        Asked {
            from,
            to,
            first,
            known: Known {
                total: known_total,
                ..Known::default()
            },
        }
    }

    fn answer(status: u16) -> Answer<'static> {
        Answer {
            status,
            content_range: None,
            content_length: None,
            location: None,
            retry_after: None,
            etag: None,
            last_modified: None,
            content_type: None,
        }
    }

    fn opening() -> Asked<'static> {
        asked(0, Some(1024), true, None)
    }

    fn later() -> Asked<'static> {
        asked(1024, Some(2048), false, Some(4096))
    }

    /// [`later`] after a first answer that said `known` (with its size of 4096).
    fn later_of(known: Known<'static>) -> Asked<'static> {
        Asked {
            known: Known {
                total: Some(4096),
                ..known
            },
            ..later()
        }
    }

    /// The 206 that [`later`] asks for.
    fn later_piece() -> Answer<'static> {
        Answer {
            content_range: Some("bytes 1024-2047/4096"),
            ..answer(206)
        }
    }

    const ACCEPTED: Verdict = Verdict::Piece {
        from: 1024,
        to: 2048,
        total: Some(4096),
    };

    #[test]
    fn a_later_206_with_another_validator_is_a_changed_file() {
        let now = SystemTime::now();
        let strong = later_of(Known {
            etag: Some("\"v1\""),
            ..Known::default()
        });
        let same = Answer {
            etag: Some("\"v1\""),
            ..later_piece()
        };
        assert_eq!(classify(&strong, &same, now, CAP), ACCEPTED);
        let other = Answer {
            etag: Some("\"v2\""),
            ..later_piece()
        };
        assert_eq!(classify(&strong, &other, now, CAP), Verdict::Changed);
        // Weak comparison: the weak form of the same tag is the same file.
        let weakened = Answer {
            etag: Some("W/\"v1\""),
            ..later_piece()
        };
        assert_eq!(classify(&strong, &weakened, now, CAP), ACCEPTED);
        // A weak ETag alone, which If-Range cannot carry, still tells a new file.
        let weak = later_of(Known {
            etag: Some("W/\"a1\""),
            ..Known::default()
        });
        let replaced = Answer {
            etag: Some("W/\"b2\""),
            ..later_piece()
        };
        assert_eq!(classify(&weak, &replaced, now, CAP), Verdict::Changed);
        // An answer without an ETag cannot be compared on it.
        assert_eq!(classify(&strong, &later_piece(), now, CAP), ACCEPTED);

        let dated = later_of(Known {
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            ..Known::default()
        });
        let same_instant = Answer {
            last_modified: Some("Wednesday, 21-Oct-15 07:28:00 GMT"),
            ..later_piece()
        };
        assert_eq!(classify(&dated, &same_instant, now, CAP), ACCEPTED);
        let newer = Answer {
            last_modified: Some("Thu, 22 Oct 2015 07:28:00 GMT"),
            ..later_piece()
        };
        assert_eq!(classify(&dated, &newer, now, CAP), Verdict::Changed);

        // The opening request has nothing to compare with.
        let first = Answer {
            content_range: Some("bytes 0-1023/4096"),
            etag: Some("\"v9\""),
            ..answer(206)
        };
        assert!(matches!(
            classify(&opening(), &first, now, CAP),
            Verdict::Piece { .. }
        ));
    }

    /// N1: two strong ETags decide alone. A server may stamp Last-Modified with the time of
    /// each answer, and the same strong ETag is still the same file.
    #[test]
    fn two_strong_etags_decide_without_the_date() {
        let now = SystemTime::now();
        let known = later_of(Known {
            etag: Some("\"v1\""),
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            ..Known::default()
        });
        let restamped = Answer {
            etag: Some("\"v1\""),
            last_modified: Some("Thu, 22 Oct 2015 07:28:00 GMT"),
            ..later_piece()
        };
        assert_eq!(
            classify(&known, &restamped, now, CAP),
            ACCEPTED,
            "the same strong ETag with another date"
        );
        let replaced = Answer {
            etag: Some("\"v2\""),
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT"),
            ..later_piece()
        };
        assert_eq!(
            classify(&known, &replaced, now, CAP),
            Verdict::Changed,
            "another strong ETag with the same date"
        );
        // A weak ETag on either side does not prove the same bytes, so the date still counts.
        let weakened = Answer {
            etag: Some("W/\"v1\""),
            last_modified: Some("Thu, 22 Oct 2015 07:28:00 GMT"),
            ..later_piece()
        };
        assert_eq!(
            classify(&known, &weakened, now, CAP),
            Verdict::Changed,
            "a weak ETag with another date"
        );
    }

    #[test]
    fn without_validators_the_media_type_decides() {
        let now = SystemTime::now();
        let typed = later_of(Known {
            content_type: Some("application/zip"),
            ..Known::default()
        });
        let html = Answer {
            content_type: Some("text/html; charset=utf-8"),
            ..later_piece()
        };
        assert_eq!(classify(&typed, &html, now, CAP), Verdict::Changed);
        let same = Answer {
            content_type: Some("Application/ZIP; name=a.zip"),
            ..later_piece()
        };
        assert_eq!(classify(&typed, &same, now, CAP), ACCEPTED);
        assert_eq!(
            classify(&typed, &later_piece(), now, CAP),
            ACCEPTED,
            "no type to compare"
        );
        // With a validator to compare, the media type is not consulted.
        let validated = later_of(Known {
            etag: Some("\"v1\""),
            content_type: Some("application/zip"),
            ..Known::default()
        });
        let retyped = Answer {
            etag: Some("\"v1\""),
            content_type: Some("application/x-zip-compressed"),
            ..later_piece()
        };
        assert_eq!(classify(&validated, &retyped, now, CAP), ACCEPTED);
    }

    #[test]
    fn ranges_are_bounded_and_inclusive() {
        assert_eq!(range_header(0, Some(MIB)), "bytes=0-1048575");
        assert_eq!(range_header(500, Some(501)), "bytes=500-500");
        assert_eq!(range_header(7, None), "bytes=7-");
    }

    #[test]
    fn if_range_uses_a_strong_etag_else_last_modified() {
        let date = "Wed, 21 Oct 2015 07:28:00 GMT";
        assert_eq!(
            if_range(Some("\"v1\""), Some(date)).as_deref(),
            Some("\"v1\"")
        );
        assert_eq!(
            if_range(Some("W/\"v1\""), Some(date)).as_deref(),
            Some(date),
            "never a weak ETag"
        );
        assert_eq!(if_range(Some("W/\"v1\""), None), None);
        assert_eq!(if_range(None, None), None);
    }

    #[test]
    fn content_ranges_parse() {
        assert_eq!(
            parse_content_range("bytes 0-499/1234"),
            Some(ContentRange::Range {
                first: 0,
                last: 499,
                total: Some(1234)
            })
        );
        assert_eq!(
            parse_content_range("bytes 500-999/*"),
            Some(ContentRange::Range {
                first: 500,
                last: 999,
                total: None
            })
        );
        assert_eq!(
            parse_content_range("bytes */0"),
            Some(ContentRange::Unsatisfied { total: 0 })
        );
        for bad in [
            "bytes 5-4/10",
            "bytes 0-9/5",
            "items 0-1/2",
            "bytes x-1/2",
            "bytes +0-1/2",
            "bytes 0-1",
        ] {
            assert_eq!(parse_content_range(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_matching_206_is_a_piece() {
        let now = SystemTime::now();
        let full = Answer {
            content_range: Some("bytes 0-1023/4096"),
            ..answer(206)
        };
        assert_eq!(
            classify(&opening(), &full, now, CAP),
            Verdict::Piece {
                from: 0,
                to: 1024,
                total: Some(4096)
            }
        );
        // A shorter piece than asked is fine: the rest is asked for next.
        let short = Answer {
            content_range: Some("bytes 0-511/4096"),
            ..answer(206)
        };
        assert_eq!(
            classify(&opening(), &short, now, CAP),
            Verdict::Piece {
                from: 0,
                to: 512,
                total: Some(4096)
            }
        );
        // A later answer may leave the size out; the recorded one holds.
        let no_size = Answer {
            content_range: Some("bytes 1024-2047/*"),
            ..answer(206)
        };
        assert_eq!(
            classify(&later(), &no_size, now, CAP),
            Verdict::Piece {
                from: 1024,
                to: 2048,
                total: None
            }
        );
    }

    #[test]
    fn a_mismatched_206_is_refused() {
        let now = SystemTime::now();
        for wrong in ["bytes 1-1024/4096", "bytes 0-2047/4096", "bytes 0-1023/*"] {
            let lying = Answer {
                content_range: Some(wrong),
                ..answer(206)
            };
            assert_eq!(
                classify(&opening(), &lying, now, CAP),
                Verdict::NoRanges,
                "{wrong}"
            );
        }
        assert_eq!(
            classify(&opening(), &answer(206), now, CAP),
            Verdict::NoRanges,
            "no Content-Range at all"
        );
        let other_total = Answer {
            content_range: Some("bytes 1024-2047/8192"),
            ..answer(206)
        };
        assert_eq!(classify(&later(), &other_total, now, CAP), Verdict::Changed);
        let wrong_start = Answer {
            content_range: Some("bytes 0-1023/4096"),
            ..answer(206)
        };
        assert_eq!(
            classify(&later(), &wrong_start, now, CAP),
            Verdict::Retry {
                after: None,
                slow_down: false
            },
            "a later glitch is retried and keeps the progress"
        );
    }

    #[test]
    fn a_200_means_no_ranges_or_a_changed_file() {
        let now = SystemTime::now();
        let whole = Answer {
            content_length: Some(4096),
            ..answer(200)
        };
        assert_eq!(
            classify(&opening(), &whole, now, CAP),
            Verdict::WholeBody { total: Some(4096) }
        );
        assert_eq!(classify(&later(), &whole, now, CAP), Verdict::Changed);
    }

    #[test]
    fn statuses_are_retried_or_fatal() {
        let now = SystemTime::now();
        for status in [408, 500, 502, 504] {
            assert_eq!(
                classify(&later(), &answer(status), now, CAP),
                Verdict::Retry {
                    after: None,
                    slow_down: false
                },
                "{status}"
            );
        }
        for status in [429, 503] {
            assert_eq!(
                classify(&later(), &answer(status), now, CAP),
                Verdict::Retry {
                    after: None,
                    slow_down: true
                },
                "{status}"
            );
        }
        for status in [204, 300, 304, 400, 401, 403, 404, 410, 501, 505] {
            assert_eq!(
                classify(&later(), &answer(status), now, CAP),
                Verdict::Fatal(status),
                "{status}"
            );
        }
        let moved = Answer {
            location: Some("/elsewhere"),
            ..answer(302)
        };
        assert_eq!(
            classify(&later(), &moved, now, CAP),
            Verdict::Redirect("/elsewhere".into())
        );
        assert_eq!(
            classify(&later(), &answer(301), now, CAP),
            Verdict::Fatal(301),
            "a redirect without Location"
        );
    }

    #[test]
    fn a_416_means_empty_no_ranges_or_changed() {
        let now = SystemTime::now();
        let empty = Answer {
            content_range: Some("bytes */0"),
            ..answer(416)
        };
        assert_eq!(classify(&opening(), &empty, now, CAP), Verdict::Empty);
        let odd = Answer {
            content_range: Some("bytes */5000"),
            ..answer(416)
        };
        assert_eq!(classify(&opening(), &odd, now, CAP), Verdict::NoRanges);
        assert_eq!(classify(&later(), &answer(416), now, CAP), Verdict::Changed);
    }

    #[test]
    fn retry_after_is_seconds_or_a_date_and_capped() {
        // Wed, 21 Oct 2015 07:28:00 GMT
        let now = UNIX_EPOCH + Duration::from_secs(1_445_412_480);
        let two_minutes = Some(Duration::from_secs(120));
        assert_eq!(retry_after("120", now, CAP), two_minutes);
        assert_eq!(
            retry_after("Wed, 21 Oct 2015 07:30:00 GMT", now, CAP),
            two_minutes
        );
        assert_eq!(
            retry_after("Wednesday, 21-Oct-15 07:30:00 GMT", now, CAP),
            two_minutes
        );
        assert_eq!(
            retry_after("Wed Oct 21 07:30:00 2015", now, CAP),
            two_minutes
        );
        assert_eq!(
            retry_after("Wed, 21 Oct 2015 07:00:00 GMT", now, CAP),
            Some(Duration::ZERO),
            "a date in the past"
        );
        assert_eq!(retry_after("86400", now, CAP), Some(CAP));
        for unreadable in [
            "soon",
            "Wed, 31 Feb 2015 07:30:00 GMT",
            "Wed, 21 Oct 2015 25:00:00 GMT",
        ] {
            assert_eq!(retry_after(unreadable, now, CAP), None, "{unreadable}");
        }
        let busy = Answer {
            retry_after: Some("1"),
            ..answer(503)
        };
        assert_eq!(
            classify(&later(), &busy, now, CAP),
            Verdict::Retry {
                after: Some(Duration::from_secs(1)),
                slow_down: true
            }
        );
    }

    #[test]
    fn two_digit_years_stay_within_50_years_ahead() {
        assert_eq!(full_year(15, 2026), 2015);
        assert_eq!(full_year(70, 2026), 2070);
        assert_eq!(full_year(99, 2026), 1999);
        assert_eq!(year_of(1_445_412_480), 2015);
        assert_eq!(year_of(0), 1970);
        assert_eq!(
            year_of(1_420_070_399),
            2014,
            "one second before 2015 is still 2014"
        );
    }

    #[test]
    fn backoff_has_full_jitter_within_its_cap() {
        let base = Duration::from_secs(1);
        let cap = Duration::from_secs(60);
        for failures in 0..64 {
            let ceiling = cap.min(base.saturating_mul(2u32.saturating_pow(failures)));
            for random in [0.0, 0.25, 0.5, 0.999] {
                let wait = backoff(failures, base, cap, random);
                assert!(wait <= ceiling, "{failures} {random}: {wait:?}");
            }
        }
        assert_eq!(backoff(0, base, cap, 0.0), Duration::ZERO);
        assert_eq!(backoff(3, base, cap, 0.5), Duration::from_secs(4));
        assert_eq!(backoff(30, base, cap, 0.5), Duration::from_secs(30));
    }

    #[test]
    fn pieces_follow_speed_within_bounds() {
        let target = Duration::from_secs(2);
        assert_eq!(piece_size(0, target, MIB, 32 * MIB), MIB);
        assert_eq!(piece_size(4 * MIB, target, MIB, 32 * MIB), 8 * MIB);
        assert_eq!(piece_size(100 * MIB, target, MIB, 32 * MIB), 32 * MIB);
    }

    #[test]
    fn the_referer_follows_the_browser_default_policy() {
        let referrer = Url::parse("https://example.org/downloads/page?x=1#top").unwrap();
        let same = Url::parse("https://example.org/files/a.zip").unwrap();
        let other = Url::parse("https://cdn.example.net/a.zip").unwrap();
        let plain = Url::parse("http://example.org/a.zip").unwrap();
        assert_eq!(
            referer_for(&referrer, &same).as_deref(),
            Some("https://example.org/downloads/page?x=1")
        );
        assert_eq!(
            referer_for(&referrer, &other).as_deref(),
            Some("https://example.org/")
        );
        assert_eq!(
            referer_for(&referrer, &plain),
            None,
            "never from https to http"
        );
        let from_http = Url::parse("http://example.org/p").unwrap();
        assert_eq!(
            referer_for(&from_http, &same).as_deref(),
            Some("http://example.org/")
        );
        let with_login = Url::parse("https://user:secret@example.org/p").unwrap();
        assert_eq!(
            referer_for(&with_login, &same).as_deref(),
            Some("https://example.org/p"),
            "credentials never leave"
        );
    }

    #[test]
    fn numbers_at_the_u64_limit_never_overflow() {
        let max = u64::MAX;
        assert_eq!(
            parse_content_range(&format!("bytes 0-{}/{max}", max - 1)),
            Some(ContentRange::Range {
                first: 0,
                last: max - 1,
                total: Some(max)
            })
        );
        for overflowing in [
            "bytes 0-18446744073709551616/*",
            "bytes 0-1/18446744073709551616",
            "bytes */18446744073709551616",
        ] {
            assert_eq!(parse_content_range(overflowing), None, "{overflowing}");
        }
        // A range that ends on the last byte a u64 can number has no end offset to give.
        let at_the_limit = Answer {
            content_range: Some("bytes 0-18446744073709551615/*"),
            ..answer(206)
        };
        assert_eq!(
            classify(
                &asked(0, None, false, Some(4096)),
                &at_the_limit,
                SystemTime::now(),
                CAP
            ),
            Verdict::Retry {
                after: None,
                slow_down: false
            }
        );
    }
}
