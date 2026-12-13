# Outflow — Home Assistant add-on

Runs the Outflow server (web UI + API) on your Home Assistant box, so you and
your household can use it from any browser or the mobile app. Full docs:
https://github.com/jeremy8883/outflow

The image is prebuilt for arm64 and amd64 and pulled from
`ghcr.io/jeremy8883/outflow`; nothing is compiled on your Home Assistant host.

## What it does

- Serves the web UI + `/api` on port **8099** (change the host port in this
  add-on's **Network** section).
- Stores the database at **`/data/outflow.db`**, included in Home Assistant
  backups.
- Credentials saved in the Outflow app's Settings (the Anthropic key and
  Dropbox credentials) are stored in `/data/secrets.json`, never in the
  database.
- Runs your **bank-sync script** (below) on demand and on a schedule — the
  image ships Node, Chromium and the `outflow` CLI for it.

## Install

1. **Settings → Apps → App store → ⋮ → Repositories**, add
   `https://github.com/jeremy8883/outflow`.
2. Install **Outflow** and start it.
3. **Straight away**, open the web UI (`http://<your-ha-host>:8099`) and create
   your account: the first visitor to a fresh install gets the first-run setup
   screen. Add the rest of your household from Settings → Users.

Updates arrive like any other add-on update.

## Seeding an existing ledger

To start from an existing Outflow database instead of an empty one, copy it to
**`/share/outflow-seed.db`** (e.g. via the Samba add-on's `share` folder)
*before the first start*. On start, if (and only if) `/data/outflow.db`
doesn't exist yet, the add-on copies the seed into place. An existing database
is never overwritten. Delete the seed file afterwards.

## Options

- `debug_logging` — log every API request (command, args, timing). Errors and
  auth failures are logged even when this is off.
- `sync_script` / `sync_schedule` / `sync_env` — the bank-sync hook, see the
  **Bank sync** section below.

## Bank sync (bring your own script)

Outflow is deliberately bank-agnostic: it doesn't know how to talk to any
bank. Instead, **you supply a script** (e.g. a Playwright scraper) and this
add-on runs it:

- **Configure** it on the add-on's **Configuration** tab (`sync_script`,
  `sync_schedule`, `sync_env`).
- **Trigger** it manually from the app: **Settings → Bank sync → Run now**.
- **Watch** it in the same Settings section — every run keeps its own log
  for 14 days (stored in `/data/sync-logs`), and clicking a run shows it.
  The add-on's **Log** tab still streams the output live, prefixed `sync|`.

The script scrapes/downloads statements however it likes and imports them
with the bundled `outflow` CLI; refresh the app afterwards and the new
transactions are just there. While `sync_script` is unset, the feature is off.

### What the image provides

- **Node** (`node`, `npm`, `npx`) — same major version the frontend builds
  with.
- **Chromium** at `/usr/bin/chromium` — point Playwright-style scripts here
  (e.g. a `browserExecutable` config) instead of letting Playwright download
  its own browser, which is version-locked to the npm package and won't be
  cached.
- **The `outflow` CLI** on `PATH`, with `$OUTFLOW_DB` already pointing at the
  live database — `outflow import <file> --account <NAME|ID> --wet` is the
  whole import story (content-hash dedup makes re-imports of overlapping
  statements a no-op; add `--pending` for pending-statement files).

### The script contract

- `sync_script` names a file inside the add-on's own config folder, which is
  mounted at **`/config`** in the container.
- It's executed with `sh` (so a lost exec bit — common after a Samba copy —
  doesn't matter), with the **working directory set to the script's folder**.
- Its environment is the add-on's `sync_env` entries plus the server's own
  (including `$OUTFLOW_DB`).
- **Exit 0 = success**; anything else is logged as a failed sync.
- stdout+stderr stream to the add-on **Log** tab (prefixed `sync|`). A run is
  killed after 30 minutes.

### Setup, step by step

1. **Copy your script folder in.** Install the **Samba** add-on (or use the
   SSH add-on) and copy your project to the `addon_configs` share, under this
   add-on's folder — e.g.
   `\\<ha-host>\addon_configs\<id>_outflow\sync\` (the `<id>` prefix is
   Home Assistant's id for this repository). That folder appears in
   the container as `/config/sync/`. (Unlike `/share`, other add-ons can't
   mount this folder — that's why the script and its credentials live here.)
2. **Write the entry script** — e.g. `/config/sync/run.sh`:

   ```sh
   #!/bin/sh
   set -e
   # cwd is already this folder. First run installs deps (node_modules
   # persists here, so later runs skip the download).
   npm ci --no-audit --no-fund
   npm start                     # your exporter: scrape → CSVs in output/
   for f in output/*/*.csv; do
     outflow import "$f" --account "$(basename "$f" .csv)" --wet
   done
   ```

   Match the account names/ids to your Outflow accounts (`outflow accounts`
   lists them, or check the sidebar).
3. **Configure the add-on** (Settings → Apps → Outflow → Configuration):

   ```yaml
   sync_script: /config/sync/run.sh
   sync_schedule: "02:30"
   sync_env:
     - name: MYBANK_USERNAME
       value: "…"
     - name: MYBANK_PASSWORD
       value: "…"
   ```

   Whatever env vars your script reads go in `sync_env` — the values are
   masked in the UI, stored in the Supervisor's per-add-on options (not in
   Outflow's DB, secrets file, or anywhere the web login can read), and
   exported to the script by `run.sh`. `sync_schedule` is either a daily run
   time (`"02:30"` — 24h, the box's local time) or a 5-field cron expression
   (`"30 5 * * 1-5"` for 5:30 am on weekdays); leave it empty for
   manual-only. Saving restarts the add-on.
4. **Test it** from the app: open **Settings → Bank sync** and hit
   **Run now**. The run appears in the list (Running → OK/Failed) and
   clicking it shows the log; the add-on's **Log** tab streams the same
   output live as `sync|` lines.

Notes on the schedule: the daily `HH:MM` form fires once per day, with
catch-up — if the box was off (or the add-on restarting) at that moment, the
run happens as soon as the server is next up. The cron form is standard
cron: it fires only on minutes that match the expression, with no catch-up.
A `sync_schedule` the server can't parse disables scheduled runs and logs a
warning at startup (check the Log tab).

### Playwright/Chromium notes

- Launch the **installed** browser: set your script's executable path to
  `/usr/bin/chromium`.
- The container runs as root, so Chromium needs its sandbox off and container
  shared-memory workarounds — launch with `--no-sandbox
  --disable-dev-shm-usage` (or Playwright's `chromiumSandbox: false` plus the
  latter as an arg).
- Keep any persistent browser profile **inside your `/config/sync/` folder**
  so it survives restarts and rebuilds.
- It's **headless-only** in here: a bank that throws a 2FA/challenge screen
  can't be answered in the container. Keep a way to run your scraper headful
  on a desktop for that case.
- Be a good citizen: automated bank access is usually against the bank's ToS
  and carries a lockout risk. Once a day plus the occasional button press is
  the intended cadence — don't schedule it aggressively.

### Security notes

- HA backups include add-on options — so with credentials in `sync_env`,
  **turn on password-protected backups** (HA Settings → System → Backups).
- The manual trigger is the app's `run_sync` command, behind the normal
  session login like every other command — the script's credentials stay in
  the Supervisor's options and are never readable through the app.
- **Never print credentials from your script.** Run logs are shown to every
  signed-in user in Settings → Bank sync, so anything the script echoes
  (including a debug dump of its environment) ends up there.
