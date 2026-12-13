//! Outflow CLI — a thin command-line adapter over `outflow-core`, for importing
//! CSV/QIF bank exports without opening the desktop or web app.
//!
//! Like the Axum (`server`) adapter, it just resolves a
//! `Connection` and calls the core `*_impl` functions. Arg parsing is hand-rolled
//! (no clap) so the crate depends only on `outflow-core` + `serde_json` and
//! builds against the same offline cache as core.
//!
//! Commands:
//!   outflow import <FILE> --account <NAME|ID> [--wet] [...]
//!   outflow accounts [--json]
//!   outflow categories [--json]
//!   outflow transactions [--account <NAME|ID>] [--from/--to] [...]
//!   outflow spending [--by category|month|account|payee] [--from/--to] [...]
//!   outflow recurring [--account <NAME|ID>]... [--all] [--json]
//!   outflow projections [--account <NAME|ID>]... [--window <DAYS>] [--json]
//!   outflow overview [--json]
//!   outflow balances [--from/--to] [--json] [--months]
//!   outflow backup [--out <DIR|FILE.db>] [--json]
//!   outflow reset-password <USERNAME> [--db <path>]
//!
//! Import is a **dry-run by default**: it previews the New/Duplicate/Error
//! classification and writes nothing. Pass `--wet` to actually commit the new
//! rows (one undoable command, exactly like the in-app import).
//!
//! Running alongside the app: it's safe. SQLite runs in WAL mode (see
//! `db::open`), which supports many readers plus one writer across processes, so
//! the CLI can open the same `outflow.db` while the desktop/web app is running
//! without risk of corruption. The server caches no ledger data (every command
//! reads the live DB) and undo state lives in the DB (`log_head`), so there's no
//! need to restart anything — just refresh the browser and the app picks up the
//! import. Caveat: until you refresh, the open app shows stale rows and undo/redo
//! state; and since no `busy_timeout` is set, a write landing at the exact same
//! instant as an in-app edit can fail with "database is locked" (retryable, not
//! corrupting).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use outflow_core::commands::{
    accounts, backup, balance, categories, import, overview, projections, recurring, reports,
    seed, settings, transactions, users,
};
use outflow_core::db;
use outflow_core::models::{Account, AccountFields, Category};

/// Data-directory name shared with the server, so a dev machine's CLI and
/// server resolve the same default `outflow.db` when `OUTFLOW_DB` is unset.
const APP_IDENTIFIER: &str = "net.jeremycasey.outflow";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            print_help();
            Ok(())
        }
        Some("import") => cmd_import(&args[1..]),
        Some("accounts") => cmd_accounts(&args[1..]),
        Some("categories") => cmd_categories(&args[1..]),
        Some("transactions") => cmd_transactions(&args[1..]),
        Some("spending") => cmd_spending(&args[1..]),
        Some("recurring") => cmd_recurring(&args[1..]),
        Some("projections") => cmd_projections(&args[1..]),
        Some("overview") => cmd_overview(&args[1..]),
        Some("balances") => cmd_balances(&args[1..]),
        Some("backup") => cmd_backup(&args[1..]),
        Some("reset-password") => cmd_reset_password(&args[1..]),
        Some(other) => Err(format!("unknown command '{other}'. Try `outflow --help`.")),
    }
}

fn cmd_import(args: &[String]) -> Result<(), String> {
    let mut file: Option<String> = None;
    let mut account_spec: Option<String> = None;
    let mut date_format: Option<String> = None;
    let mut format_type: Option<String> = None;
    let mut liability: Option<bool> = None;
    let mut pending = false;
    let mut wet = false;
    let mut create_account = false;
    let mut currency = "AUD".to_string();
    let mut kind = "checking".to_string();
    let mut db_override: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--account" => account_spec = Some(value(args, &mut i, "--account")?),
            "--date-format" => {
                let v = value(args, &mut i, "--date-format")?;
                date_format = Some(parse_date_format(&v)?);
            }
            "--format" => {
                let v = value(args, &mut i, "--format")?;
                format_type = Some(parse_import_format(&v)?);
            }
            "--liability-balance" => liability = Some(true),
            "--pending" => pending = true,
            "--wet" => wet = true,
            "--create-account" => create_account = true,
            "--currency" => currency = value(args, &mut i, "--currency")?,
            "--kind" => kind = value(args, &mut i, "--kind")?,
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `import`"));
            }
            _ => {
                if file.is_some() {
                    return Err(format!("unexpected extra argument '{}'", args[i]));
                }
                file = Some(args[i].clone());
            }
        }
        i += 1;
    }

    let file = file.ok_or(
        "missing <FILE> to import (e.g. `outflow import statement.csv --account \"Personal\"`)",
    )?;
    let account_spec = account_spec.ok_or("missing --account <NAME|ID>")?;

    let path = resolve_db_path(db_override);
    let mut conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    seed::run(&mut conn).map_err(|e| e.to_string())?;

    // Resolve the target account, or — with --create-account — create it. We only
    // actually create on a --wet run; a dry-run just reports what it would make
    // and previews against a non-existent id (so every row reads as New, exactly
    // what a brand-new account would see).
    let existing = accounts::list_impl(&conn).map_err(|e| e.to_string())?;
    let account_id = match resolve_account(&existing, &account_spec) {
        Some(a) => a.id,
        None if create_account && wet => {
            let created = accounts::create_impl(
                &mut conn,
                AccountFields {
                    name: account_spec.clone(),
                    kind: kind.clone(),
                    currency: currency.clone(),
                    wallet_address: None,
                },
            )
            .map_err(|e| e.to_string())?;
            eprintln!(
                "created account \"{}\" (#{}, {}, {})",
                created.name, created.id, created.kind, created.currency
            );
            created.id
        }
        None if create_account => {
            eprintln!("(dry-run) would create account \"{account_spec}\" ({kind}, {currency})");
            -1
        }
        None => return Err(account_not_found_msg(&account_spec, &existing, true)),
    };

    let content = std::fs::read_to_string(&file).map_err(|e| format!("reading {file}: {e}"))?;
    // Keep the extension — core picks CSV vs QIF from the filename.
    let filename = Path::new(&file)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&file)
        .to_string();

    let preview = import::preview_impl(
        &conn,
        account_id,
        filename.clone(),
        content.clone(),
        date_format.clone(),
        liability,
        pending,
        format_type.clone(),
    )
    .map_err(|e| e.to_string())?;

    // Refuse to write under a *guessed* date format. A dry-run only warns, so the
    // counts are still useful while the user decides.
    let ambiguous = date_format.is_none()
        && preview.date_format_ambiguous
        && preview.previous_date_format.is_none();
    if ambiguous {
        if wet {
            return Err(format!(
                "date format is ambiguous for {filename}; pass --date-format dmy|mdy|iso"
            ));
        }
        eprintln!(
            "warning: date format ambiguous; assuming {}. Pass --date-format to be sure.",
            preview.date_format
        );
    }

    if !wet {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&preview).map_err(|e| e.to_string())?
            );
        } else {
            print!("{}", format_preview(&preview, &filename));
            println!("  (dry-run — pass --wet to import)");
        }
        return Ok(());
    }

    let result = import::commit_impl(
        &mut conn,
        account_id,
        filename.clone(),
        content,
        // Commit under exactly the format the preview applied.
        preview.date_format.clone(),
        None,
        liability,
        pending,
        format_type.clone(),
    )
    .map_err(|e| e.to_string())?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
        );
    } else {
        let batch = result
            .batch_id
            .map(|b| format!("batch #{b}"))
            .unwrap_or_else(|| "nothing imported".to_string());
        println!(
            "{filename}: imported {}, {} duplicate, {} error  ({batch})",
            result.imported_count, result.duplicate_count, result.error_count
        );
    }
    Ok(())
}

