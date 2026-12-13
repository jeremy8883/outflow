//! Spending/income reports: read-only aggregations over the ledger for the
//! Reports page. Like [`crate::commands::balance`], these compute nothing into
//! the state tables and write no command-log entry, so they never touch the
//! undo model.
//!
//! Money is **never summed across currencies** (currency lives on the account —
//! see `CLAUDE.md`), so every aggregation groups by `accounts.currency` and the
//! frontend renders one block per currency. Amounts are bucketed into `income`
//! and `expense` by the **category's kind**, netted within each bucket — a
//! refund in an expense category reduces that category's expense rather than
//! showing up as income (see [`INCOME_EXPENSE`]). Uncategorised rows net into
//! expense too (they're almost always spending); only the Correction transfer
//! falls back to the sign of the amount. The Android widget's
//! [`account_period_stats_impl`] is the deliberate exception: it reports raw
//! sign-based cash movement per account.

use rusqlite::{params_from_iter, types::Value, Connection};
use serde::Serialize;

use crate::commands::seed::CORRECTION_CATEGORY;
use crate::commands::validate::investment_kinds_sql;
use crate::error::{AppError, AppResult};

/// One (currency, category) bucket of the ledger. Categories carry their group
/// so the frontend can roll rows up to the group level and drill back down.
/// `group_id`/`group_name` are `None` for ungrouped categories; `category_id`/
/// `category_name` are `None` for uncategorised transactions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CategoryBreakdownRow {
    pub currency: String,
    pub group_id: Option<i64>,
    pub group_name: Option<String>,
    pub category_id: Option<i64>,
    pub category_name: Option<String>,
    pub kind: Option<String>,
    /// Net income in this bucket, in signed cents. Positive = money earned;
    /// negative if reversals outweigh the earnings.
    pub income: i64,
    /// Net spending in this bucket, in signed cents. Positive = money spent;
    /// negative when refunds outweigh the spend (never clamped).
    pub expense: i64,
}

/// One (currency, calendar-month) bucket, for the income-vs-expenses trend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MonthlyTotalRow {
    pub currency: String,
    /// `YYYY-MM`.
    pub month: String,
    /// Signed net income for the month, cents (see [`CategoryBreakdownRow`]).
    pub income: i64,
    /// Signed net spending for the month, cents (see [`CategoryBreakdownRow`]).
    pub expense: i64,
}

/// Build the shared `account_ids`/`group_ids`/`from`/`to` filter the same way
/// [`crate::commands::transactions::list_impl`] does — a `WHERE 1=1` tail with
/// positional params appended in lockstep. An empty `account_ids` means "all
/// accounts" (no predicate); otherwise it restricts to that set with `IN (…)`.
/// Same for `group_ids` (category groups, via the `c` join): a non-empty set
/// keeps only categories in those groups, which drops uncategorised rows and
/// ungrouped categories — their `group_id` is NULL, never in the set.
fn push_filters(
    sql: &mut String,
    p: &mut Vec<Value>,
    account_ids: &[i64],
    group_ids: &[i64],
    from: Option<String>,
    to: Option<String>,
) {
    if !account_ids.is_empty() {
        let placeholders = vec!["?"; account_ids.len()].join(", ");
        sql.push_str(&format!(" AND t.account_id IN ({placeholders})"));
        for id in account_ids {
            p.push(Value::Integer(*id));
        }
    }
    if !group_ids.is_empty() {
        let placeholders = vec!["?"; group_ids.len()].join(", ");
        sql.push_str(&format!(" AND c.group_id IN ({placeholders})"));
        for id in group_ids {
            p.push(Value::Integer(*id));
        }
    }
    if let Some(f) = from {
        sql.push_str(" AND t.date >= ?");
        p.push(Value::Text(f));
    }
    if let Some(t) = to {
        sql.push_str(" AND t.date <= ?");
        p.push(Value::Text(t));
    }
}

/// Kind-based bucketing, evaluated per transaction row:
/// - `kind = 'income'` → the income bucket, signed (a reversal reduces it).
/// - `kind = 'expense'` → the expense bucket as net spending, `-amount` (a
///   refund reduces it; a refund-heavy period can go negative — never clamped).
/// - `kind = 'loan_payment'` → expense. Rows of this kind that survive
///   [`push_kind_exclusion`] are exactly the repayment's outflow leg in the
///   cash-flow view, so this is the "$2,292/mo mortgage" as spending.
/// - **NULL category → expense, netted.** Uncategorised rows are almost always
///   spending; real income is regular and gets categorised. A stray
///   uncategorised deposit reads as negative spending — deliberately
///   conspicuous — rather than polluting the income bucket, until it's
///   categorised. (NULL kinds fall through the kind arms safely: `NULL =
///   'income'` is not true in SQL.)
/// - `transfer` rows (only the Correction survives the exclusion) → sign
///   fallback: positive is income, negative is expense. Corrections are
///   reconciled drift, so a positive one genuinely is money the ledger missed.
///
/// Invariant: `income - expense = SUM(amount)` over the included rows, so the
/// summary cards always add up.
const INCOME_EXPENSE: &str = "SUM(CASE \
        WHEN c.kind = 'income' THEN t.amount \
        WHEN c.kind = 'transfer' AND t.amount > 0 THEN t.amount \
        ELSE 0 END) AS income, \
     SUM(CASE \
        WHEN c.kind = 'income' THEN 0 \
        WHEN c.kind = 'transfer' THEN \
            CASE WHEN t.amount < 0 THEN -t.amount ELSE 0 END \
        ELSE -t.amount END) AS expense";

/// Opening Balance and inter-account transfers are bookkeeping movements, not
/// real income or spending, so reports drop every `kind = 'transfer'` category.
/// The lone exception is the seeded "Correction" category — also a transfer by
/// kind, but it stands for a genuine reconciled discrepancy the user wants to
/// see. Uncategorised rows (NULL kind) are always kept.
///
/// `kind = 'loan_payment'` (a repayment leg of a loan) depends on the view:
/// - **`cash_flow = false`** (true-cost view, the default): excluded exactly
///   like a transfer — only the loan's interest, a plain expense, is the cost.
/// - **`cash_flow = true`**: the outflow leg counts as an expense ("$2,292/mo
///   mortgage") while the matching inflow leg is ignored, and `kind = 'loan'`
///   accounts drop out entirely — their interest rows are already inside the
///   repayment amount, so counting both would double-count.
///
/// Appends the predicates and binds the Correction name; call it right after
/// [`push_filters`] so the `?` lands in positional order.
fn push_kind_exclusion(sql: &mut String, p: &mut Vec<Value>, cash_flow: bool) {
    if cash_flow {
        // NULL-kind rows must survive each predicate, hence the `IS NULL OR`
        // shape — `NOT (c.kind = … AND …)` would evaluate to NULL for them and
        // silently drop every uncategorised row.
        sql.push_str(" AND a.kind <> 'loan'");
        sql.push_str(" AND (c.kind IS NULL OR c.kind <> 'transfer' OR c.name = ?)");
        sql.push_str(" AND (c.kind IS NULL OR c.kind <> 'loan_payment' OR t.amount < 0)");
    } else {
        sql.push_str(
            " AND (c.kind IS NULL OR c.kind NOT IN ('transfer', 'loan_payment') OR c.name = ?)",
        );
    }
    p.push(Value::Text(CORRECTION_CATEGORY.to_string()));
}

/// Drop investment accounts ([`crate::commands::validate::INVESTMENT_KINDS`])
/// from a report query entirely — they're a net-worth concern (the sidebar's
/// Investments section), not a budgeting one, and their movement would drown
/// the spending picture.
/// Deliberately NOT part of [`push_kind_exclusion`]: that helper is shared with
/// the widget's single-account stats (`account_period_stats_impl`), where an
/// investment account the user explicitly pinned must keep reporting.
fn push_investment_exclusion(sql: &mut String) {
    sql.push_str(&format!(" AND a.kind NOT IN ({})", investment_kinds_sql()));
}

/// Sign-based money in/out for the Android widget — per-account cash movement,
/// deliberately not kind-bucketed like [`INCOME_EXPENSE`] (and the widget parses
/// the literal `inflow`/`outflow` JSON keys).
const SIGN_INOUT: &str = "SUM(CASE WHEN t.amount > 0 THEN t.amount ELSE 0 END) AS inflow, \
     SUM(CASE WHEN t.amount < 0 THEN -t.amount ELSE 0 END) AS outflow";

/// Inflow/outflow/net for one account over a date range, for the Android
/// home-screen widget. Excludes transfers (keeps Corrections), like the reports.
/// Single account, so currency is unambiguous (currency lives on the account).
#[derive(Debug, Clone, Serialize)]
pub struct AccountPeriodStats {
    /// `None` for the all-cash-flow-accounts card
    /// ([`all_accounts_period_stats_impl`]).
    pub account_id: Option<i64>,
    pub account_name: String,
    pub currency: String,
    /// Sum of positive amounts, cents (≥ 0).
    pub inflow: i64,
    /// Magnitude of negative amounts, cents (≥ 0).
    pub outflow: i64,
    /// `inflow - outflow` over the period, signed cents.
    pub net: i64,
    /// The account's current running balance — sum of ALL its transactions
    /// (all-time, transfers + corrections included), independent of the period.
    /// This is what the widget's "Total" shows.
    pub balance: i64,
}

