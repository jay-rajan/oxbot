#!/bin/sh
# The phone app's screens in a Mac window, for testing them against a dev
# cloud: "Rent a computer" signs in to accounts and wakes the cloud home.
# Never released; the Mac app is the home computer.
#
#   scripts/phone-window.sh                 # accounts at http://127.0.0.1:8000
#   OXBOT_ACCOUNTS_URL=http://… scripts/phone-window.sh
#
# Its own build folder (target/phone-window) and its own app id, so it
# doesn't touch the Mac app's build or data. Its pairing is kept in
# ~/Library/Application Support/dev.oxbot.phonewindow.
set -e
cd "$(dirname "$0")/.."
export OXBOT_ACCOUNTS_URL="${OXBOT_ACCOUNTS_URL:-http://127.0.0.1:8000}"
export TAURI_CONFIG='{"identifier":"dev.oxbot.phonewindow","app":{"withGlobalTauri":true}}'
export CARGO_TARGET_DIR=target/phone-window
exec cargo run -p oxbot-desktop --features phone-window