fn cmd_accounts(args: &[String]) -> Result<(), String> {
    let mut db_override: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                println!("usage: outflow accounts [--json] [--db <path>]");
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' for `accounts`")),
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let accts = accounts::list_impl(&conn).map_err(|e| e.to_string())?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&accts).map_err(|e| e.to_string())?
        );
    } else if accts.is_empty() {
        println!("No accounts yet.");
    } else {
        for a in &accts {
            println!("{:>3}  {}  ({}, {})", a.id, a.name, a.kind, a.currency);
        }
    }
    Ok(())
}

fn cmd_transactions(args: &[String]) -> Result<(), String> {
    let mut account_spec: Option<String> = None;
    let mut from: Option<String> = None;
    let mut to: Option<String> = None;
    let mut category_spec: Option<String> = None;
    let mut uncategorised = false;
    let mut search: Option<String> = None;
    let mut min: Option<i64> = None;
    let mut max: Option<i64> = None;
    let mut limit: i64 = 100;
    let mut offset: i64 = 0;
    let mut db_override: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--account" => account_spec = Some(value(args, &mut i, "--account")?),
            "--from" => from = Some(value(args, &mut i, "--from")?),
            "--to" => to = Some(value(args, &mut i, "--to")?),
            "--category" => category_spec = Some(value(args, &mut i, "--category")?),
            "--uncategorised" | "--uncategorized" => uncategorised = true,
            "--search" => search = Some(value(args, &mut i, "--search")?),
            "--min" => min = Some(parse_amount(&value(args, &mut i, "--min")?)?),
            "--max" => max = Some(parse_amount(&value(args, &mut i, "--max")?)?),
            "--limit" => {
                let v = value(args, &mut i, "--limit")?;
                limit = v.parse().map_err(|_| format!("invalid --limit '{v}'"))?;
            }
            "--offset" => {
                let v = value(args, &mut i, "--offset")?;
                offset = v.parse().map_err(|_| format!("invalid --offset '{v}'"))?;
            }
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                println!(
                    "usage: outflow transactions [--account <NAME|ID>] [--from YYYY-MM-DD] \
                     [--to YYYY-MM-DD] [--category <NAME|ID>] [--uncategorised] \
                     [--search <TEXT>] [--min <AMOUNT>] [--max <AMOUNT>] \
                     [--limit N] [--offset N] [--json] [--db <path>]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' for `transactions`")),
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;

    let account_id = match account_spec {
        Some(spec) => {
            let existing = accounts::list_impl(&conn).map_err(|e| e.to_string())?;
            match resolve_account(&existing, &spec) {
                Some(a) => Some(a.id),
                None => return Err(account_not_found_msg(&spec, &existing, false)),
            }
        }
        None => None,
    };

    // The category list serves double duty: resolving --category, and decoding
    // ids into names for the text output.
    let cats = categories::list_impl(&conn).map_err(|e| e.to_string())?;
    let category_id = match category_spec {
        Some(spec) => match resolve_category(&cats, &spec) {
            Some(c) => Some(c.id),
            None => {
                return Err(format!(
                    "no category matches \"{spec}\". Run `outflow categories` to list them."
                ))
            }
        },
        None => None,
    };

    let page = transactions::list_page_impl(
        &conn,
        account_id,
        &[],
        from,
        to,
        category_id,
        if uncategorised { Some(true) } else { None },
        search,
        min,
        max,
        false, // include investment accounts — the CLI lists everything
        None,  // default sort: date
        None,  // default direction: DESC (newest first)
        limit,
        offset,
    )
    .map_err(|e| e.to_string())?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&page).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    if page.total == 0 {
        println!("No matching transactions.");
        return Ok(());
    }

    let cat_name = |id: Option<i64>| -> &str {
        id.and_then(|id| cats.iter().find(|c| c.id == id))
            .map(|c| c.name.as_str())
            .unwrap_or("-")
    };
    for t in &page.rows {
        let pending = if t.is_pending { "  (pending)" } else { "" };
        println!(
            "{:>6}  {}  {:>12}  {:<20}  {}{pending}",
            t.id,
            t.date,
            format_cents(t.amount),
            cat_name(t.category_id),
            t.description.as_deref().unwrap_or(""),
        );
    }
    // Status to stderr so stdout stays parseable.
    eprintln!(
        "showing {} of {} (offset {offset}); newest first",
        page.rows.len(),
        page.total,
    );
    Ok(())
}

