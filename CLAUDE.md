# Working in this repo

A self-hosted personal-finance web app (with an Android wrapper). Notes below
are for Claude (or any agent) picking up this codebase mid-stream.

## Stack

- **Frontend**: React 19 + TypeScript + Vite, **Mantine v9** for all UI
  components. No other UI library. Tests with Vitest + Testing Library +
  happy-dom.
- **Backend**: Rust, **rusqlite (bundled)** for SQLite. The connection lives in
  a `Mutex<Connection>` and every command grabs the lock. Served by an Axum HTTP
  server — see the workspace section below.
- **Lint**: ESLint flat config (`eslint.config.js`).
- **Package manager**: pnpm.

## Workspace & how it runs (self-hosted)

The app is **hosted**: the Axum server serves the SPA and the API, and the
clients are the **browser** and an **Android WebView**. It's typically run as a
Home Assistant add-on (`homeassistant/`); the server is the single owner of
`outflow.db`.

Cargo workspace (root `Cargo.toml`):

- **`crates/core`** (`outflow-core`) — all application logic: `db`, `error`,
  `models`, `rules_tree`, `commands/` (the pure `*_impl(conn, …)` fns), and
  `migrations/`. **No adapter/HTTP-framework dependency** (it does use `ureq`
  for the Anthropic API and `base64`).
- **`server`** (`outflow-server`) — thin Axum adapter. `src/dispatch.rs` is a
  single `POST /api/cmd/{name}` match; `GET /api/events` is SSE for AI progress;
  `src/auth.rs` is the session-auth gate (+ the open login/setup/logout/status
  routes); `src/dropbox.rs` is the backup sink. It serves the built `dist/` and
  opens `outflow.db` (env `OUTFLOW_DB`).
  **Logging** is plain stdout/stderr (lands in the HA add-on log): command
  errors and auth 401s (with which credential failed) are always logged;
  `OUTFLOW_DEBUG=1` (add-on option `debug_logging`) additionally logs every
  request with args + timing — password/secret-carrying bodies are redacted
  (`REDACTED_COMMANDS` in dispatch.rs), long bodies truncated. Keep new
  failure paths on this rule: an error a client might swallow must leave a
  server-log line.
- **`crates/cli`** (`outflow`) — a thin CLI adapter (import, balances, backup),
  handy over SSH on the host.

