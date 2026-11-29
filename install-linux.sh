#!/bin/sh
# Builds Chattercraft and installs it for this user on Linux: the program in ~/.local/bin and a
# menu entry that also receives the mmauth:// link of browser (single sign-on) sign-in and
# carries the unread badge. Needs Rust (https://rustup.rs). Run from this folder:  sh install-linux.sh
set -eu
cd "$(dirname "$0")"
cargo build --release
BIN="$HOME/.local/bin"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
mkdir -p "$BIN" "$APPS"
install -m 755 target/release/chattercraft "$BIN/chattercraft"
cat > "$APPS/chattercraft.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Chattercraft
Comment=Chat client for Mattermost servers
Exec="$BIN/chattercraft" %u
Terminal=false
Categories=Network;InstantMessaging;
MimeType=x-scheme-handler/mmauth;
StartupWMClass=chattercraft
DESKTOP
# remove what was installed under the old name (Native Chat)
rm -f "$APPS/native-chat.desktop" "$BIN/native-chat"
update-desktop-database "$APPS" 2>/dev/null || true
xdg-mime default chattercraft.desktop x-scheme-handler/mmauth 2>/dev/null || true
echo "Installed: $BIN/chattercraft (and 'Chattercraft' in your applications menu)."
