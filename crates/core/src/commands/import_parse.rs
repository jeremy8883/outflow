//! Hand-rolled CSV / QIF parsing, amount + date normalization, and the
//! dependency-free content hash used for import dedup. Kept dependency-free on
//! purpose (no `csv`/`qif`/hashing crates) so the desktop build needs no extra
//! vendored dependencies.

use crate::error::{AppError, AppResult};

/// Accepted CSV header names (lower-cased) for each logical column. The first
/// A Date column and an amount source (either a single Amount column or a
/// Debit/Credit pair) are required; the rest are optional.
pub const DATE_HEADERS: &[&str] = &["date", "transaction date", "posted date", "date posted"];
pub const AMOUNT_HEADERS: &[&str] = &["amount", "value"];
pub const DEBIT_HEADERS: &[&str] =
    &["debit", "debit amount", "withdrawal", "withdrawals", "money out", "paid out"];
pub const CREDIT_HEADERS: &[&str] =
    &["credit", "credit amount", "deposit", "deposits", "money in", "paid in"];
pub const DESCRIPTION_HEADERS: &[&str] =
    &["description", "payee", "name", "merchant", "details"];
pub const NOTES_HEADERS: &[&str] = &["notes", "memo", "note"];
pub const BALANCE_HEADERS: &[&str] = &["balance", "running balance", "balance amount"];

/// A raw parsed line before date interpretation. `date_raw` is interpreted later
/// against a chosen [`DateFmt`] because detection needs every row's date first.
#[derive(Debug, Clone)]
pub struct RawRow {
    pub line_no: usize,
    pub date_raw: String,
    pub amount: i64,
    pub description: Option<String>,
    pub notes: Option<String>,
    /// Running balance reported by the file (signed cents), if a balance column
    /// is present. Captured for future integrity checks; not validated yet.
    pub balance: Option<i64>,
    /// Set when the amount could not be parsed; such rows become preview errors.
    pub parse_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateFmt {
    Iso,
    Dmy,
    Mdy,
}

impl DateFmt {
    pub fn label(self) -> &'static str {
        match self {
            DateFmt::Iso => "YYYY-MM-DD",
            DateFmt::Dmy => "DD/MM/YYYY",
            DateFmt::Mdy => "MM/DD/YYYY",
        }
    }

    pub fn from_label(s: &str) -> AppResult<DateFmt> {
        match s {
            "YYYY-MM-DD" => Ok(DateFmt::Iso),
            "DD/MM/YYYY" => Ok(DateFmt::Dmy),
            "MM/DD/YYYY" => Ok(DateFmt::Mdy),
            other => Err(AppError::Invalid(format!("unknown date format: {other}"))),
        }
    }
}

/// `"csv"` unless the filename ends in `.qif`.
pub fn detect_format(filename: &str) -> String {
    if filename.to_lowercase().trim_end().ends_with(".qif") {
        "qif".to_string()
    } else {
        "csv".to_string()
    }
}

/// `decimals` is the account currency's minor-unit scale (2 for fiat, 8 for
/// crypto — see `exchange_rates::decimals_for`); every amount and balance cell
/// in the file is parsed at that scale.
pub fn parse_file(content: &str, format: &str, decimals: u32) -> AppResult<Vec<RawRow>> {
    match format {
        "qif" => parse_qif(content, decimals),
        "australian-super" => parse_australian_super(content, decimals),
        _ => parse_csv(content, decimals),
    }
}

// --- CSV -------------------------------------------------------------------

/// Minimal RFC-4180 field splitter: handles `"quoted"` fields and `""` escapes.
/// Embedded newlines inside quotes are not supported (Phase 1 limitation).
fn split_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else {
            match c {
                '"' => in_quotes = true,
                ',' => {
                    out.push(cur.trim().to_string());
                    cur = String::new();
                }
                _ => cur.push(c),
            }
        }
    }
    out.push(cur.trim().to_string());
    out
}

fn find_col(headers: &[String], candidates: &[&str]) -> Option<usize> {
    headers.iter().position(|h| candidates.contains(&h.as_str()))
}

