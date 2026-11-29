#!/usr/bin/env bash
# Builds an installed FlagForge AI that serves this checkout through Vite.
# The running app is not stopped; after replacement, one normal restart moves
# it to the new binary. App support data and Keychain records are untouched.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUILT_APP="$ROOT/src-tauri/target/debug/bundle/macos/FlagForge AI.app"
DEV_BINARY="$ROOT/src-tauri/target/debug/proofstack"
INSTALLED_APP="/Applications/FlagForge AI.app"
STAGING_OLD="/Applications/.proofstack-before-live-dev-$$.app"
USER_HOME_DIR="$(dscl . -read "/Users/$(id -un)" NFSHomeDirectory | awk '{print $2}')"
STAMP="$(date +%Y%m%d-%H%M%S)"
TRASHED_APP="$USER_HOME_DIR/.Trash/proofstack-before-live-dev-$STAMP.app"
LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"

cd "$ROOT"
PROOFSTACK_NODE_BINARY="$(command -v node)"
if [[ ! -x "$PROOFSTACK_NODE_BINARY" ]]; then
  echo "error: Node is required to install FlagForge AI live development" >&2
  exit 1
fi
export PROOFSTACK_NODE_BINARY

# First produce the complete, correctly structured macOS bundle. Tauri's build
# command enables its embedded-asset protocol, so replace only the executable
# with a normal development binary afterwards; that binary treats `devUrl` as
# its trusted application origin and keeps every Tauri IPC API available.
# Sign only after that replacement. This local debug bundle does not need an
# Apple timestamp request; release and distribution signing are unchanged.
npm run tauri -- build --debug --bundles app --features live-dev --no-sign \
  --config '{"bundle":{"createUpdaterArtifacts":false}}'
cargo build --manifest-path src-tauri/Cargo.toml --bin proofstack --features live-dev

if [[ ! -d "$BUILT_APP" ]]; then
  echo "error: live development bundle was not produced at $BUILT_APP" >&2
  exit 1
fi

if [[ ! -x "$DEV_BINARY" ]]; then
  echo "error: development binary was not produced at $DEV_BINARY" >&2
  exit 1
fi

cp "$DEV_BINARY" "$BUILT_APP/Contents/MacOS/proofstack"
SIGNING_IDENTITY="${PROOFSTACK_MACOS_SIGNING_IDENTITY:-Developer ID Application: MADHURI ANNABHEEMOJU (C5L6LJRBL7)}"
codesign --force --deep --options runtime --timestamp=none \
  --entitlements "$ROOT/src-tauri/Entitlements.live-dev.plist" \
  --sign "$SIGNING_IDENTITY" "$BUILT_APP"
codesign --verify --deep --strict "$BUILT_APP"

if [[ -e "$STAGING_OLD" || -e "$TRASHED_APP" ]]; then
  echo "error: a backup destination already exists; no app was replaced" >&2
  exit 1
fi

restore_previous_app() {
  if [[ -d "$STAGING_OLD" && ! -e "$INSTALLED_APP" ]]; then
    mv "$STAGING_OLD" "$INSTALLED_APP"
  fi
}
trap restore_previous_app EXIT

if [[ -d "$INSTALLED_APP" ]]; then
  mv "$INSTALLED_APP" "$STAGING_OLD"
fi

if ! ditto "$BUILT_APP" "$INSTALLED_APP"; then
  echo "error: the live development app could not be copied" >&2
  exit 1
fi

codesign --verify --deep --strict "$INSTALLED_APP"

if [[ -d "$STAGING_OLD" ]]; then
  mv "$STAGING_OLD" "$TRASHED_APP"
  "$LSREGISTER" -u "$TRASHED_APP" >/dev/null 2>&1 || true
  echo "previous app moved to $TRASHED_APP"
fi

"$LSREGISTER" -f "$INSTALLED_APP"

trap - EXIT

echo "installed live development app at $INSTALLED_APP"
echo "restart FlagForge AI once; frontend edits will then hot-reload automatically"
