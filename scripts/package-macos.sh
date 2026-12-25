#!/bin/sh
# Builds the macOS release folder:
#
#   Jalantol.app        the desktop app, with the jalantol agent beside it in
#                       Contents/MacOS (the app runs the agent next to itself)
#   jalantol            a link to that agent, for Terminal and PATH
#   START-HERE.txt, Guide/
#
#   scripts/package-macos.sh <jalantol> <jalantol-desktop> <version> <label> <folder>
#
# macOS only (sips, iconutil). The folder must not exist yet. Sign and
# notarize it afterwards with scripts/notarize-macos.sh, before archiving.
set -eu
cli=$1 desktop=$2 version=$3 label=$4 dir=$5
root=$(cd "$(dirname "$0")/.." && pwd)
test ! -e "$dir" || { echo "$dir already exists" >&2; exit 1; }
contents="$dir/Jalantol.app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" "$dir/Guide"
cp "$cli" "$desktop" "$contents/MacOS/"
chmod 755 "$contents/MacOS/jalantol" "$contents/MacOS/jalantol-desktop"

# Every size Finder and the Dock ask for, from the 1024 px render of
# desktop/icons/icon.svg (scripts/render-icons.cjs).
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
set=$work/icon.iconset
mkdir "$set"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$root/desktop/icons/icon-1024.png" --out "$set/icon_${size}x${size}.png" > /dev/null
  double=$((size * 2))
  sips -z "$double" "$double" "$root/desktop/icons/icon-1024.png" --out "$set/icon_${size}x${size}@2x.png" > /dev/null
done
iconutil -c icns "$set" -o "$contents/Resources/icon.icns"

cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>Jalantol</string>
  <key>CFBundleExecutable</key><string>jalantol-desktop</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundleIdentifier</key><string>com.jalantol.desktop</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Jalantol</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>LSMinimumSystemVersion</key><string>10.15</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$contents/Info.plist" > /dev/null

# Relative, so the link keeps working wherever the folder is moved.
ln -s Jalantol.app/Contents/MacOS/jalantol "$dir/jalantol"
cp "$root"/docs/drive/* "$dir/Guide/"
sed -e "s/{VERSION}/$version/g" -e "s/{PLATFORM}/$label/g" "$root/packaging/START-HERE-macos.txt" > "$dir/START-HERE.txt"
