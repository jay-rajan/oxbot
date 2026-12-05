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
# OXBOT_IOS_PROFILE: sign with this provisioning profile (its name, e.g.
# "oxbot") instead of Xcode's automatic signing. Push needs a profile made
# for the app: the wildcard one Xcode falls back to without an account
# can't have it. Undone afterwards, like the test build's changes.
if [ -n "${OXBOT_IOS_PROFILE:-}" ]; then
  pbx="$apple/oxbot-desktop.xcodeproj/project.pbxproj"
  if [ ! -f "$kept/1" ]; then cp "$pbx" "$kept/1"; printf '%s' "$pbx" > "$kept/1.path"; fi
  sed -i '' "s/CODE_SIGN_IDENTITY = \"iPhone Developer\";/CODE_SIGN_IDENTITY = \"iPhone Developer\"; CODE_SIGN_STYLE = Manual; PROVISIONING_PROFILE_SPECIFIER = \"$OXBOT_IOS_PROFILE\";/" "$pbx"
fi
# Firebase's settings for push notifications (scripts/firebase.sh): the test
# app has its own (its own bundle id).
. "$root/scripts/firebase.sh"
if [ "${OXBOT_IOS_TEST:-}" = 1 ]; then
  firebase_copy "$apple/GoogleService-Info.plist" Test_GoogleService-Info.plist
else
  firebase_copy "$apple/GoogleService-Info.plist" GoogleService-Info.plist
fi
# The app carries the screens built from ui-src (crates/oxbot/ui-dist): build
# them now, so the app never ships an old copy.
(cd "$root/crates/oxbot/ui-src" && npm run build)
cd "$root/app/src-tauri"
# With a named profile, Tauri's own export (automatic signing) fails
# without an Xcode sign-in: the archive is what's wanted, exported below.
build() {
  if [ -n "$config" ]; then
    cargo tauri ios build --debug --export-method debugging --target aarch64 --config "$config"
  else
    cargo tauri ios build --debug --export-method debugging --target aarch64
  fi
}
ipa="$root/app/src-tauri/gen/apple/build/arm64/oxbot.ipa"
if [ -n "${OXBOT_IOS_PROFILE:-}" ]; then
  archive="$apple/build/oxbot-desktop_iOS.xcarchive"
  rm -rf "$archive"
  build || true
  [ -d "$archive" ] || { echo "no archive made: see the build output above" >&2; exit 1; }
  id=ai.laughtr.oxbot
  [ "${OXBOT_IOS_TEST:-}" = 1 ] && id=ai.laughtr.oxbot.test
  options="$kept/ExportOptions.plist"
  cat >"$options" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>method</key><string>debugging</string>
<key>signingStyle</key><string>manual</string>
<key>teamID</key><string>3P46AD5J2K</string>
<key>provisioningProfiles</key><dict><key>$id</key><string>$OXBOT_IOS_PROFILE</string></dict>
</dict></plist>
PLIST
  rm -rf "$kept/export"
  xcodebuild -exportArchive -archivePath "$archive" -exportPath "$kept/export" -exportOptionsPlist "$options"
  mkdir -p "$(dirname "$ipa")"
  cp "$kept/export/"*.ipa "$ipa"
else
  build
fi
if [ $# -gt 0 ]; then
  xcrun devicectl device install app --device "$1" "$ipa"
fi
