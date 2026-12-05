# Firebase's settings for push notifications (google-services.json for
# Android, GoogleService-Info.plist for iPhone). They're app settings, not
# secrets, but the repo is public, so they're kept out of git and copied
# into the generated projects at build time from OXBOT_FIREBASE_DIR
# (default ~/Documents/Oxbot/push notifications). Source this, then:
#   firebase_copy <to> <file> [<file>…]   the first file there, copied to <to>
# A build without them works, with no push notifications;
# OXBOT_FIREBASE_REQUIRED=1 (the store builds) makes that an error.
firebase_dir="${OXBOT_FIREBASE_DIR:-$HOME/Documents/Oxbot/push notifications}"
firebase_copy() {
  to=$1; shift
  for f in "$@"; do
    if [ -f "$firebase_dir/$f" ]; then
      cp "$firebase_dir/$f" "$to"
      return 0
    fi
  done
  rm -f "$to"
  if [ "${OXBOT_FIREBASE_REQUIRED:-}" = 1 ]; then
    echo "No $1 in $firebase_dir (OXBOT_FIREBASE_DIR): a store build needs push notifications." >&2
    exit 1
  fi
  echo "warning: no $1 in $firebase_dir (OXBOT_FIREBASE_DIR): this build has no push notifications." >&2
}
