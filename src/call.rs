//! Taking part in a call through the Calls plugin, the way its web client does (see CALLS.md):
//! a websocket of its own, `calls_join`, then WebRTC with the plugin's media server, which
//! starts from a data channel ("calls-dc") so that no microphone is needed to be in the call.
//! Step 1 of CALLS.md: in the call and connected; no sound in or out yet.
use crate::session::{Bus, Ev};
use serde_json::{Value, json};
use std::io::{ErrorKind, Write};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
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
}

/// A call this app is in. Dropping it leaves the call.
pub struct Handle {
    /// Tells this call's messages apart from those of an earlier call in the same channel.
    pub id: u64,
    pub channel: String,
    tx: Sender<Cmd>,
}

impl Handle {
    pub fn leave(&self) {
        let _ = self.tx.send(Cmd::Leave);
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
    std::thread::spawn(move || {
        let end = run(id, &ws_url, &token, &ch, &rx, &bus, sid).err().unwrap_or_default();
        bus.send(sid, Ev::Call(id, Status::Ended(end)));
    });
    Handle { id, channel, tx }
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
}

fn run(id: u64, ws_url: &str, token: &str, channel: &str, rx: &Receiver<Cmd>, bus: &Bus, sid: u64) -> Result<(), String> {
    use tungstenite::client::IntoClientRequest;
    use tungstenite::stream::MaybeTlsStream;
    let mut req = ws_url.into_client_request().map_err(|e| e.to_string())?;
    if let Ok(h) = format!("Bearer {token}").parse() {
        req.headers_mut().insert("Authorization", h);
    }
    let (mut ws, _) = tungstenite::connect(req).map_err(|e| format!("Couldn't reach the server for the call: {e}"))?;
    let tick = Some(Duration::from_millis(5));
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
    loop {
        match rx.try_recv() {
            Ok(Cmd::Leave) | Err(TryRecvError::Disconnected) => {
                let _ = link.send("leave", json!({}));
                let _ = link.ws.close(None);
                return Ok(());
            }
            Err(TryRecvError::Empty) => {}
        }
        // the server's messages for this call
        match link.ws.read() {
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
            let timeout = loop {
                match m.rtc.poll_output().map_err(|e| e.to_string())? {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        let _ = m.socket.send_to(&t.contents, t.destination);
                    }
                    Output::Event(Event::Connected) => bus.send(sid, Ev::Call(id, Status::Connected)),
                    Output::Event(Event::IceConnectionStateChange(IceConnectionState::Disconnected)) => {
                        return Err("The call's connection dropped".into());
                    }
                    Output::Event(_) => {}
                }
            };
            let wait = timeout.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(1), Duration::from_millis(5));
            let _ = m.socket.set_read_timeout(Some(wait));
            buf.resize(2000, 0);
            let input = match m.socket.recv_from(&mut buf) {
                Ok((n, source)) => match buf[..n].try_into() {
                    Ok(contents) => Some(Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination: m.local, contents })),
                    Err(_) => None,
                },
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Some(Input::Timeout(Instant::now())),
                Err(e) => return Err(e.to_string()),
            };
            if let Some(i) = input {
                m.rtc.handle_input(i).map_err(|e| e.to_string())?;
            }
        } else if !conn.is_empty() && started.elapsed() > Duration::from_secs(20) {
            return Err("The server didn't let us into the call".into());
        }
    }
}

/// After the server's join ack: a UDP socket, our address as the ICE candidate, and the offer
/// with the "calls-dc" data channel (which the web client opens to connect without tracks).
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
    let (offer, pending) = change.apply().ok_or("Couldn't prepare the call connection")?;
    link.send_sdp("offer", offer.to_sdp_string())?;
    Ok(Media { rtc, socket, local, pending: Some(pending) })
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
}
