#!/bin/sh
# Builds the Android device app (debug APK for arm64 phones), with oxbot's
# Android settings in place first. Install it with:
#   adb install -r app/src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
. "$root/scripts/android-env.sh"
"$root/scripts/android-apply.sh"
# The app carries the screens built from ui-src (crates/oxbot/ui-dist): build
# them now, so the app never ships an old copy.
(cd "$root/crates/oxbot/ui-src" && npm run build)
cd "$root/app/src-tauri"
cargo tauri android build --debug --apk --target aarch64