fn cmd_categories(args: &[String]) -> Result<(), String> {
    let mut db_override: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                println!("usage: outflow categories [--json] [--db <path>]");
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' for `categories`")),
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let cats = categories::list_with_groups_impl(&conn).map_err(|e| e.to_string())?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&cats).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    if cats.is_empty() {
        println!("No categories yet.");
        return Ok(());
    }

    // Rows arrive grouped (group name ascending, ungrouped last), so a plain
    // walk prints one heading per group boundary.
    let mut current_group: Option<Option<String>> = None;
    for c in &cats {
        if current_group.as_ref() != Some(&c.group_name) {
            current_group = Some(c.group_name.clone());
            println!("{}", c.group_name.as_deref().unwrap_or("(no group)"));
        }
        let system = if c.system { ", system" } else { "" };
        println!("  {:>3}  {}  ({}{system})", c.id, c.name, c.kind);
    }
    Ok(())
}

fn cmd_balances(args: &[String]) -> Result<(), String> {
    let mut db_override: Option<String> = None;
    let mut json = false;
    let mut show_months = false;
    let mut from: Option<String> = None;
    let mut to: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "--months" => show_months = true,
            "--from" => from = Some(value(args, &mut i, "--from")?),
            "--to" => to = Some(value(args, &mut i, "--to")?),
            "-h" | "--help" => {
                println!(
                    "usage: outflow balances [--from YYYY-MM-DD] [--to YYYY-MM-DD] \
                     [--json] [--months] [--db <path>]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' for `balances`")),
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let reports =
        balance::account_balance_reports_impl(&conn, from, to).map_err(|e| e.to_string())?;

    // JSON always carries the full per-month breakdown; the flag only affects the
    // human-readable layout, which is otherwise one summary line per account.
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&reports).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    if reports.is_empty() {
        println!("No accounts yet.");
        return Ok(());
    }

    for r in &reports {
        println!(
            "{:>3}  {}  ({})\n     balance {} {}  ·  in {}  ·  out {}",
            r.account_id,
            r.name,
            r.kind,
            format_cents(r.balance),
            r.currency,
            format_cents(r.inflow),
            format_cents(r.outflow),
        );
        if show_months {
            for m in &r.months {
                println!(
                    "       {}  in {:>12}  out {:>12}  balance {:>12}",
                    m.month,
                    format_cents(m.inflow),
                    format_cents(m.outflow),
                    format_cents(m.closing_balance),
                );
            }
        }
    }
    Ok(())
}

/// Resolve every `--account` spec (repeatable, name or id) against the account
/// list. An empty spec list means "all accounts" throughout the report commands.
fn resolve_account_ids(existing: &[Account], specs: &[String]) -> Result<Vec<i64>, String> {
    specs
        .iter()
        .map(|spec| {
            resolve_account(existing, spec)
                .map(|a| a.id)
                .ok_or_else(|| account_not_found_msg(spec, existing, false))
        })
        .collect()
}

fn cmd_spending(args: &[String]) -> Result<(), String> {
    let mut by = "category".to_string();
    let mut account_specs: Vec<String> = Vec::new();
    let mut from: Option<String> = None;
    let mut to: Option<String> = None;
    let mut cash_flow = false;
    let mut limit: Option<usize> = None;
    let mut db_override: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--by" => by = value(args, &mut i, "--by")?,
            "--account" => account_specs.push(value(args, &mut i, "--account")?),
            "--from" => from = Some(value(args, &mut i, "--from")?),
            "--to" => to = Some(value(args, &mut i, "--to")?),
            "--cash-flow" => cash_flow = true,
            "--limit" => {
                let v = value(args, &mut i, "--limit")?;
                limit = Some(v.parse().map_err(|_| format!("invalid --limit '{v}'"))?);
            }
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                println!(
                    "usage: outflow spending [--by category|month|account|payee] \
                     [--account <NAME|ID>]... [--from YYYY-MM-DD] [--to YYYY-MM-DD] \
                     [--cash-flow] [--limit N] [--json] [--db <path>]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' for `spending`")),
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let account_ids = if account_specs.is_empty() {
        Vec::new()
    } else {
        let existing = accounts::list_impl(&conn).map_err(|e| e.to_string())?;
        resolve_account_ids(&existing, &account_specs)?
    };

    // Each grouping serializes its own row type; a passed --limit caps both the
    // JSON and text output (text additionally defaults payee to the top 20 —
    // merchant lists run long).
    fn cap<T>(rows: Vec<T>, limit: Option<usize>) -> Vec<T> {
        match limit {
            Some(n) => rows.into_iter().take(n).collect(),
            None => rows,
        }
    }
    // A macro rather than a generic fn: the trait bound would have to name
    // serde::Serialize, and this crate deliberately depends only on
    // outflow-core + serde_json.
    macro_rules! emit_json {
        ($rows:expr) => {{
            println!(
                "{}",
                serde_json::to_string_pretty($rows).map_err(|e| e.to_string())?
            );
            return Ok(());
        }};
    }

    match by.as_str() {
        "category" => {
            let rows = cap(
                reports::category_breakdown_impl(&conn, account_ids, vec![], from, to, cash_flow)
                    .map_err(|e| e.to_string())?,
                limit,
            );
            if json {
                emit_json!(&rows);
            }
            if rows.is_empty() {
                println!("No matching transactions.");
                return Ok(());
            }
            for r in &rows {
                println!(
                    "{}  exp {:>12}  inc {:>12}  {}{}",
                    r.currency,
                    format_cents(r.expense),
                    format_cents(r.income),
                    r.category_name.as_deref().unwrap_or("(uncategorised)"),
                    r.group_name
                        .as_deref()
                        .map(|g| format!("  [{g}]"))
                        .unwrap_or_default(),
                );
            }
        }
        "month" => {
            let rows = cap(
                reports::monthly_totals_impl(&conn, account_ids, vec![], from, to, cash_flow)
                    .map_err(|e| e.to_string())?,
                limit,
            );
            if json {
                emit_json!(&rows);
            }
            if rows.is_empty() {
                println!("No matching transactions.");
                return Ok(());
            }
            for r in &rows {
                println!(
                    "{}  {}  inc {:>12}  exp {:>12}  net {:>12}",
                    r.currency,
                    r.month,
                    format_cents(r.income),
                    format_cents(r.expense),
                    format_cents(r.income - r.expense),
                );
            }
        }
        "account" => {
            let rows = cap(
                reports::account_breakdown_impl(&conn, account_ids, from, to, cash_flow)
                    .map_err(|e| e.to_string())?,
                limit,
            );
            if json {
                emit_json!(&rows);
            }
            if rows.is_empty() {
                println!("No matching transactions.");
                return Ok(());
            }
            for r in &rows {
                println!(
                    "{}  exp {:>12}  inc {:>12}  {} (#{}, {})",
                    r.currency,
                    format_cents(r.expense),
                    format_cents(r.income),
                    r.account_name,
                    r.account_id,
                    r.kind,
                );
            }
        }
        "payee" => {
            let rows = reports::payee_breakdown_impl(&conn, account_ids, from, to, cash_flow)
                .map_err(|e| e.to_string())?;
            if json {
                emit_json!(&cap(rows, limit));
            }
            let rows = cap(rows, limit.or(Some(20)));
            if rows.is_empty() {
                println!("No matching transactions.");
                return Ok(());
            }
            for r in &rows {
                println!(
                    "{}  exp {:>12}  inc {:>12}  ×{:<4} {}",
                    r.currency,
                    format_cents(r.expense),
                    format_cents(r.income),
                    r.count,
                    r.payee,
                );
            }
        }
        other => {
            return Err(format!(
                "invalid --by '{other}' (use category, month, account, or payee)"
            ))
        }
    }
    Ok(())
}

