//! Sync a crypto account's ledger from its public wallet address.
//!
//! BTC only for now: confirmed transactions are fetched from the Blockstream
//! Esplora API (free, keyless — <https://github.com/Blockstream/esplora/blob/master/API.md>)
//! and inserted as ONE undoable command, so unlike the exchange-rate cache this
//! path goes through `apply_in_tx` like any other ledger mutation. Other coins
//! would each need their own explorer API; they keep CSV import.
//!
//! Each on-chain transaction is reduced to its **net effect on the address**
//! (outputs paying the address minus inputs spending from it), in satoshis —
//! which are exactly the 8-decimal minor units the ledger stores for crypto.
//! When the wallet spends, the miner fee is part of the net by construction.
//!
//! Dedup is by txid, stored in `transactions.import_hash` (the same column and
//! `(account_id, import_hash)` index CSV import dedups on, but a 64-hex txid
//! rather than a 16-hex content hash), so re-syncing is idempotent. Rows that
//! came in via CSV import carry content hashes, not txids — mixing CSV import
//! and wallet sync on the same account can therefore double-count; use one or
//! the other per account.
//!
//! Unconfirmed (mempool) transactions are ignored entirely — they land on the
//! next sync after confirming, which keeps this path out of the pending-import
//! replace semantics.
//!
//! Like `sync_exchange_rates`, HTTP runs with the DB lock released; the lock is
//! re-taken only to write.

use std::collections::HashSet;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use crate::commands::categorize;
use crate::commands::log::{apply_in_tx, next_id_in, now_in, Op};
use crate::dates::days_to_iso;
use crate::error::{AppError, AppResult};
use crate::models::Transaction;

const ESPLORA_BASE: &str = "https://blockstream.info/api";
/// Esplora serves confirmed history newest-first, 25 transactions per page.
const PAGE_SIZE: usize = 25;
/// Pagination safety cap: 40 pages = 1,000 transactions, far beyond a personal
/// wallet. Hitting it sets `truncated` on the result rather than erroring.
const MAX_PAGES: usize = 40;

/// One confirmed on-chain transaction, reduced to its net effect on the
/// wallet address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainTx {
    pub txid: String,
    /// UTC date of the containing block.
    pub date: String,
    /// Net satoshis for the address (received − spent, miner fee included when
    /// spending) — already the ledger's 8-decimal minor units.
    pub amount: i64,
}

#[derive(Debug, Serialize)]
pub struct WalletSyncResult {
    pub imported_count: usize,
    /// Confirmed on-chain transactions already in the ledger (matched by txid).
    pub skipped_existing: usize,
    /// True when the wallet has more history than the page cap fetched — the
    /// oldest transactions were not seen this sync.
    pub truncated: bool,
}

/// Satoshis in `outputs` paying `address`. Used for both a tx's `vout` and the
/// `prevout`s of its `vin` (what the tx spent).
fn sum_for_address(outputs: &[Value], address: &str) -> i64 {
    outputs
        .iter()
        .filter(|o| {
            o.get("scriptpubkey_address").and_then(Value::as_str) == Some(address)
        })
        .filter_map(|o| o.get("value").and_then(Value::as_i64))
        .sum()
}

