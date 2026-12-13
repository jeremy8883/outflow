# Balance grounding & reconciliation

How Outflow uses the **balance figures supplied by imported bank statements** to
keep the ledger honest — detecting when it has drifted from the bank, and fixing
it with one click.

## The model: ledger of record, statement as checkpoint

Outflow follows the **ledger model** (the same approach as YNAB, Actual Budget,
GnuCash) rather than the aggregation model (Mint):

- **Transactions are the source of truth.** An account's balance is *derived* by
  summing transaction amounts — there is no stored balance column on `accounts`.
- **The bank's balance is a checkpoint, not a continuous truth.** Each imported
  statement row carries the bank's running balance *after* that transaction.
  These act as **anchors**: points in time where we know, authoritatively, what
  the balance was.

The key consequence: between two anchors, the ledger is *allowed* to differ from
the bank (pending/manual entries, forecasting). We only assert equality **at the
anchors**. So entering a manual transaction never "breaks" anything — the next
import either confirms it or surfaces a discrepancy.

## What's stored

Import already captures everything the grounding layer needs (no schema was
added for the integrity check):

| Column | Meaning |
| --- | --- |
| `transactions.balance` | The running balance the statement reported *after* this row, in signed cents. Set only on imported rows; `NULL` for manual entries and for files without a balance column. (`migrations/0005`) |
| `transactions.import_batch_id` | Which import a row came from. |
| `transactions.import_hash` | Dedup key, so re-uploading an overlapping statement is idempotent. |

Per-format reality (why `balance` is nullable):

- **CSV (with a balance column)** — a running balance *per row*. The richest
  case: we can ground every transaction and pinpoint exactly where drift starts.
- **OFX/QFX** — a single closing balance (not currently parsed; would be one
  anchor per import).
- **QIF / balance-less CSV** — no balance at all. Rows import fine but provide no
  anchors, so the account simply can't be integrity-checked from the file.

## The integrity check

`commands/balance.rs :: check_impl` is **read-only** — it writes nothing to the
state tables and no command-log entry, so it never touches the undo model.

For one account, it walks transactions in *statement* order
(`COALESCE(statement_date, date) ASC, id ASC`) and grounds on every imported
balance:

```
expected = None                       # ledger balance accumulated since the last anchor
for each transaction (in order):
    if expected is set: expected += amount
    if this row has a balance (it's an anchor):
        if expected is set and expected != balance:
            record a discrepancy (difference = balance - expected)
        expected = balance            # RE-GROUND on the bank's truth
```

**Between two anchors A and B, the bank's reported change must equal the sum of
every transaction (imported *and* manual) that falls between them.** Where it
doesn't, the ledger has drifted — a deleted/edited import, or a manual row the
bank never saw.

**Re-grounding** (`expected = balance` at each anchor) is the important detail:
it means a single drift is reported **once, against its own segment**, instead of
cascading into every later anchor.

### Chronological (statement) order

The walk orders by `(COALESCE(statement_date, date) ASC, id ASC)`. The
`COALESCE` matters because an imported row that matched a pending twin adopts
the twin's earlier purchase date as its display `date` (see import.rs); its
statement balance still chains at the date the bank *cleared* it, which is
what `statement_date` records. Manual rows (and pre-`statement_date` history)
fall back to `date`. Row **`id` must reflect chronological order** within a
date, because the per-row balance only chains oldest-to-newest.
Banks order statements inconsistently (often newest-first, sometimes
newest-first by day but oldest-first within a day). So at import
(`order_chronologically` in `import.rs`) rows are sorted by date and then, within
each day, ordered by **following the balance chain itself** — each row's
pre-balance (`balance - amount`) must equal the previous row's balance. That
derives the true order from the money math, independent of how the bank sorted
the file. Days with no usable chain (balance-less CSVs, or a gap from a genuinely
missing transaction) fall back to file order, reversed when the file is clearly
newest-first (`statement_is_descending`).

### What the check returns (`BalanceCheck`)

