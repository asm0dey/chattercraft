# Native Chat

A native desktop client for Mattermost servers (Rust + egui), no Electron or web view.

## Linux
    sh install-linux.sh
Installs the program in `~/.local/bin` and a "Native Chat" menu entry.

## macOS (11 or later)
    sh build-macos.sh
Makes `target/Native Chat.app`; drag it into Applications. Signing in through your company's
single sign-on (the browser) needs the app opened from that bundle.

Both need Rust from https://rustup.rs (macOS also the Xcode command line tools:
`xcode-select --install`). Settings live in `~/.config/native-chat` (Linux) or
`~/Library/Application Support/native-chat` (macOS); servers set up in the original desktop
app are brought over on first start.
