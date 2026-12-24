//! The Account section's facts: there's no server yet, so it tells what is
//! true on this Mac. The usage numbers are counted here, off the main
//! thread (`SettingsHost::count_usage`).

use rusqlite::Connection;
use std::path::Path;

/// The footer's name until accounts exist: this Mac's user's full name,
/// read once. It stays in memory: never saved, synced or logged.
pub fn local_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| shown_name(&full_user_name()))
}

/// What the footer shows for the system's full name: it, trimmed, or
/// "This Mac" when there's none.
pub fn shown_name(full: &str) -> String {
    let full = full.trim();
    if full.is_empty() { "This Mac".into() } else { full.into() }
}

#[cfg(target_os = "macos")]
fn full_user_name() -> String {
    objc2_foundation::NSFullUserName().to_string()
}

#[cfg(not(target_os = "macos"))]
fn full_user_name() -> String {
    String::new()
}

/// The footer's plan line until accounts exist.
pub const LOCAL_PLAN: &str = "Local \u{b7} Free";

/// The footer chip's initial: the name's first letter, upper case.
pub fn initial(name: &str) -> String {
    name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default()
}

/// What this Mac holds, as the Account section shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub notes: usize,
    /// The library file and its write-ahead log.
    pub library_bytes: u64,
    pub pictures: usize,
    pub picture_bytes: u64,
    /// Time studied in sessions that started this month (pauses left out).
    pub study_secs: i64,
}

/// The usage of the library `conn` (at `db`, its pictures in `assets`),
/// at `now` (Unix seconds). Slow on a big library: call it off the main
/// thread.
pub fn usage_in(conn: &Connection, db: &Path, assets: &Path, now: i64) -> Usage {
    let notes: i64 = conn.query_row("SELECT COUNT(*) FROM cards", [], |r| r.get(0)).unwrap_or(0);
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    let library_bytes = size(db) + size(Path::new(&wal));
    let (mut pictures, mut picture_bytes) = (0, 0);
    if let Ok(entries) = std::fs::read_dir(assets) {
        for e in entries.flatten() {
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            if let Ok(m) = e.metadata()
                && m.is_file()
                && !hidden
            {
                pictures += 1;
                picture_bytes += m.len();
            }
        }
    }
    let since = month_start(now);
    let study_secs = learning_skills_store::study::load_sessions(conn)
        .unwrap_or_default()
        .iter()
        .filter(|s| s.started >= since && s.started <= now)
        .filter_map(crate::study::session_duration)
        .sum();
    Usage { notes: notes.max(0) as usize, library_bytes, pictures, picture_bytes, study_secs }
}

/// Midnight on the first of `now`'s month, UTC (as the Study tab's dates).
pub fn month_start(now: i64) -> i64 {
    let days = now.div_euclid(86_400);
    let (y, m, _) = crate::study::days_to_ymd(days);
    days_from_civil(y as i64, m as i64, 1) * 86_400
}

/// (year, month, day) → days from 1970-01-01. Howard Hinnant's algorithm.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A size as Finder writes it (1 KB = 1000 bytes): "48.6 MB".
pub fn fmt_bytes(n: u64) -> String {
    let n = n as f64;
    if n < 1e6 {
        format!("{} KB", (n / 1e3).ceil() as u64)
    } else if n < 1e9 {
        format!("{:.1} MB", n / 1e6)
    } else {
        format!("{:.1} GB", n / 1e9)
    }
}

#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;
