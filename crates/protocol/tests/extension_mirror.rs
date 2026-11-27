//! The extension keeps its own copy of the error codes (`extension/src/protocol.ts`) and a
//! string for each one (`extension/_locales/en/messages.json`). These tests fail as soon as
//! either falls behind `ErrorCode`.

use std::path::PathBuf;

use sluice_protocol::ErrorCode;

fn extension_file(relative: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../extension")
        .join(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// The text between the first `start` and the next `end` after it.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let from = text
        .find(start)
        .unwrap_or_else(|| panic!("{start:?} not found"))
        + start.len();
    let length = text[from..]
        .find(end)
        .unwrap_or_else(|| panic!("{end:?} not found after {start:?}"));
    &text[from..from + length]
}

#[test]
fn the_extension_mirrors_every_error_code() {
    let protocol = extension_file("src/protocol.ts");
    let union = between(&protocol, "export type ErrorCode =", ";");
    let set = between(&protocol, "const ERROR_CODES", "]);");
    for code in ErrorCode::ALL {
        let quoted = format!("\"{}\"", code.as_str());
        assert!(
            union.contains(&quoted),
            "{code} missing from the ErrorCode type"
        );
        assert!(set.contains(&quoted), "{code} missing from ERROR_CODES");
    }
    // Two quotes per code: nothing in the extension that Rust does not know.
    assert_eq!(union.matches('"').count(), ErrorCode::ALL.len() * 2);
    assert_eq!(set.matches('"').count(), ErrorCode::ALL.len() * 2);
}

#[test]
fn the_extension_has_a_string_for_every_error_code() {
    let messages: serde_json::Value =
        serde_json::from_str(&extension_file("_locales/en/messages.json")).unwrap();
    for code in ErrorCode::ALL {
        let key = format!("error_{}", code.as_str());
        let text = messages[&key]["message"].as_str().unwrap_or_default();
        assert!(!text.is_empty(), "{key} missing from messages.json");
    }
}
