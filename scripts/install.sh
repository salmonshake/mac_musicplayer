#!/usr/bin/env bash
# Installs the Maplay.app built by scripts/bundle.sh into /Applications.
# Run again to update (quit Maplay first). Your library, playlists and
# settings in ~/Library/Application Support/Maplay/ are not touched.
#
#   scripts/install.sh             # install or update
#   scripts/install.sh --remove    # remove the app (your data stays)
set -euo pipefail
cd "$(dirname "$0")/.."

APP="${CARGO_TARGET_DIR:-target}/dist/Maplay.app"
DEST="/Applications/Maplay.app"

if pgrep -xq maplay; then
  echo "Maplay is running; quit it first" >&2
  exit 1
fi

if [ "${1:-}" = "--remove" ]; then
  rm -rf "$DEST"
  echo "removed $DEST (your data stays in ~/Library/Application Support/Maplay/)"
  exit 0
fi

[ -d "$APP" ] || { echo "build it first: scripts/bundle.sh" >&2; exit 1; }
rm -rf "$DEST"
cp -R "$APP" "$DEST"
echo "installed $DEST"
