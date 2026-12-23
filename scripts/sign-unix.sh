#!/bin/sh
set -eu
file=${1:-target/release/jalantol}
case "$(uname -s)" in
  Darwin)
    codesign --timestamp --options runtime --sign "${JALANTOL_SIGN_ID:?choose a Developer ID Application identity}" "$file"
    codesign --verify --strict --verbose "$file"
    ;;
  Linux)
    gpg --local-user "${JALANTOL_SIGN_ID:?choose a signing identity}" --armor --detach-sign "$file"
    gpg --verify "$file.asc" "$file"
    ;;
  *) exit 2 ;;
esac
