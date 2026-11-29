#!/bin/sh
# Builds Native Chat and installs it for this user on Linux: the program in ~/.local/bin and a
# menu entry that also receives the mmauth:// link of browser (single sign-on) sign-in and
# carries the unread badge. Needs Rust (https://rustup.rs). Run from this folder:  sh install-linux.sh
set -eu
cd "$(dirname "$0")"
cargo build --release
BIN="$HOME/.local/bin"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$BIN" "$APPS"
install -m 755 target/release/native-chat "$BIN/native-chat"
cat > "$APPS/native-chat.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Native Chat
Comment=Chat client for Mattermost servers
Exec="$BIN/native-chat" %u
Terminal=false
Categories=Network;InstantMessaging;
MimeType=x-scheme-handler/mmauth;
StartupWMClass=native-chat
DESKTOP
update-desktop-database "$APPS" 2>/dev/null || true
xdg-mime default native-chat.desktop x-scheme-handler/mmauth 2>/dev/null || true
echo "Installed: $BIN/native-chat (and 'Native Chat' in your applications menu)."
