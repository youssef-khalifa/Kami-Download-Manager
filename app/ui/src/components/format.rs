//! Numbers and times as the window shows them.

use sluice_protocol::DownloadStatus;
use sluice_protocol::ui::DownloadView;
use wasm_bindgen::JsValue;

/// 1024-based units with Windows names (KB, MB, GB), one decimal above bytes.
pub fn bytes(value: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if value < 1024 {
        return format!("{value} B");
    }
    let mut size = value as f64 / 1024.0;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.1} {}", UNITS[unit])
}

/// "received of total", or the received size alone while the total is unknown.
pub fn size(received: u64, total: Option<u64>, unknown: &str) -> String {
    match total {
        Some(total) if received == 0 || received == total => bytes(total),
        Some(total) => format!("{} of {}", bytes(received), bytes(total)),
        None if received > 0 => bytes(received),
        None => unknown.to_owned(),
    }
}

/// Value of the row's `<progress>` (0 to 100). `None` means indeterminate, used only while a
/// download of unknown size is running, so a waiting row never looks busy.
pub fn percent(status: DownloadStatus, received: u64, total: Option<u64>) -> Option<f64> {
    match (status, total) {
        (DownloadStatus::Completed, _) => Some(100.0),
        (_, Some(total)) if total > 0 => {
            Some((received as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
        }
        (DownloadStatus::Active, _) => None,
        _ => Some(0.0),
    }
}

/// [`percent`] for a row. A stream's size is unknown until its output exists, so until then
/// its parts tell how far it is (C13), with no bar while they are still uncounted.
pub fn row_percent(item: &DownloadView) -> Option<f64> {
    match &item.stream {
        Some(stream) if item.total_bytes.is_none() => percent(
            item.status,
            u64::from(stream.parts_done),
            stream.parts_total.map(u64::from),
        ),
        _ => percent(item.status, item.received_bytes, item.total_bytes),
    }
}

/// Local time as `YYYY-MM-DD HH:MM`.
pub fn time(unix_ms: i64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(unix_ms as f64));
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        date.get_full_year(),
        date.get_month() + 1,
        date.get_date(),
        date.get_hours(),
        date.get_minutes()
    )
}

/// Machine-readable form for `<time datetime>`.
pub fn iso_time(unix_ms: i64) -> String {
    String::from(js_sys::Date::new(&JsValue::from_f64(unix_ms as f64)).to_iso_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_use_windows_units() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1536), "1.5 KB");
        assert_eq!(bytes(10 * 1024 * 1024), "10.0 MB");
        assert_eq!(size(512, Some(2048), "?"), "512 B of 2.0 KB");
        assert_eq!(size(0, None, "?"), "?");
    }

    #[test]
    fn waiting_rows_never_look_busy() {
        assert_eq!(percent(DownloadStatus::Queued, 0, None), Some(0.0));
        assert_eq!(percent(DownloadStatus::Active, 10, None), None);
        assert_eq!(percent(DownloadStatus::Active, 50, Some(200)), Some(25.0));
        assert_eq!(percent(DownloadStatus::Completed, 0, None), Some(100.0));
    }
}