fn cmd_recurring(args: &[String]) -> Result<(), String> {
    let mut account_specs: Vec<String> = Vec::new();
    let mut show_all = false;
    let mut today: Option<String> = None;
    let mut db_override: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--account" => account_specs.push(value(args, &mut i, "--account")?),
            "--all" => show_all = true,
            "--today" => today = Some(value(args, &mut i, "--today")?),
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                println!(
                    "usage: outflow recurring [--account <NAME|ID>]... [--all] \
                     [--today YYYY-MM-DD] [--json] [--db <path>]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' for `recurring`")),
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let account_ids = if account_specs.is_empty() {
        Vec::new()
    } else {
        let existing = accounts::list_impl(&conn).map_err(|e| e.to_string())?;
        resolve_account_ids(&existing, &account_specs)?
    };

    let items = recurring::recurring_impl(&conn, &account_ids, today).map_err(|e| e.to_string())?;

    // JSON always includes lapsed series (active: false); --all only widens the
    // text view, like --months on balances.
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    let visible: Vec<_> = items.iter().filter(|it| show_all || it.active).collect();
    if visible.is_empty() {
        if items.is_empty() {
            println!("No recurring transactions detected.");
        } else {
            // Everything detected has lapsed — don't claim there's nothing.
            println!(
                "No active recurring transactions ({} lapsed — pass --all to see them).",
                items.len()
            );
        }
        return Ok(());
    }
    for it in &visible {
        let status = if it.active {
            format!("next ~{}", it.next_expected)
        } else {
            format!("lapsed, last {}", it.last_date)
        };
        println!(
            "{:>12} {}  {:<11}  {}  ({} — ×{}, {})",
            format_cents(it.typical_amount),
            it.currency,
            it.cadence,
            it.payee,
            it.account_name,
            it.occurrences,
            status,
        );
    }
    let lapsed = items.len() - items.iter().filter(|it| it.active).count();
    if !show_all && lapsed > 0 {
        eprintln!("(+{lapsed} lapsed series hidden — pass --all to include them)");
    }
    Ok(())
}

