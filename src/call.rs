//! Taking part in a call through the Calls plugin, the way its web client does (see CALLS.md):
//! a websocket of its own, `calls_join`, then WebRTC with the plugin's media server, which
//! carries the others' voices here and, while unmuted, the microphone there.
use crate::audio::{self, FRAME, Mixer, RATE};
use crate::session::{Bus, Ev};
use serde_json::{Value, json};
use std::io::{ErrorKind, Write};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use tungstenite::Message;

const PREFIX: &str = "custom_com.mattermost.calls_";

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Joining,
    Connected,
    /// The call ended for us, with what went wrong (empty when we left).
    Ended(String),
}

pub enum Cmd {
    Leave,
    Mute(bool),
}

/// The call's sound on its way: everyone's voices, and what the microphone heard.
#[derive(Clone, Default)]
pub struct Sound {
    pub mixer: Arc<Mutex<Mixer>>,
    pub heard: Arc<Mutex<VecDeque<f32>>>,
}

/// A call this app is in. Dropping it leaves the call.
pub struct Handle {
    /// Tells this call's messages apart from those of an earlier call in the same channel.
    pub id: u64,
    pub channel: String,
    tx: Sender<Cmd>,
    thread: Option<std::thread::JoinHandle<()>>,
    #[cfg(test)]
    pub sound: Sound,
}

impl Handle {
    /// Close or open the microphone; `Ev::CallMic` tells when it's done. Calls start muted.
    pub fn mute(&self, on: bool) {
        let _ = self.tx.send(Cmd::Mute(on));
    }

    pub fn leave(&self) {
        let _ = self.tx.send(Cmd::Leave);
    }

    /// Leave, and wait until the server has been told: for when the app quits. Without it the
    /// server keeps us in the call for 10 more seconds, and that ghost leaving then ends a
    /// direct-message call for everyone, even one we have joined again.
    pub fn leave_now(mut self) {
        self.leave();
        let start = Instant::now();
        while self.thread.as_ref().is_some_and(|t| !t.is_finished()) && start.elapsed() < Duration::from_millis(1500) {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.thread = None;
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.leave();
    }
}

pub fn join(ws_url: String, token: String, channel: String, bus: Bus, sid: u64) -> Handle {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (tx, rx) = std::sync::mpsc::channel();
    let ch = channel.clone();
    let sound = Sound::default();
    #[cfg(test)]
    let shared = sound.clone();
    let thread = std::thread::spawn(move || {
        let end = run(id, &ws_url, &token, &ch, &rx, &bus, sid, sound).err().unwrap_or_default();
        bus.send(sid, Ev::Call(id, Status::Ended(end)));
    });
    Handle {
        id,
        channel,
        tx,
        thread: Some(thread),
        #[cfg(test)]
        sound: shared,
    }
}

type Ws = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

struct Link {
    ws: Ws,
    seq: u64,
}

impl Link {
    fn send(&mut self, action: &str, data: Value) -> Result<(), String> {
        self.seq += 1;
        let msg = json!({"action": format!("{PREFIX}{action}"), "seq": self.seq, "data": data});
        self.ws.send(Message::text(msg.to_string())).map_err(|e| format!("Lost the connection to the server: {e}"))
    }