/// Report only the required columns that are actually missing.
fn mapping_error(missing_date: bool, missing_amount: bool) -> AppError {
    let mut missing: Vec<String> = Vec::new();
    if missing_date {
        missing.push(format!("Date (one of: {})", DATE_HEADERS.join(", ")));
    }
    if missing_amount {
        missing.push(format!(
            "Amount (one of: {}), or a Debit/Credit column pair",
            AMOUNT_HEADERS.join(", ")
        ));
    }
    AppError::Invalid(format!(
        "CSV is missing required column(s): {}",
        missing.join("; ")
    ))
}

/// Read one amount cell. `Ok(None)` ⇒ column absent or blank; `Err` ⇒ a
/// non-empty cell that could not be parsed.
fn cell_amount(
    fields: &[String],
    col: Option<usize>,
    decimals: u32,
) -> Result<Option<i64>, String> {
    match col.and_then(|i| fields.get(i)) {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Ok(None),
        Some(s) => parse_amount(s, decimals)
            .map(Some)
            .ok_or_else(|| format!("could not parse amount: \"{s}\"")),
    }
}

/// Resolve a row's signed-cents amount from either a single Amount column or a
/// Debit/Credit pair (debit = outflow, credit = inflow).
fn row_amount(
    fields: &[String],
    amount_i: Option<usize>,
    debit_i: Option<usize>,
    credit_i: Option<usize>,
    decimals: u32,
) -> (i64, Option<String>) {
    if amount_i.is_some() {
        return match cell_amount(fields, amount_i, decimals) {
            Ok(Some(a)) => (a, None),
            Ok(None) => (0, Some("missing amount".to_string())),
            Err(e) => (0, Some(e)),
        };
    }
    match (
        cell_amount(fields, debit_i, decimals),
        cell_amount(fields, credit_i, decimals),
    ) {
        (Err(e), _) | (_, Err(e)) => (0, Some(e)),
        (Ok(debit), Ok(credit)) => {
            // Columns normally hold positive magnitudes; abs() guards against
            // banks that sign them. credit (in) − debit (out).
            let amount = credit.unwrap_or(0).abs() - debit.unwrap_or(0).abs();
            (amount, None)
        }
    }
}

fn parse_csv(content: &str, decimals: u32) -> AppResult<Vec<RawRow>> {
    let mut lines = content
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty());

    let (_, header_line) = lines
        .next()
        .ok_or_else(|| AppError::Invalid("the CSV file is empty".into()))?;
    let headers: Vec<String> = split_csv_line(header_line)
        .iter()
        .map(|h| h.to_lowercase())
        .collect();

    let date_i = find_col(&headers, DATE_HEADERS);
    let amount_i = find_col(&headers, AMOUNT_HEADERS);
    let debit_i = find_col(&headers, DEBIT_HEADERS);
    let credit_i = find_col(&headers, CREDIT_HEADERS);
    let has_amount_source = amount_i.is_some() || debit_i.is_some() || credit_i.is_some();
    if date_i.is_none() || !has_amount_source {
        return Err(mapping_error(date_i.is_none(), !has_amount_source));
    }
    let date_i = date_i.unwrap();
    let description_i = find_col(&headers, DESCRIPTION_HEADERS);
    let notes_i = find_col(&headers, NOTES_HEADERS);
    let balance_i = find_col(&headers, BALANCE_HEADERS);

    let mut rows = Vec::new();
    for (idx, line) in lines {
        let fields = split_csv_line(line);
        let cell = |i: usize| fields.get(i).cloned().unwrap_or_default();
        let opt_cell = |i: Option<usize>| i.and_then(|i| fields.get(i)).map(|s| s.to_string());

        let (amount, parse_error) = row_amount(&fields, amount_i, debit_i, credit_i, decimals);
        // Balance is best-effort: an unparseable balance cell is ignored, not an error.
        let balance = cell_amount(&fields, balance_i, decimals).ok().flatten();
        rows.push(RawRow {
            line_no: idx + 1,
            date_raw: cell(date_i),
            amount,
            description: non_empty(opt_cell(description_i)),
            notes: non_empty(opt_cell(notes_i)),
            balance,
            parse_error,
        });
    }
    Ok(rows)
}

// --- Australian Super ------------------------------------------------------

