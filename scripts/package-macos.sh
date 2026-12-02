#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release
app=dist/TangoDB.app
mkdir -p "$app/Contents/MacOS"
cp target/release/tangodb "$app/Contents/MacOS/TangoDB"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>TangoDB</string>
<key>CFBundleExecutable</key><string>TangoDB</string>
<key>CFBundleIdentifier</key><string>org.tangodb.catalogue</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$app"
codesign --verify --strict "$app"
