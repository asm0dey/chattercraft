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
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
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
