#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
metadata=$(cargo metadata --locked --no-deps --format-version 1)
version=$(printf '%s' "$metadata" | plutil -extract packages.0.version raw -o - -)
target_dir=$(printf '%s' "$metadata" | plutil -extract target_directory raw -o - -)
case "${1:-}" in
    '') cargo build --locked --release ;;
    aarch64-apple-darwin|x86_64-apple-darwin)
        cargo build --locked --release --target "$1"
        target_dir="$target_dir/$1" ;;
    *) echo "Unsupported macOS target: $1" >&2; exit 1 ;;
esac
binary="$target_dir/release/tangodb"
arch=$(lipo -archs "$binary")
case "$arch" in
    arm64|x86_64) ;;
    *) printf 'Unsupported macOS binary architecture: %s\n' "$arch" >&2; exit 1 ;;
esac

work=$(mktemp -d "${TMPDIR:-/tmp}/tandas-libre-package.XXXXXX")
trap 'rm -r "$work"' EXIT
app="$work/image/Tanda Libre.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/TangoDB"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
cp src/restoration/beats/LICENSE "$app/Contents/Resources/BEATs-LICENSE.txt"
cp discography/classics/LICENSE-Tango-Discographies.txt "$app/Contents/Resources/"

iconset="$work/AppIcon.iconset"
mkdir "$iconset"
for size in 16 32 128 256 512; do
    retina_size=$((size * 2))
    sips -z "$size" "$size" assets/tands-libre.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -z "$retina_size" "$retina_size" assets/tands-libre.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Tanda Libre</string>
<key>CFBundleDisplayName</key><string>Tanda Libre</string>
<key>CFBundleIconFile</key><string>AppIcon.icns</string>
<key>CFBundleExecutable</key><string>TangoDB</string>
<key>CFBundleIdentifier</key><string>org.tangodb.catalogue</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>${version%%[-+]*}</string>
<key>CFBundleVersion</key><string>${version%%[-+]*}</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSMicrophoneUsageDescription</key><string>Tanda Libre uses the microphone to display the sound level in the room during playback.</string>
<key>NSAppleEventsUsageDescription</key><string>Tanda Libre reads playlists and local file paths from Music to import your playlists.</string>
</dict></plist>
PLIST
codesign --force --sign - "$app"
codesign --verify --strict "$app"

dmg="Tandas-Libre-$version-macos-$arch.dmg"
ln -s /Applications "$work/image/Applications"
# Leave 64 MiB for filesystem metadata and temporary copies during creation.
image_kib=$(du -sk "$work/image")
image_mib=$(( (${image_kib%%[[:space:]]*} + 1023) / 1024 + 64 ))
df -h "$work"
# A runner may briefly keep the temporary disk image busy.
for attempt in 1 2 3; do
    echo "Creating $dmg ($image_mib MiB, attempt $attempt/3)"
    if hdiutil create -size "${image_mib}m" -volname "Tanda Libre" -srcfolder "$work/image" \
        -format UDZO "$work/$attempt.dmg"; then
        mv "$work/$attempt.dmg" "$work/$dmg"
        break
    fi
    [ "$attempt" -lt 3 ] || exit 1
    sleep "$((attempt * 5))"
done
hdiutil verify "$work/$dmg"
mkdir -p dist
ditto "$app" "dist/Tanda Libre.app"
mv "$work/$dmg" "dist/$dmg"
# Older updaters extract this exact bundle path from the ZIP.
mv "$app" "$work/Tandas Libre.app"
app="$work/Tandas Libre.app"
ditto -c -k --sequesterRsrc --keepParent "$app" "dist/${dmg%.dmg}.zip"
unzip -tq "dist/${dmg%.dmg}.zip"
printf 'Created dist/%s\n' "$dmg"
