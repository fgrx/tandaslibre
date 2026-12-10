#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release
app="dist/Tandas Libre.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/tangodb "$app/Contents/MacOS/TangoDB"
cp src/restoration/beats/LICENSE "$app/Contents/Resources/BEATs-LICENSE.txt"

icon_tmp=$(mktemp -d "${TMPDIR:-/tmp}/tands-libre-icon.XXXXXX")
trap 'rm -r "$icon_tmp"' EXIT
iconset="$icon_tmp/AppIcon.iconset"
mkdir "$iconset"
for size in 16 32 128 256 512; do
    retina_size=$((size * 2))
    sips -z "$size" "$size" assets/tands-libre.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -z "$retina_size" "$retina_size" assets/tands-libre.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"

cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Tandas Libre</string>
<key>CFBundleDisplayName</key><string>Tandas Libre</string>
<key>CFBundleIconFile</key><string>AppIcon.icns</string>
<key>CFBundleExecutable</key><string>TangoDB</string>
<key>CFBundleIdentifier</key><string>org.tangodb.catalogue</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppleEventsUsageDescription</key><string>Tandas Libre reads playlists and local file paths from Music to import your playlists.</string>
</dict></plist>
PLIST
codesign --force --sign - "$app"
codesign --verify --strict "$app"