**Adding a command is a two-place change**: the `*_impl` in `crates/core`, and
an arm in `server/src/dispatch.rs`. AI commands take `conn: &Mutex<Connection>`
+ an `emit: impl Fn(usize, usize)` closure so the adapter supplies its progress
channel (the server's broadcast→SSE).

The frontend talks through **`src/api/bridge.ts`** (`invoke`/`listen`):
`fetch` to `/api/cmd/{name}` and an `EventSource` on `/api/events` (events
arrive as a `{ event, id, payload }` envelope, defined in bridge.ts).

## Mobile (Android) & self-hosting

- **`android/`** — a WebView shell over the hosted app (`MainActivity` +
  `AppPrefs` for the server URL; cookie-persisted login). A failed main-frame
  load swaps in a native error screen (retry + app settings), and returning
  from settings with a changed server URL reloads the WebView in place — no
  app restart. Every saved server URL feeds a most-recent-first history
  (`HostHistory`, JVM-tested; persisted in `AppPrefs`) shown as an
  autocomplete dropdown (`ServerUrlField`) on the setup and settings screens,
  for hopping between the production URL and a LAN dev box. Plus a Glance
  home-screen **widget** (`widget/`) of configurable, reorderable account-stat
  cards, backed by the `widget_stats` command. A card is one account — or the
  "All cash-flow accounts" option (`accountId` absent on the wire →
  `all_accounts_period_stats_impl`: default-currency, non-investment accounts
  summed, the sidebar-total scope). Tapping a card deep-links to the
  transactions page with the card's account+period as filters; the currency
  code is elided for default-currency accounts; an opt-in per-card comparison
  line shows spend vs the average of the three prior like-for-like windows —
  same-elapsed spans for calendar periods (July 12 compares Apr/May/Jun
  1st–12th), the three preceding windows for rolling ones. The baseline maths
  is client-side (`Period.baselineRanges`, `spendComparison` — JVM-tested):
  the widget just batches three extra ranges into the same `widget_stats`
  call. The web login hands the session token to native via
  `window.OutflowNative` (`WebAppBridge`) so the widget can authenticate — the
  login asks the server to echo the token (`wantToken`) only when that bridge
  exists; a plain browser never sees it.
- **WebView origin lock (both platforms)**: only the configured server's
  origin renders in-app — other http(s) links open in the system browser,
  other schemes are dropped; the JS bridge ignores calls from any other origin;
  deep links (Android intent extra, iOS `outflow://widget/…`) go through
  `DeepLink.resolve`, which requires a single-`/` path and re-checks the final
  URL's origin (`ServerOrigin.kt` / `ServerOrigin.swift`, unit-tested). The
  session token is excluded from backups (Android `allowBackup=false`; iOS
  Keychain, this-device-only), and capture logs redact amounts/merchants in
  release builds.
- **App lock** (`android/.../lock/`, opt-in "Security" toggle in the native
  app settings): the framework `BiometricPrompt` (deliberately NOT
  androidx.biometric — that needs a FragmentActivity and a new dependency;
  minSdk 31 makes the platform API sufficient) with device-credential
  fallback. Locks on cold start and after >1 min in the background
  (`AppLockPolicy`, a JVM-tested started-activity-count state machine on
  monotonic `elapsedRealtime` — activity hops never count as backgrounding).
  Gated screens: MainActivity (opaque `LockScreen` composed OVER the live
  WebView, so deep-link navigation still lands underneath; recents thumbnail
  suppressed on API 33+), AppSettingsActivity (so the toggle can't be
  switched off past the grace window) and WidgetConfigActivity (home-screen
  reachable). The widget's stat cards themselves stay visible by design.
  Enabling runs a confirm prompt first — the pref flips only on success.
- **Native notifications & deep links** (`Notifications.kt`): the app's
  notifications open a filtered transactions view by passing a path+query the
  SPA already understands (`?category=none`, `?range=from_to`) as an intent
  extra (`MainActivity.EXTRA_DEEP_LINK_PATH`); `MainActivity` is `singleTask`
  and navigates the live WebView to `baseUrl + path` (`onNewIntent`) — no
  second activity. POST_NOTIFICATIONS is requested when a notifying feature is
  toggled on in app settings. Two producers:
  - **Needs a category**: a capture flush whose server response reports
    `uncategorized > 0` (rows no rule matched — see `CaptureResult`) →
    `/transactions?category=none`.
  - **Nightly summary** (`summary/`, opt-in toggle in app settings): an
    inexact daily `AlarmManager` repeat at a user-picked time (time-picker in
    the same card, default 9 pm). Alarms are wiped on reboot, package update
    (= every deploy) and force-stop, so it's re-registered by `BootReceiver`
    (BOOT_COMPLETED + MY_PACKAGE_REPLACED) and re-armed on app open
    (`ensureScheduled`, FLAG_NO_CREATE probe). The card's "Send now" button
    tests the full path (server, token, permission) immediately —
    `DailySummaryNotifier`, shared with the receiver, logs failures under the
    `OutflowSummary` tag. The alarm calls the `daily_summary` command with the device-local
    date and posts the result; tap → today's transactions. Server half:
    `reports::daily_spend_stats_impl` (spend that day vs the trailing 30-day
    average — default-currency, non-investment accounts, transfers excluded,
    pending included) + `commands/daily_summary.rs`, which adds a best-effort
    haiku-model `ai_message` when the Anthropic key is set (AI failure never
    fails the command; HTTP runs with the DB lock released). Scheduling/format
    logic is pure and JVM-tested (`DailySummaryScheduler.nextRunAt`,
    `DailySummaryFormat`).
- **Google Wallet capture** (`android/.../capture/`, server half in
  `crates/core/src/commands/capture.rs`): a `NotificationListenerService`
  reads Wallet's tap-to-pay notifications (opt-in + notification access +
  target account, all set in the NATIVE app-settings screen —
  `AppSettingsActivity`, opened from the web overflow menu's "App settings"
  item via `window.OutflowNative.openAppSettings`; the item renders only when
  the bridge exposes it, see `src/utils/native.ts`). A defensive parser
  (`WalletNotificationParser`, JVM-unit-tested) extracts amount+merchant —
  unparseable shapes are skipped, not guessed. An opt-in **auto-dismiss**
  (`captureAutoDismiss` pref) cancels the Wallet notification after a
  successful parse only — anything unparseable (tickets, passes) is never
  dismissed. Captures queue offline in
  SharedPreferences (`CaptureQueue`) and flush to `capture_transactions`
  (batch; owner = the session user; idempotent via per-item `capture_id`
  stored as `import_hash` `capture:<id>`). The whole pipeline logs under the
  **`OutflowCapture`** logcat tag (enqueue, flush attempt/result, skipped
  unparseable notifications; `flushAsync` failures are logged, never silently
  swallowed) — the capture analogue of `OutflowSummary`. Each lands as a **pending row**
  riding the normal pending/matching rails: the posted bank import consumes it
  and inherits category/owner/`captured_at`; a pending CSV refresh absorbs it
  the same way. When the scrape got there FIRST (bank pending row already in
  the ledger), the flush **merges** the capture into that row instead of
  duplicating beside it — same amount, dates within ±1 day, and one
  description a case-insensitive prefix of the other with the shorter ≥15
  chars (Wallet's merchant string is a truncation of the bank's; a short
  prefix like "COLES" is not trusted). The merge stamps owner/`captured_at`/
  capture-hash onto the row (undoably, via delete+recreate ops); an
  unconfirmed match falls back to the old self-healing duplicate. Posted rows
  are NEVER merge targets (standing decision). `transactions.captured_at`
  (migration 0016) holds the exact
  ISO timestamp — capture provenance, deliberately NOT on `TransactionFields`
  so edits preserve it.
- **`homeassistant/`** — the Home Assistant add-on (config.yaml, DOCS.md,
  run.sh); the repo root is the add-on repository (`repository.yaml`). The
  image (root `Dockerfile`) is built by `.github/workflows/image.yml` on every
  push to master — tests first, then one native runner per arch (amd64, arm64)
  pushing `:sha-<sha>-<arch>`, then a manifest job tagging `:latest`,
  `:sha-<short>` and — only if not already published — `:<version>` from
  config.yaml. HA pulls `:<version>`, so **releasing = bumping the version**
  (`scripts/release.sh`). Nothing is built on the HA host.
