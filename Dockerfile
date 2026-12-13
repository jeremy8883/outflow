# syntax=docker/dockerfile:1
#
# Multi-arch image (linux/amd64 + linux/arm64) for the Outflow Home Assistant
# add-on. Built and published to ghcr.io by .github/workflows/image.yml — one
# native runner per arch, so nothing compiles under emulation (and nothing is
# built on the Home Assistant host). The frontend and backend are built in their
# own stages; only the binaries + dist land in the runtime image.
#
# The runtime base is Home Assistant's glibc Debian base (s6-overlay + bashio,
# which run.sh uses to read the add-on options), bookworm to match the
# rust:bookworm ABI. Its image names are per-arch, so pick by TARGETARCH.
ARG TARGETARCH
FROM ghcr.io/home-assistant/amd64-base-debian:bookworm AS runtime-amd64
FROM ghcr.io/home-assistant/aarch64-base-debian:bookworm AS runtime-arm64

# --- Frontend (Vite) -------------------------------------------------------
FROM node:20-bookworm-slim AS frontend
WORKDIR /build
RUN corepack enable
# Install deps first so this layer caches across source-only changes.
# pnpm-workspace.yaml must be here too: it holds the overrides, and a frozen
# install cross-checks them against the lockfile. pnpm 10+, not 9 — only 10
# reads config from pnpm-workspace.yaml.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
RUN corepack prepare pnpm@10 --activate && pnpm install --frozen-lockfile
COPY . .
RUN pnpm build   # -> /build/dist

# --- Backend (Axum server) -------------------------------------------------
FROM rust:1-bookworm AS backend
WORKDIR /build
RUN apt-get update \
  && apt-get install -y --no-install-recommends pkg-config \
  && rm -rf /var/lib/apt/lists/*
COPY . .
# The server plus the CLI (both pull in outflow-core).
# The CLI ships in the runtime image so bank-sync scripts can import with
# `outflow import --wet …` against the same $OUTFLOW_DB.
RUN cargo build --release -p outflow-server -p outflow-cli

# --- Runtime (HA add-on) ---------------------------------------------------
FROM runtime-${TARGETARCH}
# Bank-sync script support (~+700MB, the price of running scrapers in-box):
# Debian's chromium for Playwright-style scripts — deliberately NOT a
# Playwright-downloaded browser, which is version-locked to whatever
# `playwright` npm version the user's script installs and would drift; scripts
# point their launcher at /usr/bin/chromium instead. ca-certificates for the
# scripts' own HTTPS (the server itself doesn't need it: rustls uses bundled
# webpki roots); fonts so bank pages render sanely headless.
RUN apt-get update \
  && apt-get install -y --no-install-recommends chromium ca-certificates fonts-liberation \
  && rm -rf /var/lib/apt/lists/*
# Node for the sync scripts, copied from the frontend stage — same
# bookworm/glibc ABI, and no nodesource dance. The symlinks recreate npm/npx.
COPY --from=frontend /usr/local/bin/node /usr/local/bin/node
COPY --from=frontend /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -sf /usr/local/lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
  && ln -sf /usr/local/lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx
COPY --from=backend /build/target/release/outflow-server /usr/local/bin/outflow-server
COPY --from=backend /build/target/release/outflow /usr/local/bin/outflow
COPY --from=frontend /build/dist /app/dist
COPY homeassistant/run.sh /run.sh
RUN chmod +x /run.sh
EXPOSE 8099
CMD [ "/run.sh" ]
