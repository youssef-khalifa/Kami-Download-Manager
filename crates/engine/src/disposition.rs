//! The file name a server suggests (plan B12, R4): `Content-Disposition` (`filename*` per
//! RFC 8187 first, then `filename`), else the last path segment of the final address.

use url::Url;

use crate::filename::{name_from_url, sanitize};

/// The name a server gives the file, sanitised: from `Content-Disposition` when it holds a
/// usable one, else from the last path segment of the final address. `None` when the name is
/// locked (a person or the browser chose it) or nothing usable is left.
pub fn server_name(
    locked: bool,
    content_disposition: Option<&str>,
    final_url: &Url,
) -> Option<String> {
    if locked {
        return None;
    }
    content_disposition
        .and_then(file_name)
        .and_then(|name| sanitize(&name))
        .or_else(|| name_from_url(final_url))
}

/// The name a `Content-Disposition` value suggests, not yet sanitised: `filename*` (RFC 8187,
/// UTF-8 or ISO-8859-1) when it decodes, else `filename`. `None` when neither gives a name.
pub fn file_name(header: &str) -> Option<String> {
    // The disposition type comes first; a value that starts with a parameter has none.
    let (kind, rest) = header.split_once(';').unwrap_or((header, ""));
    let params = if kind.contains('=') { header } else { rest };
    let mut extended = None;
    let mut plain = None;
    for (name, value) in parameters(params) {
        if name.eq_ignore_ascii_case("filename*") {
            if extended.is_none() {
                extended = decode_ext_value(&value).filter(|name| !name.is_empty());
            }
        } else if name.eq_ignore_ascii_case("filename") && plain.is_none() {
            plain = Some(value).filter(|name| !name.is_empty());
        }
    }
    extended.or(plain)
}

/// The `name=value` pairs of a parameter list, quoted values unescaped. Stops at a quoted
/// string that never ends.
fn parameters(text: &str) -> Vec<(&str, String)> {
    let mut found = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches([' ', '\t', ';']);
        if rest.is_empty() {
            break;
        }
        let name_end = rest.find(['=', ';']).unwrap_or(rest.len());
        let name = rest[..name_end].trim();
        rest = &rest[name_end..];
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start_matches([' ', '\t']);
        let (value, tail) = if let Some(quoted) = value.strip_prefix('"') {
            match unquote(quoted) {
                Some(found) => found,
                None => break,
            }
        } else {
            let end = value.find(';').unwrap_or(value.len());
            (value[..end].trim_end().to_owned(), &value[end..])
        };
        found.push((name, value));
        // Whatever follows a value up to the next `;` is not part of it.
        rest = tail.find(';').map_or("", |index| &tail[index..]);
    }
    found
}

/// The content of a quoted string whose opening quote is already gone, and the text after
/// its closing quote.
fn unquote(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut chars = text.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((value, &text[index + 1..])),
            '\\' => value.push(chars.next()?.1),
            c => value.push(c),
        }
    }
    None
}

/// `charset'language'percent-encoded` (RFC 8187), for UTF-8 and ISO-8859-1.
fn decode_ext_value(value: &str) -> Option<String> {
    let (charset, rest) = value.split_once('\'')?;
    let (_language, encoded) = rest.split_once('\'')?;
    if !encoded.is_ascii() {
        return None;
    }
    let bytes = percent_decode_strict(encoded)?;
    if charset.eq_ignore_ascii_case("utf-8") {
        String::from_utf8(bytes).ok()
    } else if charset.eq_ignore_ascii_case("iso-8859-1") {
        Some(bytes.into_iter().map(char::from).collect())
    } else {
        None
    }
}

/// Percent-decoding that refuses a `%` without two hex digits after it.
fn percent_decode_strict(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'%' {
            let high = hex_value(*bytes.get(index + 1)?)?;
            let low = hex_value(*bytes.get(index + 2)?)?;
            decoded.push(high << 4 | low);
            index += 3;
        } else {
            decoded.push(byte);
            index += 1;
        }
    }
    Some(decoded)
}

