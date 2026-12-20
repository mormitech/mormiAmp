#!/bin/bash
# Wraps the release binary in mormiAmp.app (run from the rust/ folder after `cargo build --release`).
set -euo pipefail
VERSION="${1:-$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)}"
APP="target/release/mormiAmp.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/mormiamp "$APP/Contents/MacOS/mormiamp"

ICONSET="$(mktemp -d)/icon.iconset"
mkdir -p "$ICONSET"
for s in 16 32 128 256 512; do
  sips -z $s $s packaging/icon.png --out "$ICONSET/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) packaging/icon.png --out "$ICONSET/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/icon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>mormiAmp</string>
  <key>CFBundleDisplayName</key><string>mormiAmp</string>
  <key>CFBundleIdentifier</key><string>com.mormitech.mormiamp</string>
  <key>CFBundleExecutable</key><string>mormiamp</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDocumentTypes</key><array><dict>
    <key>CFBundleTypeName</key><string>Audio</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSItemContentTypes</key><array><string>public.audio</string></array>
    <key>CFBundleTypeExtensions</key><array>
$(for e in mp3 flac ogg oga wav m4a aac opus aif aiff mka caf; do echo "      <string>$e</string>"; done)
    </array>
  </dict></array>
</dict></plist>
PLIST
echo "Built $APP"
