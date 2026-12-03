#!/bin/sh
# Builds the iPhone app with oxbot's cloud ("Start a family portal"), for a phone
# plugged into this Mac, and installs it on that phone when one is given:
#   scripts/ios-cloud-build.sh [<device id from `xcrun devicectl list devices`>]
# OXBOT_ACCOUNTS_URL: the accounts service (default production). The app id
# is the regular one (ai.laughtr.oxbot, the same as Android): it replaces the app on the phone.
# OXBOT_IOS_TEST=1 (scripts/ios-test-build.sh): "oxbot test" instead
# (ai.laughtr.oxbot.test, the amber icon), which installs next to it.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
url="${OXBOT_ACCOUNTS_URL:-https://oxbot-accounts-1041415695754.northamerica-northeast2.run.app}"
file="$root/app/src-tauri/accounts-url"
# Xcode compiles the app without this shell's environment: build.rs reads
# the address from this file instead. Removed afterwards, even on failure.
printf '%s\n' "$url" > "$file"
apple="$root/app/src-tauri/gen/apple"
kept=$(mktemp -d)
put_back() {
  rm -f "$file"
  # The test build's changes, undone (the project stays the real app's).
  for n in 1 2 3 4; do
    [ -f "$kept/$n" ] && cp "$kept/$n" "$(cat "$kept/$n.path")"
  done
  rm -rf "$kept"
}
trap put_back EXIT
config=""
if [ "${OXBOT_IOS_TEST:-}" = 1 ]; then
  n=0
  for f in "$apple/oxbot-desktop.xcodeproj/project.pbxproj" "$apple/project.yml" "$apple/oxbot-desktop_iOS/Info.plist" "$root/app/src-tauri/Info.ios.plist"; do
    n=$((n + 1)); cp "$f" "$kept/$n"; printf '%s' "$f" > "$kept/$n.path"
  done
  sed -i '' -e 's/PRODUCT_BUNDLE_IDENTIFIER = ai.laughtr.oxbot;/PRODUCT_BUNDLE_IDENTIFIER = ai.laughtr.oxbot.test;/' \
    -e 's/ASSETCATALOG_COMPILER_APPICON_NAME = AppIcon;/ASSETCATALOG_COMPILER_APPICON_NAME = AppIconTest;/' "$apple/oxbot-desktop.xcodeproj/project.pbxproj"
  sed -i '' 's/PRODUCT_BUNDLE_IDENTIFIER: ai.laughtr.oxbot$/PRODUCT_BUNDLE_IDENTIFIER: ai.laughtr.oxbot.test/' "$apple/project.yml"
  for plist in "$apple/oxbot-desktop_iOS/Info.plist" "$root/app/src-tauri/Info.ios.plist"; do
    sed -i '' 's|<string>Oxbot Family</string>|<string>oxbot test</string>|' "$plist"
  done
  config='{"identifier":"ai.laughtr.oxbot.test"}'
fi
# The app carries the screens built from ui-src (crates/oxbot/ui-dist): build
# them now, so the app never ships an old copy.
(cd "$root/crates/oxbot/ui-src" && npm run build)
cd "$root/app/src-tauri"
if [ -n "$config" ]; then
  cargo tauri ios build --debug --export-method debugging --target aarch64 --config "$config"
else
  cargo tauri ios build --debug --export-method debugging --target aarch64
fi
ipa="$root/app/src-tauri/gen/apple/build/arm64/oxbot.ipa"
if [ $# -gt 0 ]; then
  xcrun devicectl device install app --device "$1" "$ipa"
fi
