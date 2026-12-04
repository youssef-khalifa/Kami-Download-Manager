//! Windows-safe file names: sanitising hints, naming from addresses, avoiding clashes.

use std::path::Path;

use percent_encoding::percent_decode_str;
use url::Url;

use crate::error::EngineError;
use crate::model::PART_EXTENSION;

/// Longest name Sluice creates, in UTF-16 code units (what NTFS counts), leaving room for
/// " (9999)" and ".sluice-part" within its limit of 255 (R4).
pub const MAX_NAME_UNITS: usize = 200;
const MAX_EXTENSION_UNITS: usize = 16;
const MAX_SUFFIX: u32 = 9999;
pub const FALLBACK_NAME: &str = "download";
/// The base of a stream's name when nothing else names it.
const STREAM_BASE: &str = "stream";

/// Device names Windows reserves, whatever the extension.
const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
    "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6",
    "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
];

/// Makes `raw` a single safe file name, or `None` when nothing usable is left.
///
/// Keeps only the last path component, replaces characters Windows forbids, control
/// characters and [hidden characters](is_hidden) with `_`, trims leading spaces and trailing
/// dots and spaces, prefixes reserved device names with `_`, and shortens long names while
/// keeping a short extension.
pub fn sanitize(raw: &str) -> Option<String> {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let replaced: String = last
        .chars()
        .map(|c| {
            if c.is_control()
                || is_hidden(c)
                || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let mut name = replaced
        .trim_start_matches(' ')
        .trim_end_matches(['.', ' '])
        .to_owned();
    if name.is_empty() || name.chars().all(|c| c == '_' || c == '.') {
        return None;
    }
    if is_reserved(&name) {
        name.insert(0, '_');
    }
    Some(shorten(name))
}

/// Characters Windows accepts in a name but that make it look like something else: the
/// Unicode format characters (General_Category Cf, Unicode 16: bidirectional controls such as
/// U+202E, which shows `invoice<U+202E>fdp.exe` as "invoiceexe.pdf", zero-width characters,
/// tags), the line and paragraph separators, and noncharacters.
fn is_hidden(c: char) -> bool {
    let code = u32::from(c);
    let format_or_separator = matches!(
        code,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x2028..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    );
    let noncharacter = (0xFDD0..=0xFDEF).contains(&code) || (code & 0xFFFE) == 0xFFFE;
    format_or_separator || noncharacter
}

fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    RESERVED
        .iter()
        .any(|reserved| reserved.to_uppercase() == stem.to_uppercase())
}

fn shorten(name: String) -> String {
    if utf16_units(&name) <= MAX_NAME_UNITS {
        return name;
    }
    let (stem, extension) = split_extension(&name);
    match extension {
        Some(ext) if utf16_units(ext) <= MAX_EXTENSION_UNITS => {
            let keep = MAX_NAME_UNITS - utf16_units(ext) - 1;
            format!(
                "{}.{ext}",
                take_utf16_units(stem, keep).trim_end_matches(['.', ' '])
            )
        }
        _ => take_utf16_units(&name, MAX_NAME_UNITS)
            .trim_end_matches(['.', ' '])
            .to_owned(),
    }
}

pub(crate) fn utf16_units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The longest prefix of whole characters that fits in `max` UTF-16 units.
pub(crate) fn take_utf16_units(text: &str, max: usize) -> &str {
    let mut used = 0;
    let mut end = 0;
    for (index, c) in text.char_indices() {
        used += c.len_utf16();
        if used > max {
            break;
        }
        end = index + c.len_utf8();
    }
    &text[..end]
}

/// `("archive.tar", Some("gz"))` for `archive.tar.gz`; no extension for `.profile` or `name.`.
pub fn split_extension(name: &str) -> (&str, Option<&str>) {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, Some(ext)),
        _ => (name, None),
    }
}

/// Name taken from the last non-empty path segment, percent-decoded.
pub fn name_from_url(url: &Url) -> Option<String> {
    let segment = url
        .path_segments()?
        .rev()
        .find(|segment| !segment.is_empty())?;
    sanitize(&percent_decode_str(segment).decode_utf8_lossy())
}

/// The hint if usable, else the name in the address, else [`FALLBACK_NAME`].
pub fn choose_name(hint: Option<&str>, url: &Url) -> String {
    hint.and_then(sanitize)
        .or_else(|| name_from_url(url))
        .unwrap_or_else(|| FALLBACK_NAME.to_owned())
}

/// The name of a stream until its first start (API design, "Name"): the hint if usable,
/// else `<base>.mp4`, where the base is the title (a slash in it is not a folder), else the
/// address's last segment without its extension, else `stream`.
pub fn choose_stream_name(hint: Option<&str>, title: Option<&str>, url: &Url) -> String {
    if let Some(name) = hint.and_then(sanitize) {
        return name;
    }
    let base = title
        .and_then(|title| sanitize(&title.replace(['/', '\\'], "_")))
        .or_else(|| name_from_url(url).and_then(|name| sanitize(split_extension(&name).0)))
        .unwrap_or_else(|| STREAM_BASE.to_owned());
    sanitize(&format!("{base}.mp4")).unwrap_or_else(|| format!("{STREAM_BASE}.mp4"))
}

