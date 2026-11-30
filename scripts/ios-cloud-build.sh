#!/bin/sh
# Builds the iPhone app with oxbot's cloud ("Start a family portal"), for a phone
# plugged into this Mac, and installs it on that phone when one is given:
#   scripts/ios-cloud-build.sh [<device id from `xcrun devicectl list devices`>]
# OXBOT_ACCOUNTS_URL: the accounts service (default production). The app id
# is the regular one (ai.laughtr.oxbot, the same as Android): it replaces the app on the phone.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
url="${OXBOT_ACCOUNTS_URL:-https://oxbot-accounts-1041415695754.northamerica-northeast2.run.app}"
file="$root/app/src-tauri/accounts-url"
# Xcode compiles the app without this shell's environment: build.rs reads
# the address from this file instead. Removed afterwards, even on failure.
printf '%s\n' "$url" > "$file"
trap 'rm -f "$file"' EXIT
# The app carries the screens built from ui-src (crates/oxbot/ui-dist): build
# them now, so the app never ships an old copy.
(cd "$root/crates/oxbot/ui-src" && npm run build)
cd "$root/app/src-tauri"
cargo tauri ios build --debug --export-method debugging --target aarch64
ipa="$root/app/src-tauri/gen/apple/build/arm64/oxbot.ipa"
if [ $# -gt 0 ]; then
  xcrun devicectl device install app --device "$1" "$ipa"
fi