/// Australian Super's transaction export: a wide, tab-delimited layout whose
/// real amount is the final `Total Amount` column (the contribution/investment-
/// option breakdown columns just sum into it) and which has no running balance.
/// Maps `Date` → date, `Total Amount` → amount, and joins `Title` + `Description`
/// into the transaction description (`[Title, Description].join(" - ")`). Every
/// other column (Category, Payment period, the per-option breakdowns) is ignored;
/// rows are left uncategorised for the usual rules/AI pass.
fn parse_australian_super(content: &str, decimals: u32) -> AppResult<Vec<RawRow>> {
    let mut lines = content
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty());

    let (_, header_line) = lines
        .next()
        .ok_or_else(|| AppError::Invalid("the file is empty".into()))?;
    // The export is tab-delimited; fall back to comma so a re-saved CSV still works.
    let tab_delimited = header_line.contains('\t');
    let split = |line: &str| -> Vec<String> {
        if tab_delimited {
            line.split('\t').map(|f| f.trim().to_string()).collect()
        } else {
            split_csv_line(line)
        }
    };

    let headers: Vec<String> = split(header_line).iter().map(|h| h.to_lowercase()).collect();
    let date_i = find_col(&headers, DATE_HEADERS);
    let amount_i = headers.iter().position(|h| h == "total amount");
    if date_i.is_none() || amount_i.is_none() {
        return Err(AppError::Invalid(
            "Australian Super file is missing a \"Date\" and/or \"Total Amount\" column".into(),
        ));
    }
    let date_i = date_i.unwrap();
    let title_i = headers.iter().position(|h| h == "title");
    let description_i = headers.iter().position(|h| h == "description");

    let mut rows = Vec::new();
    for (idx, line) in lines {
        let fields = split(line);
        let cell = |i: usize| fields.get(i).cloned().unwrap_or_default();
        let opt_cell = |i: Option<usize>| i.and_then(|i| fields.get(i)).map(|s| s.trim().to_string());

        let (amount, parse_error) = row_amount(&fields, amount_i, None, None, decimals);
        let description = [opt_cell(title_i), opt_cell(description_i)]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" - ");
        rows.push(RawRow {
            line_no: idx + 1,
            date_raw: cell(date_i),
            amount,
            description: non_empty(Some(description)),
            notes: None,
            balance: None,
            parse_error,
        });
    }
    Ok(rows)
}

// --- QIF -------------------------------------------------------------------

#[derive(Default)]
struct QifAccum {
    date_raw: String,
    amount_str: String,
    description: Option<String>,
    notes: Option<String>,
}

impl QifAccum {
    fn is_empty(&self) -> bool {
        self.date_raw.is_empty()
            && self.amount_str.is_empty()
            && self.description.is_none()
            && self.notes.is_none()
    }

    fn into_row(self, line_no: usize, decimals: u32) -> RawRow {
        let (amount, parse_error) = match parse_amount(&self.amount_str, decimals) {
            Some(a) => (a, None),
            None => (
                0,
                Some(format!("could not parse amount: \"{}\"", self.amount_str)),
            ),
        };
        RawRow {
            line_no,
            date_raw: self.date_raw,
            amount,
            description: non_empty(self.description),
            notes: non_empty(self.notes),
            balance: None,
            parse_error,
        }
    }
}

fn parse_qif(content: &str, decimals: u32) -> AppResult<Vec<RawRow>> {
    let mut rows = Vec::new();
    let mut cur: Option<QifAccum> = None;
    let mut start_line = 0usize;

    for (idx, raw) in content.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('!') {
            continue;
        }
        if line.starts_with('^') {
            if let Some(acc) = cur.take() {
                if !acc.is_empty() {
                    rows.push(acc.into_row(start_line, decimals));
                }
            }
            continue;
        }
        let mut chars = line.chars();
        let tag = chars.next().unwrap();
        let rest = chars.as_str().trim().to_string();
        if cur.is_none() {
            cur = Some(QifAccum::default());
            start_line = idx + 1;
        }
        let acc = cur.as_mut().unwrap();
        match tag {
            'D' => acc.date_raw = rest,
            'T' | 'U' => {
                if acc.amount_str.is_empty() {
                    acc.amount_str = rest;
                }
            }
            'P' => acc.description = Some(rest),
            'M' => acc.notes = Some(rest),
            _ => {}
        }
    }
    if let Some(acc) = cur.take() {
        if !acc.is_empty() {
            rows.push(acc.into_row(start_line, decimals));
        }
    }
    Ok(rows)
}