/// Parse one Esplora `/address/:addr/txs/chain` page (a JSON array of
/// transactions) into net-effect [`ChainTx`]s. Pure.
///
/// Returns `(txs, page_len, last_txid)`: `page_len`/`last_txid` describe the
/// RAW page (for pagination — a full page means there may be older history,
/// and the next page is keyed on the last txid seen), while `txs` drops
/// zero-net transactions (the address neither gained nor lost) and anything
/// unconfirmed or missing a block time (defensive; this endpoint should only
/// serve confirmed transactions).
fn parse_address_txs(
    json: &str,
    address: &str,
) -> AppResult<(Vec<ChainTx>, usize, Option<String>)> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| AppError::WalletSync(format!("unexpected explorer response: {e}")))?;
    let txs = v
        .as_array()
        .ok_or_else(|| AppError::WalletSync("explorer response is not a list".into()))?;

    let mut out = Vec::new();
    let mut last_txid = None;
    for tx in txs {
        let Some(txid) = tx.get("txid").and_then(Value::as_str) else {
            return Err(AppError::WalletSync("transaction without a txid".into()));
        };
        last_txid = Some(txid.to_string());

        let status = tx.get("status");
        let confirmed = status
            .and_then(|s| s.get("confirmed"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let block_time = status.and_then(|s| s.get("block_time")).and_then(Value::as_i64);
        let (true, Some(ts)) = (confirmed, block_time) else {
            continue;
        };

        let received = tx
            .get("vout")
            .and_then(Value::as_array)
            .map(|outs| sum_for_address(outs, address))
            .unwrap_or(0);
        // Inputs list what the tx spent; each carries the output it consumes.
        let spent = tx
            .get("vin")
            .and_then(Value::as_array)
            .map(|ins| {
                ins.iter()
                    .filter_map(|i| i.get("prevout"))
                    .filter(|p| {
                        p.get("scriptpubkey_address").and_then(Value::as_str)
                            == Some(address)
                    })
                    .filter_map(|p| p.get("value").and_then(Value::as_i64))
                    .sum::<i64>()
            })
            .unwrap_or(0);

        let net = received - spent;
        if net == 0 {
            continue;
        }
        out.push(ChainTx {
            txid: txid.to_string(),
            // Block time is unix seconds → UTC day, the same basis as
            // dates::days_from_civil.
            date: days_to_iso(ts.div_euclid(86_400)),
            amount: net,
        });
    }
    Ok((out, txs.len(), last_txid))
}

/// One GET of the confirmed-transactions history. `last_seen` keys the next
/// page (Esplora pages on the last txid of the previous one); `None` fetches
/// the newest page.
fn fetch_page(address: &str, last_seen: Option<&str>) -> AppResult<String> {
    let url = match last_seen {
        Some(txid) => format!("{ESPLORA_BASE}/address/{address}/txs/chain/{txid}"),
        None => format!("{ESPLORA_BASE}/address/{address}/txs/chain"),
    };
    match ureq::get(&url).call() {
        Ok(r) => r
            .into_string()
            .map_err(|e| AppError::WalletSync(format!("couldn't read explorer response: {e}"))),
        // Esplora returns plain-text error bodies (e.g. an invalid address).
        Err(ureq::Error::Status(code, r)) => {
            let detail = r.into_string().unwrap_or_default();
            Err(AppError::WalletSync(format!(
                "explorer API error {code}: {detail}"
            )))
        }
        Err(e) => Err(AppError::WalletSync(format!(
            "couldn't reach the block explorer: {e}"
        ))),
    }
}

/// Insert the not-yet-known `chain_txs` as one undoable command. Pure DB layer
/// (no HTTP) so tests can drive it directly. Returns `(imported, skipped)`.
///
/// Rows get the account's rules applied (same as CSV import), the txid in
/// `import_hash` (dedup) and `notes` (cross-reference in an explorer; freely
/// editable), and no statement balance — balance grounding has nothing to
/// anchor on, which is fine: the sync brings the address's full history, so
/// the ledger sum IS the on-chain balance.
pub fn apply_chain_txs(
    conn: &mut Connection,
    account_id: i64,
    chain_txs: &[ChainTx],
) -> AppResult<(usize, usize)> {
    let currency: String = conn.query_row(
        "SELECT currency FROM accounts WHERE id = ?1",
        [account_id],
        |r| r.get(0),
    )?;

    let existing: HashSet<String> = {
        let mut stmt = conn.prepare(
            "SELECT import_hash FROM transactions
              WHERE account_id = ?1 AND import_hash IS NOT NULL",
        )?;
        let rows = stmt.query_map([account_id], |r| r.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };

    let mut fresh: Vec<&ChainTx> = chain_txs
        .iter()
        .filter(|t| !existing.contains(&t.txid))
        .collect();
    let skipped = chain_txs.len() - fresh.len();
    if fresh.is_empty() {
        // Nothing to write → no command logged, nothing to undo.
        return Ok((0, skipped));
    }
    // Ids are the ledger's within-day tiebreak, so assign them chronologically
    // (txid tiebreak only for same-block determinism).
    fresh.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.txid.cmp(&b.txid)));

    let rules = categorize::load_active_rules(conn)?;
    let tx = conn.transaction()?;
    let base_id = next_id_in(&tx, "transactions")?;
    let now = now_in(&tx)?;

    let mut rows: Vec<Transaction> = Vec::with_capacity(fresh.len());
    for (i, c) in fresh.iter().enumerate() {
        let description = if c.amount > 0 {
            format!("Received {currency}")
        } else {
            format!("Sent {currency}")
        };
        let row = Transaction {
            id: base_id + i as i64,
            date: c.date.clone(),
            amount: c.amount,
            account_id,
            // Same rule evaluation as CSV import, against the stored
            // description. (Rule amount conditions are fiat/2-decimal by
            // design, so they compare against sats here — the documented
            // crypto-import behaviour, mirrored deliberately.)
            category_id: categorize::match_category(&rules, Some(&description), c.amount),
            description: Some(description),
            notes: Some(c.txid.clone()),
            created_at: now.clone(),
            updated_at: now.clone(),
            import_batch_id: None,
            import_hash: Some(c.txid.clone()),
            balance: None,
            statement_date: None,
            is_pending: false,
            owner_id: None,
            captured_at: None,
        };
        crate::commands::validate::transaction_fields(&crate::models::TransactionFields {
            date: row.date.clone(),
            amount: row.amount,
            account_id,
            category_id: None,
            description: row.description.clone(),
            notes: row.notes.clone(),
            owner_id: None,
        })?;
        rows.push(row);
    }

    let forward: Vec<Op> = rows
        .iter()
        .map(|r| Op::CreateTransaction { row: r.clone() })
        .collect();
    let inverse: Vec<Op> = rows
        .iter()
        .rev()
        .map(|r| Op::DeleteTransaction { id: r.id })
        .collect();
    apply_in_tx(
        &tx,
        &format!("transaction.wallet_sync:{}", rows.len()),
        &forward,
        &inverse,
    )?;
    tx.commit()?;

    Ok((rows.len(), skipped))
}

