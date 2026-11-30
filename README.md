<img src="assets/icon-128.png" width="96" alt="Chattercraft logo">

# Chattercraft

A native desktop client for Mattermost servers (Rust + egui), no Electron or web view.

## Linux
    sh install-linux.sh
Installs the program in `~/.local/bin` and a "Chattercraft" menu entry. Building it needs the
ALSA headers for notification sounds (`libasound2-dev` on Debian/Ubuntu, `alsa-lib-devel` on Fedora).

## macOS (11 or later)
    sh build-macos.sh
Makes `target/Chattercraft.app`; drag it into Applications. Signing in through your company's
single sign-on (the browser) needs the app opened from that bundle.

## Windows (10 or later)
    cargo build --release
The program is `target\release\chattercraft.exe`. Signing in through single sign-on registers
the browser's return link for your user the first time you use it.

## Downloads
The repo's Releases page has "Latest build", updated each time a change lands on `main` and
passes on all three systems, and a release for each version tag (`git tag v0.1.0 && git push
--tags`). Each has the Linux, macOS (Apple Silicon) and Windows builds.

All need Rust from https://rustup.rs (macOS also the Xcode command line tools:
`xcode-select --install`). Settings live in `~/.config/chattercraft` (Linux) or
`~/Library/Application Support/chattercraft` (macOS); servers set up in the original desktop
app are brought over on first start.

## Tests
    cargo test
runs the checks that need nothing else. One more test talks to a real Mattermost server and
sets it up with sample users and messages: start one with
`docker run -p 8065:8065 mattermost/mattermost-preview`, then run
`cargo test -- --include-ignored`. GitHub runs them on every push (Linux, macOS and Windows).