fn cmd_projections(args: &[String]) -> Result<(), String> {
    let mut account_specs: Vec<String> = Vec::new();
    let mut window: i64 = projections::DEFAULT_WINDOW_DAYS;
    let mut today: Option<String> = None;
    let mut db_override: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--account" => account_specs.push(value(args, &mut i, "--account")?),
            "--window" => {
                let v = value(args, &mut i, "--window")?;
                window = v.parse().map_err(|_| format!("invalid --window '{v}'"))?;
            }
            "--today" => today = Some(value(args, &mut i, "--today")?),
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                println!(
                    "usage: outflow projections [--account <NAME|ID>]... [--window <DAYS>] \
                     [--today YYYY-MM-DD] [--json] [--db <path>]"
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' for `projections`")),
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let account_ids = if account_specs.is_empty() {
        Vec::new()
    } else {
        let existing = accounts::list_impl(&conn).map_err(|e| e.to_string())?;
        resolve_account_ids(&existing, &account_specs)?
    };

    let rows = projections::projection_impl(&conn, &account_ids, window, today)
        .map_err(|e| e.to_string())?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    if rows.is_empty() {
        println!("No transactions to project from.");
        return Ok(());
    }
    for r in &rows {
        println!(
            "{}  balance {}  →  {} projected at {} ({} days left)\n     \
             month so far: in {} · out {}  ·  {}-day run rate {}/day",
            r.currency,
            format_cents(r.balance),
            format_cents(r.projected_eom_balance),
            r.month_end,
            r.days_remaining,
            format_cents(r.mtd_inflow),
            format_cents(r.mtd_outflow),
            r.window_days,
            format_cents(r.avg_daily_net),
        );
    }
    Ok(())
}

fn cmd_overview(args: &[String]) -> Result<(), String> {
    let mut today: Option<String> = None;
    let mut db_override: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--today" => today = Some(value(args, &mut i, "--today")?),
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                println!("usage: outflow overview [--today YYYY-MM-DD] [--json] [--db <path>]");
                return Ok(());
            }
            other => return Err(format!("unknown argument '{other}' for `overview`")),
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let o = overview::overview_impl(&conn, today).map_err(|e| e.to_string())?;

    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&o).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    println!("As of {}", o.today);

    println!("\nACCOUNTS");
    if o.accounts.is_empty() {
        println!("  (none yet)");
    }
    for a in &o.accounts {
        println!(
            "  {:>3}  {:<24} {:>14} {}",
            a.id,
            format!("{} ({})", a.name, a.kind),
            format_cents(a.balance),
            a.currency,
        );
    }

    println!("\nMONTH TO DATE (top spending categories)");
    let mut spends: Vec<_> = o.month_to_date.iter().filter(|r| r.expense > 0).collect();
    spends.sort_by(|a, b| b.expense.cmp(&a.expense));
    if spends.is_empty() {
        println!("  no spending yet this month");
    }
    for r in spends.iter().take(5) {
        println!(
            "  {:>12} {}  {}",
            format_cents(r.expense),
            r.currency,
            r.category_name.as_deref().unwrap_or("(uncategorised)"),
        );
    }

    println!("\nRECURRING (active)");
    if o.recurring.is_empty() {
        println!("  none detected");
    }
    for it in &o.recurring {
        println!(
            "  {:>12} {}  {:<11}  {}  (next ~{})",
            format_cents(it.typical_amount),
            it.currency,
            it.cadence,
            it.payee,
            it.next_expected,
        );
    }

    println!("\nPROJECTION");
    if o.projections.is_empty() {
        println!("  no transactions to project from");
    }
    for p in &o.projections {
        println!(
            "  {}  balance {}  →  {} projected at {}",
            p.currency,
            format_cents(p.balance),
            format_cents(p.projected_eom_balance),
            p.month_end,
        );
    }
    Ok(())
}

/// The lockout escape hatch: reset a user's password directly against the DB
/// (run over SSH on the host). The in-app path is Settings → Users, where any
/// signed-in household member can reset another's — this exists for when
/// nobody can sign in at all. The new password is read from stdin, keeping it
/// out of shell history and `ps`; the target's existing sessions are revoked.
fn cmd_reset_password(args: &[String]) -> Result<(), String> {
    let mut db_override: Option<String> = None;
    let mut username: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "-h" | "--help" => {
                println!("usage: outflow reset-password <USERNAME> [--db <path>]");
                return Ok(());
            }
            other if username.is_none() && !other.starts_with('-') => {
                username = Some(other.to_string());
            }
            other => return Err(format!("unknown argument '{other}' for `reset-password`")),
        }
        i += 1;
    }
    let username = username.ok_or("usage: outflow reset-password <USERNAME> [--db <path>]")?;

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let all = users::list_impl(&conn).map_err(|e| e.to_string())?;
    let user = all
        .iter()
        .find(|u| u.username.eq_ignore_ascii_case(&username))
        .ok_or_else(|| {
            let known: Vec<&str> = all.iter().map(|u| u.username.as_str()).collect();
            format!("no user '{username}'. Users: {}", known.join(", "))
        })?;

    eprint!("New password for {} (min 8 chars, input is visible): ", user.username);
    let mut pw = String::new();
    std::io::stdin()
        .read_line(&mut pw)
        .map_err(|e| format!("reading password: {e}"))?;
    let pw = pw.trim_end_matches(['\r', '\n']);

    users::reset_password_impl(&conn, user.id, pw).map_err(|e| e.to_string())?;
    println!(
        "Password reset for {} (@{}). Their existing sessions were signed out.",
        user.display_name, user.username
    );
    Ok(())
}

fn cmd_backup(args: &[String]) -> Result<(), String> {
    let mut db_override: Option<String> = None;
    let mut out: Option<String> = None;
    let mut json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => out = Some(value(args, &mut i, "--out")?),
            "--db" => db_override = Some(value(args, &mut i, "--db")?),
            "--json" => json = true,
            "-h" | "--help" => {
                println!("usage: outflow backup [--out <DIR|FILE.db>] [--json] [--db <path>]");
                return Ok(());
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown flag '{other}' for `backup`"));
            }
            // A bare path is shorthand for --out.
            _ => {
                if out.is_some() {
                    return Err(format!("unexpected extra argument '{}'", args[i]));
                }
                out = Some(args[i].clone());
            }
        }
        i += 1;
    }

    let path = resolve_db_path(db_override);
    let conn = db::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;

    // Where the snapshot goes, and whether it disturbs the app's auto-backup
    // bookkeeping. An explicit --out is ad-hoc and leaves that state untouched;
    // the no --out default targets the app's configured folder and records it,
    // exactly like the in-app backup.
    let written = match out {
        Some(spec) if is_folder_spec(&spec) => {
            backup::snapshot_to_folder_impl(&conn, &spec).map_err(|e| e.to_string())?
        }
        Some(spec) => {
            let file = PathBuf::from(&spec);
            backup::backup_to_file_impl(&conn, &file).map_err(|e| e.to_string())?;
            file
        }
        None => {
            let dir = settings::get_impl(&conn, backup::BACKUP_FOLDER_KEY)
                .map_err(|e| e.to_string())?
                .filter(|d| !d.trim().is_empty())
                .ok_or(
                    "no backup folder configured. Pass --out <DIR|FILE.db>, \
                     or set a backup folder in the app's Settings.",
                )?;
            backup::backup_now_impl(&conn, &dir).map_err(|e| e.to_string())?
        }
    };

    let path_str = written.to_string_lossy();
    if json {
        println!("{{\"path\": {}}}", serde_json::to_string(&*path_str).map_err(|e| e.to_string())?);
    } else {
        println!("wrote {path_str}");
    }
    Ok(())
}

