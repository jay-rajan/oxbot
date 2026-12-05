#!/bin/sh
# Builds Oxbot Family for the App Store (ai.laughtr.oxbot, production
# accounts), signed for App Store Connect, and with "upload" sends it to
# TestFlight:
#   scripts/ios-store-build.sh <build number> [<version>] [upload]
# The build number must be higher than every upload before it (App Store
# Connect refuses a repeat); the version defaults to the phone app's
# (app/src-tauri/tauri.ios.conf.json).
# Signing and upload use the App Store Connect API key (Admin): Xcode makes
# the Apple Distribution certificate and the App Store profile with it the
# first time; no Xcode sign-in needed. The key: OXBOT_ASC_KEY_ID (default
# 56PLH86BWL), OXBOT_ASC_ISSUER, and the file
# ~/Documents/Oxbot/AuthKey_<key id>.p8 (downloadable from Apple only once).
# Output: target/store/oxbot-family-ios-<version>-<build>.ipa
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
build=${1:-}
case "$build" in ''|*[!0-9]*) echo "usage: ios-store-build.sh <build number> [<version>] [upload]" >&2; exit 2 ;; esac
version=${2:-$(sed -n 's/^  "version": "\(.*\)"/\1/p' "$root/app/src-tauri/tauri.ios.conf.json")}
[ "$version" = upload ] && { version=$(sed -n 's/^  "version": "\(.*\)"/\1/p' "$root/app/src-tauri/tauri.ios.conf.json"); set -- "$1" "$version" upload; }
key_id=${OXBOT_ASC_KEY_ID:-56PLH86BWL}
issuer=${OXBOT_ASC_ISSUER:-e3ea04f6-253a-4aed-a064-5f3b9ff29bbe}
key="$HOME/Documents/Oxbot/AuthKey_$key_id.p8"
[ -f "$key" ] || { echo "no App Store Connect API key at $key" >&2; exit 1; }
url="${OXBOT_ACCOUNTS_URL:-https://oxbot-accounts-1041415695754.northamerica-northeast2.run.app}"
file="$root/app/src-tauri/accounts-url"
apple="$root/app/src-tauri/gen/apple"
# Xcode compiles without this shell's environment: build.rs reads the
# accounts address from this file. The build also writes its number into
# the generated Info.plist and ExportOptions.plist: all put back afterwards,
# so the project stays as committed.
printf '%s\n' "$url" > "$file"
kept=$(mktemp -d)
cp "$apple/oxbot-desktop_iOS/Info.plist" "$kept/Info.plist"
cp "$apple/ExportOptions.plist" "$kept/ExportOptions.plist"
cp "$apple/oxbot-desktop.xcodeproj/project.pbxproj" "$kept/project.pbxproj"
put_back() {
  rm -f "$file"
  cp "$kept/Info.plist" "$apple/oxbot-desktop_iOS/Info.plist"
  cp "$kept/ExportOptions.plist" "$apple/ExportOptions.plist"
  cp "$kept/project.pbxproj" "$apple/oxbot-desktop.xcodeproj/project.pbxproj"
  rm -rf "$kept"
}
trap put_back EXIT
# Firebase's settings for push notifications (scripts/firebase.sh): part of
# the released app, so no build without them.
. "$root/scripts/firebase.sh"
OXBOT_FIREBASE_REQUIRED=1 firebase_copy "$apple/GoogleService-Info.plist" GoogleService-Info.plist
# The app carries the screens built from ui-src: never an old copy.
(cd "$root/crates/oxbot/ui-src" && npm run build)
# The build signs with a development profile that has push notifications
# (the app has them since Dec 3, 2026). Xcode's automatic signing can make
# one only while an Apple account is signed in to Xcode; so, by default,
# sign by hand with the profile named "$OXBOT_IOS_PROFILE" (default "oxbot",
# made on developer.apple.com, installed in
# ~/Library/MobileDevice/Provisioning Profiles). The export below re-signs
# for the App Store with the API key. OXBOT_IOS_PROFILE= (empty) keeps
# automatic signing.
profile=${OXBOT_IOS_PROFILE-oxbot}
if [ -n "$profile" ]; then
  sed -i '' "s|CODE_SIGN_IDENTITY = \"iPhone Developer\";|CODE_SIGN_IDENTITY = \"Apple Development\"; CODE_SIGN_STYLE = Manual; PROVISIONING_PROFILE_SPECIFIER = \"$profile\";|" \
    "$apple/oxbot-desktop.xcodeproj/project.pbxproj"
fi
archive="$apple/build/oxbot-desktop_iOS.xcarchive"
rm -rf "$archive"
# Tauri builds and archives; its own export needs an Xcode sign-in, so it
# may fail at that last step: the archive is what's wanted.
(cd "$root/app/src-tauri" && cargo tauri ios build --export-method app-store-connect --target aarch64 \
  --build-number "$build" --config "{\"version\":\"$version\"}") || true
[ -d "$archive" ] || { echo "no archive made: see the build output above" >&2; exit 1; }
options=$(mktemp -d)/ExportOptions.plist
cat > "$options" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>method</key><string>app-store-connect</string>
  <key>teamID</key><string>3P46AD5J2K</string>
  <key>signingStyle</key><string>automatic</string>
  <key>destination</key><string>export</string>
</dict>
</plist>
PLIST
exported=$(mktemp -d)
xcodebuild -exportArchive -archivePath "$archive" -exportPath "$exported" -exportOptionsPlist "$options" \
  -allowProvisioningUpdates -authenticationKeyPath "$key" -authenticationKeyID "$key_id" \
  -authenticationKeyIssuerID "$issuer"
mkdir -p "$root/target/store"
out="$root/target/store/oxbot-family-ios-$version-$build.ipa"
cp "$(ls "$exported"/*.ipa | head -1)" "$out"
echo "$out"
if [ "${3:-}" = upload ]; then
  # altool finds the key in ~/.appstoreconnect/private_keys (or ./private_keys).
  mkdir -p "$HOME/.appstoreconnect/private_keys"
  ln -sf "$key" "$HOME/.appstoreconnect/private_keys/AuthKey_$key_id.p8"
  xcrun altool --upload-app -f "$out" -t ios --apiKey "$key_id" --apiIssuer "$issuer"
fi