// --- Amount + date helpers -------------------------------------------------

fn non_empty(s: Option<String>) -> Option<String> {
    s.and_then(|s| {
        let t = s.trim();
        if t.is_empty() {
            None
        } else {
            Some(t.to_string())
        }
    })
}

/// Parse a money string to signed integer minor units at the given decimal
/// scale (2 → cents, 8 → satoshi-style crypto units). Handles `$`, thousands
/// separators, currency letters, a leading `-`, and `(parentheses)` for
/// negatives. Fractional digits beyond `decimals` are truncated.
pub fn parse_amount(s: &str, decimals: u32) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut neg = false;
    let mut int_digits = String::new();
    let mut frac_digits = String::new();
    let mut seen_dot = false;
    for c in s.chars() {
        match c {
            '(' => neg = true,
            '-' => neg = true,
            '0'..='9' => {
                if seen_dot {
                    frac_digits.push(c);
                } else {
                    int_digits.push(c);
                }
            }
            '.' => {
                if seen_dot {
                    return None;
                }
                seen_dot = true;
            }
            _ => {} // ',', ' ', '$', currency letters, etc. ignored
        }
    }
    if int_digits.is_empty() && frac_digits.is_empty() {
        return None;
    }
    let int_part: i64 = if int_digits.is_empty() {
        0
    } else {
        int_digits.parse().ok()?
    };
    frac_digits.truncate(decimals as usize);
    while frac_digits.len() < decimals as usize {
        frac_digits.push('0');
    }
    let frac_part: i64 = if frac_digits.is_empty() {
        0
    } else {
        frac_digits.parse().ok()?
    };
    let minor = int_part
        .checked_mul(10i64.checked_pow(decimals)?)?
        .checked_add(frac_part)?;
    Some(if neg { -minor } else { minor })
}

fn split_date_parts(s: &str) -> Option<[i64; 3]> {
    let parts: Vec<&str> = s
        .trim()
        .split(|c| c == '/' || c == '-' || c == '.')
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() != 3 {
        return None;
    }
    let mut out = [0i64; 3];
    for (i, p) in parts.iter().enumerate() {
        if !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out[i] = p.parse().ok()?;
    }
    Some(out)
}

fn normalize_year(y: i64) -> i64 {
    if y < 100 {
        2000 + y
    } else {
        y
    }
}

fn build_iso(y: i64, m: i64, d: i64) -> Option<String> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(1000..=9999).contains(&y) {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02}"))
}

/// Interpret a raw date string under a given format, returning ISO `YYYY-MM-DD`.
pub fn parse_date(raw: &str, fmt: DateFmt) -> Option<String> {
    let [a, b, c] = split_date_parts(raw)?;
    match fmt {
        // ISO requires a 4-digit year first to avoid mis-reading DMY/MDY.
        DateFmt::Iso => {
            if a < 1000 {
                return None;
            }
            build_iso(a, b, c)
        }
        DateFmt::Dmy => build_iso(normalize_year(c), b, a),
        DateFmt::Mdy => build_iso(normalize_year(c), a, b),
    }
}

/// Auto-detect a single date format consistent across every row. Returns the
/// detected format (or `None`), and whether the data is ambiguous between
/// DD/MM and MM/DD (true only when both fit and ISO does not).
pub fn detect_date_format(dates: &[&str]) -> (Option<DateFmt>, bool) {
    let dates: Vec<&str> = dates
        .iter()
        .copied()
        .filter(|d| !d.trim().is_empty())
        .collect();
    if dates.is_empty() {
        return (None, false);
    }
    let all = |fmt: DateFmt| dates.iter().all(|d| parse_date(d, fmt).is_some());
    let iso_ok = all(DateFmt::Iso);
    let dmy_ok = all(DateFmt::Dmy);
    let mdy_ok = all(DateFmt::Mdy);

    if iso_ok {
        (Some(DateFmt::Iso), false)
    } else if dmy_ok && mdy_ok {
        (None, true)
    } else if dmy_ok {
        (Some(DateFmt::Dmy), false)
    } else if mdy_ok {
        (Some(DateFmt::Mdy), false)
    } else {
        (None, false)
    }
}