- **Auth: real user accounts** (`users`/`sessions` tables, migration `0013`;
  core logic in `commands/users.rs`, HTTP gate in `server/src/auth.rs`).
  Passwords are argon2id; a login mints a random session token whose **SHA-256**
  is stored (backups leave the machine, so a leaked snapshot must not contain
  working credentials). Browser carries the raw token in the `outflow_session`
  HttpOnly cookie, the Android widget as `Authorization: Bearer`; the login
  response echoes the token in its body for the native bridge. Auth is always
  on — no users yet means the SPA shows the first-run setup screen
  (`POST /api/setup`, self-locking once a user exists); dev == prod (the old
  `OUTFLOW_TOKEN` is gone). Users/sessions are auth config, not ledger state:
  like `settings`, written directly, outside `apply_in_tx`/undo. The auth
  middleware attaches `CurrentUser` to each request (dispatch threads it into
  commands — `change_password` targets the session user). **Remember me**:
  checked → 1-year cookie + session; unchecked → browser-session cookie with a
  7-day server session backstop. **Forgot password** is household recovery:
  any signed-in member resets another's from Settings → Users
  (`reset_password`, self-targeting rejected so `change_password`'s
  current-password check can't be sidestepped; revokes the target's sessions),
  and `outflow reset-password <username>` on the host is the everyone's-locked-out
  escape hatch.

## The undo model (most important thing)

State tables (`accounts`, `categories`, `transactions`) are the source of truth
for queries. Alongside them is an **append-only `command_log`** that records
every user-level mutation as a `(forward, inverse)` pair of `Op` JSON. A
single-row `log_head` table tracks `head_seq` — the most recently *applied*
command.

Distinct from the log: **`transactions.owner_id`** records who *made* the
purchase (nullable FK → users, `ON DELETE SET NULL`, unattributed by default —
attribution, not audit). **`transactions.captured_at`** travels with it (see
the Google Wallet capture bullet). Editable in the grid's Owner column (same
resting/editing cell pattern as category), included in the full-fields
update/undo like any other field, and **carried across the pending-import
lifecycle exactly like the category** (a matched twin's owner lands on the
posted row; a pending refresh preserves it). Deleting a user clears their
attributions in place, un-undoably — user deletion isn't a logged command; the
Users UI warns.

Each log row also records **who acted** (`command_log.actor` → `users.id`,
`ON DELETE SET NULL`). Attribution is ambient, not a parameter: dispatch wraps
each command in `log::with_actor(session user)`, a thread-local that
`apply_in_tx` reads — sound because commands run synchronously on one blocking
thread (see "Don't reach for an async runtime"). NULL = pre-accounts rows or
actorless contexts (CLI, tests); server-dispatched commands always set it.

```
                  head_seq ─────┐
                                ▼
  seq:   1   2   3   4   5      6       7   8
       [───── applied ──────][ HEAD ] [── redo future ──]
                              undo to here       redo from here
```

- **Undo** = read row at `head_seq`, apply inverse, walk `head_seq` back to the
  previous seq.
- **Redo** = find smallest seq above `head_seq`, apply forward, advance
  `head_seq` to it.
- **Any new mutation** while `seq > head_seq` rows exist deletes that redo
  future first. Standard undo/redo semantics.

### Rules

1. **Every mutation must go through `commands::log::apply_in_tx`.** It runs the
   forward ops, writes the log row, clears the redo future, advances
   `head_seq` — all in one SQL transaction. Bypassing it (writing directly to
   state tables) silently breaks undo, so don't do it!
2. **Defining a new command type** = define both halves up front. If the
   inverse can't be expressed as an `OpSeq`, the operation needs a design
   conversation, not a hack.
3. **FK side effects need to be captured in the inverse.** Example: deleting a
   category fires `ON DELETE SET NULL` on linked transactions. The inverse
   records the affected transaction ids and emits
   `Op::SetTransactionCategory { id, category_id }` to re-link them on undo.
   When you add similar cascading FKs, do the same.
4. **Schema migrations are not user-undoable** — they live in `migrations/`
   and aren't reflected in the log.
5. **App config is exempt, too.** The `settings` key/value table
   (`commands/settings.rs`) holds non-ledger config (e.g. the
   `date_display_format` preference, backup bookkeeping) and is written directly,
   outside `apply_in_tx` / the command_log — config, not a user-level ledger
   mutation, so deliberately not undoable (same spirit as migrations). Don't put
   ledger state here. **Secrets** (Anthropic key, Dropbox creds) are NOT in the
   DB at all — see the Secrets section.

## Money

Stored as **signed integer minor units** in `transactions.amount` (cents for
fiat). Negative is outflow, positive is inflow. Never store floats. Convert at
the UI boundary (`src/utils/money.ts`).

**Currency lives on the account.** Each account picks an ISO 4217 code at
creation (default: the `default_currency` setting, itself defaulting `AUD`);
transactions inherit it via `account_id`. When formatting amounts, look up the
account's currency rather than reaching for a global. The "All accounts" view
shows multiple currencies side-by-side and deliberately does not sum across
them.

**Decimals are per-currency, not universally 2.** Crypto accounts (next
section) store amounts at **8 minor-unit decimals** (satoshi-style, uniform
across coins); everything else at 2. The scale resolvers are
`exchange_rates::decimals_for()` (Rust — used by import parsing) and
`decimalsFor()` in `src/utils/money.ts` (TS — grid cells,
`formatMoney`/`formatAmount`, the amount filter). Never hardcode `* 100` /
`toFixed(2)` on a transaction-amount path. (Known, deliberate exception: rule
amount conditions stay fiat/2-decimal.)

## Crypto accounts & exchange rates

- **Account kind `crypto`**: currency is a curated ticker (BTC, ETH, … — the
  `CRYPTO_COINS` ticker→CoinGecko-id table in
  `crates/core/src/commands/exchange_rates.rs` is the single backend source,
  mirrored as `CRYPTO_CURRENCIES` in `src/utils/money.ts`; keep the two in
  sync), plus a public `wallet_address` (linked to blockchain.com from the
  account modal for BTC/ETH; CSV import as usual, AI categorisation
  unchanged). Validation pairs them: crypto kind ⇔ crypto ticker, and crypto
  tickers are rejected on other kinds.
