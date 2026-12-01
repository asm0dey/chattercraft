# Calls inside Chattercraft: the plan

Today "Start call" and "Join call" open the call in the browser. This is how to make the app
take part in a call itself, voice first. Everything below was read from the Calls plugin at
the version the Bellsoft server runs (mattermost-plugin-calls v0.29.7: `server/websocket.go`,
`server/client_message.go`, `webapp/src/client.ts`, `webapp/src/websocket.ts`).

## How a call works

1. **A second websocket.** The web app opens its own connection to `/api/v4/websocket`, just
   for the call, and remembers the `connection_id` from the server's `hello`.
2. **Join.** It sends the action `custom_com.mattermost.calls_join` with
   `{channelID, title?, threadID?}`. The server answers with the event
   `custom_com.mattermost.calls_join` (the "join ack").
3. **WebRTC with the server.** After the ack, the app and the server's media server (built into
   the plugin, written with the Go library pion) negotiate a normal WebRTC connection:
   - The app's SDP offers and answers go out as `custom_com.mattermost.calls_sdp`, with
     `data` = the SDP as JSON, zlib-compressed, sent as a **binary MessagePack** frame.
   - Its ICE candidates go out as `custom_com.mattermost.calls_ice`, `data` = JSON text.
   - The server's offers, answers and candidates arrive as the event
     `custom_com.mattermost.calls_signal`: `data.data` is JSON (`type` offer, answer or
     candidate), `data.connID` says which connection it's for.
   - The server sends a fresh offer whenever new voices or screens become available, so the
     app must answer renegotiations, not only the first offer.
4. **Media.** Voice is Opus at 48 kHz: one track up (the microphone), one track down per
   person in the call. The ICE (STUN/TURN) servers come from
   `/plugins/com.mattermost.calls/config` (`ICEServersConfigs`).
5. **In the call.** `calls_mute` / `calls_unmute`, `calls_raise_hand` / `calls_unraise_hand`,
   `calls_react`, and `calls_leave` when done. If the websocket drops, `calls_reconnect` with
   `{channelID, originalConnID, prevConnID}` keeps the place in the call.
   The server tells everyone `user_joined`, `user_left`, `user_muted`, `user_unmuted`,
   `user_voice_on` / `user_voice_off` (who is speaking), `user_raise_hand`, `call_end`.

## The pieces (Rust)

| Job | Crate | Why |
|---|---|---|
| WebRTC (ICE, DTLS, SRTP, SDP) | `str0m` | Pure Rust, no async runtime: it fits the app's plain threads. Made for talking to media servers like this one. (`webrtc`, the other choice, needs tokio.) |
| Opus encode and decode | `opus` | Bindings to libopus, the reference codec; builds it from source. |
| Microphone and speakers | `cpal` | Already in the app through `rodio` (notification sounds). |
| Sample-rate conversion | `rubato` | Devices often run at 44.1 kHz; Opus wants 48 kHz. |
| Signalling frames | `rmp-serde`, `flate2` | MessagePack and zlib, as the web app sends them. |
| Echo cancellation (later) | `webrtc-audio-processing` | Without it, use headphones: the others hear themselves through speakers. |

## Steps, each one usable and testable

1. **Signalling only.** Second websocket, join, leave, mute and unmute, and the call bar
   (who is in the call, who is speaking, mute button, leave button). The server already
   counts us in the call; nobody hears anything yet. Testable against the local
   `mattermost/mattermost-preview` server, which ships the Calls plugin.
2. **Hear the call.** WebRTC with str0m, answer the server's offers, decode every incoming
   Opus track, mix and play. Test: join from the browser, talk, hear it in the app.
3. **Speak.** Microphone → resample → Opus 20 ms frames → upstream track. Mute stops sending.
   Test: talk in the app, hear it in the browser.
4. **Make it solid.** Reconnect after a network change, choose microphone and speaker in
   Settings, push-to-talk, echo cancellation, raise hand and reactions.
5. **Later, if wanted:** watching someone's screen share (decode VP8/H.264), sharing yours
   (screen capture differs per system), ringing for incoming direct calls.

## Time and risk

- Steps 1–3 are the core: a few focused sessions. Step 1 is safe; steps 2–3 are where WebRTC
  details bite (renegotiation order, DTLS roles, codec parameters).
- Newer Calls plugins (1.x) keep this protocol, but the browser link already handles them,
  so the browser link stays as a fallback if joining inside the app fails.
- A call needs the server's media port (UDP 8443 by default, or TURN) to be reachable,
  the same as for the browser.
