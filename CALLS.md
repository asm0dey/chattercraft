# Calls inside Chattercraft

Calls run inside the app: joining, hearing everyone, speaking, and who is talking. This is how
it works and what is left. Everything below was read from the Calls plugin at the version the
first server it was made for runs (mattermost-plugin-calls v0.29.7: `server/websocket.go`,
`server/client_message.go`, `webapp/src/client.ts`, `webapp/src/websocket.ts`) and its media
server (rtcd v0.16.2: `service/rtc`). It is tested against v1.12 (`mattermost-preview`).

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
| Sample-rate conversion | our own, `audio::Resampler` | Devices often run at 44.1 kHz; Opus wants 48 kHz. |
| Signalling frames | `rmp-serde`, `flate2` | MessagePack and zlib, as the web app sends them. |
| Echo cancellation (later) | `webrtc-audio-processing` | Without it, use headphones: the others hear themselves through speakers. |

## Steps, each one usable and testable

1. **In the call (done).** Second websocket, join, leave, and the WebRTC connection through
   the "calls-dc" data channel; the call bar. Joining alone isn't enough: the server drops a
   participant whose WebRTC connection doesn't come up within 10 seconds, so this step
   already does ICE, DTLS and SCTP with str0m. `call::tests::joins_a_call_on_the_local_server`
   checks it against `mattermost/mattermost-preview` (Calls 1.12; unlicensed, so calls only
   in direct messages).
2. **Hear the call (done).** The server offers one Opus track per person who has spoken;
   `src/call.rs` answers, decodes each, and `src/audio.rs` mixes them after collecting 60 ms,
   so uneven packets don't crackle.
3. **Speak (done).** Our voice track is in the very first offer, silent until unmuted, so only
   the server ever renegotiates and the two sides can't offer at the same moment. Unmuting
   opens the microphone and muting closes it. Each 20 ms packet carries its loudness, from which
   the server tells everyone who is talking.
   `call::tests::two_people_hear_each_other_on_the_local_server` checks 2 and 3.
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
