#!/bin/sh
# Builds Oxbot Family for the App Store (ai.laughtr.oxbot, production
# accounts), signed for App Store Connect, ready to upload for TestFlight:
#   scripts/ios-store-build.sh <build number> [<version>]
# The build number must be higher than every upload before it (App Store
# Connect refuses a repeat); the version defaults to the workspace's
# (Cargo.toml). Signing is automatic with the team in tauri.ios.conf.json:
# Xcode makes the Apple Distribution certificate and the App Store profile
# the first time (it must be signed in to the team's Apple account:
# Xcode → Settings → Accounts).
# Output: target/store/oxbot-family-ios-<version>-<build>.ipa
# Upload: scripts/ios-store-upload.sh <that .ipa>, or drag it into Apple's
# Transporter app.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
build=${1:-}
case "$build" in ''|*[!0-9]*) echo "usage: ios-store-build.sh <build number> [<version>]" >&2; exit 2 ;; esac
version=${2:-$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)}
url="${OXBOT_ACCOUNTS_URL:-https://oxbot-accounts-1041415695754.northamerica-northeast2.run.app}"
file="$root/app/src-tauri/accounts-url"
# Xcode compiles without this shell's environment: build.rs reads the
# accounts address from this file. Removed afterwards, even on failure.
printf '%s\n' "$url" > "$file"
# The build writes its number into the generated Info.plist: put it back,
# so the project stays as committed.
plist="$root/app/src-tauri/gen/apple/oxbot-desktop_iOS/Info.plist"
kept=$(mktemp)
cp "$plist" "$kept"
trap 'rm -f "$file"; cp "$kept" "$plist"; rm -f "$kept"' EXIT
# The app carries the screens built from ui-src: never an old copy.
(cd "$root/crates/oxbot/ui-src" && npm run build)
cd "$root/app/src-tauri"
cargo tauri ios build --export-method app-store-connect --target aarch64 \
  --build-number "$build" --config "{\"version\":\"$version\"}"
mkdir -p "$root/target/store"
out="$root/target/store/oxbot-family-ios-$version-$build.ipa"
cp "$root/app/src-tauri/gen/apple/build/arm64/oxbot.ipa" "$out"
echo "$out"