- `anchored` — does the account have any imported balance to check against?
- `ok` — did every checkable segment reconcile?
- `reported_balance` — the most recent imported balance (the bank's last word).
- `current_balance` — `reported_balance` carried forward over manual rows entered
  since the last import. This is the account's **current balance, grounded on the
  statement** — shown in the accounts nav.
- `discrepancies[]` — each localized to the segment that *ends* at
  `to_transaction_id`, with `expected_balance`, `reported_balance`, and the signed
  `difference`.

## Reconciliation: the Correction adjustment

`commands/balance.rs :: reconcile_impl` clears an account's drift by inserting a
**Correction adjustment per discrepancy** — a real transaction whose `amount` is
the discrepancy's `difference`, dated at the closing anchor. This is the standard
"reconciliation balance adjustment" / plug.

Because a correction is a real ledger row routed through `apply_in_tx`:

- `SUM(amount)` stays self-consistent — no special-casing of balance math.
- The whole reconcile (all corrections + the category, see below) is **one
  undoable command**. One Ctrl+Z reverts it.
- It's **convergent or nothing**: after inserting the corrections, reconcile
  re-runs the check and, if the account isn't fully reconciled (an edge a dated
  correction can't fix), **rolls the whole thing back and errors**. Repeated
  clicks can never pile non-settling corrections up.

### Placement: corrections sort ahead of same-date anchors

A correction must settle *inside* the segment it fixes — i.e. it must be counted
before the anchor that closes that segment. Since new rows always get the highest
`id`, a correction dated on the anchor's date would otherwise sort *after* it. So
the integrity walk orders:

```sql
ORDER BY COALESCE(statement_date, date) ASC,
         CASE WHEN category_id = <Correction> THEN 0 ELSE 1 END ASC,
         id ASC
```

Corrections (and only corrections) sort first within a date, so they land in the
closing segment and reconcile it. Ordinary manual rows keep natural `(date, id)`
order, which avoids false positives from same-date *pending* entries.

### The "Correction" category

Corrections are categorized to a protected, app-owned **"Correction"** category:

- **Created lazily** on the first reconcile, as part of that command (so undo
  removes it too if that reconcile introduced it). It is *not* seeded in a
  migration — that would force every existing install and category test to
  account for it.
- Marked with the **`categories.system` flag** (`migrations/0006`). System
  categories can't be renamed or deleted (`ensure_not_system` in
  `categories.rs`) and are hidden from the transaction category picker and the
  category manager — but still resolve their name on an already-assigned row.

## Opening balance

An account's balance is derived (`SUM(amount)`), so the starting balance has to
be a real row too. **Every account gets exactly one "Opening Balance" row the
moment it's created** (`accounts::create_impl`) — amount `0`, dated today, in a
protected, app-owned **"Opening Balance"** system category (seeded alongside
"Correction"). It's the plug that lets `SUM(amount)` equal the real balance, and
it always exists exactly once rather than being conjured by the first import.

- **Always first.** It must sort before every statement anchor: the integrity
  walk ignores its amount only while `expected` is still unset (nothing anchored
  yet). The walk, the running-balance column, and the grid order it first within
  a date — **Opening < Correction < everything else** — instead of relying on it
  having the lowest id. It carries no `balance` (it's a plug, not an anchor).
- **Editable amount, managed position.** The user can edit its amount (to declare
  a starting balance on a manual/QIF account) but can't move its date/category or
  delete it: `update_transaction` rejects moving it, `delete`/`delete_many` reject
  removing it, and the grid renders those cells read-only and hides its controls.
  Deleting the account still cascades it.
- **Kept first automatically.** When a row lands earlier than the opening:
  - a **grounded import** re-grounds it on the new earliest statement balance
    (`earliest.balance − earliest.amount`) and moves it to that date;
  - a **balance-less import or a manual backdated entry** moves it to the new
    earliest date and shrinks its amount by the backdated rows, so the current
    balance is unchanged.

  A still-zero opening is an unestablished placeholder, so it only moves date —
  letting a fresh account's first history build the balance up rather than going
  negative. Every adjustment is folded into the triggering command
  (`transactions::reposition_opening_ops`), so one undo reverts it.

## API surface

| Command | Purpose |
| --- | --- |
| `check_account_balance(account_id)` | `BalanceCheck` for one account. |
| `check_balances()` | `BalanceCheck[]` for all accounts — one round-trip for the nav indicators. |
| `reconcile_account(account_id)` | Insert corrections for every discrepancy; returns how many were made. |

Frontend: `src/api/balance.ts` (`useBalanceChecks`, `useReconcileAccount`). The
checks auto-refresh after any mutation because `useApiMutation` invalidates the
whole query cache. The nav (`AccountsNav.tsx`) shows the grounded current balance,
a ⚠️ on drift, and a one-click reconcile wrench.

## Known limitations

- **Intra-day ordering needs the balance chain.** With a balance column, rows
  within a day are ordered by following the chain regardless of file direction —
  so newest-first, date-descending-but-time-ascending, and single-date statements
  all order correctly. A **balance-less** file falls back to a date-direction
  heuristic and can still mis-order same-date rows.
- **A genuine drift between two same-date anchors can't be auto-corrected**: a
  single dated correction can't sort *between* two anchors that share a date.
  Reconcile detects it can't converge and rolls back rather than looping.
  Cross-date segments — the normal case — reconcile fine.
- **OFX/QFX closing balances aren't parsed yet**, so those imports provide no
  anchors. Only CSV running-balance columns currently ground the ledger.
- **An opening balance is only inferred from a *grounded* import.** A new
  account's opening starts at zero (see "Opening balance"); a balance-less import
  or manual entry never invents a starting figure — it just keeps the zero
  placeholder first. The user sets a real starting balance by editing the opening
  amount.
- **The opening only ever moves earlier, never later.** Deleting the
  earliest rows can leave it dated before the remaining ones. Harmless (it's still
  first), but its date may not match the new earliest transaction until the next
  earlier-reaching import or backdated entry.
