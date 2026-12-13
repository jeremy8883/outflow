#!/usr/bin/env bash
#
# Release a new add-on version: bump `version` in homeassistant/config.yaml,
# commit, push master, and watch the "Build image" workflow publish
# ghcr.io/jeremy8883/outflow:<version>. Then update the add-on in Home
# Assistant (Settings → Apps → Outflow → Update).
#
# Usage:
#   scripts/release.sh 0.4.1       # explicit version
#   scripts/release.sh patch       # bump x.y.Z (also: minor, major)
#
# Needs a clean master and the GitHub CLI (`gh`) for watching the build.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
CONFIG=homeassistant/config.yaml

arg="${1:-}"
if [ -z "$arg" ]; then
  sed -n '3,11p' "$0"
  exit 1
fi

if [ "$(git rev-parse --abbrev-ref HEAD)" != "master" ]; then
  echo "error: release from master" >&2
  exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
  echo "error: working tree isn't clean" >&2
  exit 1
fi

current="$(sed -nE 's/^version: *"?([^"]+)"?.*/\1/p' "$CONFIG")"
IFS=. read -r major minor patch <<<"$current"
case "$arg" in
  major) next="$((major + 1)).0.0" ;;
  minor) next="${major}.$((minor + 1)).0" ;;
  patch) next="${major}.${minor}.$((patch + 1))" ;;
  *)
    [[ "$arg" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "error: not a version: $arg" >&2; exit 1; }
    next="$arg"
    ;;
esac

echo "==> ${current} -> ${next}"
sed -i.bak -E "s/^version: *\"?[^\"]+\"?/version: \"${next}\"/" "$CONFIG" && rm -f "$CONFIG.bak"
git commit -q -m "Release ${next}" -- "$CONFIG"
git push -q origin master

echo "==> Watching the image build (Ctrl+C stops watching, not the build)"
sleep 5
run_id="$(gh run list --workflow image.yml --branch master --limit 1 --json databaseId --jq '.[0].databaseId')"
gh run watch "$run_id" --exit-status
echo "==> Published ghcr.io/jeremy8883/outflow:${next} — update the add-on in Home Assistant."