/// First of `name`, `stem (1).ext`, `stem (2).ext`, ... that exists neither as a file nor as a
/// partial file in `dir` and is not `taken` by an unfinished download. `None` after 9999 tries.
pub fn unique_name<E>(
    dir: &Path,
    name: &str,
    mut taken: impl FnMut(&str) -> Result<bool, E>,
) -> Result<Option<String>, E> {
    let (stem, extension) = split_extension(name);
    for n in 0..=MAX_SUFFIX {
        let candidate = match (n, extension) {
            (0, _) => name.to_owned(),
            (n, Some(ext)) => format!("{stem} ({n}).{ext}"),
            (n, None) => format!("{stem} ({n})"),
        };
        let on_disk = dir.join(&candidate).exists()
            || dir.join(format!("{candidate}.{PART_EXTENSION}")).exists();
        if !on_disk && !taken(&candidate)? {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

/// How many times [`store_free_name`] picks again after losing a name to an add.
const NAME_TRIES: usize = 5;

/// Picks the first free name (`pick`, usually [`unique_name`]) and stores it (`store`). An add
/// can take that name between the two (the store then says `TargetInUse`); the next free name
/// is then picked, a few times (database design, Q17). `Ok(None)` when no name is free.
pub(crate) fn store_free_name<T>(
    mut pick: impl FnMut() -> Result<Option<String>, EngineError>,
    mut store: impl FnMut(&str) -> Result<T, EngineError>,
) -> Result<Option<T>, EngineError> {
    let mut lost = None;
    for _ in 0..NAME_TRIES {
        let Some(name) = pick()? else {
            return Ok(None);
        };
        match store(&name) {
            Err(EngineError::TargetInUse(path)) => lost = Some(path),
            stored => return stored.map(Some),
        }
    }
    Err(EngineError::TargetInUse(lost.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::convert::Infallible;
    use std::path::PathBuf;

    /// R8-5: a name an add took between the check and the update gives way to the next one.
    #[test]
    fn a_name_taken_meanwhile_gives_way_to_the_next_free_one() {
        let taken = RefCell::new(vec!["a.bin".to_owned()]);
        let pick = || Ok(Some(format!("a ({}).bin", taken.borrow().len())));
        let mut raced = false;
        let stored = store_free_name(pick, |name| {
            if !std::mem::replace(&mut raced, true) {
                // An add stores this name first.
                taken.borrow_mut().push(name.to_owned());
                return Err(EngineError::TargetInUse(PathBuf::from(name)));
            }
            Ok(name.to_owned())
        })
        .unwrap();
        assert_eq!(stored.as_deref(), Some("a (2).bin"));

        // Every try lost: the clash is reported, after a bounded number of tries.
        let mut tries = 0;
        let lost = store_free_name(
            || Ok(Some("b.bin".to_owned())),
            |name| -> Result<(), EngineError> {
                tries += 1;
                Err(EngineError::TargetInUse(PathBuf::from(name)))
            },
        );
        assert!(matches!(lost, Err(EngineError::TargetInUse(_))), "{lost:?}");
        assert_eq!(tries, NAME_TRIES);

        // Other errors are not retried.
        let mut calls = 0;
        let broken = store_free_name(
            || Ok(Some("c.bin".to_owned())),
            |_| -> Result<(), EngineError> {
                calls += 1;
                Err(EngineError::Inconsistent("broken".into()))
            },
        );
        assert!(matches!(broken, Err(EngineError::Inconsistent(_))));
        assert_eq!(calls, 1);
        assert_eq!(store_free_name(|| Ok(None), |_| Ok(())).unwrap(), None);
    }

    #[test]
    fn forbidden_characters_are_replaced() {
        assert_eq!(sanitize("re:port?.pdf").as_deref(), Some("re_port_.pdf"));
        assert_eq!(
            sanitize("a<b>c|d*e\"f.txt").as_deref(),
            Some("a_b_c_d_e_f.txt")
        );
        assert_eq!(sanitize("tab\there.txt").as_deref(), Some("tab_here.txt"));
    }

    #[test]
    fn only_the_last_component_survives() {
        assert_eq!(
            sanitize(r"..\..\Windows\evil.exe").as_deref(),
            Some("evil.exe")
        );
        assert_eq!(sanitize("dir/sub/file.zip").as_deref(), Some("file.zip"));
        assert_eq!(sanitize("..").as_deref(), None);
        assert_eq!(sanitize("???").as_deref(), None);
        assert_eq!(sanitize("   ").as_deref(), None);
    }

    #[test]
    fn hidden_and_reordering_characters_are_replaced() {
        // U+202E would show "invoice<U+202E>fdp.exe" as "invoiceexe.pdf".
        assert_eq!(
            sanitize("invoice\u{202E}fdp.exe").as_deref(),
            Some("invoice_fdp.exe")
        );
        for hidden in [
            '\u{00AD}',
            '\u{061C}',
            '\u{180E}',
            '\u{200B}',
            '\u{200D}',
            '\u{200F}',
            '\u{2028}',
            '\u{2029}',
            '\u{2066}',
            '\u{2069}',
            '\u{FEFF}',
            '\u{FFFE}',
            '\u{FDD0}',
            '\u{E0041}',
            '\u{1FFFF}',
        ] {
            let name = format!("a{hidden}b.txt");
            let code = u32::from(hidden);
            assert_eq!(sanitize(&name).as_deref(), Some("a_b.txt"), "U+{code:04X}");
        }
    }

    #[test]
    fn letters_of_every_script_are_kept() {
        for name in ["تقرير 2.pdf", "報告書.pdf", "Résumé 📦.zip", "प्रतिवेदन.txt"]
        {
            assert_eq!(sanitize(name).as_deref(), Some(name));
        }
    }

    #[test]
    fn hidden_characters_in_addresses_are_replaced_too() {
        let url = Url::parse("https://example.org/invoice%E2%80%AEfdp.exe").unwrap();
        assert_eq!(name_from_url(&url).as_deref(), Some("invoice_fdp.exe"));
    }

    #[test]
    fn trailing_dots_and_spaces_go() {
        assert_eq!(sanitize("  name.zip. . ").as_deref(), Some("name.zip"));
    }

    #[test]
    fn reserved_device_names_are_prefixed() {
        assert_eq!(sanitize("CON").as_deref(), Some("_CON"));
        assert_eq!(sanitize("nul.txt").as_deref(), Some("_nul.txt"));
        assert_eq!(sanitize("com1.tar.gz").as_deref(), Some("_com1.tar.gz"));
        assert_eq!(sanitize("console.txt").as_deref(), Some("console.txt"));
    }

    #[test]
    fn long_names_keep_their_extension() {
        let long = format!("{}.iso", "x".repeat(300));
        let short = sanitize(&long).unwrap();
        assert_eq!(units(&short), MAX_NAME_UNITS);
        assert!(short.ends_with(".iso"));
    }

    fn units(text: &str) -> usize {
        text.encode_utf16().count()
    }

    #[test]
    fn length_limits_count_utf16_units() {
        let emoji = "\u{1F600}"; // two UTF-16 units, as NTFS counts
        let with_extension = sanitize(&format!("{}.txt", emoji.repeat(200))).unwrap();
        assert_eq!(with_extension, format!("{}.txt", emoji.repeat(98)));
        assert_eq!(units(&with_extension), MAX_NAME_UNITS);

        let no_extension = sanitize(&format!("a{}", emoji.repeat(200))).unwrap();
        assert_eq!(
            no_extension,
            format!("a{}", emoji.repeat(99)),
            "the 100th emoji is not split"
        );
        assert_eq!(units(&no_extension), 199);

        // A 16-unit extension is kept; a longer one counts as part of the name.
        let short_ext = sanitize(&format!("{}.{}", "x".repeat(300), emoji.repeat(8))).unwrap();
        assert!(short_ext.ends_with(&format!(".{}", emoji.repeat(8))));
        assert_eq!(units(&short_ext), MAX_NAME_UNITS);
        let long_ext = sanitize(&format!("{}.{}", "x".repeat(300), emoji.repeat(9))).unwrap();
        assert_eq!(long_ext, "x".repeat(200));
    }

    #[test]
    fn names_from_addresses() {
        let url = Url::parse("https://example.org/files/My%20Tool%202.1.zip?token=abc").unwrap();
        assert_eq!(name_from_url(&url).as_deref(), Some("My Tool 2.1.zip"));
        let dir = Url::parse("https://example.org/files/").unwrap();
        assert_eq!(name_from_url(&dir).as_deref(), Some("files"));
        let root = Url::parse("https://example.org/").unwrap();
        assert_eq!(choose_name(None, &root), FALLBACK_NAME);
        assert_eq!(choose_name(Some("hint.bin"), &url), "hint.bin");
        assert_eq!(choose_name(Some("..."), &url), "My Tool 2.1.zip");
    }

    #[test]
    fn clashes_get_numbered() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("setup.exe"), b"x").unwrap();
        std::fs::write(dir.path().join("setup (1).exe.sluice-part"), b"x").unwrap();
        let name = unique_name(dir.path(), "setup.exe", |_| Ok::<_, Infallible>(false)).unwrap();
        assert_eq!(name.as_deref(), Some("setup (2).exe"));
        let taken =
            unique_name(dir.path(), "notes", |c| Ok::<_, Infallible>(c == "notes")).unwrap();
        assert_eq!(taken.as_deref(), Some("notes (1)"));
    }
}
