<img src="assets/icon-128.png" width="96" alt="Chattercraft logo">

# Chattercraft

A native desktop client for Mattermost servers (Rust + egui), no Electron or web view.

## What works (0.3.0)

**Servers and signing in**
- Several servers, each with its own sign-in; add, edit and remove them. Servers set up
  in the official Mattermost desktop app are brought over on first start.
- Email or username and password, and single sign-on (GitLab, Google, Entra ID, OpenID, SAML)
  through your browser.
- Reopens the team and channel you had open last.

**Reading**
- Teams, then channels in Favorites, Channels and Direct Messages, with unread and mention counts.
- Messages in Markdown: bold, italics, lists, quotes, tables, links, and code blocks with syntax
  highlighting. Clickable @mentions open a profile card; @all, @channel and @here are highlighted.
- Colour emoji, including custom emoji from your server and skin tones.
- Pictures and files in messages, a full-size picture viewer, and link previews.
- Threads in a side panel (collapsed reply threads): click a message to open its thread.
- Live updates: new, edited and deleted messages, reactions, "… is typing", and messages read
  on your other devices. It reconnects by itself after sleep or a network change and catches up.
- A "New Messages" line above the first unread message.
- Search messages: the box at the top, Ctrl+F (in the open channel) or `/search`, with the
  server's filters (`from:`, `in:`, `on:`, `before:`, `after:`, `-word`, `"a phrase"`). A click
  goes to the message. Ctrl+Shift+M shows recent mentions.

**Writing and acting on messages**
- Send messages and thread replies; Enter sends, Shift+Enter adds a line (or Ctrl+Enter to send,
  following your server setting). Formatting buttons, "… is typing" shown to others, and
  @-mention suggestions as you type a name (arrows to choose, Enter or Tab to pick).
- Slash commands: type "/" to see the ones your server offers (`/away`, `/msg`, `/join`...) and
  run them. Answers only you can see appear in the chat. A space before the "/" sends it as text.
  Not here: `/marketplace` and commands that open a form.
- Reactions (one click for recent ones, or pick any emoji), reply, edit, delete, pin, save,
  follow or unfollow a thread, mark as unread, copy text or link, and reminders.
- Right-click links to open or copy them. Links to a message on your server open that message
  here (its channel or thread, highlighted) instead of in the browser.

**Channels**
- Favorite, mute, mark as unread, copy link, add members, leave, and close direct messages.
- Open a channel in a new tab; Back and Forward through the channels you visited.
- Ctrl+K (Cmd+K on a Mac) or "Find channel" in the sidebar: jump to a channel or person by name.
- Start a direct message from someone's profile card.
- Calls (with the Calls plugin): start or join one from the channel header or its message, hear
  everyone and speak. You join muted; the call bar at the bottom of the sidebar has the mute
  button (Ctrl+Shift+Space) and shows who is talking. The microphone is only open while you're
  unmuted. Use headphones: there's no echo cancellation yet. Shared screens aren't shown;
  "Continue in browser" has those (details: [CALLS.md](CALLS.md)).

**Desktop**
- Notifications for direct messages and mentions, with the same six sounds as Mattermost
  (Settings, Notifications), also while the window is minimized.
- Unread mention count in the window title, on the Linux launcher icon and the macOS Dock.
- Your Mattermost theme and display settings (clock, link previews, join/leave messages, and more).
- The web app's common keys: Alt+Up/Down between channels, Up to edit your last message, Ctrl+B...
  Ctrl+/ lists them all.
- The official app's menus and keyboard shortcuts: zoom, full screen, reload, switching servers
  and tabs.

**Not yet:** searching files, the Threads and Drafts views, sending files, forwarding messages, sidebar
categories you made, online status dots, editing your profile, screen sharing in calls, and plugins.

## Linux
    sh install-linux.sh
Installs the program in `~/.local/bin` and a "Chattercraft" menu entry. Building it needs the
ALSA headers for sound (`libasound2-dev` on Debian/Ubuntu, `alsa-lib-devel` on Fedora).

## macOS (11 or later)
    sh build-macos.sh
Makes `target/Chattercraft.app`; drag it into Applications. Signing in through your company's
single sign-on (the browser) needs the app opened from that bundle.

## Windows (10 or later)
    cargo build --release
The program is `target\release\chattercraft.exe`. Signing in through single sign-on registers
the browser's return link for your user the first time you use it.

## Updates
Chattercraft checks GitHub for a new release once a day; when there is one, **Update to …**
appears at the top. It downloads the release, checks it against its published SHA-256, makes sure
it starts on your computer, replaces the program and offers to restart. Turn the check off in
Settings, Desktop App. A copy that can't replace itself (built from source, or in a folder you
can't write to) opens the release page instead. Only numbered versions count, not "Latest build".

## Downloads
The repo's Releases page has each version and "Latest build", updated each
time a change lands on `main` and passes on all three systems. Each has the Linux, macOS (Apple
Silicon) and Windows builds. A new version is made by tagging it (`git tag v0.4.0 && git push
--tags`).

All need Rust from https://rustup.rs and CMake (it builds Opus, the calls' voice codec) (macOS also the Xcode command line tools:
`xcode-select --install`). Settings live in `~/.config/chattercraft` (Linux) or
`~/Library/Application Support/chattercraft` (macOS); servers set up in the original desktop
app are brought over on first start.

## Tests
    cargo test
runs the checks that need nothing else. One more test talks to a real Mattermost server and
sets it up with sample users and messages: start one with
`docker run -p 8065:8065 -p 8443:8443/udp mattermost/mattermost-preview`, then run
`cargo test -- --include-ignored` (one of them joins a call there). GitHub runs them on every push (Linux, macOS and Windows).
