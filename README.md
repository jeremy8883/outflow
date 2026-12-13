# Outflow

A self-hosted personal-finance app for tracking transactions, importing bank
statements, AI-assisted categorisation, and reports. Data lives in a single
SQLite file owned by the server.

It's a web app served by a small Axum HTTP server, used from the **browser** and
from **Android/iOS** WebView wrappers (with home-screen widgets). Typically run
as a **Home Assistant add-on**. The Rust core (`crates/core`) holds all the
logic.

This is a personal project, and is primarily vibe coded.

## Layout

Cargo workspace:

- `crates/core` — all application logic, no UI/HTTP dependency.
- `server` — the Axum adapter: `POST /api/cmd/{name}`, SSE at `/api/events`,
  session auth, Dropbox backups; serves the built frontend.
- `crates/cli` — a small `outflow` CLI (import, balances, backup).
- `src/` — the shared React frontend (`src/api/bridge.ts` → the server).
- `android/`, `ios/` — the WebView apps + home-screen widgets.
- `homeassistant/` — the Home Assistant add-on manifest, docs and entrypoint;
  `Dockerfile` (repo root) builds its image.
- `scripts/release.sh` — bump the add-on version and publish an image.

## Development

Prereqs: Node (`pnpm`), Rust toolchain, and [Zellij](https://zellij.dev/) for
the launcher below.

```bash
pnpm install

# Axum server (:3847) + Vite (:1420), then open http://localhost:1420
zellij --layout web.kdl
#   …or run the two yourself:
pnpm dev                       # vite, proxies /api -> :3847
pnpm server                    # cargo run -p outflow-server
```

**Testing from a phone on the same LAN**: Vite binds to all interfaces, so
point the Android app (or a mobile browser) at the `Network` URL Vite prints
(`http://<machine-ip>:1420`). The server must run with
`OUTFLOW_INSECURE_COOKIE=1` (the `web.kdl` launcher already sets it): the
session cookie is `Secure` by default, and on a plain-HTTP non-localhost
origin the browser silently drops it — login appears to work but every
request after it 401s. Don't set that var in production.

Auth is per-user accounts stored in the DB — a fresh DB (dev included) shows a
first-run setup screen that creates the owner. The Anthropic key + Dropbox creds live
in a `secrets.json` beside the DB (set them in Settings, or point
`$OUTFLOW_SECRETS_FILE` somewhere).

Quality gates:

```bash
pnpm test        # vitest (frontend)
pnpm lint        # eslint
cargo test       # Rust unit tests (whole workspace, in-memory SQLite)
```

## Self-hosting

### Home Assistant add-on

The image is prebuilt for arm64 and amd64 and published to
`ghcr.io/jeremy8883/outflow`. In your Home Assistant admin:

1. **Settings → Apps → App store → ⋮ → Repositories**, add
   `https://github.com/jeremy8883/outflow`.
2. Install **Outflow** and start it. It listens on host port **8099**.
3. Open the web UI straight away and create your account — the first visitor
   to a fresh install gets the first-run setup screen.

**`homeassistant/DOCS.md`** (also the add-on's Documentation tab) covers the
options, seeding an existing database, and the bank-sync script hook.

### Releasing

Every push to `master` runs the tests and builds the image
(`.github/workflows/image.yml`). Home Assistant installs `:<version>` from
`homeassistant/config.yaml`, so a release is a version bump:

```bash
scripts/release.sh patch       # or minor / major / an explicit x.y.z
```

### Configuration

Configuration (env): `OUTFLOW_DB`, `OUTFLOW_HOST`/`OUTFLOW_PORT`,
`OUTFLOW_SECRETS_FILE` (plus dev-only `OUTFLOW_INSECURE_COOKIE`, above). Login is per-user accounts in the DB (first-run setup
screen; manage users in Settings). The
Anthropic key and Dropbox credentials are entered in the app's Settings and
stored in the secrets file (never in the DB, so never in a backup).

## Android

`android/` is a WebView shell pointing at your server URL (entered on first run;
login persists via cookies). It also provides a home-screen **widget** of
configurable account-stat cards (pick account, period, and which of
inflow/outflow/total/name to show). Build with Android Studio or
`./gradlew assembleDebug`.

## App keyboard shortcuts

- **Cmd/Ctrl+Z** — undo
- **Cmd/Ctrl+Shift+Z** — redo
- **Click cell** — start editing (or **Enter** when a row is focused)
- **Tab / Shift+Tab** — commit and move to next/previous cell
- **Enter** — commit in place (on the draft row, also saves the new transaction)
- **Esc** — cancel current edit

## Not yet built

- Split transactions, paired transfers between accounts
