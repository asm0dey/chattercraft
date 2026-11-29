# Mattermost Desktop 6.4.0 — what the native rebuild follows

Source: `resources/app.asar` → `index.js` (webpack bundle, minified). Offsets are byte
offsets in that file (evidence ev_e50fd8d2…, js_app_map ev_eb301bd1…). The original is
Electron, so there are no native function addresses; offsets stand in for them.

## Config file (index.js @1579233, schema @290835)
`config.json`, `version: 4`. Defaults:
| key | default | rebuild |
|---|---|---|
| servers | [] — `{name, url, order, isPredefined}` | used |
| showTrayIcon | true | stored only (no tray yet) |
| trayIconTheme | "use_system" | stored only |
| minimizeToTray | false on Linux, true elsewhere | stored only |
| notifications.flashWindow | 0 on Linux, 2 elsewhere | stored only |
| notifications.bounceIcon / bounceIconType | true / "informational" | stored only |
| showUnreadBadge | true | used: mention count in window title + server tabs |
| useSpellChecker | true | stored only |
| autostart | true | stored only |
| hideOnStart | false | stored only |
| darkMode | false | used: dark theme |
| lastActiveServer | 0 | used |
| downloadLocation | `$XDG_DOWNLOAD_DIR` or ~/Downloads | used for attachments |
| startInFullscreen | false | used |
| viewLimit | 15 (min 1; setServers raises it to ≥ server count @1588542) | stored |
| themeSyncing | true | stored only |
Unknown keys are preserved on save (rebuild keeps them in a JSON map).

## Server URL validation (handleServerURLValidation @~119000–121500)
1. Empty → "URL is required." Name empty → "Name is required."
2. No scheme → prefix `https://`.
3. Unparseable → "URL is not formatted correctly."
4. Same URL as another server → "A server with the same URL already exists."
   Same name → "A server with the same name already exists."
5. Try HTTPS (`GET /api/v4/system/ping`, then `GET /api/v4/config/client?format=old`), then HTTP (@468056).
6. No config → "does not appear to point to a valid Mattermost server" (NotMattermost); a non-root path is retried with the last path segment removed.
7. HTTP success → Insecure warning ("Your server URL is potentially insecure…").
8. `SiteURL` differs → URLUpdated (use SiteURL) when it answers, else URLNotMatched.
9. Suggested name: `SiteName`, or first host label when SiteName is "Mattermost".
10. OK → "Server URL is valid. Server version: {Version}".

## Unreads / mentions (AppState @284674, badge @1605503)
- Per server: mentions = sum of channel mentions; unread = any channel unread.
- Total mention count = sum over servers. Linux badge = mentions + (any session expired ? 1 : 0).
- Tooltip texts: "You have unread mentions ({n})", "You have unread channels", "You have no unread messages", "Session Expired: Please sign in to continue receiving notifications."

## Notifications (@1534200)
- Title `"{serverName}: {title}"`, body = message. Not sent for the active (focused) view.
- Clicking switches to that server/channel (rebuild: focuses the window; channel switch is estimated).

## Chat (not in the shell; Mattermost REST API v4, public API docs)
- Login `POST /api/v4/users/login {login_id,password,token}` → header `Token`.
- `GET users/me`, `users/me/teams`, `users/me/teams/{t}/channels`, `.../channels/members`,
  `channels/{c}/posts?per_page=60`, `POST posts`, `POST channels/members/me/view`,
  `GET users/ids` (POST body), websocket `/api/v4/websocket` with `authentication_challenge`.
- Unread = `total_msg_count - member.msg_count > 0`; mentions = `member.mention_count`.

## Native program: what decompiling com.Mattermost.Desktop found
`com.Mattermost.Desktop` (ELF x86_64, stripped, sha256 34cef161…) is the Electron/Chromium
engine. The app's own settings and messages are not in it (`showUnreadBadge`, `/api/v4/`:
0 hits, ev_0ab0a5fb…, ev_958c1eba…, ev_f611d3ce…); they are the JavaScript in app.asar, read above.
Ghidra failed on this 234 MB file and the built-in engine stopped at its instruction limit
before reaching these functions, so they were read with objdump (ev_6a2703c1…) after a
rip-relative scan of the code segment for references to the badge strings.

### Linux launcher badge — Electron `shell/browser/linux/launcher_entry.cc`
| address | what it does |
|---|---|
| 0x646bdf0 | SetCount(count): stores `count` (key string @0x107a4ae, setter 0x646c940) and `count-visible` = `count != 0` (`setne` @0x646be44, bool variant 'b' @0x646c990), then emits |
| 0x646bea0 | EmitUpdate: gets the desktop file name; empty → nothing sent; else app URI = `"application://"` (@0x140aff1, 14 bytes) + desktop file name |
| 0x646bfa1–0x646c0a2 | D-Bus signal: interface `com.canonical.Unity.LauncherEntry` (@0x205a350), member `Update` (@0x1200450), path `/com/canonical/unity/launcherentry` (@0x205a380, 0x22 bytes, no suffix) |
| 0x646c350 | body: (s app URI, a{sv} properties) — dict type `{sv}` @0x205a3a4 |
The count passed in is Mattermost's Linux badge number: mentions + (any session expired ? 1 : 0)
(index.js @1605503, `app.setBadgeCount`).
Rebuild: `src/badge.rs` sends the same signal with `application://chattercraft.desktop`
(checked with dbus-monitor: `count` int64, `count-visible` boolean). Docks only show it when a
`chattercraft.desktop` launcher is installed (not installed by this build).

Neighbouring code (same file region) is Electron's power monitor (`org.freedesktop.login1`
Inhibit "sleep"/"shutdown", 0x646b449–0x646b9af) and libnotify loading (0x646cdb8–0x646d035,
tries libnotify.so.4, .5, .1, then libnotify.so; "Unable to find libnotify; notifications disabled").
The rebuild's notifications go through notify-rust over D-Bus instead of libnotify.