- **Wallet sync (BTC only)** — `commands/wallet_sync.rs`, the Transactions
  page's "Sync from wallet" button (shown for BTC accounts with an address).
  Fetches *confirmed* transactions from the Blockstream Esplora API (free,
  keyless), paginated via `/address/{addr}/txs/chain` (25/page, capped at 40
  pages → `truncated` flag); each tx is reduced to its net effect on the
  address in satoshis (= the 8-dp minor units) and inserted as ONE undoable
  command (`transaction.wallet_sync:N`) — unlike the rates cache this IS a
  ledger mutation and goes through `apply_in_tx`. Dedup is the raw txid in
  `transactions.import_hash` (same column/index as CSV dedup, different
  namespace — 64-hex vs 16-hex), so re-syncs are idempotent; the txid also
  lands in `notes` as visible provenance. Unconfirmed mempool txs are skipped
  (they arrive once confirmed) — deliberately NOT routed into the
  pending-import replace semantics. Mixing CSV import and wallet sync on one
  account can double-count (content hashes ≠ txids); use one per account.
  Rules apply like import; rows carry no statement `balance`, so balance
  grounding stays out of the way (full-history sync ⇒ ledger sum IS the
  on-chain balance). Other coins each need their own explorer API — they keep
  CSV import.
- **Investment-class kinds: `crypto`, `super`, `property`, `investment`**
  ("Other investment" — the generic bucket, e.g. a small brokerage tracked at
  face value). All are excluded from the cash-flow Reports —
  `push_investment_exclusion` in `reports.rs` (kept out of
  `push_kind_exclusion` so the Android widget's explicit single-account stats
  still work for a pinned investment account). The frontend hides them from
  the Reports account picker in the cash-flow view. In the sidebar they
  render under an **"Investments"** section instead: crypto shows native
  balance + ≈ value in the `default_currency` setting; the fiat kinds show a
  plain balance and count in the section total only when they share the
  default currency. The one report that DOES include them is **Net worth**
  (next bullet) — that's the whole point of it.
  **Adding a kind is a two-line change**: a row in `ACCOUNT_KIND_META`
  (`src/utils/accounts.ts` — the single frontend source; label, hue and
  investment-ness derive from it) and `ACCOUNT_KINDS` in
  `crates/core/src/commands/validate.rs` (+ `INVESTMENT_KINDS` there if it's
  an investment — the report SQL renders from that const). The two languages
  can't share a constant, so `src/utils/accounts.test.ts` pins the TS table
  against the Rust lists as a tripwire.
- **Property / other-investment accounts have no data feed** — value changes
  are manual transactions (opening balance = purchase price, then delta rows
  when a new valuation is known, e.g. a neighbouring sale or a brokerage
  statement), typically against the **"Revaluation"** category (a plain user
  category, kind `transfer`: seeded in the Transfers group on fresh installs,
  backfilled to established DBs by migration
  `0012_revaluation_category.sql` — guarded so it doesn't make `seed::run`
  skip the default chart on first boot). Net worth's fill-forward then values
  the account at its last-known figure; market feeds were deliberately
  rejected (no free AU property index API, an index tracks the market rather
  than the specific dwelling, and per-stock tracking was descoped as
  complexity not worth it for a small holding).
- **Net worth report** — the Reports page has a view `SegmentedControl`
  ("Cash flow" | "Net worth", URL param `view`, default cash-flow never in
  the URL). `net_worth_history_impl` returns one series per account (crypto
  included; the shared per-account timeline core is `account_timelines`,
  extracted from `balance_history_impl`), every series covering the same
  union of bucket dates (fill-forward) so the frontend stacks them directly.
  Values are `default_currency` minor units: crypto converts through the
  stored daily rates (`exchange_rates::rate_history`/`rate_at` — latest rate
  ≤ the date, clamped to the earliest stored rate for dates before coverage,
  ~365 days on the free tier). Clamping is an approximation, so a non-zero
  crypto balance priced from a clamped rate sets `rates_clamped` on the
  result and the chart shows a warning (icon + warning colour); backfilling
  older rates into `exchange_rates` (e.g. a one-off historical CSV) extends
  coverage and clears it. Non-default fiat counts 1:1 (no fiat rates stored,
  documented limitation); a crypto account with NO rates at all is omitted
  rather than plotted at 0. The
  chart (`NetWorthChart.tsx`) is a recharts stacked `AreaChart` with
  `stackOffset="sign"` (liabilities stack below zero); colours are per-KIND
  hues with per-account shades (`KIND_HUE`/`accountShade` in
  `netWorthData.ts`). In net-worth view the category + cash-flow filters are
  hidden and the account picker includes crypto.
- **`exchange_rates` table** holds daily crypto→fiat rates from **CoinGecko**.
  It is a derived, re-fetchable **cache**, written directly OUTSIDE
  `apply_in_tx` / the command_log — the same non-undoable carve-out as
  `settings`. `rate` is REAL on purpose (market data, not ledger money).
- **`sync_exchange_rates`** is called by the frontend as a *second,
  non-blocking* query (`useExchangeRates`, gated `enabled:` on ≥1 crypto
  account) — never on the accounts/transactions read path. It fetches only
  **held** coins, quotes in `default_currency`, backfills daily rates from
  each coin's earliest transaction date (capped at 365 days — the free-tier
  history limit), skips HTTP entirely when today's rates are already stored,
  and does its HTTP with the DB lock released (the AI-command shape). Do NOT
  send `interval=daily` to CoinGecko — that param is Enterprise-only; parsing
  keeps the last point per UTC date instead.
- The **CoinGecko demo API key is optional** (keyless works at lower limits)
  and lives in the secrets file (`coingecko_api_key`) with the same write-only
  masked Settings UI as the Anthropic key.

