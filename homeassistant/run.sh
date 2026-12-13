#!/usr/bin/with-contenv bashio
# Add-on entrypoint: translate the HA add-on options (/data/options.json) into
# the env vars the server reads, then exec it. The DB lives in /data so it
# persists across rebuilds/restarts.
set -e

export OUTFLOW_HOST="0.0.0.0"
export OUTFLOW_PORT="8099"
export OUTFLOW_DIST="/app/dist"
export OUTFLOW_DB="/data/outflow.db"
# Secrets (Anthropic key + Dropbox creds) live in a file beside the DB, set from
# the Settings UI — kept out of the DB so they're never in a backup snapshot.
export OUTFLOW_SECRETS_FILE="/data/secrets.json"

# One-time seed: if there's no DB yet but a seed file was dropped in /share,
# import it. Never clobbers an existing /data/outflow.db.
if [ ! -f /data/outflow.db ] && bashio::fs.file_exists '/share/outflow-seed.db'; then
  bashio::log.info "Seeding /data/outflow.db from /share/outflow-seed.db"
  cp /share/outflow-seed.db /data/outflow.db
fi

# Auth needs no options: login is user accounts stored in the DB. A fresh DB
# shows a first-run setup screen in the browser (the old shared access_token /
# OUTFLOW_TOKEN is gone).

# Verbose per-request API logging (add-on Configuration tab). Errors and auth
# failures land in the add-on log even when this is off.
if bashio::config.true 'debug_logging'; then
  export OUTFLOW_DEBUG=1
  bashio::log.info "Debug request logging enabled"
fi

# Session-cookie Secure attribute: always (default) / auto (Secure iff the
# request came via https, per X-Forwarded-Proto — lets plain-http LAN and an
# https reverse proxy coexist) / never (plain-http only; token unprotected in
# transit). See the config.yaml comment.
if bashio::config.has_value 'cookie_secure'; then
  export OUTFLOW_COOKIE_SECURE="$(bashio::config 'cookie_secure')"
  if [ "${OUTFLOW_COOKIE_SECURE}" != "always" ]; then
    bashio::log.warning "Session cookie Secure mode: ${OUTFLOW_COOKIE_SECURE} — plain-http logins allowed"
  fi
fi

# Bank sync: a user-supplied script (in this add-on's /config folder — the
# add-on's folder under the `addon_configs` share) that the server runs on the daily
# sync_schedule and on the app's Settings → Bank sync "Run now" button.
# The script's credentials come from `sync_env`, exported here so the spawned
# script inherits them — they never touch the DB, the app's secrets file, or
# the web UI. The values also sit in this process's environment; that's the
# same trust domain as the script itself.
if bashio::config.has_value 'sync_script'; then
  export OUTFLOW_SYNC_SCRIPT="$(bashio::config 'sync_script')"
  bashio::log.info "Bank sync script: ${OUTFLOW_SYNC_SCRIPT}"
  if bashio::config.has_value 'sync_schedule'; then
    export OUTFLOW_SYNC_SCHEDULE="$(bashio::config 'sync_schedule')"
    bashio::log.info "Bank sync daily at: ${OUTFLOW_SYNC_SCHEDULE}"
  fi
  for i in $(bashio::config 'sync_env|keys'); do
    name="$(bashio::config "sync_env[${i}].name")"
    export "${name}=$(bashio::config "sync_env[${i}].value")"
    bashio::log.info "Bank sync env: ${name} (set)"
  done
fi

bashio::log.info "Starting Outflow server on :${OUTFLOW_PORT}"
exec outflow-server