pub fn account_period_stats_impl(
    conn: &Connection,
    account_id: i64,
    from: Option<String>,
    to: Option<String>,
) -> AppResult<AccountPeriodStats> {
    let (account_name, currency): (String, String) = conn
        .query_row(
            "SELECT name, currency FROM accounts WHERE id = ?1",
            [account_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| AppError::NotFound(format!("account {account_id}")))?;

    let mut sql = format!(
        "SELECT {SIGN_INOUT} FROM transactions t \
         JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id \
         WHERE 1=1"
    );
    let mut p: Vec<Value> = Vec::new();
    push_filters(&mut sql, &mut p, &[account_id], &[], from, to);
    // The widget always shows the default (true-cost) view.
    push_kind_exclusion(&mut sql, &mut p, false);

    // SUM over no rows is NULL — coalesce to 0.
    let (inflow, outflow): (i64, i64) = conn.query_row(&sql, params_from_iter(p), |r| {
        Ok((
            r.get::<_, Option<i64>>(0)?.unwrap_or(0),
            r.get::<_, Option<i64>>(1)?.unwrap_or(0),
        ))
    })?;

    // Running balance = sum of ALL the account's transactions (all-time, no
    // period filter, nothing excluded — it's the actual account balance).
    let balance: i64 = conn.query_row(
        "SELECT COALESCE(SUM(amount), 0) FROM transactions WHERE account_id = ?1",
        [account_id],
        |r| r.get(0),
    )?;

    Ok(AccountPeriodStats {
        account_id: Some(account_id),
        account_name,
        currency,
        inflow,
        outflow,
        net: inflow - outflow,
        balance,
    })
}

/// [`account_period_stats_impl`] across every cash-flow account at once — the
/// widget's "All cash-flow accounts" card. Scope matches the sidebar total and
/// the nightly summary: default-currency, non-investment accounts (a
/// cross-currency sum would be meaningless), transfers excluded (Corrections
/// kept). Balance = the sum of those accounts' running balances.
pub fn all_accounts_period_stats_impl(
    conn: &Connection,
    from: Option<String>,
    to: Option<String>,
) -> AppResult<AccountPeriodStats> {
    let currency = crate::commands::settings::get_impl(conn, "default_currency")?
        .unwrap_or_else(|| "AUD".to_string());

    let mut sql = format!(
        "SELECT {SIGN_INOUT} FROM transactions t \
         JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id \
         WHERE a.currency = ?"
    );
    let mut p: Vec<Value> = vec![Value::Text(currency.clone())];
    push_filters(&mut sql, &mut p, &[], &[], from, to);
    push_kind_exclusion(&mut sql, &mut p, false);
    push_investment_exclusion(&mut sql);

    // SUM over no rows is NULL — coalesce to 0.
    let (inflow, outflow): (i64, i64) = conn.query_row(&sql, params_from_iter(p), |r| {
        Ok((
            r.get::<_, Option<i64>>(0)?.unwrap_or(0),
            r.get::<_, Option<i64>>(1)?.unwrap_or(0),
        ))
    })?;

    // Combined running balance of the participating accounts (all-time, no
    // period filter, nothing category-excluded — actual account balances).
    let balance: i64 = conn.query_row(
        &format!(
            "SELECT COALESCE(SUM(t.amount), 0) FROM transactions t \
             JOIN accounts a ON a.id = t.account_id \
             WHERE a.currency = ?1 AND a.kind NOT IN ({})",
            investment_kinds_sql()
        ),
        [currency.as_str()],
        |r| r.get(0),
    )?;

    Ok(AccountPeriodStats {
        account_id: None,
        account_name: "All accounts".to_string(),
        currency,
        inflow,
        outflow,
        net: inflow - outflow,
        balance,
    })
}

/// One of the day's largest purchases — context lines for the phone's nightly
/// notification and grounding for its AI note.
#[derive(Debug, Clone, Serialize)]
pub struct DailyTopExpense {
    pub description: Option<String>,
    pub category_name: Option<String>,
    /// Spend magnitude, minor units (> 0).
    pub amount: i64,
}

/// The nightly-notification numbers: what went out on `date`, against the
/// recent norm. Scope is default-currency, non-investment accounts (a
/// cross-currency sum would be meaningless — same stance as the sidebar
/// total), with transfers excluded like the reports (Corrections kept).
/// Pending rows count: a tap captured this afternoon belongs in tonight's
/// summary.
#[derive(Debug, Clone, Serialize)]
pub struct DailySpendStats {
    pub date: String,
    pub currency: String,
    /// Total outflow magnitude on `date`, minor units (≥ 0).
    pub spent: i64,
    /// Number of outflow rows on `date`.
    pub tx_count: i64,
    /// Mean daily outflow over the 30 days before `date`, minor units.
    pub avg_spent_30d: i64,
    /// Up to the 3 largest outflows of the day.
    pub top_expenses: Vec<DailyTopExpense>,
}

pub fn daily_spend_stats_impl(conn: &Connection, date: &str) -> AppResult<DailySpendStats> {
    if !crate::commands::validate::is_iso_date(date) {
        return Err(AppError::Invalid(format!(
            "invalid date (expected YYYY-MM-DD): {date}"
        )));
    }
    let currency = crate::commands::settings::get_impl(conn, "default_currency")?
        .unwrap_or_else(|| "AUD".to_string());

    // Shared scope tail: default-currency accounts, no transfers (Corrections
    // kept), no investment kinds. `WHERE a.currency = ?` replaces the usual
    // `WHERE 1=1` seed; push_filters only ever appends `AND …`.
    let scoped = |from: &str, to: &str| {
        let mut sql = String::from(" WHERE a.currency = ?");
        let mut p: Vec<Value> = vec![Value::Text(currency.clone())];
        push_filters(&mut sql, &mut p, &[], &[], Some(from.into()), Some(to.into()));
        push_kind_exclusion(&mut sql, &mut p, false);
        push_investment_exclusion(&mut sql);
        (sql, p)
    };
    const FROM_LEDGER: &str = "FROM transactions t \
         JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id";
    const OUTFLOW_COUNT: &str = "SELECT \
         COALESCE(SUM(CASE WHEN t.amount < 0 THEN -t.amount ELSE 0 END), 0), \
         COALESCE(SUM(CASE WHEN t.amount < 0 THEN 1 ELSE 0 END), 0)";

    let (tail, p) = scoped(date, date);
    let (spent, tx_count): (i64, i64) = conn.query_row(
        &format!("{OUTFLOW_COUNT} {FROM_LEDGER}{tail}"),
        params_from_iter(p),
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    // The trailing 30-day window, dated by SQLite (no date crate in core).
    let (win_from, win_to): (String, String) = conn.query_row(
        "SELECT date(?1, '-30 days'), date(?1, '-1 day')",
        [date],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (tail, p) = scoped(&win_from, &win_to);
    let prior_spent: i64 = conn.query_row(
        &format!(
            "SELECT COALESCE(SUM(CASE WHEN t.amount < 0 THEN -t.amount ELSE 0 END), 0) \
             {FROM_LEDGER}{tail}"
        ),
        params_from_iter(p),
        |r| r.get(0),
    )?;

    let (tail, p) = scoped(date, date);
    let mut stmt = conn.prepare(&format!(
        "SELECT t.description, c.name, -t.amount {FROM_LEDGER}{tail} \
         AND t.amount < 0 ORDER BY t.amount ASC LIMIT 3"
    ))?;
    let top_expenses = stmt
        .query_map(params_from_iter(p), |r| {
            Ok(DailyTopExpense {
                description: r.get(0)?,
                category_name: r.get(1)?,
                amount: r.get(2)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    Ok(DailySpendStats {
        date: date.to_string(),
        currency,
        spent,
        tx_count,
        avg_spent_30d: prior_spent / 30,
        top_expenses,
    })
}

/// Aggregate the (filtered) ledger into per-currency, per-category
/// income/expense buckets (see [`INCOME_EXPENSE`]), carrying each category's
/// group for drill-down. Uncategorised rows and ungrouped categories fall out
/// as `None` ids.
pub fn category_breakdown_impl(
    conn: &Connection,
    account_ids: Vec<i64>,
    group_ids: Vec<i64>,
    from: Option<String>,
    to: Option<String>,
    cash_flow: bool,
) -> AppResult<Vec<CategoryBreakdownRow>> {
    let mut sql = format!(
        "SELECT a.currency, c.group_id, g.name, t.category_id, c.name, c.kind, {INCOME_EXPENSE} \
         FROM transactions t \
         JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id \
         LEFT JOIN category_groups g ON g.id = c.group_id \
         WHERE 1=1"
    );
    let mut p: Vec<Value> = Vec::new();
    push_filters(&mut sql, &mut p, &account_ids, &group_ids, from, to);
    push_kind_exclusion(&mut sql, &mut p, cash_flow);
    push_investment_exclusion(&mut sql);
    // One row per category (uncategorised collapses to its own NULL bucket).
    sql.push_str(" GROUP BY a.currency, c.group_id, t.category_id");
    sql.push_str(" ORDER BY a.currency ASC, expense DESC, income DESC");

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(p), |r| {
        Ok(CategoryBreakdownRow {
            currency: r.get(0)?,
            group_id: r.get(1)?,
            group_name: r.get(2)?,
            category_id: r.get(3)?,
            category_name: r.get(4)?,
            kind: r.get(5)?,
            income: r.get(6)?,
            expense: r.get(7)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// Aggregate the (filtered) ledger into per-currency, per-month income/expense
/// totals, ordered oldest-first so the trend chart reads left-to-right.
pub fn monthly_totals_impl(
    conn: &Connection,
    account_ids: Vec<i64>,
    group_ids: Vec<i64>,
    from: Option<String>,
    to: Option<String>,
    cash_flow: bool,
) -> AppResult<Vec<MonthlyTotalRow>> {
    let mut sql = format!(
        "SELECT a.currency, strftime('%Y-%m', t.date) AS month, {INCOME_EXPENSE} \
         FROM transactions t \
         JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id \
         WHERE 1=1"
    );
    let mut p: Vec<Value> = Vec::new();
    push_filters(&mut sql, &mut p, &account_ids, &group_ids, from, to);
    push_kind_exclusion(&mut sql, &mut p, cash_flow);
    push_investment_exclusion(&mut sql);
    sql.push_str(" GROUP BY a.currency, month");
    sql.push_str(" ORDER BY a.currency ASC, month ASC");

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(p), |r| {
        Ok(MonthlyTotalRow {
            currency: r.get(0)?,
            month: r.get(1)?,
            income: r.get(2)?,
            expense: r.get(3)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// One (currency, account) bucket of the filtered ledger — expenses paid from /
/// income received into the account, with the same exclusions and kind-based
/// netting as the sibling reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AccountBreakdownRow {
    pub account_id: i64,
    pub account_name: String,
    /// The account's kind (checking/savings/loan/…), not a category kind.
    pub kind: String,
    pub currency: String,
    /// Signed net income, cents (see [`CategoryBreakdownRow`]).
    pub income: i64,
    /// Signed net spending, cents (see [`CategoryBreakdownRow`]).
    pub expense: i64,
}

/// Aggregate the (filtered) ledger into per-account income/expense buckets.
/// Currency comes with the account, so rows are naturally per-currency too.
pub fn account_breakdown_impl(
    conn: &Connection,
    account_ids: Vec<i64>,
    from: Option<String>,
    to: Option<String>,
    cash_flow: bool,
) -> AppResult<Vec<AccountBreakdownRow>> {
    let mut sql = format!(
        "SELECT t.account_id, a.name, a.kind, a.currency, {INCOME_EXPENSE} \
         FROM transactions t \
         JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id \
         WHERE 1=1"
    );
    let mut p: Vec<Value> = Vec::new();
    push_filters(&mut sql, &mut p, &account_ids, &[], from, to);
    push_kind_exclusion(&mut sql, &mut p, cash_flow);
    push_investment_exclusion(&mut sql);
    sql.push_str(" GROUP BY t.account_id");
    sql.push_str(" ORDER BY a.currency ASC, expense DESC, income DESC");

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(p), |r| {
        Ok(AccountBreakdownRow {
            account_id: r.get(0)?,
            account_name: r.get(1)?,
            kind: r.get(2)?,
            currency: r.get(3)?,
            income: r.get(4)?,
            expense: r.get(5)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
}

/// One (currency, payee) bucket. `payee` is the *normalised* description —
/// [`crate::commands::ai_rules::normalise_description`], the same key the AI
/// rule generator groups by — so "SHELL 1234 04/06" and "SHELL 5678 11/06"
/// merge into one merchant. `example` keeps one raw description for display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PayeeBreakdownRow {
    pub currency: String,
    pub payee: String,
    pub example: String,
    /// How many transactions merged into this bucket.
    pub count: usize,
    /// Signed net income, cents (see [`CategoryBreakdownRow`]).
    pub income: i64,
    /// Signed net spending, cents — a merchant's refund reduces its spend.
    pub expense: i64,
}

/// Aggregate the (filtered) ledger into per-currency, per-merchant buckets —
/// "where does the money actually go", by counterparty rather than category.
/// Rows with no usable description are skipped (they can't name a merchant);
/// exclusions match the sibling reports. Grouping happens in Rust because the
/// normalisation does.
pub fn payee_breakdown_impl(
    conn: &Connection,
    account_ids: Vec<i64>,
    from: Option<String>,
    to: Option<String>,
    cash_flow: bool,
) -> AppResult<Vec<PayeeBreakdownRow>> {
    use std::collections::HashMap;

    let mut sql = String::from(
        "SELECT a.currency, t.description, t.amount, c.kind \
         FROM transactions t \
         JOIN accounts a ON a.id = t.account_id \
         LEFT JOIN categories c ON c.id = t.category_id \
         WHERE t.description IS NOT NULL AND TRIM(t.description) <> ''",
    );
    let mut p: Vec<Value> = Vec::new();
    push_filters(&mut sql, &mut p, &account_ids, &[], from, to);
    push_kind_exclusion(&mut sql, &mut p, cash_flow);
    push_investment_exclusion(&mut sql);

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(p), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;

    let mut buckets: HashMap<(String, String), PayeeBreakdownRow> = HashMap::new();
    for row in rows {
        let (currency, description, amount, kind) = row?;
        let payee = crate::commands::ai_rules::normalise_description(&description);
        let bucket = buckets
            .entry((currency.clone(), payee.clone()))
            .or_insert_with(|| PayeeBreakdownRow {
                currency,
                payee,
                example: description,
                count: 0,
                income: 0,
                expense: 0,
            });
        bucket.count += 1;
        // Same rule as INCOME_EXPENSE, evaluated in Rust because the payee
        // grouping is: income by kind, the Correction (the only surviving
        // transfer) by sign, everything else — expenses, loan legs, and
        // uncategorised rows — netted into expense.
        match kind.as_deref() {
            Some("income") => bucket.income += amount,
            Some("transfer") if amount > 0 => bucket.income += amount,
            _ => bucket.expense += -amount,
        }
    }

    let mut out: Vec<PayeeBreakdownRow> = buckets.into_values().collect();
    // Biggest spend first within a currency; payee name as a stable tiebreak.
    out.sort_by(|a, b| {
        a.currency
            .cmp(&b.currency)
            .then(b.expense.cmp(&a.expense))
            .then(b.income.cmp(&a.income))
            .then(a.payee.cmp(&b.payee))
    });
    Ok(out)
}

/// One point on a balance-over-time line: the running ledger balance at a bucket
/// boundary. `date` is the bucket's anchor as `YYYY-MM-DD` so the frontend plots
/// a real time axis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BalanceHistoryPoint {
    pub date: String,
    pub balance: i64,
}

/// A balance-over-time line for one currency: the *combined* running balance of
/// the selected accounts that share this currency, bucketed at `bucket`
/// resolution. Balances are never combined across currencies, so each currency
/// present yields its own series (mirroring the rest of this module).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BalanceHistorySeries {
    pub currency: String,
    /// `"day"`, `"week"`, or `"month"` — chosen from the requested span.
    pub bucket: String,
    pub points: Vec<BalanceHistoryPoint>,
}

/// The SQL that anchors a transaction's `date` to its bucket, as a real
/// `YYYY-MM-DD`. Week anchors to the Sunday on/after the date (a Mon–Sun week
/// labelled by its closing Sunday); month to the first of the month.
fn bucket_expr(bucket: &str) -> &'static str {
    match bucket {
        "week" => "date(date, 'weekday 0')",
        "month" => "date(date, 'start of month')",
        _ => "date(date)",
    }
}

/// Pick the bucket resolution from the window span in days: day up to ~3 months,
/// week up to ~2 years, month beyond. Keeps the point count bounded and the line
/// readable regardless of the range.
fn pick_bucket(span_days: f64) -> &'static str {
    if span_days <= 92.0 {
        "day"
    } else if span_days <= 730.0 {
        "week"
    } else {
        "month"
    }
}

/// Per-account running-balance timelines over a window — the shared core of
/// [`balance_history_impl`] and [`net_worth_history_impl`]: effective window →
/// bucket resolution, per-account carry-in, and each account's ascending
/// `(bucket_date, running_balance)` timeline.
struct AccountTimelines {
    bucket: &'static str,
    /// Balance entering the window per account (empty when `from` is `None` —
    /// the window is open-ended and carry is 0).
    carry: std::collections::HashMap<i64, i64>,
    timelines: std::collections::HashMap<i64, Vec<(String, i64)>>,
}

impl AccountTimelines {
    /// The account's carried-forward balance as of bucket date `d`.
    fn balance(&self, account_id: i64, d: &str) -> i64 {
        balance_at(
            self.timelines.get(&account_id),
            self.carry.get(&account_id).copied().unwrap_or(0),
            d,
        )
    }
}

/// Compute [`AccountTimelines`] for `ids`. `None` when the accounts have no
/// transactions at all (no window can be derived).
fn account_timelines(
    conn: &Connection,
    ids: &[i64],
    from: &Option<String>,
    to: &Option<String>,
) -> AppResult<Option<AccountTimelines>> {
    use std::collections::HashMap;

    let id_ph = vec!["?"; ids.len()].join(", ");

    // Effective window + bucket resolution. Missing bounds fall back to the
    // data's own min/max date so the span is always well-defined.
    let (min_date, max_date): (Option<String>, Option<String>) = conn.query_row(
        &format!("SELECT MIN(date), MAX(date) FROM transactions WHERE account_id IN ({id_ph})"),
        params_from_iter(ids.iter().copied()),
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (Some(eff_from), Some(eff_to)) =
        (from.clone().or(min_date), to.clone().or(max_date))
    else {
        return Ok(None); // no transactions at all
    };
    let span_days: f64 = conn.query_row(
        "SELECT COALESCE(julianday(?1) - julianday(?2), 0)",
        params_from_iter([Value::Text(eff_to), Value::Text(eff_from)]),
        |r| r.get(0),
    )?;
    let bucket = pick_bucket(span_days);

    // Carry-in per account: the balance entering the window (everything before
    // `from`). Absent `from` → the window is open-ended and carry is 0.
    let mut carry: HashMap<i64, i64> = HashMap::new();
    if let Some(f) = from {
        let mut cp: Vec<Value> = ids.iter().map(|i| Value::Integer(*i)).collect();
        cp.push(Value::Text(f.clone()));
        let sql = format!(
            "SELECT account_id, COALESCE(SUM(amount), 0) FROM transactions \
             WHERE account_id IN ({id_ph}) AND date < ? GROUP BY account_id"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(cp), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (id, bal) = row?;
            carry.insert(id, bal);
        }
    }

    // Per-account, per-bucket net movement inside the window, accumulated into
    // a running-balance timeline (seeded from carry-in).
    let bexpr = bucket_expr(bucket);
    let mut np: Vec<Value> = ids.iter().map(|i| Value::Integer(*i)).collect();
    let mut nsql = format!(
        "SELECT account_id, {bexpr} AS b, SUM(amount) AS net FROM transactions \
         WHERE account_id IN ({id_ph})"
    );
    if let Some(f) = from {
        nsql.push_str(" AND date >= ?");
        np.push(Value::Text(f.clone()));
    }
    if let Some(t) = to {
        nsql.push_str(" AND date <= ?");
        np.push(Value::Text(t.clone()));
    }
    nsql.push_str(" GROUP BY account_id, b ORDER BY account_id, b");

    let mut timelines: HashMap<i64, Vec<(String, i64)>> = HashMap::new();
    {
        let mut stmt = conn.prepare(&nsql)?;
        let rows = stmt.query_map(params_from_iter(np), |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
        })?;
        // Rows arrive grouped by account then bucket, so a running total resets at
        // each account boundary.
        let mut cur: Option<i64> = None;
        let mut running = 0i64;
        for row in rows {
            let (acct, b, net) = row?;
            if cur != Some(acct) {
                cur = Some(acct);
                running = carry.get(&acct).copied().unwrap_or(0);
            }
            running += net;
            timelines.entry(acct).or_default().push((b, running));
        }
    }

    Ok(Some(AccountTimelines {
        bucket,
        carry,
        timelines,
    }))
}

/// The account's running balance as of bucket date `d`: the value at the latest
/// timeline entry on or before `d`, or the pre-window `carry` if it has no
/// activity yet. `timeline` is sorted ascending by date.
fn balance_at(timeline: Option<&Vec<(String, i64)>>, carry: i64, d: &str) -> i64 {
    let Some(tl) = timeline else {
        return carry;
    };
    let idx = tl.partition_point(|(date, _)| date.as_str() <= d);
    if idx == 0 {
        carry
    } else {
        tl[idx - 1].1
    }
}

/// Balance-over-time for the Reports line chart: the combined running ledger
/// balance of the selected accounts, one series per currency. Empty `account_ids`
/// means all accounts.
///
/// Unlike the spending/income reports above, **nothing is excluded** — transfers
/// and the Opening Balance row are counted, since this is the actual account
/// balance (the last point equals the account's current balance, matching the
/// sidebar). The running total is seeded with each account's *carry-in* (the sum
/// of everything before `from`), so the first plotted point reflects the balance
/// entering the window, not just the movement inside it. Accounts of different
/// currencies never combine into one line.
pub fn balance_history_impl(
    conn: &Connection,
    account_ids: Vec<i64>,
    from: Option<String>,
    to: Option<String>,
) -> AppResult<Vec<BalanceHistorySeries>> {
    use std::collections::{BTreeMap, BTreeSet};

    // 1. Which accounts, and their currency. Empty selection = all accounts.
    // Investment accounts never plot here (same exclusion as the aggregations —
    // this query selects accounts, not transactions, so it can't reuse
    // push_investment_exclusion's `a.`-prefixed predicate).
    let mut acct_sql = format!(
        "SELECT id, currency FROM accounts WHERE kind NOT IN ({})",
        investment_kinds_sql(),
    );
    let mut ap: Vec<Value> = Vec::new();
    if !account_ids.is_empty() {
        let ph = vec!["?"; account_ids.len()].join(", ");
        acct_sql.push_str(&format!(" AND id IN ({ph})"));
        for id in &account_ids {
            ap.push(Value::Integer(*id));
        }
    }
    acct_sql.push_str(" ORDER BY id");
    let accounts: Vec<(i64, String)> = {
        let mut stmt = conn.prepare(&acct_sql)?;
        let rows = stmt
            .query_map(params_from_iter(ap), |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    if accounts.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = accounts.iter().map(|(id, _)| *id).collect();

    // 2–4. Window/bucket, carry-in, per-account running-balance timelines.
    let Some(tl) = account_timelines(conn, &ids, &from, &to)? else {
        return Ok(Vec::new()); // no transactions at all
    };

    // 5. Combine into one line per currency: at each bucket date present for the
    //    currency, sum every account's carried-forward balance.
    let mut by_ccy: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (id, ccy) in &accounts {
        by_ccy.entry(ccy.clone()).or_default().push(*id);
    }

    let mut out: Vec<BalanceHistorySeries> = Vec::new();
    for (ccy, accs) in by_ccy {
        let mut dates: BTreeSet<String> = BTreeSet::new();
        for a in &accs {
            if let Some(t) = tl.timelines.get(a) {
                for (d, _) in t {
                    dates.insert(d.clone());
                }
            }
        }
        if dates.is_empty() {
            continue;
        }
        let points = dates
            .iter()
            .map(|d| {
                let balance: i64 = accs.iter().map(|a| tl.balance(*a, d)).sum();
                BalanceHistoryPoint { date: d.clone(), balance }
            })
            .collect();
        out.push(BalanceHistorySeries {
            currency: ccy,
            bucket: tl.bucket.to_string(),
            points,
        });
    }
    Ok(out)
}

/// One point on an account's net-worth series: the account's carried-forward
/// balance at a bucket date, valued in the report's quote currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NetWorthPoint {
    pub date: String,
    /// Minor units (2-decimal) of the quote currency.
    pub value: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NetWorthSeries {
    pub account_id: i64,
    pub account_name: String,
    /// Account kind (checking/…/crypto) — drives the chart's colour families.
    pub kind: String,
    /// The account's native currency, for tooltips/caveats.
    pub currency: String,
    /// One point per bucket date in the union across ALL series (fill-forward),
    /// so the frontend can stack the series directly.
    pub points: Vec<NetWorthPoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NetWorthHistory {
    pub quote_currency: String,
    pub bucket: String,
    pub series: Vec<NetWorthSeries>,
    /// True when at least one non-zero crypto balance was valued from a rate
    /// clamped to the earliest stored price (its bucket date predates the ~365
    /// days of coverage). The chart surfaces this as a warning so a
    /// "locked to the earliest known rate" value isn't read as exact.
    pub rates_clamped: bool,
}

/// Net worth over time: every account's running balance (crypto INCLUDED,
/// unlike [`balance_history_impl`]) valued in the `default_currency` setting,
/// one series per account so the frontend can stack them.
///
/// Valuation, not budgeting — nothing is excluded, like the balance history.
/// Crypto balances convert through the stored daily rates ([`exchange_rates::
/// rate_history`]); the rate for a date is the latest on or before it. Known
/// limitations, all deliberate:
/// - a crypto account with NO stored rates is omitted entirely (a flat-zero
///   line would be a lie; the sidebar shows no ≈value for it either);
/// - a crypto balance on a date that predates rate coverage (only ~365 days
///   backfill on the free tier) is valued at the EARLIEST stored rate — an
///   approximation, so those points are flagged via `rates_clamped` and the
///   chart warns. (Backfilling older rates into `exchange_rates` — e.g. a
///   one-off historical CSV — extends coverage and clears the warning.)
/// - fiat accounts in a non-default currency count at 1:1 face value (no fiat
///   rates are stored yet).
///
/// Accounts with no activity and a zero carry are skipped (legend noise).
pub fn net_worth_history_impl(
    conn: &Connection,
    account_ids: Vec<i64>,
    from: Option<String>,
    to: Option<String>,
) -> AppResult<NetWorthHistory> {
    use std::collections::BTreeSet;

    let quote = crate::commands::settings::get_impl(conn, "default_currency")?
        .unwrap_or_else(|| "AUD".to_string());
    let empty = |quote: String| NetWorthHistory {
        quote_currency: quote,
        bucket: "day".to_string(),
        series: Vec::new(),
        rates_clamped: false,
    };

    // Which accounts — crypto included. Empty selection = all accounts.
    let mut acct_sql = String::from("SELECT id, name, kind, currency FROM accounts WHERE 1=1");
    let mut ap: Vec<Value> = Vec::new();
    if !account_ids.is_empty() {
        let ph = vec!["?"; account_ids.len()].join(", ");
        acct_sql.push_str(&format!(" AND id IN ({ph})"));
        for id in &account_ids {
            ap.push(Value::Integer(*id));
        }
    }
    acct_sql.push_str(" ORDER BY id");
    let accounts: Vec<(i64, String, String, String)> = {
        let mut stmt = conn.prepare(&acct_sql)?;
        let rows = stmt
            .query_map(params_from_iter(ap), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows
    };
    if accounts.is_empty() {
        return Ok(empty(quote));
    }
    let ids: Vec<i64> = accounts.iter().map(|(id, ..)| *id).collect();

    let Some(tl) = account_timelines(conn, &ids, &from, &to)? else {
        return Ok(empty(quote)); // no transactions at all
    };

    // The union of bucket dates across all accounts: every series carries a
    // point for every one of these (fill-forward via the timeline lookup).
    let dates: BTreeSet<String> = tl
        .timelines
        .values()
        .flat_map(|t| t.iter().map(|(d, _)| d.clone()))
        .collect();
    if dates.is_empty() {
        return Ok(empty(quote));
    }

    let rates = crate::commands::exchange_rates::rate_history(conn, &quote)?;
    // The quote is a fiat currency → 2-decimal minor units (the TS mirror of
    // this conversion is cryptoToQuoteMinor in src/utils/money.ts).
    let quote_scale = 10f64.powi(crate::commands::exchange_rates::decimals_for(&quote) as i32);

    let mut rates_clamped = false;
    let mut series: Vec<NetWorthSeries> = Vec::new();
    for (id, name, kind, currency) in &accounts {
        // No activity in the window and nothing carried in → an all-zero flat
        // line that only adds legend noise. Skip it.
        if !tl.timelines.contains_key(id) && tl.carry.get(id).copied().unwrap_or(0) == 0 {
            continue;
        }
        let crypto_history = if kind == "crypto" {
            match rates.get(currency) {
                Some(h) => Some(h.as_slice()),
                None => continue, // no rates at all → omit rather than plot 0
            }
        } else {
            None
        };
        // The earliest date we have a rate for this coin — anything before it is
        // valued at that rate (clamped), which we flag.
        let earliest_rate = crypto_history.and_then(|h| h.first().map(|(d, _)| d.clone()));
        let points = dates
            .iter()
            .map(|d| {
                let bal = tl.balance(*id, d);
                let value = match crypto_history {
                    Some(h) => {
                        // A non-zero balance priced before coverage begins is
                        // locked to the earliest known rate — an approximation.
                        if bal != 0 && earliest_rate.as_deref().is_some_and(|e| d.as_str() < e) {
                            rates_clamped = true;
                        }
                        // rate_at is Some for a non-empty history by contract.
                        let rate = crate::commands::exchange_rates::rate_at(h, d)
                            .unwrap_or_default();
                        ((bal as f64) / 1e8 * rate * quote_scale).round() as i64
                    }
                    None => bal,
                };
                NetWorthPoint {
                    date: d.clone(),
                    value,
                }
            })
            .collect();
        series.push(NetWorthSeries {
            account_id: *id,
            account_name: name.clone(),
            kind: kind.clone(),
            currency: currency.clone(),
            points,
        });
    }

    Ok(NetWorthHistory {
        quote_currency: quote,
        bucket: tl.bucket.to_string(),
        series,
        rates_clamped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{categories, category_groups, transactions};
    use crate::db::open_in_memory;
    use crate::models::{CategoryFields, CategoryGroupFields, TransactionFields};

    // Bare account (no Opening Balance row) so reports aggregate only the rows
    // these tests create; opening behaviour lives in the accounts/balance tests.
    fn account(conn: &mut Connection, name: &str, currency: &str) -> i64 {
        account_kind(conn, name, "checking", currency)
    }

    fn account_kind(conn: &mut Connection, name: &str, kind: &str, currency: &str) -> i64 {
        conn.execute(
            "INSERT INTO accounts (name, kind, currency, created_at)
             VALUES (?1, ?2, ?3, datetime('now'))",
            rusqlite::params![name, kind, currency],
        )
        .unwrap();
        conn.last_insert_rowid()
    }

    fn group(conn: &mut Connection, name: &str) -> i64 {
        category_groups::create_impl(conn, CategoryGroupFields { name: name.into() })
            .unwrap()
            .id
    }

    fn category(conn: &mut Connection, name: &str, group_id: Option<i64>) -> i64 {
        category_kind(conn, name, "expense", group_id)
    }

    fn category_kind(
        conn: &mut Connection,
        name: &str,
        kind: &str,
        group_id: Option<i64>,
    ) -> i64 {
        categories::create_impl(
            conn,
            CategoryFields {
                name: name.into(),
                kind: kind.into(),
                group_id,
            },
        )
        .unwrap()
        .id
    }

    fn txn(
        conn: &mut Connection,
        account_id: i64,
        date: &str,
        amount: i64,
        category_id: Option<i64>,
    ) {
        transactions::create_impl(
            conn,
            TransactionFields {
                date: date.into(),
                amount,
                account_id,
                category_id,
                description: None,
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();
    }

    fn find<'a>(
        rows: &'a [CategoryBreakdownRow],
        category_id: Option<i64>,
    ) -> Option<&'a CategoryBreakdownRow> {
        rows.iter().find(|r| r.category_id == category_id)
    }

    #[test]
    fn nets_refunds_within_an_expense_category() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let food = category(&mut conn, "Food", None);
        // Two spends and one refund against the same category: the refund
        // reduces the expense and must NOT leak into income.
        txn(&mut conn, acct, "2026-01-05", -1000, Some(food));
        txn(&mut conn, acct, "2026-01-10", -500, Some(food));
        txn(&mut conn, acct, "2026-01-12", 200, Some(food));

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let f = find(&rows, Some(food)).unwrap();
        assert_eq!(f.expense, 1300);
        assert_eq!(f.income, 0);
        assert_eq!(f.currency, "AUD");
    }

    #[test]
    fn net_positive_expense_category_shows_negative_expense() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let care = category(&mut conn, "Childcare", None);
        // A refund bigger than the period's spend: negative expense, no clamp.
        txn(&mut conn, acct, "2026-01-05", -500, Some(care));
        txn(&mut conn, acct, "2026-01-20", 800, Some(care));

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let c = find(&rows, Some(care)).unwrap();
        assert_eq!(c.expense, -300);
        assert_eq!(c.income, 0);

        let monthly = monthly_totals_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let jan = monthly.iter().find(|r| r.month == "2026-01").unwrap();
        assert_eq!(jan.expense, -300);
        assert_eq!(jan.income, 0);
    }

    #[test]
    fn income_category_nets_reversals() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let salary = category_kind(&mut conn, "Salary", "income", None);
        txn(&mut conn, acct, "2026-01-15", 5000_00, Some(salary));
        // An overpayment clawed back: reduces income, never shows as expense.
        txn(&mut conn, acct, "2026-01-20", -500_00, Some(salary));

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let s = find(&rows, Some(salary)).unwrap();
        assert_eq!(s.income, 4500_00);
        assert_eq!(s.expense, 0);
    }

    #[test]
    fn uncategorised_nets_into_expense_never_income() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        // Uncategorised rows are treated as spending by default: deposits net
        // against the spends instead of reading as income.
        txn(&mut conn, acct, "2026-01-05", 200, None);
        txn(&mut conn, acct, "2026-01-06", -300, None);

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let u = find(&rows, None).unwrap();
        assert_eq!(u.income, 0);
        assert_eq!(u.expense, 100);
    }

    #[test]
    fn uncategorised_deposit_reads_as_negative_spending() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        // A lone uncategorised deposit: conspicuous negative spending, not
        // income, until the user categorises it.
        txn(&mut conn, acct, "2026-01-05", 5000, None);

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let u = find(&rows, None).unwrap();
        assert_eq!(u.income, 0);
        assert_eq!(u.expense, -5000);
    }

    #[test]
    fn income_minus_expense_always_sums_to_included_net() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let salary = category_kind(&mut conn, "Salary", "income", None);
        let food = category(&mut conn, "Food", None);
        let correction = crate::commands::seed::ensure_correction_category(&conn).unwrap();
        txn(&mut conn, acct, "2026-01-01", 5000_00, Some(salary));
        txn(&mut conn, acct, "2026-01-02", -200_00, Some(salary)); // reversal
        txn(&mut conn, acct, "2026-01-03", -1000, Some(food));
        txn(&mut conn, acct, "2026-01-04", 300, Some(food)); // refund
        txn(&mut conn, acct, "2026-01-05", 200, None); // uncategorised in
        txn(&mut conn, acct, "2026-01-06", -300, None); // uncategorised out
        txn(&mut conn, acct, "2026-01-07", -250, Some(correction));
        let included_net = 5000_00 - 200_00 - 1000 + 300 + 200 - 300 - 250;

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let breakdown_net: i64 = rows.iter().map(|r| r.income - r.expense).sum();
        assert_eq!(breakdown_net, included_net);

        let monthly = monthly_totals_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let monthly_net: i64 = monthly.iter().map(|r| r.income - r.expense).sum();
        assert_eq!(monthly_net, included_net);
    }

    #[test]
    fn rolls_group_and_keeps_uncategorised_and_ungrouped_apart() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let essentials = group(&mut conn, "Essentials");
        let groceries = category(&mut conn, "Groceries", Some(essentials));
        let rent = category(&mut conn, "Rent", Some(essentials));
        let hobby = category(&mut conn, "Hobby", None); // ungrouped
        txn(&mut conn, acct, "2026-01-01", -100, Some(groceries));
        txn(&mut conn, acct, "2026-01-02", -200, Some(rent));
        txn(&mut conn, acct, "2026-01-03", -50, Some(hobby));
        txn(&mut conn, acct, "2026-01-04", -30, None); // uncategorised

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();

        // Both Essentials categories carry the group id/name for frontend rollup.
        let g = find(&rows, Some(groceries)).unwrap();
        assert_eq!(g.group_id, Some(essentials));
        assert_eq!(g.group_name.as_deref(), Some("Essentials"));

        // Ungrouped category: group is None but it's still its own category row.
        let h = find(&rows, Some(hobby)).unwrap();
        assert_eq!(h.group_id, None);
        assert_eq!(h.expense, 50);

        // Uncategorised: both ids None.
        let u = find(&rows, None).unwrap();
        assert_eq!(u.group_id, None);
        assert_eq!(u.category_name, None);
        assert_eq!(u.expense, 30);
    }

    #[test]
    fn excludes_transfers_and_opening_balance_but_keeps_corrections() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let food = category(&mut conn, "Food", None); // kind = expense
        let xfer = category_kind(&mut conn, "Transfer Between Accounts", "transfer", None);
        let opening = category_kind(&mut conn, "Opening Balance", "transfer", None);
        // Seeded Correction: also kind = transfer, but a real reconciled movement.
        let correction = crate::commands::seed::ensure_correction_category(&conn).unwrap();

        txn(&mut conn, acct, "2026-01-01", -1000, Some(food));
        txn(&mut conn, acct, "2026-01-02", -5000, Some(xfer)); // transfer out
        txn(&mut conn, acct, "2026-01-03", 100_000, Some(opening)); // opening inflow
        txn(&mut conn, acct, "2026-01-04", -250, Some(correction)); // correction out
        txn(&mut conn, acct, "2026-01-05", -30, None); // uncategorised
        txn(&mut conn, acct, "2026-01-06", 100, Some(correction)); // correction in

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        // Transfers + opening balance are dropped...
        assert!(find(&rows, Some(xfer)).is_none());
        assert!(find(&rows, Some(opening)).is_none());
        // ...real spend, the correction, and uncategorised rows are kept. The
        // correction's kind is 'transfer', so it buckets by sign, per side.
        assert_eq!(find(&rows, Some(food)).unwrap().expense, 1000);
        assert_eq!(find(&rows, Some(correction)).unwrap().expense, 250);
        assert_eq!(find(&rows, Some(correction)).unwrap().income, 100);
        assert_eq!(find(&rows, None).unwrap().expense, 30);

        // Monthly totals exclude the same rows: the 100000 opening inflow and the
        // 5000 transfer are gone, leaving expense 1000 + 250 + 30 = 1280 and the
        // positive correction as income 100.
        let monthly = monthly_totals_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let jan = monthly.iter().find(|r| r.month == "2026-01").unwrap();
        assert_eq!(jan.expense, 1280);
        assert_eq!(jan.income, 100);
    }

    /// The canonical loan month: a repayment leaves checking (loan_payment kind),
    /// its twin lands in the loan account, and the bank charges interest there.
    /// Returns (checking, loan, mortgage_cat, interest_cat, groceries_cat).
    fn loan_fixture(conn: &mut Connection) -> (i64, i64, i64, i64, i64) {
        let checking = account(conn, "Offset", "AUD");
        let loan = account_kind(conn, "Loan Fixed", "loan", "AUD");
        let mortgage = category_kind(conn, "Mortgage Payment", "loan_payment", None);
        let interest = category(conn, "Bank Fees & Interest", None);
        let groceries = category(conn, "Groceries", None);
        txn(conn, checking, "2026-06-25", -2292_00, Some(mortgage)); // repayment out
        txn(conn, loan, "2026-06-25", 2292_00, Some(mortgage)); // repayment in
        txn(conn, loan, "2026-06-24", -1822_03, Some(interest)); // interest charged
        txn(conn, checking, "2026-06-10", -1000, Some(groceries)); // ordinary spend
        (checking, loan, mortgage, interest, groceries)
    }

    #[test]
    fn loan_payment_excluded_by_default_but_loan_account_interest_counted() {
        let mut conn = open_in_memory().unwrap();
        let (_, _, mortgage, interest, groceries) = loan_fixture(&mut conn);

        // True-cost view: the repayment pair vanishes like a transfer; the
        // interest is the loan's real cost and stays.
        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        assert!(find(&rows, Some(mortgage)).is_none());
        assert_eq!(find(&rows, Some(interest)).unwrap().expense, 1822_03);
        assert_eq!(find(&rows, Some(groceries)).unwrap().expense, 1000);
    }

    #[test]
    fn cash_flow_counts_loan_payment_outflow_and_drops_loan_accounts() {
        let mut conn = open_in_memory().unwrap();
        let (checking, _, mortgage, interest, groceries) = loan_fixture(&mut conn);
        let xfer = category_kind(&mut conn, "Transfer Between Accounts", "transfer", None);
        txn(&mut conn, checking, "2026-06-12", -500, Some(xfer));

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, true).unwrap();
        // Only the outflow leg counts — the +2292.00 twin sits in the loan
        // account, which is excluded wholesale.
        let m = find(&rows, Some(mortgage)).unwrap();
        assert_eq!(m.expense, 2292_00);
        assert_eq!(m.income, 0);
        // Interest lives in the loan account: gone (it's inside the 2292.00).
        assert!(find(&rows, Some(interest)).is_none());
        // Ordinary transfers stay excluded in both views.
        assert!(find(&rows, Some(xfer)).is_none());
        assert_eq!(find(&rows, Some(groceries)).unwrap().expense, 1000);
    }

    #[test]
    fn cash_flow_ignores_positive_loan_payment_legs_everywhere() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let mortgage = category_kind(&mut conn, "Mortgage Payment", "loan_payment", None);
        // A refunded repayment lands back in a NON-loan account: still not income.
        txn(&mut conn, acct, "2026-06-25", 100, Some(mortgage));

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, true).unwrap();
        assert!(find(&rows, Some(mortgage)).is_none());
    }

    #[test]
    fn cash_flow_excludes_every_loan_account_row_but_keeps_uncategorised_elsewhere() {
        let mut conn = open_in_memory().unwrap();
        let checking = account(&mut conn, "Offset", "AUD");
        let loan = account_kind(&mut conn, "Loan Fixed", "loan", "AUD");
        txn(&mut conn, loan, "2026-06-24", -150, None); // uncategorised, loan acct
        txn(&mut conn, checking, "2026-06-24", -30, None); // uncategorised, checking

        // Default view keeps both; cash flow drops the loan account's row only.
        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        assert_eq!(find(&rows, None).unwrap().expense, 180);
        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, true).unwrap();
        assert_eq!(find(&rows, None).unwrap().expense, 30);
    }

    #[test]
    fn cash_flow_keeps_corrections() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let correction = crate::commands::seed::ensure_correction_category(&conn).unwrap();
        txn(&mut conn, acct, "2026-06-01", -250, Some(correction));

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, true).unwrap();
        assert_eq!(find(&rows, Some(correction)).unwrap().expense, 250);
    }

    #[test]
    fn monthly_totals_cash_flow_toggle() {
        let mut conn = open_in_memory().unwrap();
        loan_fixture(&mut conn);

        // True cost: interest + groceries; the repayment pair nets out of view.
        let rows = monthly_totals_impl(&conn, vec![], vec![], None, None, false).unwrap();
        let jun = rows.iter().find(|r| r.month == "2026-06").unwrap();
        assert_eq!(jun.expense, 1822_03 + 1000);
        assert_eq!(jun.income, 0);

        // Cash flow: the full repayment + groceries; the loan account drops out.
        let rows = monthly_totals_impl(&conn, vec![], vec![], None, None, true).unwrap();
        let jun = rows.iter().find(|r| r.month == "2026-06").unwrap();
        assert_eq!(jun.expense, 2292_00 + 1000);
        assert_eq!(jun.income, 0);
    }

    #[test]
    fn segments_by_currency_and_never_sums_across() {
        let mut conn = open_in_memory().unwrap();
        let aud = account(&mut conn, "AUD acct", "AUD");
        let usd = account(&mut conn, "USD acct", "USD");
        let food = category(&mut conn, "Food", None);
        txn(&mut conn, aud, "2026-01-05", -1000, Some(food));
        txn(&mut conn, usd, "2026-01-05", -700, Some(food));

        let rows = category_breakdown_impl(&conn, vec![], vec![], None, None, false).unwrap();
        // The same category appears once per currency, never merged.
        let by_currency: Vec<(&str, i64)> = rows
            .iter()
            .filter(|r| r.category_id == Some(food))
            .map(|r| (r.currency.as_str(), r.expense))
            .collect();
        assert!(by_currency.contains(&("AUD", 1000)));
        assert!(by_currency.contains(&("USD", 700)));
        assert_eq!(by_currency.len(), 2);
    }

    #[test]
    fn breakdown_respects_account_and_date_filters() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        let b = account(&mut conn, "B", "AUD");
        let food = category(&mut conn, "Food", None);
        txn(&mut conn, a, "2026-01-15", -100, Some(food));
        txn(&mut conn, a, "2026-02-15", -200, Some(food));
        txn(&mut conn, b, "2026-01-15", -999, Some(food));

        // Scoped to account A and January only.
        let rows = category_breakdown_impl(
            &conn,
            vec![a],
            vec![],
            Some("2026-01-01".into()),
            Some("2026-01-31".into()),
            false,
        )
        .unwrap();
        let f = find(&rows, Some(food)).unwrap();
        assert_eq!(f.expense, 100);
    }

    #[test]
    fn group_filter_keeps_only_categories_in_those_groups() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let essentials = group(&mut conn, "Essentials");
        let fun = group(&mut conn, "Fun");
        let groceries = category(&mut conn, "Groceries", Some(essentials));
        let games = category(&mut conn, "Games", Some(fun));
        let hobby = category(&mut conn, "Hobby", None); // ungrouped
        txn(&mut conn, acct, "2026-01-01", -100, Some(groceries));
        txn(&mut conn, acct, "2026-01-02", -200, Some(games));
        txn(&mut conn, acct, "2026-01-03", -50, Some(hobby));
        txn(&mut conn, acct, "2026-01-04", -30, None); // uncategorised

        // One group: its categories only — ungrouped and uncategorised rows
        // have a NULL group_id and drop out.
        let rows =
            category_breakdown_impl(&conn, vec![], vec![essentials], None, None, false).unwrap();
        assert_eq!(find(&rows, Some(groceries)).unwrap().expense, 100);
        assert!(find(&rows, Some(games)).is_none());
        assert!(find(&rows, Some(hobby)).is_none());
        assert!(find(&rows, None).is_none());

        // Multiple groups union.
        let rows = category_breakdown_impl(&conn, vec![], vec![essentials, fun], None, None, false)
            .unwrap();
        assert!(find(&rows, Some(groceries)).is_some());
        assert!(find(&rows, Some(games)).is_some());

        // Monthly totals honour the same filter.
        let monthly = monthly_totals_impl(&conn, vec![], vec![fun], None, None, false).unwrap();
        let jan = monthly.iter().find(|r| r.month == "2026-01").unwrap();
        assert_eq!(jan.expense, 200);
    }

    #[test]
    fn monthly_totals_bucket_by_month_and_currency() {
        let mut conn = open_in_memory().unwrap();
        let aud = account(&mut conn, "AUD acct", "AUD");
        let usd = account(&mut conn, "USD acct", "USD");
        txn(&mut conn, aud, "2026-01-10", -1000, None);
        txn(&mut conn, aud, "2026-01-20", 3000, None);
        txn(&mut conn, aud, "2026-02-10", -500, None);
        txn(&mut conn, usd, "2026-01-10", -400, None);

        let rows = monthly_totals_impl(&conn, vec![], vec![], None, None, false).unwrap();

        // All rows are uncategorised → everything nets into expense: the
        // January deposit outweighs the spend, so the month reads negative.
        let jan_aud = rows
            .iter()
            .find(|r| r.currency == "AUD" && r.month == "2026-01")
            .unwrap();
        assert_eq!(jan_aud.expense, 1000 - 3000);
        assert_eq!(jan_aud.income, 0);

        let feb_aud = rows
            .iter()
            .find(|r| r.currency == "AUD" && r.month == "2026-02")
            .unwrap();
        assert_eq!(feb_aud.expense, 500);

        let jan_usd = rows
            .iter()
            .find(|r| r.currency == "USD" && r.month == "2026-01")
            .unwrap();
        assert_eq!(jan_usd.expense, 400);

        // Ordered oldest-first within a currency.
        let aud_months: Vec<&str> = rows
            .iter()
            .filter(|r| r.currency == "AUD")
            .map(|r| r.month.as_str())
            .collect();
        assert_eq!(aud_months, vec!["2026-01", "2026-02"]);
    }

    fn txn_desc(
        conn: &mut Connection,
        account_id: i64,
        date: &str,
        amount: i64,
        description: &str,
    ) {
        transactions::create_impl(
            conn,
            TransactionFields {
                date: date.into(),
                amount,
                account_id,
                category_id: None,
                description: Some(description.into()),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn account_breakdown_groups_per_account_with_report_exclusions() {
        let mut conn = open_in_memory().unwrap();
        let (checking, loan, _, _interest, _) = loan_fixture(&mut conn);
        let usd = account(&mut conn, "USD acct", "USD");
        txn(&mut conn, usd, "2026-06-15", -700, None);

        // True-cost view: checking shows only the groceries (the repayment leg
        // is excluded); the loan account shows its interest.
        let rows = account_breakdown_impl(&conn, vec![], None, None, false).unwrap();
        let by_id: std::collections::HashMap<i64, &AccountBreakdownRow> =
            rows.iter().map(|r| (r.account_id, r)).collect();
        assert_eq!(by_id[&checking].expense, 1000);
        assert_eq!(by_id[&loan].expense, 1822_03);
        assert_eq!(by_id[&usd].currency, "USD");
        assert_eq!(by_id[&usd].expense, 700);

        // Cash-flow view: the repayment counts at checking, loan accounts drop.
        let rows = account_breakdown_impl(&conn, vec![], None, None, true).unwrap();
        let by_id: std::collections::HashMap<i64, &AccountBreakdownRow> =
            rows.iter().map(|r| (r.account_id, r)).collect();
        assert_eq!(by_id[&checking].expense, 2292_00 + 1000);
        assert!(!by_id.contains_key(&loan));

        // Account and date filters work like the sibling reports.
        let rows = account_breakdown_impl(
            &conn,
            vec![checking],
            Some("2026-06-01".into()),
            Some("2026-06-11".into()),
            false,
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].expense, 1000);
    }

    #[test]
    fn payee_breakdown_merges_normalised_descriptions() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        // Same merchant with different reference numbers merges into one bucket.
        txn_desc(&mut conn, acct, "2026-06-04", -4500, "SHELL 1234 04/06");
        txn_desc(&mut conn, acct, "2026-06-11", -5500, "SHELL 5678 11/06");
        txn_desc(&mut conn, acct, "2026-06-12", 1000, "SHELL 9999 refund");
        txn_desc(&mut conn, acct, "2026-06-15", -300, "Corner Cafe");
        txn(&mut conn, acct, "2026-06-16", -999, None); // no description: skipped

        let rows = payee_breakdown_impl(&conn, vec![], None, None, false).unwrap();
        assert_eq!(rows.len(), 3); // shell, shell refund, corner cafe

        let shell = rows.iter().find(|r| r.payee == "shell").unwrap();
        assert_eq!(shell.count, 2);
        assert_eq!(shell.expense, 10000);
        assert_eq!(shell.income, 0);
        assert!(shell.example.starts_with("SHELL"));

        // The refund normalises to "shell refund", so it stays its own bucket —
        // uncategorised, so its deposit nets into expense (negative spending).
        let refund = rows.iter().find(|r| r.payee == "shell refund").unwrap();
        assert_eq!(refund.expense, -1000);
        assert_eq!(refund.income, 0);

        // Sorted by expense desc: shell first, then cafe, then the refund.
        assert_eq!(rows[0].payee, "shell");
        assert_eq!(rows[1].payee, "corner cafe");
    }

    #[test]
    fn payee_breakdown_nets_refunds_for_a_categorised_merchant() {
        let mut conn = open_in_memory().unwrap();
        let acct = account(&mut conn, "A", "AUD");
        let care = category(&mut conn, "Childcare", None); // kind = expense
        for (date, amount) in [("2026-06-04", -1000), ("2026-06-20", 200)] {
            transactions::create_impl(
                &mut conn,
                TransactionFields {
                    date: date.into(),
                    amount,
                    account_id: acct,
                    category_id: Some(care),
                    description: Some("CENTRELINK CCS".into()),
                    notes: None,
                    owner_id: None,
                },
            )
            .unwrap();
        }

        let rows = payee_breakdown_impl(&conn, vec![], None, None, false).unwrap();
        let c = rows.iter().find(|r| r.payee == "centrelink ccs").unwrap();
        // The refund reduces the merchant's spend instead of reading as income.
        assert_eq!(c.expense, 800);
        assert_eq!(c.income, 0);
        assert_eq!(c.count, 2);
    }

    #[test]
    fn payee_breakdown_splits_currencies_and_respects_filters() {
        let mut conn = open_in_memory().unwrap();
        let aud = account(&mut conn, "AUD acct", "AUD");
        let usd = account(&mut conn, "USD acct", "USD");
        let xfer = category_kind(&mut conn, "Transfer", "transfer", None);
        txn_desc(&mut conn, aud, "2026-06-04", -4500, "Netflix");
        txn_desc(&mut conn, usd, "2026-06-05", -700, "Netflix");
        // Transfers are excluded like every other report.
        transactions::create_impl(
            &mut conn,
            TransactionFields {
                date: "2026-06-06".into(),
                amount: -5000,
                account_id: aud,
                category_id: Some(xfer),
                description: Some("Netflix".into()),
                notes: None,
                owner_id: None,
            },
        )
        .unwrap();

        let rows = payee_breakdown_impl(&conn, vec![], None, None, false).unwrap();
        let buckets: Vec<(&str, i64)> = rows
            .iter()
            .map(|r| (r.currency.as_str(), r.expense))
            .collect();
        assert!(buckets.contains(&("AUD", 4500)));
        assert!(buckets.contains(&("USD", 700)));
        assert_eq!(rows.len(), 2);

        // Date window drops the AUD row.
        let rows = payee_breakdown_impl(
            &conn,
            vec![],
            Some("2026-06-05".into()),
            Some("2026-06-05".into()),
            false,
        )
        .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].currency, "USD");
    }

    #[test]
    fn balance_history_running_total_over_the_window() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        txn(&mut conn, a, "2026-01-10", 1000, None);
        txn(&mut conn, a, "2026-02-10", -300, None);
        txn(&mut conn, a, "2026-03-10", -200, None);

        // No bounds → spans the data (≤ 3 months) so it buckets by day.
        let series = balance_history_impl(&conn, vec![], None, None).unwrap();
        assert_eq!(series.len(), 1);
        let s = &series[0];
        assert_eq!(s.currency, "AUD");
        assert_eq!(s.bucket, "day");
        let points: Vec<(&str, i64)> =
            s.points.iter().map(|p| (p.date.as_str(), p.balance)).collect();
        assert_eq!(
            points,
            vec![("2026-01-10", 1000), ("2026-02-10", 700), ("2026-03-10", 500)],
        );
        // Last point equals the account's current balance (sum of all amounts).
        assert_eq!(s.points.last().unwrap().balance, 500);
    }

    #[test]
    fn balance_history_seeds_the_first_point_with_carry_in() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        txn(&mut conn, a, "2026-01-10", 1000, None);
        txn(&mut conn, a, "2026-02-10", -300, None);

        // Window starts after the +1000 row: it must still enter the window as
        // carry-in, so February's first point is 700, not -300.
        let series =
            balance_history_impl(&conn, vec![a], Some("2026-02-01".into()), None).unwrap();
        let s = &series[0];
        assert_eq!(s.points.first().unwrap().balance, 700);
    }

    #[test]
    fn balance_history_bucket_scales_with_span() {
        let mut conn = open_in_memory().unwrap();
        let a = account(&mut conn, "A", "AUD");
        txn(&mut conn, a, "2026-01-01", 100, None);
        txn(&mut conn, a, "2026-06-30", 100, None); // ~180 days → week

        let week = balance_history_impl(&conn, vec![], None, None).unwrap();
        assert_eq!(week[0].bucket, "week");

        // A multi-year span drops to monthly buckets.
        let month =
            balance_history_impl(&conn, vec![], Some("2023-01-01".into()), Some("2026-06-30".into()))
                .unwrap();
        assert_eq!(month[0].bucket, "month");
    }

    #[test]
    fn balance_history_combines_per_currency_and_never_across() {
        let mut conn = open_in_memory().unwrap();
        let a1 = account(&mut conn, "AUD one", "AUD");
        let a2 = account(&mut conn, "AUD two", "AUD");
        let u = account(&mut conn, "USD", "USD");
        txn(&mut conn, a1, "2026-01-10", 1000, None);
        txn(&mut conn, a2, "2026-02-10", 500, None); // starts later than a1
        txn(&mut conn, u, "2026-01-10", 700, None);

        let series = balance_history_impl(&conn, vec![], None, None).unwrap();
        assert_eq!(series.len(), 2);

        let aud = series.iter().find(|s| s.currency == "AUD").unwrap();
        let aud_pts: Vec<(&str, i64)> =
            aud.points.iter().map(|p| (p.date.as_str(), p.balance)).collect();
        // a2 carries forward as 0 until its first row, then both sum into one line.
        assert_eq!(aud_pts, vec![("2026-01-10", 1000), ("2026-02-10", 1500)]);

        let usd = series.iter().find(|s| s.currency == "USD").unwrap();
        assert_eq!(usd.points, vec![BalanceHistoryPoint {
            date: "2026-01-10".into(),
            balance: 700,
        }]);
    }

    #[test]
    fn crypto_accounts_are_excluded_from_every_report_but_not_the_widget() {
        let mut conn = open_in_memory().unwrap();
        let fiat = account(&mut conn, "Everyday", "AUD");
        let wallet = account_kind(&mut conn, "Wallet", "crypto", "BTC");
        let cat = category(&mut conn, "Food", None);
        txn(&mut conn, fiat, "2026-01-10", -1000, Some(cat));
        txn(&mut conn, wallet, "2026-01-10", -5_000_000, Some(cat));
        txn(&mut conn, wallet, "2026-01-15", 9_000_000, None);

        // All-accounts reports: only the fiat currency appears.
        for cash_flow in [false, true] {
            let breakdown =
                category_breakdown_impl(&conn, vec![], vec![], None, None, cash_flow).unwrap();
            assert!(breakdown.iter().all(|r| r.currency == "AUD"), "{breakdown:?}");

            let monthly =
                monthly_totals_impl(&conn, vec![], vec![], None, None, cash_flow).unwrap();
            assert!(monthly.iter().all(|r| r.currency == "AUD"));

            let by_account =
                account_breakdown_impl(&conn, vec![], None, None, cash_flow).unwrap();
            assert!(by_account.iter().all(|r| r.account_id == fiat));

            let by_payee =
                payee_breakdown_impl(&conn, vec![], None, None, cash_flow).unwrap();
            assert!(by_payee.iter().all(|r| r.currency == "AUD"));
        }

        // Even asking for the crypto account explicitly returns nothing.
        let explicit =
            category_breakdown_impl(&conn, vec![wallet], vec![], None, None, false).unwrap();
        assert!(explicit.is_empty());

        // No BTC series in the balance chart.
        let series = balance_history_impl(&conn, vec![], None, None).unwrap();
        assert!(series.iter().all(|s| s.currency != "BTC"));

        // The widget's explicit single-account stats still work for crypto.
        let stats = account_period_stats_impl(&conn, wallet, None, None).unwrap();
        assert_eq!(stats.currency, "BTC");
        assert_eq!(stats.balance, 4_000_000);
        assert_eq!(stats.outflow, 5_000_000);
        assert_eq!(stats.inflow, 9_000_000);
    }

    #[test]
    fn all_accounts_widget_stats_sum_default_currency_cash_flow_only() {
        let mut conn = open_in_memory().unwrap();
        // default_currency unset → AUD.
        let aud1 = account(&mut conn, "Everyday", "AUD");
        let aud2 = account(&mut conn, "Bills", "AUD");
        let usd = account(&mut conn, "Travel", "USD");
        let wallet = account_kind(&mut conn, "Wallet", "crypto", "BTC");
        let cat = category(&mut conn, "Food", None);
        let tfr = category_kind(&mut conn, "Shuffle", "transfer", None);

        txn(&mut conn, aud1, "2026-01-10", -1000, Some(cat));
        txn(&mut conn, aud2, "2026-01-11", -250, None); // uncategorised still counts
        txn(&mut conn, aud1, "2026-01-12", 5000, Some(cat));
        txn(&mut conn, aud1, "2026-01-13", -700, Some(tfr)); // transfer: out of flows, in balance
        txn(&mut conn, usd, "2026-01-10", -9999, Some(cat)); // non-default currency
        txn(&mut conn, wallet, "2026-01-10", -5_000_000, Some(cat)); // investment kind
        txn(&mut conn, aud2, "2025-12-31", -400, Some(cat)); // outside the window

        let s = all_accounts_period_stats_impl(
            &conn,
            Some("2026-01-01".into()),
            Some("2026-01-31".into()),
        )
        .unwrap();
        assert_eq!(s.account_id, None);
        assert_eq!(s.currency, "AUD");
        assert_eq!(s.inflow, 5000);
        assert_eq!(s.outflow, 1250);
        assert_eq!(s.net, 3750);
        // Balance is all-time across the AUD cash-flow accounts, transfers
        // included — the sum of their actual balances.
        assert_eq!(s.balance, -1000 - 250 + 5000 - 700 - 400);
    }

    #[test]
    fn super_accounts_are_excluded_from_cash_flow_but_counted_in_net_worth() {
        let mut conn = open_in_memory().unwrap();
        let fiat = account(&mut conn, "Everyday", "AUD");
        let sup = account_kind(&mut conn, "Super", "super", "AUD");
        let cat = category(&mut conn, "Fees", None);
        txn(&mut conn, fiat, "2026-01-10", -1000, Some(cat));
        txn(&mut conn, sup, "2026-01-10", -500, Some(cat));
        txn(&mut conn, sup, "2026-01-15", 20_000, None);

        // Cash-flow reports never include the super account.
        for cash_flow in [false, true] {
            let by_account =
                account_breakdown_impl(&conn, vec![], None, None, cash_flow).unwrap();
            assert!(by_account.iter().all(|r| r.account_id != sup), "{by_account:?}");
        }
        // Even requested explicitly it returns nothing.
        let explicit =
            category_breakdown_impl(&conn, vec![sup], vec![], None, None, false).unwrap();
        assert!(explicit.is_empty());

        // The balance chart has only the fiat account (super — also AUD — is dropped).
        let series = balance_history_impl(&conn, vec![], None, None).unwrap();
        assert_eq!(series.len(), 1);

        // Net worth counts the super account at AUD face value (no FX needed).
        let h = net_worth_history_impl(&conn, vec![], None, None).unwrap();
        let s = series_for(&h, sup);
        assert_eq!((s.kind.as_str(), s.currency.as_str()), ("super", "AUD"));
        assert_eq!(s.points.last().unwrap().value, 19_500);
    }

    /// The manually-valued investment kinds (property, other investment) share
    /// super's report treatment: out of cash flow, in net worth at face value.
    #[test]
    fn manual_investment_kinds_are_excluded_from_cash_flow_but_counted_in_net_worth() {
        for kind in ["property", "investment"] {
            let mut conn = open_in_memory().unwrap();
            let fiat = account(&mut conn, "Everyday", "AUD");
            let inv = account_kind(&mut conn, "Holding", kind, "AUD");
            txn(&mut conn, fiat, "2026-01-10", -1000, None);
            // Purchase price ($650k), then a manual revaluation delta (+$25k).
            txn(&mut conn, inv, "2026-01-01", 650_000_00, None);
            txn(&mut conn, inv, "2026-01-20", 25_000_00, None);

            // Cash-flow reports never include the investment account.
            for cash_flow in [false, true] {
                let by_account =
                    account_breakdown_impl(&conn, vec![], None, None, cash_flow).unwrap();
                assert!(
                    by_account.iter().all(|r| r.account_id != inv),
                    "{kind}: {by_account:?}"
                );
            }

            // The balance chart has only the fiat account (the investment is dropped).
            let series = balance_history_impl(&conn, vec![], None, None).unwrap();
            assert_eq!(series.len(), 1, "{kind}");

            // Net worth counts it at AUD face value, fill-forward from the
            // last revaluation.
            let h = net_worth_history_impl(&conn, vec![], None, None).unwrap();
            let s = series_for(&h, inv);
            assert_eq!((s.kind.as_str(), s.currency.as_str()), (kind, "AUD"));
            assert_eq!(s.points.last().unwrap().value, 675_000_00, "{kind}");
        }
    }

    fn rate(conn: &Connection, base: &str, date: &str, rate: f64) {
        conn.execute(
            "INSERT INTO exchange_rates (base_currency, quote_currency, date, rate)
             VALUES (?1, 'AUD', ?2, ?3)",
            rusqlite::params![base, date, rate],
        )
        .unwrap();
    }

    fn series_for(h: &NetWorthHistory, id: i64) -> &NetWorthSeries {
        h.series.iter().find(|s| s.account_id == id).unwrap()
    }

    #[test]
    fn net_worth_includes_crypto_converted_at_the_daily_rate() {
        let mut conn = open_in_memory().unwrap();
        let fiat = account(&mut conn, "Everyday", "AUD");
        let wallet = account_kind(&mut conn, "Cold wallet", "crypto", "BTC");
        txn(&mut conn, fiat, "2026-01-05", 10_000, None);
        txn(&mut conn, fiat, "2026-01-20", -2_000, None);
        txn(&mut conn, wallet, "2026-01-10", 100_000_000, None); // 1 BTC
        rate(&conn, "BTC", "2026-01-10", 150_000.0);
        rate(&conn, "BTC", "2026-01-15", 160_000.0);

        let h = net_worth_history_impl(&conn, vec![], None, None).unwrap();
        assert_eq!(h.quote_currency, "AUD");
        assert_eq!(h.bucket, "day");
        assert_eq!(h.series.len(), 2);
        // Every non-zero crypto balance falls on/after the first rate → no clamp.
        assert!(!h.rates_clamped);

        // Every series has one point per union bucket date (fill-forward).
        let union = ["2026-01-05", "2026-01-10", "2026-01-20"];
        for s in &h.series {
            let dates: Vec<&str> = s.points.iter().map(|p| p.date.as_str()).collect();
            assert_eq!(dates, union, "{s:?}");
        }

        let f = series_for(&h, fiat);
        assert_eq!((f.kind.as_str(), f.currency.as_str()), ("checking", "AUD"));
        assert_eq!(
            f.points.iter().map(|p| p.value).collect::<Vec<_>>(),
            vec![10_000, 10_000, 8_000]
        );

        // 1 BTC valued in AUD cents: 0 before the buy, 150k on the buy date,
        // 160k once the newer rate applies (latest rate ≤ the bucket date).
        let c = series_for(&h, wallet);
        assert_eq!((c.kind.as_str(), c.currency.as_str()), ("crypto", "BTC"));
        assert_eq!(
            c.points.iter().map(|p| p.value).collect::<Vec<_>>(),
            vec![0, 15_000_000, 16_000_000]
        );
    }

    #[test]
    fn net_worth_clamps_pre_coverage_crypto_and_flags_it() {
        let mut conn = open_in_memory().unwrap();
        let wallet = account_kind(&mut conn, "Cold wallet", "crypto", "BTC");
        let unrated = account_kind(&mut conn, "Doge jar", "crypto", "DOGE");
        txn(&mut conn, wallet, "2026-01-05", 200_000_000, None); // 2 BTC, pre-coverage
        txn(&mut conn, wallet, "2026-01-12", 100_000_000, None); // +1 → 3 BTC, in coverage
        txn(&mut conn, unrated, "2026-01-05", 100_000_000, None);
        // Rates only start on the 10th; earlier holdings clamp to that rate.
        rate(&conn, "BTC", "2026-01-10", 150_000.0);

        let h = net_worth_history_impl(&conn, vec![], None, None).unwrap();
        // DOGE has no stored rates at all → omitted entirely.
        assert_eq!(h.series.len(), 1);
        // The 05th holds a non-zero balance before coverage → flagged.
        assert!(h.rates_clamped);
        let c = series_for(&h, wallet);
        assert_eq!(
            c.points,
            vec![
                // Before coverage → 2 BTC at the earliest known $150k (clamped).
                NetWorthPoint { date: "2026-01-05".into(), value: 30_000_000 },
                // 3 BTC × $150k → 45,000,000 cents.
                NetWorthPoint { date: "2026-01-12".into(), value: 45_000_000 },
            ]
        );
    }

    #[test]
    fn net_worth_carry_in_filters_and_flat_zero_skip() {
        let mut conn = open_in_memory().unwrap();
        let fiat = account(&mut conn, "Everyday", "AUD");
        let usd = account(&mut conn, "US savings", "USD");
        let empty = account(&mut conn, "Unused", "AUD");
        txn(&mut conn, fiat, "2025-12-01", 50_000, None);
        txn(&mut conn, fiat, "2026-01-10", -10_000, None);
        txn(&mut conn, usd, "2026-01-10", 7_000, None);

        // A `from` bound: the first point reflects the carried-in balance, and
        // the no-transaction account is skipped (no activity, zero carry).
        let h =
            net_worth_history_impl(&conn, vec![], Some("2026-01-01".into()), None).unwrap();
        assert!(h.series.iter().all(|s| s.account_id != empty));
        let f = series_for(&h, fiat);
        assert_eq!(f.points[0].value, 40_000);
        // Non-default fiat counts at face value (no fiat rates stored yet).
        let u = series_for(&h, usd);
        assert_eq!(u.currency, "USD");
        assert_eq!(u.points.last().unwrap().value, 7_000);

        // Account filter narrows the series set.
        let only =
            net_worth_history_impl(&conn, vec![usd], None, None).unwrap();
        assert_eq!(only.series.len(), 1);
        assert_eq!(only.series[0].account_id, usd);

        // Empty ledger → empty result, not an error.
        let bare = open_in_memory().unwrap();
        let none = net_worth_history_impl(&bare, vec![], None, None).unwrap();
        assert!(none.series.is_empty());
    }

    #[test]
    fn daily_spend_stats_scopes_and_averages() {
        let mut conn = open_in_memory().unwrap();
        let aud = account(&mut conn, "Everyday", "AUD");
        let usd = account(&mut conn, "US card", "USD");
        let btc = account_kind(&mut conn, "Wallet", "crypto", "AUD");
        let groceries = category(&mut conn, "Groceries", None);
        let transfer = category_kind(&mut conn, "Transfer", "transfer", None);

        // Today: two real spends, a refund, a transfer, and out-of-scope rows.
        txn(&mut conn, aud, "2026-07-09", -5_000, Some(groceries));
        txn(&mut conn, aud, "2026-07-09", -1_500, None);
        txn(&mut conn, aud, "2026-07-09", 2_000, Some(groceries)); // refund: not spend
        txn(&mut conn, aud, "2026-07-09", -9_999, Some(transfer)); // excluded kind
        txn(&mut conn, usd, "2026-07-09", -7_777, None); // other currency
        txn(&mut conn, btc, "2026-07-09", -8_888, None); // investment kind
        // The trailing window: 6_000 over 30 days → 200/day.
        txn(&mut conn, aud, "2026-07-01", -3_000, Some(groceries));
        txn(&mut conn, aud, "2026-06-15", -3_000, None);
        // Outside the window (older than 30 days) and the day itself.
        txn(&mut conn, aud, "2026-05-01", -50_000, None);

        let s = daily_spend_stats_impl(&conn, "2026-07-09").unwrap();
        assert_eq!(s.currency, "AUD");
        assert_eq!(s.spent, 6_500);
        assert_eq!(s.tx_count, 2);
        assert_eq!(s.avg_spent_30d, 200);
        // Largest first, transfer/other-currency rows absent.
        assert_eq!(
            s.top_expenses.iter().map(|t| t.amount).collect::<Vec<_>>(),
            vec![5_000, 1_500]
        );
        assert_eq!(s.top_expenses[0].category_name.as_deref(), Some("Groceries"));

        assert!(daily_spend_stats_impl(&conn, "9/7/2026").is_err());
    }
}