## CSV/QIF import & balance grounding

- **Import** (`commands/import.rs`, `import_parse.rs`) parses CSV/QIF, classifies
  each row New/Duplicate/Error in a read-only `preview`, and `commit`s the New
  rows as a single undoable command. Dedup is a dependency-free content hash plus
  an occurrence ordinal, so re-uploading an overlapping statement is idempotent.
- **Pending import** (the `is_pending` flag on `preview`/`commit`, `transactions.is_pending`)
  is a **100% replace**: committing deletes *all* of the account's existing
  pending rows and re-inserts the file as pending, in one undoable command (an
  empty file still clears them). Pending rows skip dedup and opening-balance
  maintenance, render read-only in the grid **except the category, notes and
  owner** (editable, and all carried over — see the matching bullet), and are
  **excluded from balance grounding** but **counted** in the sidebar's
  available balance and in reports. The scraper that produces pending exports
  is separate/out of tree.
- **Pending matching & the statement date.** Banks list a pending transaction
  under its purchase date, then re-date it to the *cleared* date once it posts.
  So a posted import matches each New row against the account's pending rows
  (same account, identical amount, pending date 0–5 days before the row's
  date — 5 covers a weekend-straddling clear — and a **similar description**:
  one containing the other after case/whitespace normalisation, or ≥0.8
  normalised Levenshtein (`descriptions_similar`; a missing description on
  either side abstains rather than blocks, and the pending-refresh exact-date
  match is deliberately not description-gated); closest candidate wins, each
  pending row claimable once): the inserted
  row **adopts the pending (purchase) date** as its `date`, and the matched
  pending row is consumed (deleted in the same undoable command — no
  double-count next to its posted twin). Every posted imported row also stores
  the file's own date in **`transactions.statement_date`** (backfilled for
  pre-existing imports; NULL for manual/pending rows), surfaced in the
  import-details modal. Dedup hashes are computed from the file's values, so
  re-uploads stay idempotent despite the rewritten date. **Categories — and the
  owner attribution and notes — carry over with the match**: a matched twin's
  category beats rule suggestions on the posted row (its `owner_id` and
  user-typed `notes` come along too, twin notes beating the file's notes
  column), and a pending *refresh* also matches its replacement rows (exact
  date + amount, category/owner/notes-only) so filing a pending row
  survives both the refresh cycle and the eventual clearing. The import wizard commits
  posted files **before** pending files: a pending import is a 100% replace,
  so run first it would wipe the very rows the posted file needs to match.
- **Balance grounding** (`commands/balance.rs`) uses the per-row statement
  balance captured on import (`transactions.balance`) to detect when the ledger
  has drifted from the bank, and reconciles it with one-click "Correction"
  adjustments. The integrity walk runs in **statement order** —
  `COALESCE(statement_date, date)` — not display-date order, so a row that
  adopted its pending twin's earlier date still anchors at the point it
  cleared. The full design — anchors, the integrity walk, the protected
  system category — is in **`docs/balance-grounding.md`**.

## Secrets (`commands/secrets.rs`)

The **Anthropic API key** and **Dropbox credentials** live in a JSON file beside
the DB (`/data/secrets.json` in the container; `$OUTFLOW_SECRETS_FILE`, else next
to `$OUTFLOW_DB`), written `0600`. They are deliberately **not in the database**:
a backup is `VACUUM INTO` of the `.db` only, so a separate file is excluded by
construction. Editable from the Settings UI (write-only — the UI shows a masked
`SecretsStatus`, never reads values back). `anthropic::resolve_api_key()` and
`dropbox::DropboxStore::from_secrets()` read this file.

## AI (`commands/anthropic.rs`, `ai_rules.rs`, `ai_categorize.rs`)

AI categorisation + rule generation call the **Anthropic Messages API directly**
(`ureq`), keyed by the secrets file. (There used to be a `claude` CLI subprocess
— removed; it couldn't run headless in the container.) `complete()` maps short
aliases (`haiku`/`sonnet`/`opus`) to current model IDs.

## Backups (`commands/backup.rs`)

Snapshots go to **Dropbox** (the hosted server has no local folder), configured
in the **Backups** section of Settings (`src/pages/Settings/BackupsSection.tsx`).

- **Snapshots are `VACUUM INTO`** — one compact, consistent `.db` file per backup
  (`outflow-YYYYMMDD-HHMMSS.db`, timestamp from SQLite so there's no date crate),
  WAL-safe with no `-wal`/`-shm` sidecars.
- **Retention is grandfather-father-son** (`RetentionPolicy`): keep the last N
  recent snapshots, plus the newest in each of the last W weeks / M months / Y
  years (defaults 10/8/12/10). A snapshot survives if *any* tier keeps it.
  Crucially the prune decision reads only the timestamps baked into the existing
  filenames, compared to each other — never the machine clock — so a wrong system
  clock can't cause a mass deletion (the tiny date math in `days_from_civil`
  keeps core date-crate-free). `keep_last` is count-based, guaranteeing the N most
  recent always survive regardless of their timestamps.
- **Change detection is the pair `(max command_log seq from sqlite_sequence,
  log_head.head_seq)`** — a complete O(1) fingerprint of "what state is the
  ledger in right now". Every mutation moves one or the other, and undo/redo
  count as changes. A backup runs only when the fingerprint differs from the
  last-backed-up one (persisted in `settings`), so the timer/shutdown hooks are
  no-ops when nothing changed. No bookkeeping on the mutation hot path.
- **Core stays HTTP-free.** `prepare_remote_backup` (snapshot bytes + fingerprint
  under the DB lock) / `record_remote_backup` / `names_to_prune` (takes a
  `&RetentionPolicy`) are pure; the
  server's `dropbox.rs` does the network I/O **without** holding the lock (so a
  slow upload never freezes commands). There's still a local-folder path
  (`maybe_backup_impl`) used by the CLI and as a dev fallback.