/// Fetch the account's on-chain history and insert what's new.
///
/// Validation (BTC crypto account with a wallet address) happens under the
/// lock BEFORE any HTTP; the paginated fetch then runs with the lock released,
/// and only the final insert re-takes it.
pub fn sync_wallet_transactions(
    conn: &Mutex<Connection>,
    account_id: i64,
) -> AppResult<WalletSyncResult> {
    let address = {
        let conn = conn.lock().unwrap();
        let row: Option<(String, String, Option<String>)> = conn
            .query_row(
                "SELECT kind, currency, wallet_address FROM accounts WHERE id = ?1",
                [account_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (kind, currency, wallet_address) =
            row.ok_or_else(|| AppError::NotFound(format!("account {account_id}")))?;
        if kind != "crypto" || currency != "BTC" {
            return Err(AppError::Invalid(
                "wallet sync is only available for BTC crypto accounts (for now)".into(),
            ));
        }
        match wallet_address.map(|a| a.trim().to_string()) {
            Some(a) if !a.is_empty() => a,
            _ => {
                return Err(AppError::Invalid(
                    "the account has no wallet address — add one in Edit account".into(),
                ))
            }
        }
    };

    // Newest-first pages until a short page (end of history) or the cap.
    let mut chain_txs = Vec::new();
    let mut truncated = false;
    let mut last_seen: Option<String> = None;
    for page_no in 0.. {
        if page_no == MAX_PAGES {
            truncated = true;
            break;
        }
        let body = fetch_page(&address, last_seen.as_deref())?;
        let (txs, page_len, page_last) = parse_address_txs(&body, &address)?;
        chain_txs.extend(txs);
        if page_len < PAGE_SIZE {
            break;
        }
        last_seen = page_last;
    }

    let mut conn = conn.lock().unwrap();
    let (imported_count, skipped_existing) =
        apply_chain_txs(&mut conn, account_id, &chain_txs)?;
    Ok(WalletSyncResult {
        imported_count,
        skipped_existing,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{accounts, log};
    use crate::db::open_in_memory;
    use crate::models::AccountFields;

    const ADDR: &str = "bc1qmywallet";

    /// Minimal Esplora tx JSON: `vout_pairs`/`vin_pairs` are
    /// (address, value-in-sats) lists.
    fn tx_json(
        txid: &str,
        confirmed: bool,
        block_time: Option<i64>,
        vin_pairs: &[(&str, i64)],
        vout_pairs: &[(&str, i64)],
    ) -> String {
        let outs = |pairs: &[(&str, i64)]| -> String {
            pairs
                .iter()
                .map(|(a, v)| format!(r#"{{"scriptpubkey_address":"{a}","value":{v}}}"#))
                .collect::<Vec<_>>()
                .join(",")
        };
        let vins = vin_pairs
            .iter()
            .map(|(a, v)| {
                format!(r#"{{"prevout":{{"scriptpubkey_address":"{a}","value":{v}}}}}"#)
            })
            .collect::<Vec<_>>()
            .join(",");
        let bt = block_time.map_or("null".into(), |t| t.to_string());
        format!(
            r#"{{"txid":"{txid}","status":{{"confirmed":{confirmed},"block_time":{bt}}},"vin":[{vins}],"vout":[{outs}]}}"#,
            outs = outs(vout_pairs)
        )
    }

    #[test]
    fn parse_nets_received_and_sent() {
        // Received 0.05 BTC (plus someone else's change output, ignored).
        let received = tx_json(
            "aaa",
            true,
            Some(86_400), // 1970-01-02
            &[("bc1qsomeoneelse", 6_000_000)],
            &[(ADDR, 5_000_000), ("bc1qsomeoneelse", 900_000)],
        );
        // Sent: spent 5_000_000, got 1_990_000 back as change → net −3_010_000
        // (the 10_000 fee is inside the net).
        let sent = tx_json(
            "bbb",
            true,
            Some(172_800), // 1970-01-03
            &[(ADDR, 5_000_000)],
            &[("bc1qpayee", 3_000_000), (ADDR, 1_990_000)],
        );
        let json = format!("[{received},{sent}]");
        let (txs, page_len, last) = parse_address_txs(&json, ADDR).unwrap();
        assert_eq!(page_len, 2);
        assert_eq!(last.as_deref(), Some("bbb"));
        assert_eq!(
            txs,
            vec![
                ChainTx {
                    txid: "aaa".into(),
                    date: "1970-01-02".into(),
                    amount: 5_000_000,
                },
                ChainTx {
                    txid: "bbb".into(),
                    date: "1970-01-03".into(),
                    amount: -3_010_000,
                },
            ]
        );
    }

    #[test]
    fn parse_skips_unconfirmed_and_zero_net_but_counts_them_for_paging() {
        let unconfirmed = tx_json("mem", false, None, &[], &[(ADDR, 1_000)]);
        // In and out the same amount → zero net for the address.
        let zero = tx_json(
            "zzz",
            true,
            Some(0),
            &[(ADDR, 7_000)],
            &[(ADDR, 7_000)],
        );
        let real = tx_json("rrr", true, Some(0), &[], &[(ADDR, 42)]);
        // A coinbase (mining) tx has `"prevout": null` on its input.
        let coinbase = format!(
            r#"{{"txid":"cb","status":{{"confirmed":true,"block_time":0}},"vin":[{{"prevout":null}}],"vout":[{{"scriptpubkey_address":"{ADDR}","value":100}}]}}"#
        );
        let json = format!("[{unconfirmed},{zero},{real},{coinbase}]");
        let (txs, page_len, last) = parse_address_txs(&json, ADDR).unwrap();
        assert_eq!(page_len, 4);
        assert_eq!(last.as_deref(), Some("cb"));
        assert_eq!(txs.len(), 2);
        assert_eq!(txs[0].txid, "rrr");
        assert_eq!((txs[1].txid.as_str(), txs[1].amount), ("cb", 100));
    }

    #[test]
    fn parse_rejects_garbage() {
        assert!(parse_address_txs("not json", ADDR).is_err());
        assert!(parse_address_txs(r#"{"an":"object"}"#, ADDR).is_err());
        assert!(parse_address_txs(r#"[{"no_txid":true}]"#, ADDR).is_err());
    }

    fn btc_account(conn: &mut Connection) -> i64 {
        accounts::create_impl(
            conn,
            AccountFields {
                name: "Cold wallet".into(),
                kind: "crypto".into(),
                currency: "BTC".into(),
                wallet_address: Some(ADDR.into()),
            },
        )
        .unwrap()
        .id
    }

    #[test]
    fn apply_is_idempotent_and_undoable() {
        let mut conn = open_in_memory().unwrap();
        let account_id = btc_account(&mut conn);
        let txs = vec![
            ChainTx {
                txid: "aaa".into(),
                date: "2026-07-01".into(),
                amount: 5_000_000,
            },
            ChainTx {
                txid: "bbb".into(),
                date: "2026-07-03".into(),
                amount: -3_010_000,
            },
        ];

        let (imported, skipped) = apply_chain_txs(&mut conn, account_id, &txs).unwrap();
        assert_eq!((imported, skipped), (2, 0));

        let count = |conn: &Connection| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM transactions
                  WHERE account_id = ?1 AND import_hash IS NOT NULL",
                [account_id],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(count(&conn), 2);
        let (desc, notes, hash): (String, String, String) = conn
            .query_row(
                "SELECT description, notes, import_hash FROM transactions
                  WHERE import_hash = 'bbb'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(desc, "Sent BTC");
        assert_eq!(notes, "bbb");
        assert_eq!(hash, "bbb");

        // Re-applying the same chain data inserts nothing and logs no command.
        let head_before: i64 = conn
            .query_row("SELECT head_seq FROM log_head", [], |r| r.get(0))
            .unwrap();
        let (imported, skipped) = apply_chain_txs(&mut conn, account_id, &txs).unwrap();
        assert_eq!((imported, skipped), (0, 2));
        let head_after: i64 = conn
            .query_row("SELECT head_seq FROM log_head", [], |r| r.get(0))
            .unwrap();
        assert_eq!(head_before, head_after);

        // One undo removes the whole sync.
        let label = log::undo(&mut conn).unwrap();
        assert_eq!(label, "transaction.wallet_sync:2");
        assert_eq!(count(&conn), 0);
    }

    #[test]
    fn sync_validates_before_any_http() {
        // These must all fail fast — no explorer is reachable from tests, so a
        // regression that fetches before validating would error differently.
        let mut conn = open_in_memory().unwrap();
        let checking = accounts::create_impl(
            &mut conn,
            AccountFields {
                name: "Everyday".into(),
                kind: "checking".into(),
                currency: "AUD".into(),
                wallet_address: None,
            },
        )
        .unwrap()
        .id;
        let no_address = accounts::create_impl(
            &mut conn,
            AccountFields {
                name: "Paper wallet".into(),
                kind: "crypto".into(),
                currency: "BTC".into(),
                wallet_address: None,
            },
        )
        .unwrap()
        .id;

        let conn = Mutex::new(conn);
        assert!(matches!(
            sync_wallet_transactions(&conn, 9999),
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            sync_wallet_transactions(&conn, checking),
            Err(AppError::Invalid(_))
        ));
        assert!(matches!(
            sync_wallet_transactions(&conn, no_address),
            Err(AppError::Invalid(_))
        ));
    }
}
