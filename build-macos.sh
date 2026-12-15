#!/bin/sh
# Builds "Chattercraft.app" on a Mac. Needs Rust (https://rustup.rs) and the Xcode command line
# tools (xcode-select --install). Run from this folder:  sh build-macos.sh
# The bundle registers the mmauth:// link that browser (single sign-on) sign-in returns to.
set -eu
cd "$(dirname "$0")"
cargo build --release
APP="target/Chattercraft.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/chattercraft "$APP/Contents/MacOS/chattercraft"
# the app icon from the logo PNGs
SET="target/AppIcon.iconset"
rm -rf "$SET" && mkdir -p "$SET"
for s in 16 32 128 256 512; do
  cp "assets/icon-$s.png" "$SET/icon_${s}x${s}.png"
done
cp assets/icon-32.png "$SET/icon_16x16@2x.png"
cp assets/icon-64.png "$SET/icon_32x32@2x.png"
cp assets/icon-256.png "$SET/icon_128x128@2x.png"
cp assets/icon-512.png "$SET/icon_256x256@2x.png"
cp assets/icon-1024.png "$SET/icon_512x512@2x.png"
iconutil -c icns "$SET" -o "$APP/Contents/Resources/AppIcon.icns"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Chattercraft</string>
  <key>CFBundleDisplayName</key><string>Chattercraft</string>
  <key>CFBundleIdentifier</key><string>app.chattercraft.desktop</string>
  <key>CFBundleExecutable</key><string>chattercraft</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleShortVersionString</key><string>0.3.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>NSMicrophoneUsageDescription</key><string>Your microphone is used in calls, while you're unmuted.</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>Mattermost sign-in</string>
      <key>CFBundleURLSchemes</key><array><string>mmauth</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
# ad-hoc signature so macOS runs it locally; tell Launch Services about the mmauth:// link
codesign --force --deep -s - "$APP" || true
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$APP" || true
echo "Built $APP - drag it into Applications and open it from there."
