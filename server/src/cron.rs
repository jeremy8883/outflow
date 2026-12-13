//! A minimal 5-field cron parser/matcher for the bank-sync schedule, so
//! `$OUTFLOW_SYNC_SCHEDULE` can be a full cron expression as well as the
//! simple daily "HH:MM" (sync.rs auto-detects which). Dependency-free on
//! purpose — the matcher is a few bitmasks; a cron crate would be the only
//! date-adjacent dependency in the workspace.
//!
//! Supported syntax (vixie-cron core): five whitespace-separated fields
//! `minute hour day-of-month month day-of-week`, each a comma-list of
//! `*`, `N`, `A-B`, with an optional `/STEP` on any of those. Day-of-week is
//! 0–7 with both 0 and 7 meaning Sunday. Names (`jan`, `mon`), `@daily`
//! shortcuts and seconds fields are NOT supported. The classic vixie quirk is
//! honored: when *both* day-of-month and day-of-week are restricted (don't
//! start with `*`), a day matches if EITHER does.

/// One parsed expression: a set-membership bitmask per field.
pub struct CronExpr {
    minute: u64,
    hour: u64,
    dom: u64,
    month: u64,
    dow: u64,
    dom_restricted: bool,
    dow_restricted: bool,
}

/// Parse a 5-field cron expression; `None` = not valid cron.
pub fn parse(s: &str) -> Option<CronExpr> {
    let fields: Vec<&str> = s.split_whitespace().collect();
    let [minute, hour, dom, month, dow] = fields.as_slice() else {
        return None;
    };
    Some(CronExpr {
        minute: parse_field(minute, 0, 59)?,
        hour: parse_field(hour, 0, 23)?,
        dom: parse_field(dom, 1, 31)?,
        month: parse_field(month, 1, 12)?,
        dow: fold_sunday(parse_field(dow, 0, 7)?),
        // The vixie either-day rule keys off "restricted", meaning the field
        // doesn't start with `*` (so `*/2` still counts as unrestricted).
        dom_restricted: !dom.starts_with('*'),
        dow_restricted: !dow.starts_with('*'),
    })
}

impl CronExpr {
    /// Whether the expression matches the given local-time instant.
    /// `dow` is 0–6 with 0 = Sunday (SQLite's `%w`); 7 is accepted as Sunday.
    pub fn matches(&self, minute: u32, hour: u32, dom: u32, month: u32, dow: u32) -> bool {
        let bit = |mask: u64, v: u32| v < 64 && mask & (1u64 << v) != 0;
        if !bit(self.minute, minute) || !bit(self.hour, hour) || !bit(self.month, month) {
            return false;
        }
        let dow = if dow == 7 { 0 } else { dow };
        let dom_ok = bit(self.dom, dom);
        let dow_ok = bit(self.dow, dow);
        match (self.dom_restricted, self.dow_restricted) {
            (true, true) => dom_ok || dow_ok,
            (true, false) => dom_ok,
            (false, true) => dow_ok,
            (false, false) => true,
        }
    }
}

/// Parse one field into a bitmask of allowed values in `[min, max]`.
fn parse_field(field: &str, min: u32, max: u32) -> Option<u64> {
    let mut mask = 0u64;
    for part in field.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().ok().filter(|&n| n >= 1)?),
            None => (part, 1),
        };
        let (lo, hi) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().ok()?, b.parse().ok()?)
        } else {
            let v: u32 = range.parse().ok()?;
            // Vixie reads a bare value with a step ("5/10") as "from 5 to max".
            if step > 1 {
                (v, max)
            } else {
                (v, v)
            }
        };
        if lo < min || hi > max || lo > hi {
            return None;
        }
        let mut v = lo;
        while v <= hi {
            mask |= 1u64 << v;
            v += step;
        }
    }
    Some(mask)
}

/// Fold day-of-week 7 (the "other" Sunday) onto 0.
fn fold_sunday(mask: u64) -> u64 {
    if mask & (1 << 7) != 0 {
        (mask & !(1 << 7)) | 1
    } else {
        mask
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_daily_time_matches_only_that_minute() {
        let c = parse("30 2 * * *").unwrap();
        assert!(c.matches(30, 2, 15, 7, 3));
        assert!(!c.matches(31, 2, 15, 7, 3));
        assert!(!c.matches(30, 3, 15, 7, 3));
        // Any date/weekday is fine.
        assert!(c.matches(30, 2, 1, 1, 0));
    }

    #[test]
    fn steps_ranges_and_lists() {
        let c = parse("*/15 * * * *").unwrap();
        for m in [0, 15, 30, 45] {
            assert!(c.matches(m, 12, 1, 1, 1), "{m}");
        }
        assert!(!c.matches(20, 12, 1, 1, 1));

        let c = parse("0 9-17/4 * * *").unwrap();
        for h in [9, 13, 17] {
            assert!(c.matches(0, h, 1, 1, 1), "{h}");
        }
        assert!(!c.matches(0, 11, 1, 1, 1));

        let c = parse("0 0 1,15 * *").unwrap();
        assert!(c.matches(0, 0, 1, 6, 4));
        assert!(c.matches(0, 0, 15, 6, 4));
        assert!(!c.matches(0, 0, 2, 6, 4));

        // Bare value with a step runs to the field max (vixie).
        let c = parse("5/10 * * * *").unwrap();
        assert!(c.matches(5, 0, 1, 1, 1));
        assert!(c.matches(55, 0, 1, 1, 1));
        assert!(!c.matches(0, 0, 1, 1, 1));
    }

    #[test]
    fn sunday_is_both_0_and_7() {
        let c = parse("0 0 * * 7").unwrap();
        assert!(c.matches(0, 0, 5, 7, 0));
        assert!(c.matches(0, 0, 5, 7, 7));
        assert!(!c.matches(0, 0, 5, 7, 1));
        let c = parse("0 0 * * 0").unwrap();
        assert!(c.matches(0, 0, 5, 7, 0));
    }

    #[test]
    fn vixie_either_day_rule() {
        // Both dom and dow restricted: the 1st OR any Monday.
        let c = parse("0 0 1 * 1").unwrap();
        assert!(c.matches(0, 0, 1, 7, 4)); // the 1st, a Thursday
        assert!(c.matches(0, 0, 20, 7, 1)); // a Monday, not the 1st
        assert!(!c.matches(0, 0, 20, 7, 4)); // neither
        // Only dow restricted: dom is ignored.
        let c = parse("0 0 * * 1").unwrap();
        assert!(c.matches(0, 0, 20, 7, 1));
        assert!(!c.matches(0, 0, 1, 7, 4));
        // `*/2` starts with `*` → unrestricted for the either-day rule.
        let c = parse("0 0 */2 * 1").unwrap();
        assert!(!c.matches(0, 0, 2, 7, 4)); // even day but wrong weekday → no OR rescue
    }

    #[test]
    fn rejects_invalid_expressions() {
        for bad in [
            "",
            "* * * *",          // 4 fields
            "* * * * * *",      // 6 fields
            "60 * * * *",       // minute out of range
            "* 24 * * *",       // hour out of range
            "* * 0 * *",        // dom below range
            "* * 32 * *",       // dom above range
            "* * * 13 *",       // month out of range
            "* * * * 8",        // dow out of range
            "a * * * *",        // not a number
            "*/0 * * * *",      // zero step
            "5-1 * * * *",      // inverted range
            "02:30",            // the plain daily form is not cron
        ] {
            assert!(parse(bad).is_none(), "{bad:?}");
        }
    }
}
