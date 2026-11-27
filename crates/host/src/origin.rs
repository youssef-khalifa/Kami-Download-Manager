//! Which browser started the host, from its command line.

use sluice_protocol::browser::HostFamily;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub family: HostFamily,
    /// `chrome-extension://<id>/` (Chrome, Edge) or the Firefox add-on id.
    pub origin: String,
}

/// Chrome and Edge pass `chrome-extension://<id>/` (plus `--parent-window=<n>`); Firefox passes
/// the path of the host manifest and the add-on id.
pub fn parse(args: &[String]) -> Option<Origin> {
    if let Some(origin) = args
        .iter()
        .find(|arg| arg.starts_with("chrome-extension://"))
    {
        return Some(Origin {
            family: HostFamily::Chromium,
            origin: origin.clone(),
        });
    }
    match args {
        [manifest, addon, ..]
            if manifest.to_ascii_lowercase().ends_with(".json") && !addon.is_empty() =>
        {
            Some(Origin {
                family: HostFamily::Firefox,
                origin: addon.clone(),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn chromium_passes_the_extension_origin() {
        let origin = parse(&args(&[
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
            "--parent-window=0",
        ]))
        .unwrap();
        assert_eq!(origin.family, HostFamily::Chromium);
        assert_eq!(
            origin.origin,
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/"
        );
    }

    #[test]
    fn firefox_passes_the_manifest_and_the_addon_id() {
        let origin = parse(&args(&[
            r"C:\Users\me\AppData\Local\Sluice\host\firefox.json",
            "{1b2c3d4e}",
        ]))
        .unwrap();
        assert_eq!(origin.family, HostFamily::Firefox);
        assert_eq!(origin.origin, "{1b2c3d4e}");
    }

    #[test]
    fn anything_else_is_refused() {
        assert_eq!(parse(&[]), None);
        assert_eq!(parse(&args(&["--help"])), None);
    }
}