/// Classify an `--out` value as a folder (timestamped + pruned snapshot) vs. an
/// exact file path. Folder when it already is a directory, or it ends in a path
/// separator; otherwise it's treated as the exact file to write.
fn is_folder_spec(spec: &str) -> bool {
    Path::new(spec).is_dir() || spec.ends_with('/') || spec.ends_with(std::path::MAIN_SEPARATOR)
}

/// Format signed integer cents as a plain decimal string (e.g. `-1234` → `-12.34`).
/// No currency symbol — the caller prints the account's ISO code alongside.
fn format_cents(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.unsigned_abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

/// Pull the value that follows a flag, advancing the index past it.
fn value(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

/// Map the friendly `dmy|mdy|iso` aliases to the `DateFmt` labels core expects.
fn parse_date_format(s: &str) -> Result<String, String> {
    Ok(match s.to_ascii_lowercase().as_str() {
        "dmy" => "DD/MM/YYYY",
        "mdy" => "MM/DD/YYYY",
        "iso" => "YYYY-MM-DD",
        other => {
            return Err(format!(
                "invalid --date-format '{other}' (use dmy, mdy, or iso)"
            ))
        }
    }
    .to_string())
}

/// Validate the `--format` value. `bank` (the default) keeps the historical
/// filename-based CSV/QIF detection; `australian-super` selects that layout.
fn parse_import_format(s: &str) -> Result<String, String> {
    match s.to_ascii_lowercase().as_str() {
        "bank" => Ok("bank".to_string()),
        "australian-super" => Ok("australian-super".to_string()),
        other => Err(format!(
            "invalid --format '{other}' (use bank or australian-super)"
        )),
    }
}

/// Match `spec` against a numeric id first, then an exact account name.
fn resolve_account<'a>(accounts: &'a [Account], spec: &str) -> Option<&'a Account> {
    if let Ok(id) = spec.parse::<i64>() {
        if let Some(a) = accounts.iter().find(|a| a.id == id) {
            return Some(a);
        }
    }
    accounts.iter().find(|a| a.name == spec)
}

/// `offer_create` appends the import command's `--create-account` hint; the
/// read-only commands pass `false` since they can't create anything.
fn account_not_found_msg(spec: &str, accounts: &[Account], offer_create: bool) -> String {
    if accounts.is_empty() {
        return if offer_create {
            format!(
                "no account matches \"{spec}\" — there are no accounts yet. \
                 Pass --create-account, or create one in the app."
            )
        } else {
            format!("no account matches \"{spec}\" — there are no accounts yet.")
        };
    }
    let mut s = format!("no account matches \"{spec}\". Available accounts:\n");
    for a in accounts {
        s.push_str(&format!("  {:>3}  {} ({})\n", a.id, a.name, a.kind));
    }
    if offer_create {
        s.push_str("Use one of the names/ids above, or pass --create-account to make it.");
    } else {
        s.push_str("Use one of the names/ids above.");
    }
    s
}

/// Match `spec` against a numeric id first, then an exact category name —
/// the category twin of [`resolve_account`].
fn resolve_category<'a>(categories: &'a [Category], spec: &str) -> Option<&'a Category> {
    if let Ok(id) = spec.parse::<i64>() {
        if let Some(c) = categories.iter().find(|c| c.id == id) {
            return Some(c);
        }
    }
    categories.iter().find(|c| c.name == spec)
}

/// Parse a non-negative dollar amount ("12", "12.3", "12.34") into cents.
/// The inverse of [`format_cents`], minus the sign — `--min`/`--max` filter on
/// magnitude, so a sign would be meaningless.
fn parse_amount(s: &str) -> Result<i64, String> {
    let err = || format!("invalid amount '{s}' (use dollars, e.g. 12.34)");
    let (whole, frac) = match s.split_once('.') {
        Some((w, f)) => (w, f),
        None => (s, ""),
    };
    if whole.is_empty() && frac.is_empty() {
        return Err(err());
    }
    if !whole.chars().all(|c| c.is_ascii_digit()) || whole.len() > 12 {
        return Err(err());
    }
    if !frac.chars().all(|c| c.is_ascii_digit()) || frac.len() > 2 {
        return Err(err());
    }
    let dollars: i64 = if whole.is_empty() { 0 } else { whole.parse().map_err(|_| err())? };
    let cents: i64 = match frac.len() {
        0 => 0,
        1 => frac.parse::<i64>().map_err(|_| err())? * 10,
        _ => frac.parse().map_err(|_| err())?,
    };
    Ok(dollars * 100 + cents)
}

fn format_preview(p: &import::ImportPreview, filename: &str) -> String {
    let detected = match (&p.date_format_detected, p.date_format_ambiguous) {
        (_, true) => "ambiguous".to_string(),
        (Some(d), false) => format!("detected {d}"),
        (None, false) => "default".to_string(),
    };
    let mut s = format!("{filename}\n");
    s.push_str(&format!(
        "  format: {} · dates: {} ({detected})\n",
        p.format, p.date_format
    ));
    s.push_str(&format!(
        "  {} new, {} duplicate, {} error, {} skipped\n",
        p.new_count, p.duplicate_count, p.error_count, p.skipped_count
    ));
    if p.new_count > 0 {
        let suggested = p
            .rows
            .iter()
            .filter(|r| r.suggested_category_id.is_some())
            .count();
        s.push_str(&format!(
            "  {suggested} of {} new rows will be auto-categorised\n",
            p.new_count
        ));
    }
    if p.error_count > 0 {
        s.push_str("  errors:\n");
        for r in p
            .rows
            .iter()
            .filter(|r| matches!(r.status, import::RowStatus::Error))
        {
            s.push_str(&format!(
                "    line {}: {}\n",
                r.line_no,
                r.error.as_deref().unwrap_or("(unknown)")
            ));
        }
    }
    s
}