// --- Hashing ---------------------------------------------------------------

/// FNV-1a (64-bit) hex digest. Dependency-free; collision risk is negligible
/// for the per-account row counts this app deals with.
pub fn fnv1a_hex(s: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Identity key for a transaction, *without* the occurrence ordinal. Date is
/// part of the key, so rows on different dates never share an ordinal sequence.
pub fn row_base_key(
    account_id: i64,
    date: &str,
    amount: i64,
    description: Option<&str>,
    notes: Option<&str>,
) -> String {
    format!(
        "{account_id}\u{1f}{date}\u{1f}{amount}\u{1f}{}\u{1f}{}",
        description.unwrap_or(""),
        notes.unwrap_or(""),
    )
}

/// Final per-row hash: the base key plus the occurrence ordinal, so genuinely
/// identical rows (same date/amount/description/notes) get distinct hashes.
pub fn row_hash(base_key: &str, ordinal: i64) -> String {
    fnv1a_hex(&format!("{base_key}\u{1f}{ordinal}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amount_variants() {
        assert_eq!(parse_amount("-12.34", 2), Some(-1234));
        assert_eq!(parse_amount("12.34", 2), Some(1234));
        assert_eq!(parse_amount("$1,234.56", 2), Some(123456));
        assert_eq!(parse_amount("(1,234.56)", 2), Some(-123456));
        assert_eq!(parse_amount("1234", 2), Some(123400));
        assert_eq!(parse_amount("12.5", 2), Some(1250));
        assert_eq!(parse_amount("100.00 USD", 2), Some(10000));
        assert_eq!(parse_amount("0.00", 2), Some(0));
        assert_eq!(parse_amount("", 2), None);
        assert_eq!(parse_amount("abc", 2), None);
    }

    #[test]
    fn amount_crypto_decimals() {
        // 8-decimal (satoshi-style) parsing for crypto accounts.
        assert_eq!(parse_amount("0.0523", 8), Some(5_230_000));
        assert_eq!(parse_amount("-0.00000001", 8), Some(-1));
        assert_eq!(parse_amount("1", 8), Some(100_000_000));
        assert_eq!(parse_amount("2.5", 8), Some(250_000_000));
        // Digits beyond the scale truncate rather than error.
        assert_eq!(parse_amount("0.123456789", 8), Some(12_345_678));
        assert_eq!(parse_amount("12.345", 2), Some(1234));
        // Whole-coin supply-scale values still fit i64.
        assert_eq!(parse_amount("21000000", 8), Some(2_100_000_000_000_000));
    }

    #[test]
    fn date_parsing_per_format() {
        assert_eq!(parse_date("2026-06-09", DateFmt::Iso).as_deref(), Some("2026-06-09"));
        assert_eq!(parse_date("09/06/2026", DateFmt::Dmy).as_deref(), Some("2026-06-09"));
        assert_eq!(parse_date("06/09/2026", DateFmt::Mdy).as_deref(), Some("2026-06-09"));
        assert_eq!(parse_date("9/6/26", DateFmt::Dmy).as_deref(), Some("2026-06-09"));
        assert_eq!(parse_date("2026-13-01", DateFmt::Iso), None);
        assert_eq!(parse_date("not-a-date", DateFmt::Iso), None);
    }

    #[test]
    fn detect_iso_and_ambiguous_and_unambiguous() {
        let (f, amb) = detect_date_format(&["2026-01-02", "2026-03-04"]);
        assert_eq!(f, Some(DateFmt::Iso));
        assert!(!amb);

        // Both day & month <= 12 on every row -> ambiguous.
        let (f, amb) = detect_date_format(&["03/04/2026", "05/06/2026"]);
        assert_eq!(f, None);
        assert!(amb);

        // A day > 12 disambiguates to DD/MM.
        let (f, amb) = detect_date_format(&["13/06/2026", "03/04/2026"]);
        assert_eq!(f, Some(DateFmt::Dmy));
        assert!(!amb);

        // A first-field > 12 disambiguates to MM/DD.
        let (f, amb) = detect_date_format(&["06/13/2026", "04/03/2026"]);
        assert_eq!(f, Some(DateFmt::Mdy));
        assert!(!amb);
    }

    #[test]
    fn csv_maps_common_headers() {
        let csv = "Date,Description,Amount,Memo\n\
                   2026-06-01,Coffee Shop,-4.50,morning\n\
                   2026-06-02,Salary,2000.00,\n";
        let rows = parse_csv(csv, 2).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].date_raw, "2026-06-01");
        assert_eq!(rows[0].amount, -450);
        assert_eq!(rows[0].description.as_deref(), Some("Coffee Shop"));
        assert_eq!(rows[0].notes.as_deref(), Some("morning"));
        assert_eq!(rows[1].amount, 200000);
        assert_eq!(rows[1].notes, None);
        assert_eq!(rows[1].line_no, 3);
    }

    #[test]
    fn csv_missing_required_columns_errors() {
        let csv = "Foo,Bar\n1,2\n";
        assert!(matches!(parse_csv(csv, 2), Err(AppError::Invalid(_))));
    }

    #[test]
    fn csv_error_names_only_missing_columns() {
        // Date present, no amount source -> only Amount reported.
        let err = parse_csv("Date,Description\n2026-06-01,Coffee\n", 2).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("Amount"), "{msg}");
        assert!(!msg.contains("Date ("), "should not mention Date: {msg}");

        // Amount present, no date -> only Date reported.
        let err = parse_csv("Amount,Description\n-4.50,Coffee\n", 2).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("Date"), "{msg}");
        assert!(!msg.contains("Amount ("), "should not mention Amount: {msg}");
    }

    #[test]
    fn csv_debit_credit_columns() {
        // The common bank layout: separate Debit/Credit plus a Balance column.
        let csv = "Date,Description,Debit,Credit,Balance\n\
                   2026-06-01,Coffee,4.50,,1000.00\n\
                   2026-06-02,Salary,,2000.00,3000.00\n";
        let rows = parse_csv(csv, 2).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].amount, -450); // debit -> outflow
        assert_eq!(rows[0].description.as_deref(), Some("Coffee"));
        assert_eq!(rows[0].balance, Some(100000));
        assert_eq!(rows[1].amount, 200000); // credit -> inflow
        assert_eq!(rows[1].balance, Some(300000));
        assert!(rows[0].parse_error.is_none());
    }

    #[test]
    fn csv_quoted_fields_with_commas() {
        let csv = "Date,Payee,Amount\n2026-06-01,\"Shop, Inc\",\"-1,234.56\"\n";
        let rows = parse_csv(csv, 2).unwrap();
        assert_eq!(rows[0].description.as_deref(), Some("Shop, Inc"));
        assert_eq!(rows[0].amount, -123456);
    }

    #[test]
    fn qif_records() {
        let qif = "!Type:Bank\n\
                   D06/09/2026\n\
                   T-4.50\n\
                   PCoffee Shop\n\
                   Mmorning\n\
                   ^\n\
                   D06/10/2026\n\
                   T2000.00\n\
                   PSalary\n\
                   ^\n";
        let rows = parse_qif(qif, 2).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].date_raw, "06/09/2026");
        assert_eq!(rows[0].amount, -450);
        assert_eq!(rows[0].description.as_deref(), Some("Coffee Shop"));
        assert_eq!(rows[0].notes.as_deref(), Some("morning"));
        assert_eq!(rows[1].description.as_deref(), Some("Salary"));
        assert_eq!(rows[1].notes, None);
    }

    #[test]
    fn csv_and_qif_agree_on_amounts() {
        let csv = parse_csv("Date,Payee,Amount\n09/06/2026,Shop,-4.50\n", 2).unwrap();
        let qif = parse_qif("!Type:Bank\nD09/06/2026\nT-4.50\nPShop\n^\n", 2).unwrap();
        assert_eq!(csv[0].amount, qif[0].amount);
        assert_eq!(csv[0].date_raw, qif[0].date_raw);
    }
}