fn hex_value(digit: u8) -> Option<u8> {
    char::from(digit)
        .to_digit(16)
        .and_then(|value| u8::try_from(value).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    #[test]
    fn rfc_6266_examples_parse() {
        assert_eq!(
            file_name("Attachment; filename=example.html").as_deref(),
            Some("example.html")
        );
        assert_eq!(
            file_name("INLINE; FILENAME= \"an example.html\"").as_deref(),
            Some("an example.html")
        );
        assert_eq!(
            file_name("attachment; filename*= UTF-8''%e2%82%ac%20rates").as_deref(),
            Some("€ rates")
        );
        assert_eq!(
            file_name("attachment; filename=\"EURO rates\"; filename*=utf-8''%e2%82%ac%20rates")
                .as_deref(),
            Some("€ rates")
        );
    }

    #[test]
    fn the_extended_name_wins_in_either_order() {
        assert_eq!(
            file_name("attachment; filename*=UTF-8''r%C3%A9sum%C3%A9.pdf; filename=\"resume.pdf\"")
                .as_deref(),
            Some("résumé.pdf")
        );
        assert_eq!(
            file_name("attachment; filename*=ISO-8859-1'en'%A3%20rates.txt").as_deref(),
            Some("£ rates.txt")
        );
        assert_eq!(
            file_name("attachment; filename*=UTF-8''%ZZ; filename=ok.txt").as_deref(),
            Some("ok.txt"),
            "an unusable filename* falls back to filename"
        );
    }

    #[test]
    fn quoted_strings_keep_escapes_and_semicolons() {
        assert_eq!(
            file_name(r#"attachment; filename="a \"quoted\" name; really.txt""#).as_deref(),
            Some("a \"quoted\" name; really.txt")
        );
        assert_eq!(
            file_name(r#"attachment; filename="back\\slash.txt""#).as_deref(),
            Some("back\\slash.txt")
        );
    }

    #[test]
    fn unusable_values_give_nothing() {
        for header in [
            "",
            "attachment",
            "inline; filename=",
            "attachment; filename*=UTF-8''%ZZ",
            "attachment; filename*=KOI8-R''%C1",
            "attachment; filename=\"unterminated",
        ] {
            assert_eq!(file_name(header), None, "{header:?}");
        }
    }

    #[test]
    fn the_server_name_is_sanitised_and_falls_back_to_the_address() {
        let script = Url::parse("https://cdn.example.org/files/download.php?id=3").unwrap();
        let named = Url::parse("https://cdn.example.org/files/tool%202.1.zip").unwrap();
        assert_eq!(
            server_name(
                false,
                Some("attachment; filename=\"../../evil\u{202E}fdp.exe\""),
                &script
            )
            .as_deref(),
            Some("evil_fdp.exe"),
            "path components and hidden characters go"
        );
        assert_eq!(
            server_name(false, Some("attachment; filename=\"...\""), &named).as_deref(),
            Some("tool 2.1.zip"),
            "an unusable value falls back to the address"
        );
        assert_eq!(
            server_name(false, None, &script).as_deref(),
            Some("download.php")
        );
        assert_eq!(
            server_name(true, Some("attachment; filename=new.zip"), &named),
            None,
            "a locked name is never replaced"
        );
    }

    #[test]
    fn encoded_separators_and_controls_cannot_escape_the_folder() {
        let script = Url::parse("https://cdn.example.org/files/download.php?id=3").unwrap();
        assert_eq!(
            server_name(
                false,
                Some("attachment; filename*=UTF-8''..%2F..%2Fwindows%5Csystem32%5Cevil.dll"),
                &script
            )
            .as_deref(),
            Some("evil.dll"),
            "percent-encoded / and \\ are separators too"
        );
        assert_eq!(
            server_name(
                false,
                Some("attachment; filename*=UTF-8''%2E%2E%5C%2E%2E%5C"),
                &script
            )
            .as_deref(),
            Some("download.php"),
            "nothing usable is left, so the address names the file"
        );
        assert_eq!(
            server_name(
                false,
                Some("attachment; filename*=UTF-8''report%00.exe.txt"),
                &script
            )
            .as_deref(),
            Some("report_.exe.txt"),
            "a NUL cannot cut the name short"
        );
    }
}
