//! Tiny civil-date arithmetic so `core` needs no date crate. Used by backup
//! retention (bucketing snapshot timestamps), import pending-matching
//! (day-distance between a pending and a cleared date), and the
//! recurring/projection analytics.

use rusqlite::Connection;

use crate::error::{AppError, AppResult};

/// Resolve an optional caller-supplied "today" (validated ISO `YYYY-MM-DD`) or
/// fall back to SQLite's `date('now')` — the same clock the rest of core uses
/// (`datetime('now')` timestamps), so there's still no date crate. Commands
/// take the override so agents get reproducible runs and tests a fixed date.
pub(crate) fn resolve_today(conn: &Connection, today: Option<String>) -> AppResult<String> {
    match today {
        Some(t) => {
            if iso_to_days(&t).is_none() {
                return Err(AppError::Invalid(format!(
                    "invalid date '{t}' (use YYYY-MM-DD)"
                )));
            }
            Ok(t)
        }
        None => Ok(conn.query_row("SELECT date('now')", [], |r| r.get(0))?),
    }
}

/// Days since 1970-01-01 for a proleptic-Gregorian date (Howard Hinnant's
/// `days_from_civil`). Pure integer math.
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400; // [0, 399]
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146097 + doe - 719468
}

/// The inverse of [`days_from_civil`]: a day serial back to `(year, month,
/// day)` (Howard Hinnant's `civil_from_days`). Pure integer math.
pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = z - era * 146097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// A day serial formatted as ISO `YYYY-MM-DD` — the inverse of [`iso_to_days`].
pub(crate) fn days_to_iso(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Day serial for an ISO `YYYY-MM-DD` string, or `None` if it doesn't parse.
pub(crate) fn iso_to_days(iso: &str) -> Option<i64> {
    let bytes = iso.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i64 = iso[0..4].parse().ok()?;
    let month: i64 = iso[5..7].parse().ok()?;
    let day: i64 = iso[8..10].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_from_civil_matches_known_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1970, 1, 2), 1);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(days_from_civil(2000, 3, 1), 11017);
    }

    #[test]
    fn civil_from_days_round_trips() {
        // Sweep two full leap cycles' worth of edge-heavy years day by day.
        for days in days_from_civil(1969, 1, 1)..=days_from_civil(2101, 3, 1) {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        // Leap day.
        assert_eq!(civil_from_days(days_from_civil(2028, 2, 29)), (2028, 2, 29));
    }

    #[test]
    fn days_to_iso_formats_and_pads() {
        assert_eq!(days_to_iso(0), "1970-01-01");
        assert_eq!(days_to_iso(iso_to_days("2026-07-04").unwrap()), "2026-07-04");
        assert_eq!(days_to_iso(iso_to_days("2028-02-29").unwrap()), "2028-02-29");
        // Single-digit month and day are zero-padded.
        assert_eq!(days_to_iso(days_from_civil(2026, 3, 5)), "2026-03-05");
    }

    #[test]
    fn iso_to_days_parses_and_rejects() {
        assert_eq!(iso_to_days("1970-01-01"), Some(0));
        // Spans a month boundary correctly.
        assert_eq!(
            iso_to_days("2026-07-02").unwrap() - iso_to_days("2026-06-29").unwrap(),
            3,
        );
        assert_eq!(iso_to_days("not-a-date"), None);
        assert_eq!(iso_to_days("2026-13-01"), None);
        assert_eq!(iso_to_days("2026-06-1"), None);
    }
}
