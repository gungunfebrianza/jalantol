#!/bin/sh
# Signs a folder from scripts/package-macos.sh with a Developer ID, notarizes
# it with Apple and staples the ticket to Jalantol.app, so Gatekeeper opens it
# without the quarantine workaround and the Keychain keeps trusting it after
# an update (its signature stays the same identity).
#
#   JALANTOL_SIGN_ID="Developer ID Application: Name (TEAMID)" \
#   APPLE_ID=you@example.com APPLE_TEAM_ID=TEAMID APPLE_APP_PASSWORD=app-specific-password \
#   scripts/notarize-macos.sh <folder>
#
# The identity must be in a keychain codesign can use. Nothing is published.
set -eu
dir=$1
app="$dir/Jalantol.app"
: "${JALANTOL_SIGN_ID:?choose a Developer ID Application identity}"
: "${APPLE_ID:?}" "${APPLE_TEAM_ID:?}" "${APPLE_APP_PASSWORD:?}"
sign() { codesign --force --timestamp --options runtime --sign "$JALANTOL_SIGN_ID" "$@"; }

# Inside out: the agent, then the app (which signs its main executable).
sign "$app/Contents/MacOS/jalantol"
sign "$app"
codesign --verify --deep --strict --verbose=2 "$app"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
ditto -c -k --keepParent "$app" "$work/Jalantol.zip"
account() { "$@" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD"; }
# notarytool can finish with a rejected ("Invalid") submission, so read the
# status instead of trusting its exit code, and show Apple's reasons.
account xcrun notarytool submit "$work/Jalantol.zip" --wait --output-format json > "$work/result.json" || true
cat "$work/result.json"
echo
id=$(plutil -extract id raw -o - "$work/result.json" 2>/dev/null || true)
status=$(plutil -extract status raw -o - "$work/result.json" 2>/dev/null || true)
if [ "$status" != Accepted ]; then
  echo "Notarization ended with status '${status:-unknown}'." >&2
  if [ -n "$id" ]; then
    account xcrun notarytool log "$id" >&2 || true
  fi
  exit 1
fi
xcrun stapler staple "$app"
spctl --assess --type execute --verbose=2 "$app"
