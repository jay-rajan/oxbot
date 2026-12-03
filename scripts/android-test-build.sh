#!/bin/sh
# Builds the Android test app: "oxbot test" (ai.laughtr.oxbot.test), which
# installs next to the real oxbot app with its own pairing. It offers "Rent
# a computer" against oxbot's cloud (OXBOT_ACCOUNTS_URL, default production;
# a staging address later) as well as pairing with a Mac. Install it with:
#   adb install -r app/src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
export OXBOT_ANDROID_TEST=1
export OXBOT_ACCOUNTS_URL="${OXBOT_ACCOUNTS_URL:-https://oxbot-accounts-1041415695754.northamerica-northeast2.run.app}"
exec "$root/scripts/android-build.sh"
