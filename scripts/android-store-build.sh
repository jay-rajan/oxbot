#!/bin/sh
# Builds Oxbot Family for Google Play (ai.laughtr.oxbot, production
# accounts): a release App Bundle for 64-bit phones (OXBOT_ANDROID_TARGETS,
# default aarch64; add armv7 for old 32-bit phones), signed
# with the upload key, ready to upload in Play Console (Play App Signing
# re-signs it for phones):
#   scripts/android-store-build.sh <version code> [<version name>]
# The version code must be higher than every upload before it; the name
# defaults to the phone app's (app/src-tauri/tauri.android.conf.json).
# The upload key: OXBOT_ANDROID_KEYSTORE (default ~/Documents/Oxbot/android.jks,
# alias "oxbot"), its password in the Keychain as "oxbot android key"
# (macOS asks to allow it; never printed).
# Output: target/store/oxbot-family-android-<name>-<code>.aab
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
code=${1:-}
case "$code" in ''|*[!0-9]*) echo "usage: android-store-build.sh <version code> [<version name>]" >&2; exit 2 ;; esac
name=${2:-$(sed -n 's/^  "version": "\(.*\)"/\1/p' "$root/app/src-tauri/tauri.android.conf.json")}
keystore=${OXBOT_ANDROID_KEYSTORE:-$HOME/Documents/Oxbot/android.jks}
[ -f "$keystore" ] || { echo "no upload key at $keystore" >&2; exit 1; }
OXBOT_ANDROID_PASS=$(security find-generic-password -s "oxbot android key" -w) ||
  { echo "no \"oxbot android key\" password in the Keychain" >&2; exit 1; }
export OXBOT_ANDROID_PASS
export OXBOT_ACCOUNTS_URL="${OXBOT_ACCOUNTS_URL:-https://oxbot-accounts-1041415695754.northamerica-northeast2.run.app}"
. "$root/scripts/android-env.sh"
# Push notifications are part of the released app: no build without them.
OXBOT_FIREBASE_REQUIRED=1 "$root/scripts/android-apply.sh"
# The app carries the screens built from ui-src: never an old copy.
(cd "$root/crates/oxbot/ui-src" && npm run build)
cd "$root/app/src-tauri"
# shellcheck disable=SC2086 # the targets are words
cargo tauri android build --aab --target ${OXBOT_ANDROID_TARGETS:-aarch64} \
  --config "{\"version\":\"$name\",\"bundle\":{\"android\":{\"versionCode\":$code}}}"
aab=$(ls -t "$root"/app/src-tauri/gen/android/app/build/outputs/bundle/universalRelease/*.aab | head -1)
mkdir -p "$root/target/store"
out="$root/target/store/oxbot-family-android-$name-$code.aab"
cp "$aab" "$out"
jarsigner -keystore "$keystore" -storepass:env OXBOT_ANDROID_PASS -sigalg SHA256withRSA -digestalg SHA-256 "$out" oxbot >/dev/null
jarsigner -verify "$out" >/dev/null && echo "$out"