    /// SDP goes as the web client sends it: zlib-compressed JSON in a binary MessagePack frame.
    fn send_sdp(&mut self, kind: &str, sdp: String) -> Result<(), String> {
        self.seq += 1;
        let frame = sdp_frame(self.seq, &json!({"type": kind, "sdp": sdp}).to_string());
        self.ws.send(Message::binary(frame)).map_err(|e| format!("Lost the connection to the server: {e}"))
    }
}

/// `{action: "custom_com.mattermost.calls_sdp", seq, data: {data: zlib(json)}}` as MessagePack.
pub fn sdp_frame(seq: u64, json: &str) -> Vec<u8> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(json.as_bytes());
    let packed = z.finish().unwrap_or_default();
    let mut b = Vec::new();
    let _ = rmp::encode::write_map_len(&mut b, 3);
    let _ = rmp::encode::write_str(&mut b, "action");
    let _ = rmp::encode::write_str(&mut b, &format!("{PREFIX}sdp"));
    let _ = rmp::encode::write_str(&mut b, "seq");
    let _ = rmp::encode::write_uint(&mut b, seq);
    let _ = rmp::encode::write_str(&mut b, "data");
    let _ = rmp::encode::write_map_len(&mut b, 1);
    let _ = rmp::encode::write_str(&mut b, "data");
    let _ = rmp::encode::write_bin(&mut b, &packed);
    b
}

/// This computer's address on the way to the server (no packet is sent).
fn local_ip(ws_url: &str) -> Option<std::net::IpAddr> {
    let host = url::Url::parse(ws_url).ok()?.host_str()?.trim_matches(['[', ']']).to_string();
    let target = (host.as_str(), 443).to_socket_addrs().ok()?.next()?;
    let probe = UdpSocket::bind(if target.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).ok()?;
    probe.connect(target).ok()?;
    Some(probe.local_addr().ok()?.ip())
}

struct Media {
    rtc: Rtc,
    socket: UdpSocket,
    local: SocketAddr,
    pending: Option<SdpPendingOffer>,
    /// Our microphone's track.
    voice: Mid,
}

/// Our voice on its way out: the microphone (only open while unmuted) and the Opus encoder.
struct Mic {
    device: Option<audio::Device>,
    encoder: opus::Encoder,
    /// Samples sent so far, the packets' clock.
    sent: u64,
}

impl Mic {
    fn new() -> Result<Mic, String> {
        let mut encoder = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip).map_err(|e| e.to_string())?;
        let _ = encoder.set_bitrate(opus::Bitrate::Bits(40_000));
        // lets the others' side repair a lost packet from the next one
        let _ = encoder.set_inband_fec(true);
        let _ = encoder.set_packet_loss_perc(5);
        Ok(Mic { device: None, encoder, sent: 0 })
    }

    /// Send one 20 ms packet if that much has been heard; true if one went out.
    fn send(&mut self, rtc: &mut Rtc, voice: Mid, heard: &Mutex<VecDeque<f32>>) -> Result<bool, String> {
        let frame: Vec<f32> = {
            let mut h = heard.lock().unwrap();
            if h.len() < FRAME {
                return Ok(false);
            }
            h.drain(..FRAME).collect()
        };
        self.sent += FRAME as u64;
        let Some(writer) = rtc.writer(voice) else { return Ok(false) };
        let Some(pt) = writer.payload_params().find(|p| p.spec().codec == Codec::Opus).map(|p| p.pt()) else { return Ok(false) };
        let packet = self.encoder.encode_vec_float(&frame, 1200).map_err(|e| e.to_string())?;
        let level = audio::level(&frame);
        // the server tells everyone who is talking from these levels
        writer.audio_level(level, level > -50).write(pt, Instant::now(), MediaTime::new(self.sent, Frequency::FORTY_EIGHT_KHZ), packet).map_err(|e| e.to_string())?;
        Ok(true)
    }
}

/// Turns one person's packets into sound.
struct Ear {
    decoder: opus::Decoder,
}