/// DB path precedence: explicit `--db`, then `$OUTFLOW_DB`, then the OS data dir
/// (same file the desktop app and server use).
fn resolve_db_path(override_path: Option<String>) -> PathBuf {
    if let Some(p) = override_path {
        return PathBuf::from(p);
    }
    if let Ok(p) = std::env::var("OUTFLOW_DB") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    data_dir().join(APP_IDENTIFIER).join("outflow.db")
}

/// The OS data directory, resolved without the `dirs` crate so the CLI stays on
/// the offline cache. Mirrors `dirs::data_dir()`: `$XDG_DATA_HOME` (or
/// `~/.local/share`) on Linux, `~/Library/Application Support` on macOS,
/// `%APPDATA%` on Windows. Falls back to "." if nothing is set — pass `--db` or
/// set `$OUTFLOW_DB` in that case.
fn data_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join("Library/Application Support");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata);
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg);
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".local/share");
        }
    }
    PathBuf::from(".")
}

fn print_help() {
    println!(
        "Outflow CLI — import bank exports from the command line.

USAGE:
  outflow import <FILE> --account <NAME|ID> [OPTIONS]
  outflow accounts [--json]
  outflow categories [--json]
  outflow transactions [OPTIONS]
  outflow spending [--by category|month|account|payee] [OPTIONS]
  outflow recurring [--account <NAME|ID>]... [--all] [--json]
  outflow projections [--account <NAME|ID>]... [--window <DAYS>] [--json]
  outflow overview [--json]
  outflow balances [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--json] [--months]
  outflow backup [--out <DIR|FILE.db>] [--json]
  outflow reset-password <USERNAME> [--db <path>]

IMPORT OPTIONS:
  --account <NAME|ID>   Target account (exact name or numeric id). Required.
  --date-format <FMT>   dmy | mdy | iso. Omit to auto-detect.
  --format <FMT>        bank (default) | australian-super. bank picks CSV/QIF
                        by the file extension; australian-super parses the
                        Australian Super transaction export.
  --wet                 Actually import. Without it, it's a dry-run preview.
  --create-account      Create the account if missing (only writes with --wet).
  --currency <CODE>     Currency for a created account (default AUD).
  --kind <KIND>         Kind for a created account (default checking).
  --liability-balance   Treat the statement balance as 'amount owed' (negate it).
  --pending             Import as pending: replaces ALL of the account's existing
                        pending rows with this file (a 100% replace). Pending rows
                        are excluded from balance grounding.
  --json                Machine-readable output.
  --db <PATH>           SQLite path (default: $OUTFLOW_DB or the app data dir).

TRANSACTIONS OPTIONS:
  --account <NAME|ID>   Restrict to one account (exact name or numeric id).
  --from <YYYY-MM-DD>   Earliest date, inclusive.
  --to <YYYY-MM-DD>     Latest date, inclusive.
  --category <NAME|ID>  Restrict to one category (see `outflow categories`).
  --uncategorised       Only rows with no category (wins over --category).
                        Useful for spotting gaps that would skew summaries.
  --search <TEXT>       Description must contain every word (any order).
  --min <AMOUNT>        Minimum amount in dollars (e.g. 12.34). Matches on
                        magnitude, so it catches spends and deposits alike.
  --max <AMOUNT>        Maximum amount in dollars, same magnitude rule.
  --limit <N>           Rows per page (default 100). JSON output includes
                        'total' so you can tell when results are truncated.
  --offset <N>          Skip N rows (default 0), for paging. Newest first.
  --json                Machine-readable {{rows, total}}; amounts are signed
                        integer cents (negative = outflow).
  --db <PATH>           SQLite path (default: $OUTFLOW_DB or the app data dir).

SPENDING OPTIONS:
  --by <GROUPING>       category (default) | month | account | payee.
                        Payees are normalised descriptions (reference numbers
                        and dates stripped), so one merchant is one row.
  --account <NAME|ID>   Restrict to these accounts (repeatable).
  --from <YYYY-MM-DD>   Earliest date, inclusive.
  --to <YYYY-MM-DD>     Latest date, inclusive.
  --cash-flow           Count loan repayments as spending (and drop loan
                        accounts) instead of the default true-cost view, which
                        counts only loan interest. Transfers and the opening
                        balance are excluded either way; corrections count.
  --limit <N>           Keep only the first N rows (text `--by payee` defaults
                        to the top 20; everything else is unlimited).
  --json                Machine-readable output, integer cents.
  --db <PATH>           SQLite path (default: $OUTFLOW_DB or the app data dir).

  Buckets are income/expense by category kind, netted: a refund reduces its
  category's expense instead of counting as income (a refund-heavy period can
  read negative). Uncategorised rows count as spending too — a stray deposit
  reads as negative spending until categorised; corrections split by sign.

RECURRING OPTIONS:
  --account <NAME|ID>   Restrict to these accounts (repeatable).
  --all                 Also show lapsed series in the text output (JSON always
                        includes them, flagged active: false).
  --today <YYYY-MM-DD>  Anchor 'today' for the lookback window and the active
                        test — useful for reproducible runs. Defaults to now.
  --json                Machine-readable output, integer cents.
  --db <PATH>           SQLite path (default: $OUTFLOW_DB or the app data dir).

  Detects repeating charges (subscriptions, bills, salaries): grouped by
  normalised payee per account and direction, needing 3+ occurrences at a
  weekly / fortnightly / monthly / quarterly / yearly cadence. Transfers are
  excluded; loan repayments count (they're bills).

PROJECTIONS OPTIONS:
  --account <NAME|ID>   Restrict to these accounts (repeatable).
  --window <DAYS>       Trailing window for the run rate (default 90 — wide
                        enough to smooth salary cycles and quarterly bills).
  --today <YYYY-MM-DD>  Anchor 'today' (reproducible runs). Defaults to now.
  --json                Machine-readable output, integer cents.
  --db <PATH>           SQLite path (default: $OUTFLOW_DB or the app data dir).

  Projects each currency's end-of-month balance at the recent run rate:
  balance + (window net × days remaining / window days). The net is raw —
  income and transfers included — so it's a balance forecast, consistent with
  what the ledger will actually read, not a spending forecast.

OVERVIEW OPTIONS:
  --today <YYYY-MM-DD>  Anchor 'today' (reproducible runs). Defaults to now.
  --json                Machine-readable output, integer cents.
  --db <PATH>           SQLite path (default: $OUTFLOW_DB or the app data dir).

  The one-call snapshot — call this first: account balances, month-to-date
  spending by category, active recurring bills, and the end-of-month
  projection, all anchored to the same date. Drill down with transactions/
  spending/recurring/projections afterwards.

BALANCES OPTIONS:
  --from <YYYY-MM-DD>   Start of the month window, inclusive. Earlier activity
                        still counts as carry-in, so closing balances remain the
                        true ledger balance, while in/out are window totals.
  --to <YYYY-MM-DD>     End of the window, inclusive; balance is as of this date.
  --json                Machine-readable output (always includes per-month data).
  --months              Show the per-month breakdown in the text output too.
  --db <PATH>           SQLite path (default: $OUTFLOW_DB or the app data dir).

BACKUP OPTIONS:
  --out <DIR|FILE.db>   Where to write the snapshot. A directory (or a path
                        ending in '/') gets a timestamped outflow-<ts>.db and
                        keeps the last 10; a *.db path is written exactly, as-is.
                        Omit to back up to the folder configured in the app's
                        Settings (and update its bookkeeping, like the in-app
                        backup). An explicit --out is ad-hoc and leaves that
                        bookkeeping untouched.
  --json                Machine-readable output ({{\"path\": \"...\"}}).
  --db <PATH>           SQLite path (default: $OUTFLOW_DB or the app data dir).

Balances are the raw ledger sums (every transaction counts, including transfers
and the opening balance), so balance = inflow - outflow per account. Money is
never summed across currencies — each account prints its own ISO code.

Dry-run by default: preview the New/Duplicate/Error counts, then re-run with
--wet to commit. Re-imports are idempotent (rows dedup by content hash).

Don't run this while the Outflow desktop/web app is open — single DB writer."
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acct(id: i64, name: &str) -> Account {
        Account {
            id,
            name: name.into(),
            kind: "checking".into(),
            currency: "AUD".into(),
            wallet_address: None,
            created_at: String::new(),
        }
    }

    #[test]
    fn resolves_account_by_name_and_id() {
        let accts = vec![acct(1, "Personal"), acct(5, "Joint Offset")];
        assert_eq!(resolve_account(&accts, "Joint Offset").unwrap().id, 5);
        assert_eq!(resolve_account(&accts, "5").unwrap().id, 5);
        assert_eq!(resolve_account(&accts, "1").unwrap().name, "Personal");
        assert!(resolve_account(&accts, "Nope").is_none());
        assert!(resolve_account(&accts, "99").is_none());
    }

    #[test]
    fn formats_cents_with_sign_and_two_decimals() {
        assert_eq!(format_cents(0), "0.00");
        assert_eq!(format_cents(5), "0.05");
        assert_eq!(format_cents(1234), "12.34");
        assert_eq!(format_cents(-1234), "-12.34");
        assert_eq!(format_cents(-100), "-1.00");
    }

    #[test]
    fn classifies_out_spec_as_folder_or_file() {
        // A *.db path with no trailing separator is an exact file...
        assert!(!is_folder_spec("/backups/today.db"));
        assert!(!is_folder_spec("snapshot.db"));
        // ...while a trailing separator means folder, even if it doesn't exist.
        assert!(is_folder_spec("/backups/"));
        // An existing directory is a folder regardless of extension.
        let dir = std::env::temp_dir();
        assert!(is_folder_spec(dir.to_str().unwrap()));
    }

    #[test]
    fn resolves_category_by_name_and_id() {
        let cat = |id: i64, name: &str| Category {
            id,
            name: name.into(),
            kind: "expense".into(),
            group_id: None,
            created_at: String::new(),
            system: false,
        };
        let cats = vec![cat(1, "Groceries"), cat(7, "Eating Out")];
        assert_eq!(resolve_category(&cats, "Eating Out").unwrap().id, 7);
        assert_eq!(resolve_category(&cats, "7").unwrap().id, 7);
        assert_eq!(resolve_category(&cats, "1").unwrap().name, "Groceries");
        assert!(resolve_category(&cats, "Nope").is_none());
        assert!(resolve_category(&cats, "99").is_none());
    }

    #[test]
    fn parses_amounts_as_cents() {
        assert_eq!(parse_amount("12").unwrap(), 1200);
        assert_eq!(parse_amount("12.3").unwrap(), 1230);
        assert_eq!(parse_amount("12.34").unwrap(), 1234);
        assert_eq!(parse_amount("0.05").unwrap(), 5);
        assert_eq!(parse_amount(".5").unwrap(), 50);
        assert_eq!(parse_amount("0").unwrap(), 0);
        // Signs, three decimals, and junk are rejected.
        assert!(parse_amount("-5").is_err());
        assert!(parse_amount("12.345").is_err());
        assert!(parse_amount("12,34").is_err());
        assert!(parse_amount("").is_err());
        assert!(parse_amount(".").is_err());
    }

    #[test]
    fn parses_date_format_aliases() {
        assert_eq!(parse_date_format("dmy").unwrap(), "DD/MM/YYYY");
        assert_eq!(parse_date_format("MDY").unwrap(), "MM/DD/YYYY");
        assert_eq!(parse_date_format("iso").unwrap(), "YYYY-MM-DD");
        assert!(parse_date_format("nonsense").is_err());
    }
}