- **Restore is schema-validated — and treats the file as untrusted.**
  `restore_impl` rejects a snapshot whose `schema_version` ≠
  `db::current_schema_version()` (no migration on restore), that lacks any
  migration-created table, that fails `PRAGMA quick_check`, or whose
  triggers/views differ from a freshly-migrated reference DB (a planted trigger
  would ride into the live DB). It captures the live `settings` **and the live
  `users`/`sessions`**, copies the snapshot in via rusqlite's `backup` API, then
  puts them back (secrets survive automatically — separate file): a restore
  never changes who can sign in; attributions to users that don't exist live
  are nulled.
  `restore_from_bytes`/`restore_from_base64` handle a browser upload; the server
  also lists/downloads Dropbox snapshots to restore. The frontend does
  `queryClient.clear()` after a restore.
- **Triggers** (server `main.rs`): a 5-min tokio interval + a final backup on
  SIGINT **and SIGTERM** (`shutdown_signal`) — SIGTERM is how Docker/HA stop the
  container, so it must be handled or the on-exit backup is skipped. A manual
  "Back up now" command exists too.
- Wiring is the usual two-place rule (`*_impl` in `commands/backup.rs`, arms in
  `dispatch.rs`): `backup_status`, `restore_backup`, `restore_from_upload`,
  `list_dropbox_backups`, `restore_dropbox_backup`, `dropbox_backup_now`, plus
  the secrets commands.

## Bank sync (`server/src/sync.rs` + `commands/sync_runs.rs` + Settings § Bank sync)

Outflow stays **bank-agnostic**: the sync *script* and its credentials are
supplied from outside (env vars), but the app's Settings page now owns the
**visibility and the manual trigger** — a "Run now" button, the run history,
and each run's log. (This reverses the original "no in-app surface" design,
on 2026-07-20; the old `hassio.addon_stdin` stdin trigger was removed with
it.) User-facing setup is `homeassistant/DOCS.md` § Bank sync.

- **Config = env vars**, exported by `homeassistant/run.sh` from add-on options:
  `$OUTFLOW_SYNC_SCRIPT` (a path inside `/config` — the add-on's private
  `addon_config` mount, reachable as the `addon_configs/<id>_outflow` Samba
  share; deliberately NOT world-mounted `/share`, so other add-ons can't
  tamper with a script that receives credentials), `$OUTFLOW_SYNC_SCHEDULE`
  (a daily "HH:MM" or a 5-field cron expression, auto-detected — validated
  by the server, which warns at startup on a malformed value), and the
  `sync_env` name/value pairs verbatim — the spawned child just inherits
  them. Credentials are intentionally NOT in the app's `secrets.json`, the
  DB, or anywhere the web login can read.
- **The runner** (`sync.rs`, `SyncService` in `AppState`): a plain OS thread
  per run (an `AtomicBool` serializes triggers; a drop-guard clears it even
  on panic), script executed via `sh <path>` (Samba copies lose exec bits)
  with cwd = the script's folder and stderr interleaved (`sh -c '… 2>&1'`);
  30-min kill. The DB lock is never held during a run (`start()` takes it
  only for the SQLite filename timestamp) — the script imports through the
  bundled `outflow` CLI (built into the add-on image alongside Node and
  Debian `chromium`; the CLI reads the same `$OUTFLOW_DB`, WAL-safe next to
  the server).
