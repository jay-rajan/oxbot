#!/bin/sh
# Builds the iPhone test app: "oxbot test" (ai.laughtr.oxbot.test, the amber
# icon), which installs next to Oxbot Family with its own pairing, as on
# Android (scripts/android-test-build.sh). Installs it on the phone given:
#   scripts/ios-test-build.sh [<device id from `xcrun devicectl list devices`>]
set -eu
OXBOT_IOS_TEST=1 exec "$(dirname "$0")/ios-cloud-build.sh" "$@"