impl Ear {
    fn hear(&mut self, packet: &[u8], lost_before: bool, who: &str, mixer: &Mutex<Mixer>) {
        // up to 120 ms, the longest an Opus packet can be
        let mut sound = [0.0f32; FRAME * 6];
        if lost_before {
            // the packet carries a rough copy of the one before it
            if let Ok(n) = self.decoder.decode_float(packet, &mut sound[..FRAME], true) {
                mixer.lock().unwrap().push(who, &sound[..n]);
            }
        }
        if let Ok(n) = self.decoder.decode_float(packet, &mut sound, false) {
            mixer.lock().unwrap().push(who, &sound[..n]);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(id: u64, ws_url: &str, token: &str, channel: &str, rx: &Receiver<Cmd>, bus: &Bus, sid: u64, sound: Sound) -> Result<(), String> {
    use tungstenite::client::IntoClientRequest;
    use tungstenite::stream::MaybeTlsStream;
    let mut req = ws_url.into_client_request().map_err(|e| e.to_string())?;
    if let Ok(h) = format!("Bearer {token}").parse() {
        req.headers_mut().insert("Authorization", h);
    }
    let (mut ws, _) = tungstenite::connect(req).map_err(|e| format!("Couldn't reach the server for the call: {e}"))?;
    let tick = Some(Duration::from_millis(1));
    match ws.get_mut() {
        MaybeTlsStream::Plain(s) => {
            let _ = s.set_read_timeout(tick);
        }
        MaybeTlsStream::Rustls(s) => {
            let _ = s.get_mut().set_read_timeout(tick);
        }
        _ => {}
    }
    let mut link = Link { ws, seq: 0 };
    link.ws
        .send(Message::text(json!({"seq": 0, "action": "authentication_challenge", "data": {"token": token}}).to_string()))
        .map_err(|e| e.to_string())?;
    let mut conn = String::new();
    let mut media: Option<Media> = None;
    let mut buf = vec![0u8; 2000];
    let started = Instant::now();
    let mut mic = Mic::new()?;
    let mut ears: HashMap<Mid, Ear> = HashMap::new();
    let mut speakers: Option<audio::Device> = None;
    let mut speakers_tried: Option<Instant> = None;
    let mut told = false;
    // since when the media connection has been down; it may come back by itself
    let mut down: Option<Instant> = None;
    let mut ws_read = Instant::now();
    loop {
        match rx.try_recv() {
            Ok(Cmd::Mute(false)) if mic.device.is_none() => {
                sound.heard.lock().unwrap().clear();
                match audio::open_microphone(sound.heard.clone()) {
                    Ok(d) => {
                        mic.device = Some(d);
                        link.send("unmute", json!({}))?;
                        bus.send(sid, Ev::CallMic(id, Ok(true)));
                    }
                    Err(why) => bus.send(sid, Ev::CallMic(id, Err(why))),
                }
            }
            Ok(Cmd::Mute(true)) if mic.device.is_some() => {
                mic.device = None;
                sound.heard.lock().unwrap().clear();
                link.send("mute", json!({}))?;
                bus.send(sid, Ev::CallMic(id, Ok(false)));
            }
            Ok(Cmd::Mute(_)) => {}
            Ok(Cmd::Leave) | Err(TryRecvError::Disconnected) => {
                let _ = link.send("leave", json!({}));
                let _ = link.ws.close(None);
                return Ok(());
            }
            Err(TryRecvError::Empty) => {}
        }
        if mic.device.as_ref().is_some_and(|d| d.gone()) {
            mic.device = None;
            link.send("mute", json!({}))?;
            bus.send(sid, Ev::CallMic(id, Err("The microphone was disconnected, so you're muted now.".into())));
        }
        // the speakers, again every few seconds when there are none or they went away
        if media.is_some() && speakers.as_ref().is_none_or(|d| d.gone()) && speakers_tried.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            speakers_tried = Some(Instant::now());
            speakers = None;
            match audio::open_speakers(sound.mixer.clone()) {
                Ok(d) => speakers = Some(d),
                Err(why) if !told => {
                    told = true;
                    bus.send(sid, Ev::Error(format!("You won't hear the call: {why}")));
                }
                Err(_) => {}
            }
        }
        // the server's messages for this call; now and then, so the voices get the time
        let ws_due = media.is_none() || ws_read.elapsed() > Duration::from_millis(10);
        if ws_due {
            ws_read = Instant::now();
        }
        match if ws_due { link.ws.read() } else { Ok(Message::Pong(Default::default())) } {
            Ok(Message::Text(t)) => {
                let v: Value = serde_json::from_str(t.as_str()).unwrap_or(Value::Null);
                let event = v["event"].as_str().unwrap_or_default();
                let data = &v["data"];
                if event == "hello" && conn.is_empty() {
                    conn = data["connection_id"].as_str().unwrap_or_default().to_string();
                    link.send("join", json!({"channelID": channel}))?;
                } else if let Some(ev) = event.strip_prefix(PREFIX) {
                    let ours = data["connID"].as_str().is_none_or(|c| c == conn);
                    match ev {
                        "join" if ours && media.is_none() => {
                            let m = start_media(ws_url, &mut link)?;
                            media = Some(m);
                        }
                        "signal" if ours => {
                            if let Some(m) = media.as_mut() {
                                signal(m, &mut link, data["data"].as_str().unwrap_or_default())?;
                            }
                        }
                        "error" if ours => return Err(data["data"].as_str().unwrap_or("The server refused the call").to_string()),
                        "call_end" if v["broadcast"]["channel_id"].as_str().or(data["channelID"].as_str()) == Some(channel) => {
                            return Ok(());
                        }
                        _ => {}
                    }
                }
            }
            Ok(Message::Close(_)) => return Err("The server closed the call connection".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(format!("Lost the connection to the server: {e}")),
        }
        // the media connection
        if let Some(m) = media.as_mut() {
            // after every change the connection wants to be drained before the next one
            let mut drain = |m: &mut Media| -> Result<Instant, String> {
                loop {
                    match m.rtc.poll_output().map_err(|e| e.to_string())? {
                        Output::Timeout(t) => return Ok(t),
                        Output::Transmit(t) => {
                            let _ = m.socket.send_to(&t.contents, t.destination);
                        }
                        Output::Event(Event::Connected) => bus.send(sid, Ev::Call(id, Status::Connected)),
                        Output::Event(Event::IceConnectionStateChange(state)) => {
                            down = (state == IceConnectionState::Disconnected).then(Instant::now);
                        }
                        // a shared screen comes as video, which this app doesn't show
                        Output::Event(Event::MediaData(d)) if d.params.spec().codec == Codec::Opus => {
                            let ear = match ears.entry(d.mid) {
                                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                                std::collections::hash_map::Entry::Vacant(e) => e.insert(Ear { decoder: opus::Decoder::new(RATE, opus::Channels::Mono).map_err(|e| e.to_string())? }),
                            };
                            ear.hear(&d.data, !d.contiguous, &d.mid.to_string(), &sound.mixer);
                        }
                        Output::Event(_) => {}
                    }
                }
            };
            let mut timeout = drain(m)?;
            if mic.device.is_some() {
                while mic.send(&mut m.rtc, m.voice, &sound.heard)? {
                    timeout = drain(m)?;
                }
            }
            let wait = timeout.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(1), Duration::from_millis(4));
            let _ = m.socket.set_read_timeout(Some(wait));
            buf.resize(2000, 0);
            match m.socket.recv_from(&mut buf) {
                Ok((n, source)) => {
                    if let Ok(contents) = buf[..n].try_into() {
                        let got = Receive { proto: Protocol::Udp, source, destination: m.local, contents };
                        m.rtc.handle_input(Input::Receive(Instant::now(), got)).map_err(|e| e.to_string())?;
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    m.rtc.handle_input(Input::Timeout(Instant::now())).map_err(|e| e.to_string())?;
                }
                // Windows reports an earlier packet nobody took this way
                Err(e) if e.kind() == ErrorKind::ConnectionReset => {}
                Err(e) => return Err(e.to_string()),
            }
            drain(m)?;
            if down.is_some_and(|t| t.elapsed() > Duration::from_secs(15)) {
                return Err("The call's connection dropped".into());
            }
        } else if !conn.is_empty() && started.elapsed() > Duration::from_secs(20) {
            return Err("The server didn't let us into the call".into());
        }
    }
}

/// After the server's join ack: a UDP socket, our address as the ICE candidate, and the offer
/// with the "calls-dc" data channel (as the web client) and our voice. The voice is in from the
/// start, silent until unmuted, so that only the server ever has to negotiate again.
fn start_media(ws_url: &str, link: &mut Link) -> Result<Media, String> {
    let ip = local_ip(ws_url).ok_or("Couldn't find this computer's network address")?;
    // bound to every address, so packets can go out whichever way the system routes them
    let any = if ip.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
    let socket = UdpSocket::bind(any).map_err(|e| e.to_string())?;
    let local = SocketAddr::new(ip, socket.local_addr().map_err(|e| e.to_string())?.port());
    let mut rtc = Rtc::new(Instant::now());
    let cand = Candidate::host(local, "udp").map_err(|e| e.to_string())?;
    rtc.add_local_candidate(cand);
    let mut change = rtc.sdp_api();
    change.add_channel("calls-dc".into());
    let voice = change.add_media(MediaKind::Audio, Direction::SendRecv, Some("voice".into()), None, None);
    let (offer, pending) = change.apply().ok_or("Couldn't prepare the call connection")?;
    link.send_sdp("offer", offer.to_sdp_string())?;
    Ok(Media { rtc, socket, local, pending: Some(pending), voice })
}

/// The server's half of the negotiation: its answer, later offers (new voices), candidates.
fn signal(m: &mut Media, link: &mut Link, data: &str) -> Result<(), String> {
    let v: Value = serde_json::from_str(data).unwrap_or(Value::Null);
    match v["type"].as_str() {
        Some("answer") => {
            let answer = SdpAnswer::from_sdp_string(v["sdp"].as_str().unwrap_or_default()).map_err(|e| e.to_string())?;
            if let Some(p) = m.pending.take() {
                m.rtc.sdp_api().accept_answer(p, answer).map_err(|e| e.to_string())?;
            }
        }
        Some("offer") => {
            let offer = SdpOffer::from_sdp_string(v["sdp"].as_str().unwrap_or_default()).map_err(|e| e.to_string())?;
            let answer = m.rtc.sdp_api().accept_offer(offer).map_err(|e| e.to_string())?;
            link.send_sdp("answer", answer.to_sdp_string())?;
        }
        Some("candidate") => {
            let c = &v["candidate"];
            let text = c["candidate"].as_str().or(c.as_str()).unwrap_or_default();
            if let Ok(c) = Candidate::from_sdp_string(text.trim_start_matches("a=")) {
                m.rtc.add_remote_candidate(c);
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    /// The server tests call in the same conversation: one at a time.
    static ONE_CALL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The SDP frame reads back as the web client's: a map with the action, seq and zlib data.
    #[test]
    fn sdp_frame_matches_the_web_client() {
        let frame = super::sdp_frame(7, r#"{"type":"offer","sdp":"v=0"}"#);
        let mut rd = frame.as_slice();
        assert_eq!(rmp::decode::read_map_len(&mut rd).unwrap(), 3);
        let mut s = [0u8; 64];
        assert_eq!(rmp::decode::read_str(&mut rd, &mut s).unwrap(), "action");
        assert_eq!(rmp::decode::read_str(&mut rd, &mut s).unwrap(), "custom_com.mattermost.calls_sdp");
        assert_eq!(rmp::decode::read_str(&mut rd, &mut s).unwrap(), "seq");
        assert_eq!(rmp::decode::read_int::<u64, _>(&mut rd).unwrap(), 7);
        assert_eq!(rmp::decode::read_str(&mut rd, &mut s).unwrap(), "data");
        assert_eq!(rmp::decode::read_map_len(&mut rd).unwrap(), 1);
        assert_eq!(rmp::decode::read_str(&mut rd, &mut s).unwrap(), "data");
        let n = rmp::decode::read_bin_len(&mut rd).unwrap() as usize;
        let mut json = String::new();
        flate2::read::ZlibDecoder::new(&rd[..n]).read_to_string(&mut json).unwrap();
        assert_eq!(json, r#"{"type":"offer","sdp":"v=0"}"#);
    }

    /// Needs the local test server (see README, Tests): joins a direct-message call (unlicensed
    /// servers allow calls only there), stays in it past the server's 10 s cut-off for a call
    /// without a media connection, then leaves.
    #[test]
    #[ignore]
    fn joins_a_call_on_the_local_server() {
        use crate::session::{Bus, Ev, Msg};
        use std::time::{Duration, Instant};
        let _turn = ONE_CALL.lock().unwrap_or_else(|e| e.into_inner());
        let (api, me, bob) = crate::api::local_test_users();
        let tok = api.token.clone().unwrap();
        let dm = api.direct_channel(&me.id, &bob.id).unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<Msg>();
        let bus = Bus { tx, ctx: eframe::egui::Context::default() };
        let h = super::join(api.websocket_url(), tok, dm.id.clone(), bus, 1);
        let in_call = || api.plugin_get(&format!("com.mattermost.calls/{}", dm.id)).map(|s| crate::session::call_users(&s["call"]).contains(&me.id)).unwrap_or(false);
        let start = Instant::now();
        let mut connected = false;
        while start.elapsed() < Duration::from_secs(20) {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(Msg { ev: Ev::Call(_, super::Status::Connected), .. }) => connected = true,
                Ok(Msg { ev: Ev::Call(_, super::Status::Ended(why)), .. }) => panic!("the call ended: {why}"),
                _ => {}
            }
        }
        assert!(connected, "the media connection never came up");
        assert!(in_call(), "still in the call after 20 s");
        drop(h);
        std::thread::sleep(Duration::from_secs(2));
        assert!(!in_call(), "left the call");
    }

    /// Two people in a call on the local server: each hears the other's tone while the other is
    /// unmuted, and nobody else's; the server says who is talking; muting stops the sound.
    #[test]
    #[ignore]
    fn two_people_hear_each_other_on_the_local_server() {
        use crate::audio::{FRAME, RATE, level};
        use crate::session::{Bus, Ev, Msg};
        use std::time::{Duration, Instant};
        let _turn = ONE_CALL.lock().unwrap_or_else(|e| e.into_inner());
        let (alice, me, bob_user) = crate::api::local_test_users();
        let (bob_token, _) = crate::api::Api::new("http://127.0.0.1:8065", None).login("bob", "Passw0rd!123", "").unwrap();
        let dm = alice.direct_channel(&me.id, &bob_user.id).unwrap();
        let person = |token: String| {
            let (tx, rx) = std::sync::mpsc::channel::<Msg>();
            let bus = Bus { tx, ctx: eframe::egui::Context::default() };
            (super::join(alice.websocket_url(), token, dm.id.clone(), bus, 1), rx)
        };
        let until = |rx: &std::sync::mpsc::Receiver<Msg>, what: &dyn Fn(&Ev) -> bool| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(15) {
                match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(Msg { ev: Ev::Call(_, super::Status::Ended(why)), .. }) => panic!("the call ended: {why}"),
                    Ok(m) if what(&m.ev) => return,
                    _ => {}
                }
            }
            panic!("waited too long");
        };
        // bob's ordinary live connection, which says who is talking
        let (tx, live) = std::sync::mpsc::channel::<Msg>();
        let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (url, token, on, bus) = (alice.websocket_url(), bob_token.clone(), alive.clone(), Bus { tx, ctx: eframe::egui::Context::default() });
        std::thread::spawn(move || crate::session::websocket_loop(url, token, on, bus, 1));

        let (a, a_rx) = person(alice.token.clone().unwrap());
        until(&a_rx, &|e| matches!(e, Ev::Call(_, super::Status::Connected)));
        let (b, b_rx) = person(bob_token);
        until(&b_rx, &|e| matches!(e, Ev::Call(_, super::Status::Connected)));
        a.mute(false);
        b.mute(false);
        until(&a_rx, &|e| matches!(e, Ev::CallMic(_, Ok(true))));
        until(&b_rx, &|e| matches!(e, Ev::CallMic(_, Ok(true))));

        // both speak a tone for a while and listen, 20 ms at a time as devices do
        let mut at = 0usize;
        let mut talk = |a_hz: f32, b_hz: f32, frames: usize| -> (Vec<f32>, Vec<f32>) {
            let (mut a_hears, mut b_hears) = (vec![], vec![]);
            let start = Instant::now();
            for i in 0..frames {
                let tone = |hz: f32| (0..FRAME).map(move |k| if hz == 0.0 { 0.0 } else { 0.3 * ((at + k) as f32 * hz * std::f32::consts::TAU / RATE as f32).sin() });
                a.sound.heard.lock().unwrap().extend(tone(a_hz));
                b.sound.heard.lock().unwrap().extend(tone(b_hz));
                at += FRAME;
                let mut out = [0.0; FRAME];
                a.sound.mixer.lock().unwrap().mix(&mut out);
                a_hears.extend(out);
                b.sound.mixer.lock().unwrap().mix(&mut out);
                b_hears.extend(out);
                std::thread::sleep((start + Duration::from_millis(20 * (i as u64 + 1))).saturating_duration_since(Instant::now()));
            }
            (a_hears, b_hears)
        };
        let pitch = |v: &[f32]| v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32 * RATE as f32 / v.len() as f32;
        let (a_hears, b_hears) = talk(440.0, 660.0, 250);
        let last = RATE as usize * 2;
        let (ah, bh) = (&a_hears[a_hears.len() - last..], &b_hears[b_hears.len() - last..]);
        eprintln!("alice hears {} Hz at {} dB, bob hears {} Hz at {} dB", pitch(ah), level(ah), pitch(bh), level(bh));
        assert!((pitch(bh) - 440.0).abs() < 8.0 && level(bh) > -20, "bob hears alice");
        assert!((pitch(ah) - 660.0).abs() < 8.0 && level(ah) > -20, "alice hears bob");
        // the server takes sound that comes and goes for speech, not a steady tone
        for _ in 0..8 {
            talk(440.0, 0.0, 12);
            talk(0.0, 0.0, 12);
        }
        let talking: Vec<String> = live.try_iter().filter_map(|m| match m.ev {
            Ev::Ws(v) if v["event"] == "custom_com.mattermost.calls_user_voice_on" => Some(v["data"]["userID"].as_str()?.to_string()),
            _ => None,
        }).collect();
        assert!(talking.contains(&me.id), "the server says alice is talking: {talking:?}");

        a.mute(true);
        until(&a_rx, &|e| matches!(e, Ev::CallMic(_, Ok(false))));
        let (_, b_hears) = talk(440.0, 660.0, 100);
        assert!(level(&b_hears[RATE as usize..]) < -60, "nothing from alice once she's muted");
        a.mute(false);
        until(&a_rx, &|e| matches!(e, Ev::CallMic(_, Ok(true))));
        let (_, b_hears) = talk(550.0, 0.0, 150);
        let bh = &b_hears[last / 2..];
        assert!((pitch(bh) - 550.0).abs() < 8.0, "and again after unmuting: {}", pitch(bh));
        alive.store(false, std::sync::atomic::Ordering::Relaxed);

        // quitting tells the server at once, so no ghost is left behind to end a later call
        a.leave_now();
        b.leave_now();
        let gone = (0..20).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            alice.plugin_get(&format!("com.mattermost.calls/{}", dm.id)).is_ok_and(|s| crate::session::call_users(&s["call"]).is_empty())
        });
        assert!(gone, "both left at once");
    }
}
