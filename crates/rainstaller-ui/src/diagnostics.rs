use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use rainstaller_core::APP_VERSION;

use crate::platform_win;

pub const MAX_ERROR_LOG_BYTES: usize = 4096;

pub fn last_error_log_path() -> Option<PathBuf> {
    rainstaller_core::local_data_dir().map(|d| d.join("last-error.log"))
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn format_utc_timestamp(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil-from-days algorithm (UTC, proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let mut year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or("")
}

pub fn format_last_error_entry(
    unix_secs: u64,
    app_version: &str,
    kind: &str,
    detail: &str,
) -> String {
    let ts = format_utc_timestamp(unix_secs);
    let raw = format!("timestamp: {ts}\napp: Rainstaller v{app_version}\nkind: {kind}\ndetail: {detail}\n");
    truncate_utf8_bytes(&raw, MAX_ERROR_LOG_BYTES).to_string()
}

pub fn write_last_error_log(path: &Path, kind: &str, detail: &str) -> bool {
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return false;
    }
    let entry = format_last_error_entry(current_unix_secs(), APP_VERSION, kind, detail);
    fs::write(path, entry.as_bytes()).is_ok()
}

fn write_default_last_error_log(kind: &str, detail: &str) -> Option<PathBuf> {
    let path = last_error_log_path()?;
    write_last_error_log(&path, kind, detail).then_some(path)
}

/// Install a process-wide panic hook (safe under `panic = "abort"`) that records
/// `last-error.log` best-effort and displays a native error dialog.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            *s
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.as_str()
        } else {
            "non-string panic payload"
        };
        let detail = match info.location() {
            Some(loc) => format!("{payload} (at {}:{}:{})", loc.file(), loc.line(), loc.column()),
            None => payload.to_string(),
        };
        let log_hint = match write_default_last_error_log("panic", &detail) {
            Some(path) => format!("\n\nDetails were saved to:\n{}", path.display()),
            None => String::new(),
        };
        let summary = truncate_utf8_bytes(&detail, 512);
        let msg = format!("Rainstaller encountered an unexpected error and must close.\n\n{summary}{log_hint}");
        platform_win::show_error_message_box("Rainstaller — Unexpected Error", &msg);
    }));
}

/// Record a fatal startup error to `last-error.log` and display a native error dialog.
pub fn report_fatal_startup_error(stage: &str, err_text: &str) {
    let detail = format!("{stage}: {err_text}");
    let log_hint = match write_default_last_error_log("startup-error", &detail) {
        Some(path) => format!("\n\nDetails were saved to:\n{}", path.display()),
        None => String::new(),
    };
    let summary = truncate_utf8_bytes(&detail, 512);
    let msg = format!("Rainstaller could not start.\n\n{summary}{log_hint}");
    platform_win::show_error_message_box("Rainstaller — Startup Error", &msg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_utc_timestamp_handles_epoch_and_known_dates() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_timestamp(1_735_689_600), "2025-01-01T00:00:00Z");
        assert_eq!(format_utc_timestamp(1_709_164_799), "2024-02-28T23:59:59Z");
        assert_eq!(format_utc_timestamp(1_709_164_800), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn write_last_error_log_overwrites_caps_utf8_safely_and_handles_missing_parent() {
        let dir =
            std::env::temp_dir().join(format!("rainstaller-diag-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("last-error.log");

        assert!(write_last_error_log(&path, "startup-error", "first failure"));
        let first = std::fs::read_to_string(&path).expect("read first");
        assert!(first.contains("first failure"));
        assert!(first.contains(rainstaller_core::APP_VERSION));

        let huge = "あ".repeat(3000);
        assert!(write_last_error_log(&path, "panic", &huge));
        let second = std::fs::read_to_string(&path).expect("read second valid utf8");
        assert!(second.len() <= MAX_ERROR_LOG_BYTES);
        assert!(!second.contains("first failure"));
        assert!(second.contains("kind: panic"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