- **Per-run log files** (`crates/core/src/commands/sync_runs.rs` — the pure
  filename/fs half): `sync-YYYYMMDD-HHMMSS-<status>.log` (status `running` |
  `ok` | `failed`; local-time stamp, the backup-filename strftime trick) in
  `$OUTFLOW_SYNC_LOG_DIR`, default `sync-logs/` next to the DB (`/data` in
  the add-on). The runner tees script output to stdout (`sync|` prefix — the
  add-on Log tab's live view) AND the file (raw), then renames `-running` →
  `-ok`/`-failed`; every exit path (timeout, spawn failure, …) ends renamed.
  A startup sweep marks stale `-running` files `-failed` ("interrupted"
  note), so a `-running` file on disk IS the in-flight run. Retention is
  clock-free like backup pruning: runs >14 days older than the NEWEST
  filename are pruned (never `-running`/foreign names), after each run and
  at startup. Log-file creation failure degrades to stdout-only — never
  blocks the sync.
- **Commands** (dispatch arms, no DB lock): `sync_status` {configured,
  script, schedule, running}, `list_sync_runs`, `get_sync_log {name}` (the
  strict filename grammar is the path-traversal guard; >1 MiB returns the
  tail), and `run_sync` (refusals — already running / not configured — come
  back as `Invalid` errors). Frontend: `src/api/sync.ts` +
  `src/pages/Settings/BankSyncSection.tsx`; the status/runs/log queries poll
  every 2s only while a run is in flight, the log modal tracks a run by
  *timestamp* so the finish-rename doesn't orphan it, and
  `formatRunTimestamp` (utils/dateTime.ts) formats the local-time stamp —
  NOT `formatInstant`, which would shift it. The unconfigured state renders
  env-var setup copy that deliberately never mentions Home Assistant.
- **Schedule**: a once-a-minute tokio-interval loop (the backup-timer shape),
  two shapes auto-detected by `parse_schedule` (unit tested). Daily "HH:MM"
  fires when `now >= schedule && last_fired_date != today` — once per day
  plus catch-up-after-downtime (`schedule_due`). A cron expression
  (`server/src/cron.rs` — dependency-free vixie-style parser/matcher on
  bitmasks: lists/ranges/steps, dow 0|7=Sunday, the either-day dom/dow rule;
  unit tested) fires on exactly matching minutes, deduped by minute stamp,
  no catch-up — standard cron semantics. The only other DB touches in the
  module: SQLite `strftime(…, 'localtime')` as the local clock (keeps the
  crate date-crate-free) and the `bank_sync_last_scheduled_date` settings
  key (holds the date for daily, the minute stamp for cron — internal
  bookkeeping, the usual non-undoable carve-out). The frontend shows "Runs
  daily at HH:MM" or the cron string verbatim. Bank ToS caution still
  applies — don't schedule aggressive cadences.

## Frontend conventions

- Mantine components first, every time.
- **Folder layout.** Routes are React Router (`react-router` v7) and each page
  lives at `src/pages/<PageName>/index.tsx`. Components used by only one page
  sit next to that page (e.g. `src/pages/Transactions/TransactionsGrid.tsx`).
  Once something is shared:
  - **`src/components/`** — presentational/leaf-ish shared pieces (modals,
    form bodies, the sidebar nav). May call hooks and own local state, but
    they're meant to be dropped into more than one place.
  - **`src/containers/`** — chrome and layout that owns the page frame.
    `AppLayout.tsx` is the router root: AppShell + header + sidebar +
    `<Outlet />`.
  - The app shell renders `<Outlet />`; new pages go in `src/pages/<Name>/`
    and get wired into the route table in `src/App.tsx`.
- Per-page state that should survive reloads / be deep-linkable goes in URL
  search params via `useSearchParams` (e.g. `/transactions?account=3`), not
  lifted React state. Both the sidebar (`AccountsNav`) and the page read the
  same param.
- **The transactions grid is virtualized, with lightweight per-row state.**
  `TransactionsGrid.tsx` renders a `DataTable` (`src/containers/DataTable/`)
  with one `ExistingRow` per transaction plus a persistent `DraftRow`; sorting
  is client-side via `SortHeader`. Each row holds its six editable fields in a
  small local-state hook (`useTxRowForm`, Zod-validated via the schema in
  `src/pages/Transactions/schema.ts`) — **not** react-hook-form. RHF was dropped
  here because a `useForm` per row (plus per-row category queries) made the page
  unusably slow at a few hundred rows; it's still used for the modal forms. Rows
  are `React.memo`'d and the grid passes stable callbacks + shared category data
  so a single edit re-renders only the affected row.
- **Virtualization.** The body is windowed with `@tanstack/react-virtual`'s
  `useWindowVirtualizer` (the page/document is the only scroller, so there's
  still one scrollbar). Rows are a fixed height (`GRID_ROW_HEIGHT` in
  `gridConstants.ts`, wired to CSS via `--grid-row-height`; cells are
  single-line with ellipsis), so positions are `index * GRID_ROW_HEIGHT` with no
  per-row measurement. Off-screen rows collapse into `SpacerRow`s that preserve
  scroll height. The row holding focus is pinned into the rendered set
  (`editingTxId`) so editing then scrolling never unmounts the cell — which would
  otherwise blur it and trigger a save the user didn't ask for.
- **Cells are controlled.** Generic editors in
  `src/containers/DataTable/cells/` (`TextCell`, `DateCell`) take plain
  `value`/`onChange`; transaction-specific cells (`CategoryCell`, `AmountCells`)
  sit next to the page. `CategoryCell` is memoised and receives categories /
  groups / a create-callback as props (not via its own queries). Validation
  shows as a red cell outline + a hover icon (`CellError`), never inline text —
  inline messages would reflow the fixed-height rows.
- **Saving.** `ExistingRow` saves on blur — `commit` runs only when the row is
  dirty and valid, then the cache update re-syncs it; a `useEffect` re-syncs the
  form when the row's tx changes from outside. `DraftRow` submits on Enter
  (bound manually, since there's no `<form>` — a `<form>` can't live inside
  `<tbody>`) or its + button, calls the create mutation, then resets to empty
  and refocuses the date cell.
- Snake_case throughout the wire format and TS types — mirrors Rust's
  serialization. The typed `invoke` wrappers live in `src/api/` (one file
  per entity); the server's dispatch structs use `#[serde(rename_all =
  "camelCase")]`, so top-level arg keys are camelCase.
- **Data fetching uses TanStack Query.** Each entity file in `src/api/`
  exports both the api functions and the hooks that wrap them:
  `useEntity()` query + `useCreate/Update/DeleteEntity()` mutations. The
  shared `useApiMutation` helper (in `src/hooks/`) invalidates the whole
  cache on success by default — every backend write routes through
  `apply_in_tx` and can shift undo state or FK-cascade, so precise
  invalidation usually isn't worth it. A hot-path mutation can opt out by
  passing `{ onSuccess }`, which runs *instead of* the blanket invalidate and
  owns deciding what to update/refetch. `useUpdateTransaction` does this:
  editing a cell over a long ledger would otherwise refetch + re-render
  everything, so it patches just the edited row in place (`setQueriesData` on
  the flat transactions lists) and invalidates only what an edit actually
  affects (undo-status, balance grounding, per-account totals, and the
  server-paged lists, whose sort/paging can't be patched locally). Reach for
  this only when a mutation's effects are well understood; the blanket default
  stays correct for everything else. Components call mutations directly; there
  is no `onChanged` plumbing.
- **An empty array is not the same as "no data" — it's "no data *yet known*".**
  A query that's still loading *or that errored* also reads as `[]` (we default
  `data = []`). **Never say "not found" / "no X" / "none yet" for a state that is
  merely unknown, still loading, or failed — it's actively misleading** (a
  server being down read as "you have no transactions", which sent a real person
  down the wrong path). Branch in this exact order on every read with no
  mutation: **`isLoadingError` → `<ErrorScreen>`**, then **`isPending` →
  `<LoadingScreen>`**, then the genuine empty state, then the data. Only the
  *resolved-empty* case may show "no X yet". This matters most on deep links
  (e.g. `/transactions?account=3` before accounts load). Use **`isLoadingError`,
  not `isError`** — `isError` is also true when a *background* refetch fails with
  cached data still on screen, and that case must keep the data (+ toast), not
  swap it for the error panel. Render the `<ErrorScreen>` *instead of* the whole
  list/table, not tucked inside an otherwise-empty one.
- **Read-state UI primitives (use these, don't reinvent):**
  - **`<ErrorScreen error onRetry title>`** (`src/components/ErrorScreen.tsx`) —
    the ≥300px "Something went wrong" panel with the error text and a "Try
    again" button (wire it to the query's `refetch`). Shown *instead of* an
    empty state when a cold read fails.
  - **`<LoadingScreen>`** (`src/components/LoadingScreen.tsx`) — the centered
    cold-load spinner. Use it for the initial load (no cached data).
  - **`<GlobalFetchingBar>`** (mounted once in `main.tsx`) — a slim indeterminate
    top bar driven by `useIsFetching()`. It's the signal for a *background*
    refetch (data already on screen); don't swap content out for a
    `<LoadingScreen>` in that case, the bar covers it. Since every mutation
    invalidates the whole cache, this fires after essentially every write.
  - **Failed background refetch** (a query errors but still holds cached data):
    handled centrally by `QueryCache.onError` in `main.tsx` — it keeps the stale
    data on screen and shows an error toast. Give a query a friendly
    `meta: { errorMessage }` so the toast reads e.g. "Couldn't get the latest
    transactions". The cold-load case is skipped there (the page's `ErrorScreen`
    owns it), so there's no double-report.
- **Mutations (CTAs):** the triggering control shows an inline spinner
  (`loading={mutation.isPending}`), a failure raises an error toast
  (`showErrorNotification`), success either does nothing, shows a success toast,
  or navigates. The transactions grid is the deliberate exception: it auto-saves
  per row on blur, so a success is a **green row flash** (no toast — that'd be
  far too noisy), and a failed save **toasts and keeps the row flagged red**
  until a later save succeeds (see `ExistingRow.tsx`).

## Security rules (the repo is public — assume attackers read it)

- **No command takes a server filesystem path.** The browser is a remote
  client; local-folder backup/restore/file reads are CLI-only. Restore targets
  from Dropbox must pass `backup::is_snapshot_name`.
- **`set_setting` is allow-listed** (`settings::CLIENT_WRITABLE_KEYS`, values
  validated). Server bookkeeping keys (`backup_folder`, fingerprints, sync
  schedule) are never client-writable.
- **CSRF**: `/api/cmd/*` refuses any body that isn't `Content-Type:
  application/json`, and there is deliberately no CORS layer (so cross-site
  pages never get a preflight approval). Every response carries a CSP
  (`script-src 'self'`, `frame-ancestors 'none'`) plus nosniff/X-Frame-Options/
  Referrer-Policy (`security_headers` in `main.rs`) — no inline scripts.
- **Login**: the argon2 verify runs with the DB lock released
  (`login_lookup_impl` → `verify_login` → `create_session`); unknown usernames
  verify against a once-per-process dummy hash (equal timing).
  `server/src/login_throttle.rs` refuses (429, before any argon2) after 10
  failures per username or 50 overall in 15 minutes; failures are logged.
- **Unbounded user text under the DB lock needs a cap** (e.g. Levenshtein in
  pending matching compares ≤256-char prefixes).
- **CSV export** prefixes `'` to free-text cells starting with `= + - @` (not
  to Amount/Balance).
- Keep docs and comments deployment-neutral: describe the app, not a
  particular network setup.

## Backend conventions

- One module per entity under `crates/core/src/commands/`. Each has pure
  `*_impl(conn, …)` functions for testability; the thin wrappers that lock the
  connection live in the adapter (`server/src/dispatch.rs`; the CLI for a few).
- Validation lives in `commands/validate.rs` and is called from `create_impl`
  / `update_impl`. Returns `AppError::Invalid` which serializes to the
  frontend.
- Tests use `db::open_in_memory()` (gated `#[cfg(test)]`) so every test runs
  through the real migrations on a fresh in-memory DB.

## Common commands

```bash
zellij --layout web.kdl            # run the app (Axum :3847 + vite :1420)
pnpm dev                           # vite only (proxies /api to :3847)
pnpm server                        # cargo run -p outflow-server
pnpm test                          # vitest
pnpm lint                          # eslint
cargo test                         # Rust tests (whole workspace; in-memory SQLite)
scripts/release.sh patch           # bump the add-on version → CI publishes the image
```

## Things to avoid

- **Bypassing `apply_in_tx`** — see rule #1 above.
- **Adding partial-update semantics** to entity commands — `update_*`
  currently takes a full `*Fields` and overwrites everything. Keeps the
  inverse simple. If you really need a one-field patch, build it as a new
  `Op` variant.
- **Don't reach for an async runtime to do DB work.** `rusqlite` is sync and
  fine through the `Mutex` — don't add Tokio or make the core `*_impl` functions
  async just to touch the database. The `server` crate legitimately uses Tokio
  for the HTTP layer, but each command runs synchronously behind the `Mutex` on
  `spawn_blocking` (`dispatch::handle`), so the connection model is unchanged.
