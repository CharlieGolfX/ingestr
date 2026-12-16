#!/bin/sh
# Build a signed (and, with Apple ID details, notarized) Ingestr.app + .dmg for macOS.
# Nothing secret is stored in the repository: everything comes from the environment.
#
#   APPLE_SIGNING_IDENTITY  "Developer ID Application: Your Name (TEAMID)"  (required)
#   APPLE_ID, APPLE_PASSWORD (app-specific password), APPLE_TEAM_ID       (notarization)
#   TAURI_SIGNING_PRIVATE_KEY[_PASSWORD]                                   (updates; adds --features updater)
#
# Usage: scripts/release-mac.sh [universal]
set -eu
cd "$(dirname "$0")/.."

if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
  echo "APPLE_SIGNING_IDENTITY is not set. Installed signing identities:" >&2
  security find-identity -v -p codesigning >&2 || true
  exit 1
fi
if [ -z "${APPLE_ID:-}" ] || [ -z "${APPLE_PASSWORD:-}" ] || [ -z "${APPLE_TEAM_ID:-}" ]; then
  echo "note: APPLE_ID / APPLE_PASSWORD / APPLE_TEAM_ID not all set: the app is signed but NOT notarized." >&2
fi

set -- ${1:-}
args="--bundles app,dmg"
if [ "${1:-}" = "universal" ]; then
  args="$args --target universal-apple-darwin"
fi
if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  if grep -q REPLACE_ME src-tauri/tauri.updater.conf.json; then
    echo "TAURI_SIGNING_PRIVATE_KEY is set but src-tauri/tauri.updater.conf.json still has REPLACE_ME values." >&2
    exit 1
  fi
  args="$args --features updater --config src-tauri/tauri.updater.conf.json"
fi

npm ci
npm test
(cd src-tauri && cargo test --release)
# shellcheck disable=SC2086
npm run tauri build -- $args
echo
echo "Built:"
find src-tauri/target -maxdepth 6 -path '*/bundle/*' \( -name '*.dmg' -o -name '*.app' -o -name '*.tar.gz' -o -name '*.sig' \) -print
