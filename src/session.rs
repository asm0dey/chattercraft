//! One signed-in server: its data, the background calls that fill it and the live websocket.
use crate::api::{Api, ApiError, Channel, Member, Post, Reaction, Team, User};
use eframe::egui;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Ev {
    LoggedIn(String, User),
    LoginFailed(String),
    /// sign-in choices, whether email sign-in is on, server version, its "Report a problem" link
    LoginOptions(Vec<(String, String)>, bool, String, String),
    /// `refresh`: a quiet catch-up after the live connection came back, not a first load.
    Loaded { me: User, teams: Vec<Team>, channels: Vec<Channel>, members: Vec<Member>, prefs: Vec<Value>, refresh: bool },
    Users(Vec<User>),
    Posts(String, Vec<Post>),
    Thread(Vec<Post>),
    Sent(Post),
    DmReady(Channel),
    /// a profile card's user with their status ("online", "away", ...) and last activity time
    Profile(User, String, i64),
    Unread(String, i64, i64),
    Left(String),
    Image(String, Option<egui::ColorImage>),
    Deleted(String, String),
    Ws(Value),
    WsUp(bool),
    Expired,
    Error(String),
    Info(String),
    /// Calls: who is in a call per channel; `all` replaces everything known (the plugin is on).
    Calls { all: bool, list: Vec<(String, Vec<String>)> },
    /// How the call this app is in is going (call id, status).
    Call(u64, crate::call::Status),
    /// The call's microphone was opened (true) or closed, or couldn't be (call id).
    CallMic(u64, Result<bool, String>),
    /// What a search found: (terms, messages newest first or what went wrong).
    SearchDone(String, Result<Vec<Post>, String>),
    /// Slash commands the server suggests for what was typed: (typed, [(command, hint, about)]).
    Commands(String, Vec<(String, String, String)>),
    /// A slash command ran; where to go now, if it says.
    CommandDone(String),
    /// A slash command didn't run: its text goes back to the message box (channel, thread, text, why).
    CommandFailed(String, String, String, String),
    /// A desktop notification about this message was clicked.
    NoteClicked(Box<Post>),
    /// A message a link pointed to (None: can't see it), and the link, for the browser then.
    Permalink(Option<Post>, String),
}

pub struct Msg {
    pub sid: u64,
    pub ev: Ev,
}

#[derive(Clone)]
pub struct Bus {
    pub tx: Sender<Msg>,
    pub ctx: egui::Context,
}

impl Bus {
    pub fn send(&self, sid: u64, ev: Ev) {
        let _ = self.tx.send(Msg { sid, ev });
        self.ctx.request_repaint();
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum Phase {
    SignedOut,
    SigningIn,
    Loading,
    Ready,
}

/// A picture opened in the viewer: its message-size key (`file:<id>` / `url:<address>`), its name,
/// and the file id for Download (pictures from links have none).
#[derive(Clone)]
pub struct Lightbox {
    pub key: String,
    pub name: String,
    pub file_id: Option<String>,
}

pub enum Pic {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

pub struct Session {
    pub sid: u64,
    pub url: String,
    pub api: Api,
    pub phase: Phase,
    pub expired: bool,
    pub me: User,
    pub teams: Vec<Team>,
    pub team: Option<String>,
    pub channels: Vec<Channel>,
    pub members: HashMap<String, Member>,
    pub posts: HashMap<String, Vec<Post>>,
    pub users: HashMap<String, User>,
    pub channel: Option<String>,
    pub thread: Option<String>,
    pub drafts: HashMap<String, String>,
    pub thread_draft: String,
    /// The server has the Calls plugin.
    pub calls_on: bool,
    /// Channels with a call going on → who is in it.
    pub calls: HashMap<String, Vec<String>>,
    /// The call this app is in, and how it's going.
    pub in_call: Option<(crate::call::Handle, crate::call::Status)>,
    /// Our microphone in that call is on.
    pub mic_on: bool,
    /// Who is talking in calls right now.
    pub talking: HashSet<String>,
    /// A message a link pointed to: scrolled to and highlighted until then.
    pub jump: Option<(String, Instant)>,
    /// The "@name" being typed (message box, text after "@"), and the last one asked of the server.
    mention: Option<(&'static str, String)>,
    mention_asked: String,
    /// The server's latest slash command suggestions.
    commands: Vec<(String, String, String)>,
    /// Where a slash command sent us, when that channel isn't in the list yet.
    goto: Option<String>,
    /// Something a slash command asks of the app itself ("settings", "logout").
    pub ask_app: Option<&'static str>,
    /// The message search pane.
    pub search: Search,
    /// The "Find Channels" dialog: what's typed and the chosen row.
    pub finder: Option<(String, usize)>,
    /// (channel, last read time) when the channel was opened with unread messages: the
    /// "New Messages" line goes above the first later post, and stays while the channel is open.
    pub new_messages: Option<(String, i64)>,
    /// Who is typing where: (channel, thread root or "", user) → when the last "typing" event came.
    typing: HashMap<(String, String, String), Instant>,
    /// When this app last told the server the person is typing.
    typed_at: Option<Instant>,
    /// post whose action bar is showing
    pub hovered: Option<String>,
    /// profile card: user id or username, and where it was clicked
    pub profile: Option<(String, egui::Pos2)>,
    /// post being edited: (id, text)
    pub editing: Option<(String, String)>,
    /// post waiting for delete confirmation
    pub deleting: Option<String>,
    /// pictures by key (`file:<id>` / `url:<address>`)
    pub images: HashMap<String, Pic>,
    /// the user's Mattermost preferences, "category/name" → value
    pub prefs: HashMap<String, String>,
    /// user id → (status, last activity ms)
    pub statuses: HashMap<String, (String, i64)>,
    /// keep the channel at its newest message while it loads (until this time)
    pub pin_bottom_until: Option<std::time::Instant>,
    pub error: Option<String>,
    pub ws_up: bool,
    ws_was_up: bool,
    // sign-in form
    pub login_id: String,
    pub password: String,
    pub mfa: String,
    pub pat: String,
    /// single sign-on buttons: (label, path)
    pub sso: Vec<(String, String)>,
    pub server_version: String,
    pub report_link: String,
    /// channels visited before / after the current one (History > Back / Forward)
    back: Vec<String>,
    /// open tabs (channel ids) and the one showing, as the original's closeable tabs
    pub tabs: Vec<String>,
    pub tab: usize,
    /// channel waiting for "Leave Channel" to be confirmed
    pub leaving: Option<String>,
    /// "Add Members": (channel id, username typed so far)
    pub adding_member: Option<(String, String)>,
    /// Remind > Custom: (post id, date "YYYY-MM-DD", time "HH:MM")
    pub custom_reminder: Option<(String, String, String)>,
    /// picture shown large over the chat
    pub lightbox: Option<Lightbox>,
    forward: Vec<String>,
    pub email_login: bool,
    sso_alive: Option<Arc<AtomicBool>>,
    requested_users: HashSet<String>,
    ws_alive: Option<Arc<AtomicBool>>,
    bus: Bus,
}

pub fn err_ev(e: ApiError) -> Ev {
    match e {
        ApiError::Unauthorized => Ev::Expired,
        ApiError::Other(s) => Ev::Error(s),
    }
}

impl Session {
    pub fn new(sid: u64, url: &str, token: Option<String>, bus: Bus) -> Session {
        let mut s = Session {
            sid,
            url: url.to_string(),
            api: Api::new(url, token.clone()),
            phase: Phase::SignedOut,
            expired: false,
            me: User::default(),
            teams: vec![],
            team: None,
            channels: vec![],
            members: HashMap::new(),
            posts: HashMap::new(),
            users: HashMap::new(),
            channel: None,
            thread: None,
            drafts: HashMap::new(),
            thread_draft: String::new(),
            calls_on: false,
            calls: HashMap::new(),
            in_call: None,
            mic_on: false,
            talking: HashSet::new(),
            jump: None,
            mention: None,
            mention_asked: String::new(),
            commands: vec![],
            goto: None,
            ask_app: None,
            finder: None,
            search: Search::default(),
            new_messages: None,
            typing: HashMap::new(),
            typed_at: None,
            hovered: None,
            profile: None,
            editing: None,
            deleting: None,
            images: HashMap::new(),
            prefs: HashMap::new(),
            statuses: HashMap::new(),
            pin_bottom_until: None,
            error: None,
            ws_up: false,
            ws_was_up: false,
            login_id: String::new(),
            password: String::new(),
            mfa: String::new(),
            pat: String::new(),
            sso: vec![],
            server_version: String::new(),
            report_link: String::new(),
            back: vec![],
            tabs: vec![],
            tab: 0,
            leaving: None,
            adding_member: None,
            custom_reminder: None,
            lightbox: None,
            forward: vec![],
            email_login: true,
            sso_alive: None,
            requested_users: HashSet::new(),
            ws_alive: None,
            bus,
        };
        s.spawn(|api| match api.get::<Value>("config/client?format=old") {
            Ok(c) => {
                let s = |k: &str| c[k].as_str().unwrap_or_default().to_string();
                Ev::LoginOptions(crate::sso::providers(&c), s("EnableSignInWithEmail") != "false", s("Version"), s("ReportAProblemLink"))
            }
            Err(_) => Ev::Info(String::new()),
        });
        if token.is_some() {
            s.load();
        }
        s
    }

    fn spawn(&self, f: impl FnOnce(&Api) -> Ev + Send + 'static) {
        let api = self.api.clone();
        let bus = self.bus.clone();
        let sid = self.sid;
        std::thread::spawn(move || bus.send(sid, f(&api)));
    }

    pub fn sign_in(&mut self) {
        self.phase = Phase::SigningIn;
        self.error = None;
        let (l, p, m) = (self.login_id.clone(), std::mem::take(&mut self.password), self.mfa.clone());
        self.spawn(move |api| match api.login(&l, &p, &m) {
            Ok((t, u)) => Ev::LoggedIn(t, u),
            Err(e) => Ev::LoginFailed(e.to_string()),
        });
    }

    pub fn sign_in_with_token(&mut self) {
        self.phase = Phase::SigningIn;
        self.error = None;
        let token = self.pat.trim().to_string();
        self.spawn(move |api| {
            let a = Api::new(&api.base, Some(token.clone()));
            match a.me() {
                Ok(u) => Ev::LoggedIn(token, u),
                Err(ApiError::Unauthorized) => Ev::LoginFailed("That access token was not accepted.".into()),
                Err(e) => Ev::LoginFailed(e.to_string()),
            }
        });
    }

    /// Sign in through the server's single sign-on in the system browser.
    pub fn sign_in_sso(&mut self, path: &str) {
        self.cancel_sso();
        self.phase = Phase::SigningIn;
        self.error = None;
        let alive = Arc::new(AtomicBool::new(true));
        self.sso_alive = Some(alive.clone());
        let path = path.to_string();
        self.spawn(move |api| match crate::sso::run(&api.base, &path, alive) {
            Ok(token) => match Api::new(&api.base, Some(token.clone())).me() {
                Ok(u) => Ev::LoggedIn(token, u),
                Err(e) => Ev::LoginFailed(e.to_string()),
            },
            Err(e) => Ev::LoginFailed(e),
        });
    }

    pub fn cancel_sso(&mut self) {
        if let Some(a) = self.sso_alive.take() {
            a.store(false, Ordering::Relaxed);
        }
    }

    pub fn sso_waiting(&self) -> bool {
        self.sso_alive.is_some() && self.phase == Phase::SigningIn
    }

    pub fn token(&self) -> Option<String> {
        self.api.token.clone()
    }

    pub fn load(&mut self) {
        self.phase = Phase::Loading;
        self.fetch_all(false);
    }

    /// Fetch what changed while the live connection was down, keeping the screen as it is.
    fn catch_up(&mut self) {
        self.fetch_all(true);
        if let Some(cid) = self.channel.clone() {
            self.spawn(move |api| api.posts(&cid).map(|p| Ev::Posts(cid.clone(), p)).unwrap_or_else(err_ev));
        }
        if let Some(r) = self.thread.clone() {
            self.spawn(move |api| api.thread(&r).map(Ev::Thread).unwrap_or_else(err_ev));
        }
    }

    fn fetch_all(&mut self, refresh: bool) {
        self.spawn(|api| {
            // shortcut: no Calls plugin (or an error) just means no call buttons
            let Ok(list) = api.plugin_get(&format!("{CALLS}/channels")) else { return Ev::Info(String::new()) };
            let list = list.as_array().map(|a| a.iter().filter_map(|c| Some((c["channel_id"].as_str()?.to_string(), call_users(&c["call"])))).collect());
            Ev::Calls { all: true, list: list.unwrap_or_default() }
        });
        self.spawn(move |api| {
            let run = || -> Result<Ev, ApiError> {
                let me = api.me()?;
                let teams = api.teams()?;
                let mut seen = HashSet::new();
                let mut channels = vec![];
                let mut members = vec![];
                for t in &teams {
                    for c in api.channels(&t.id)? {
                        if seen.insert(c.id.clone()) {
                            channels.push(c);
                        }
                    }
                    members.extend(api.members(&t.id)?);
                }
                let prefs = api.get::<Vec<Value>>("users/me/preferences").unwrap_or_default();
                Ok(Ev::Loaded { me, teams, channels, members, prefs, refresh })
            };
            run().unwrap_or_else(err_ev)
        });
    }

    pub fn sign_out(&mut self) {
        self.stop_ws();
        let api = self.api.clone();
        std::thread::spawn(move || api.logout());
        self.api.token = None;
        self.phase = Phase::SignedOut;
        self.channels.clear();
        self.teams.clear();
        self.posts.clear();
    }

    pub fn stop_ws(&mut self) {
        if let Some(a) = self.ws_alive.take() {
            a.store(false, Ordering::Relaxed);
        }
    }

    fn start_ws(&mut self) {
        self.stop_ws();
        let alive = Arc::new(AtomicBool::new(true));
        self.ws_alive = Some(alive.clone());
        self.ws_was_up = false;
        let (url, token, bus, sid) = (self.api.websocket_url(), self.token().unwrap_or_default(), self.bus.clone(), self.sid);
        std::thread::spawn(move || websocket_loop(url, token, alive, bus, sid));
    }

    // ---------- derived data ----------

    pub fn unread(&self, c: &Channel) -> bool {
        self.members.get(&c.id).is_some_and(|m| c.total_msg_count > m.msg_count)
    }
    pub fn mentions(&self, c: &Channel) -> i64 {
        self.members.get(&c.id).map_or(0, |m| m.mention_count)
    }
    /// Sum of channel mentions, as AppState does per server (index.js @284674).
    pub fn total_mentions(&self) -> i64 {
        self.channels.iter().map(|c| self.mentions(c)).sum()
    }
    pub fn any_unread(&self) -> bool {
        self.channels.iter().any(|c| self.unread(c))
    }
    pub fn team_mentions(&self, team: &str) -> i64 {
        self.channels.iter().filter(|c| c.team_id == team).map(|c| self.mentions(c)).sum()
    }
    pub fn team_unread(&self, team: &str) -> bool {
        self.channels.iter().any(|c| c.team_id == team && self.unread(c))
    }

    pub fn user_name(&self, id: &str) -> String {
        self.users.get(id).map(|u| u.username.clone()).unwrap_or_else(|| "someone".into())
    }

    /// "alice is typing...", "alice and bob are typing..." for a channel (`root` "") or a thread,
    /// as the web app shows under its message box. A "typing" event lasts 5 seconds.
    pub fn typing_text(&self, channel: &str, root: &str) -> Option<String> {
        let mut names: Vec<String> = self
            .typing
            .iter()
            .filter(|((c, r, _), at)| c == channel && r == root && at.elapsed() < TYPING_LASTS)
            .map(|((_, _, u), _)| self.user_name(u))
            .collect();
        names.sort();
        let last = names.pop()?;
        Some(match names.len() {
            0 => format!("{last} is typing..."),
            _ => format!("{} and {last} are typing...", names.join(", ")),
        })
    }

    /// Tell the server the person is typing, at most every few seconds (as the web app does).
    pub fn typed(&mut self, channel: &str, root: &str) {
        if self.typed_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            return;
        }
        self.typed_at = Some(Instant::now());
        let (me, body) = (self.me.id.clone(), json!({"channel_id": channel, "parent_id": root}));
        self.spawn(move |api| {
            let _ = api.post::<Value>(&format!("users/{me}/typing"), &body);
            Ev::Info(String::new())
        });
    }

    pub fn channel_title(&self, c: &Channel) -> String {
        if c.kind == "D" {
            let other = c.name.split("__").find(|id| *id != self.me.id).unwrap_or(&self.me.id);
            let n = self.user_name(other);
            return if other == self.me.id { format!("{n} (you)") } else { n };
        }
        if c.display_name.is_empty() { c.name.clone() } else { c.display_name.clone() }
    }

    pub fn current_channel(&self) -> Option<&Channel> {
        let id = self.channel.as_ref()?;
        self.channels.iter().find(|c| &c.id == id)
    }

    fn want_users(&mut self, ids: impl IntoIterator<Item = String>) {
        let need: Vec<String> = ids
            .into_iter()
            .filter(|id| !id.is_empty() && !self.users.contains_key(id) && self.requested_users.insert(id.clone()))
            .collect();
        if need.is_empty() {
            return;
        }
        self.spawn(move |api| api.users_by_ids(&need).map(Ev::Users).unwrap_or_else(err_ev));
    }

    // ---------- actions ----------

    /// The channel viewed most recently (by the server's `last_viewed_at`, so a channel read in
    /// the web or mobile app counts too), within a team or anywhere.
    fn last_viewed(&self, team: Option<&str>) -> Option<String> {
        self.channels
            .iter()
            .filter(|c| team.is_none_or(|t| c.team_id == t))
            .filter_map(|c| self.members.get(&c.id).map(|m| (m.last_viewed_at, &c.id)))
            .filter(|(at, _)| *at > 0)
            .max()
            .map(|(_, id)| id.clone())
    }

    pub fn select_team(&mut self, team: &str) {
        self.team = Some(team.to_string());
        // the channel last open in this team, else Town Square, as the original opens it
        let saved = crate::config::LastOpen::get(&self.url).channels.get(team).cloned();
        let first = saved.filter(|c| self.channels.iter().any(|x| &x.id == c)).or_else(|| {
            self.channels
                .iter()
                .filter(|c| c.team_id == team && (c.kind == "O" || c.kind == "P"))
                .min_by_key(|c| (c.name != "town-square", c.display_name.to_lowercase()))
                .map(|c| c.id.clone())
        });
        if let Some(id) = first {
            self.open_channel(&id);
        }
    }

    pub fn open_channel(&mut self, id: &str) {
        if let Some(prev) = self.channel.clone().filter(|c| c != id) {
            self.back.push(prev);
            self.forward.clear();
        }
        self.show_channel(id);
    }

    /// History > Back: the channel before this one.
    pub fn go_back(&mut self) {
        if let Some(id) = self.back.pop() {
            if let Some(cur) = self.channel.clone() {
                self.forward.push(cur);
            }
            self.show_channel(&id);
        }
    }

    /// History > Forward.
    pub fn go_forward(&mut self) {
        if let Some(id) = self.forward.pop() {
            if let Some(cur) = self.channel.clone() {
                self.back.push(cur);
            }
            self.show_channel(&id);
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Next/previous channel in the sidebar's order (Window > Select Next / Previous Tab).
    pub fn step_channel(&mut self, delta: isize) {
        let team = self.team.clone().unwrap_or_default();
        let mut ids: Vec<(String, String)> = self
            .channels
            .iter()
            .filter(|c| (c.kind == "O" || c.kind == "P") && c.team_id == team)
            .map(|c| (self.channel_title(c).to_lowercase(), c.id.clone()))
            .collect();
        ids.sort();
        let Some(at) = ids.iter().position(|(_, id)| Some(id) == self.channel.as_ref()) else { return };
        let next = (at as isize + delta).rem_euclid(ids.len() as isize) as usize;
        let id = ids[next].1.clone();
        self.open_channel(&id);
    }

    /// View > Reload / Clear Cache and Reload: fetch everything again.
    pub fn reload(&mut self, clear_cache: bool) {
        if clear_cache {
            self.images.clear();
            self.posts.clear();
        }
        if self.phase == Phase::Ready {
            self.load();
        }
    }

    // ---------- tabs ----------

    /// Right-click > Open in New Tab.
    pub fn open_in_new_tab(&mut self, id: &str) {
        if let Some(prev) = self.channel.clone() {
            self.back.push(prev);
        }
        self.tabs.push(id.to_string());
        self.tab = self.tabs.len() - 1;
        self.show_channel(id);
    }

    pub fn select_tab(&mut self, i: usize) {
        if let Some(id) = self.tabs.get(i).cloned() {
            self.tab = i;
            self.show_channel(&id);
        }
    }

    /// Closes a tab; the last one stays.
    pub fn close_tab(&mut self, i: usize) {
        if self.tabs.len() <= 1 || i >= self.tabs.len() {
            return;
        }
        self.tabs.remove(i);
        if self.tab > i || self.tab >= self.tabs.len() {
            self.tab = self.tab.saturating_sub(1);
        }
        let id = self.tabs[self.tab].clone();
        if self.channel.as_deref() != Some(&id) {
            self.show_channel(&id);
        }
    }

    // ---------- channel menu ----------

    pub fn is_favorite(&self, channel: &str) -> bool {
        self.pref("favorite_channel", channel) == Some("true")
    }

    pub fn set_favorite(&mut self, channel: &str, on: bool) {
        if on {
            self.set_pref("favorite_channel", channel, "true");
        } else {
            self.delete_pref("favorite_channel", channel);
        }
    }

    pub fn is_muted(&self, channel: &str) -> bool {
        self.members.get(channel).is_some_and(|m| m.notify_props["mark_unread"].as_str() == Some("mention"))
    }

    /// Mute Channel: only mentions mark it unread (notify_props.mark_unread = "mention").
    pub fn set_muted(&mut self, channel: &str, on: bool) {
        let value = if on { "mention" } else { "all" };
        if let Some(m) = self.members.get_mut(channel) {
            if !m.notify_props.is_object() {
                m.notify_props = json!({});
            }
            m.notify_props["mark_unread"] = json!(value);
        }
        let body = json!({"user_id": self.me.id, "channel_id": channel, "mark_unread": value});
        let path = format!("channels/{channel}/members/{}/notify_props", self.me.id);
        self.spawn(move |api| api.send_json(reqwest::Method::PUT, &path, &body).map(|_| Ev::Info(String::new())).unwrap_or_else(err_ev));
    }

    /// Channel > Mark as Unread: unread from its newest message.
    pub fn mark_channel_unread(&mut self, channel: &str) {
        let (me, cid) = (self.me.id.clone(), channel.to_string());
        self.spawn(move |api| {
            let latest = api.get::<Value>(&format!("channels/{cid}/posts?per_page=1")).ok();
            let Some(post) = latest.as_ref().and_then(|v| v["order"][0].as_str()) else { return Ev::Info(String::new()) };
            match api.send_json(reqwest::Method::POST, &format!("users/{me}/posts/{post}/set_unread"), &json!({})) {
                Ok(v) => Ev::Unread(cid, v["msg_count"].as_i64().unwrap_or(0), v["mention_count"].as_i64().unwrap_or(0)),
                Err(e) => err_ev(e),
            }
        });
    }

    pub fn leave_channel(&mut self, channel: &str) {
        let path = format!("channels/{channel}/members/{}", self.me.id);
        let cid = channel.to_string();
        self.spawn(move |api| api.delete(&path).map(|_| Ev::Left(cid.clone())).unwrap_or_else(err_ev));
    }

    pub fn add_member(&mut self, channel: &str, username: &str) {
        let (cid, name) = (channel.to_string(), username.trim().trim_start_matches('@').to_string());
        self.spawn(move |api| {
            let added = api.user_by_username(&name).and_then(|u| api.post::<Value>(&format!("channels/{cid}/members"), &json!({"user_id": u.id})));
            match added {
                Ok(_) => Ev::Info(format!("Added @{name} to the channel")),
                Err(e) => Ev::Error(format!("Could not add @{name}: {e}")),
            }
        });
    }

    /// Close Conversation: hides a direct or group message from the sidebar, as the web app does.
    pub fn close_conversation(&mut self, channel: &str) {
        let Some(c) = self.channels.iter().find(|c| c.id == channel).cloned() else { return };
        if c.kind == "D" {
            let other = c.name.split("__").find(|id| *id != self.me.id).unwrap_or(&self.me.id).to_string();
            self.set_pref("direct_channel_show", &other, "false");
        } else {
            self.set_pref("group_channel_show", channel, "false");
        }
        self.after_removed(channel);
    }

    /// Whether a direct or group message was closed (and has no new message since).
    pub fn is_hidden(&self, c: &Channel) -> bool {
        let hidden = match c.kind.as_str() {
            "D" => {
                let other = c.name.split("__").find(|id| *id != self.me.id).unwrap_or(&self.me.id);
                self.pref("direct_channel_show", other) == Some("false")
            }
            "G" => self.pref("group_channel_show", &c.id) == Some("false"),
            _ => false,
        };
        hidden && !self.unread(c)
    }

    /// Link to a channel, as the web app's "Copy Link".
    pub fn channel_link(&self, c: &Channel) -> String {
        let team = self.teams.iter().find(|t| Some(&t.id) == self.team.as_ref()).map(|t| t.name.as_str()).unwrap_or("_redirect");
        match c.kind.as_str() {
            "D" => format!("{}/{team}/messages/@{}", self.api.base, self.channel_title(c).trim_end_matches(" (you)")),
            "G" => format!("{}/{team}/messages/{}", self.api.base, c.name),
            _ => format!("{}/{team}/channels/{}", self.api.base, c.name),
        }
    }

    fn delete_pref(&mut self, category: &str, name: &str) {
        self.prefs.remove(&format!("{category}/{name}"));
        let body = json!([{"user_id": self.me.id, "category": category, "name": name, "value": "true"}]);
        let path = format!("users/{}/preferences/delete", self.me.id);
        self.spawn(move |api| api.send_json(reqwest::Method::POST, &path, &body).map(|_| Ev::Info(String::new())).unwrap_or_else(err_ev));
    }

    /// A channel left or closed: drop its tabs and, if it was showing, go to the team's default.
    fn after_removed(&mut self, channel: &str) {
        self.tabs.retain(|t| t != channel);
        if self.tabs.is_empty() {
            self.tab = 0;
        } else {
            self.tab = self.tab.min(self.tabs.len() - 1);
        }
        if self.channel.as_deref() == Some(channel) {
            self.channel = None;
            if let Some(next) = self.tabs.get(self.tab).cloned() {
                self.show_channel(&next);
            } else if let Some(team) = self.team.clone() {
                self.select_team(&team);
            }
        }
    }

    fn show_channel(&mut self, id: &str) {
        self.channel = Some(id.to_string());
        if self.tabs.is_empty() {
            self.tabs.push(id.to_string());
            self.tab = 0;
        } else {
            self.tab = self.tab.min(self.tabs.len() - 1);
            self.tabs[self.tab] = id.to_string();
        }
        if let Some(team) = &self.team {
            crate::config::LastOpen::remember(&self.url, team, id);
        }
        self.thread = None;
        self.new_messages = None;
        self.note_new_messages(id);
        let cid = id.to_string();
        self.spawn(move |api| api.posts(&cid).map(|p| Ev::Posts(cid.clone(), p)).unwrap_or_else(err_ev));
        self.mark_viewed(id);
    }

    /// The sound to play with a desktop notification, from the user's notification settings
    /// on the server (the web app's Settings > Notifications); None when sounds are off.
    pub fn notification_sound(&self) -> Option<String> {
        let p = &self.me.notify_props;
        if p["desktop_sound"].as_str() == Some("false") {
            return None;
        }
        Some(p["desktop_notification_sound"].as_str().filter(|s| !s.is_empty()).unwrap_or("Bing").to_string())
    }

    /// Change notification settings on the server, in one request.
    pub fn set_notify_props(&mut self, props: &[(&str, &str)]) {
        // the server replaces all notification settings at once: never send a partial set
        if !self.me.notify_props.is_object() {
            return;
        }
        for (k, v) in props {
            self.me.notify_props[*k] = json!(v);
        }
        let body = json!({"notify_props": self.me.notify_props});
        self.spawn(move |api| {
            api.send_json(reqwest::Method::PUT, "users/me/patch", &body).map(|_| Ev::Info(String::new())).unwrap_or_else(err_ev)
        });
    }

    /// The window came to the front: messages that arrived in the open channel while it was in
    /// the background are now on screen, so they count as read (as in the web app).
    pub fn window_focused(&mut self) {
        if let Some(c) = self.current_channel().filter(|c| self.unread(c) || self.mentions(c) > 0) {
            let id = c.id.clone();
            self.mark_viewed(&id);
        }
    }

    /// Remember where the unread messages of a channel start, unless already noted for it.
    fn note_new_messages(&mut self, id: &str) {
        if self.new_messages.as_ref().is_some_and(|(c, _)| c == id) {
            return;
        }
        if let (Some(c), Some(m)) = (self.channels.iter().find(|c| c.id == id), self.members.get(id)) {
            if self.unread(c) {
                self.new_messages = Some((id.to_string(), m.last_viewed_at));
            }
        }
    }

    pub fn mark_viewed(&mut self, id: &str) {
        if let Some(m) = self.members.get_mut(id) {
            m.last_viewed_at = chrono::Utc::now().timestamp_millis();
        }
        let total = self.channels.iter().find(|c| c.id == id).map(|c| c.total_msg_count);
        if let (Some(m), Some(t)) = (self.members.get_mut(id), total) {
            m.msg_count = t;
            m.mention_count = 0;
        }
        // the web app reports every channel switch too
        let cid = id.to_string();
        self.spawn(move |api| api.view_channel(&cid).map(|_| Ev::Info(String::new())).unwrap_or_else(err_ev));
    }

    pub fn open_thread(&mut self, root: &str) {
        self.thread = Some(root.to_string());
        self.thread_draft.clear();
        let r = root.to_string();
        self.spawn(move |api| api.thread(&r).map(|p| Ev::Thread(p)).unwrap_or_else(err_ev));
    }

    pub fn send(&mut self, channel: &str, text: &str, root: &str) {
        // as in the web app, a space before the "/" sends it as a message
        if text.starts_with('/') && text.trim().len() > 1 {
            return self.run_command(channel, text.trim(), root);
        }
        let (c, t, r) = (channel.to_string(), text.trim().to_string(), root.to_string());
        if t.is_empty() {
            return;
        }
        self.spawn(move |api| api.create_post(&c, &t, &r).map(Ev::Sent).unwrap_or_else(err_ev));
    }

    pub fn download(&self, file_id: &str, name: &str, folder: &str) {
        let (id, folder) = (file_id.to_string(), std::path::PathBuf::from(folder));
        let name = std::path::Path::new(name).file_name().map(|n| n.to_owned()).unwrap_or_else(|| "download".into());
        self.spawn(move |api| match api.download(&id) {
            Ok(bytes) => {
                let _ = std::fs::create_dir_all(&folder);
                let path = folder.join(&name);
                match std::fs::write(&path, bytes) {
                    Ok(_) => Ev::Info(format!("Saved {}", path.display())),
                    Err(e) => Ev::Error(format!("Could not save the file: {e}")),
                }
            }
            Err(e) => err_ev(e),
        });
    }

    /// Starts loading a picture once; it shows up in `images` when ready.
    pub fn load_image(&mut self, key: &str) {
        if self.images.contains_key(key) {
            return;
        }
        self.images.insert(key.to_string(), Pic::Loading);
        let key = key.to_string();
        self.spawn(move |api| {
            // the picture viewer gets a sharper copy than a message does
            let (w, h) = if key.starts_with("full:") { (2560, 1600) } else { (960, 720) };
            let img = api.image_bytes(&key).ok().and_then(|b| decode_image(&b)).map(|i| {
                let i = i.thumbnail(w, h).to_rgba8();
                egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw())
            });
            Ev::Image(key, img)
        });
    }

    fn merge_prefs(&mut self, list: Vec<Value>) {
        for p in list {
            let (c, n, v) = (p["category"].as_str(), p["name"].as_str(), p["value"].as_str());
            if let (Some(c), Some(n), Some(v)) = (c, n, v) {
                self.prefs.insert(format!("{c}/{n}"), v.to_string());
            }
        }
    }

    pub fn pref(&self, category: &str, name: &str) -> Option<&str> {
        self.prefs.get(&format!("{category}/{name}")).map(String::as_str)
    }

    /// Saves one of the user's Mattermost preferences (shared with the web and mobile apps).
    pub fn set_pref(&mut self, category: &str, name: &str, value: &str) {
        self.prefs.insert(format!("{category}/{name}"), value.to_string());
        let body = json!([{"user_id": self.me.id, "category": category, "name": name, "value": value}]);
        let me = self.me.id.clone();
        self.spawn(move |api| {
            let r = api.send_json(reqwest::Method::PUT, &format!("users/{me}/preferences"), &body);
            r.map(|_| Ev::Info(String::new())).unwrap_or_else(err_ev)
        });
    }

    /// Follow or stop following a thread (Collapsed Reply Threads).
    pub fn set_following(&mut self, post: &str, follow: bool) {
        if let Some(p) = self.post_mut(post) {
            p.is_following = Some(follow);
        }
        let path = format!("users/{}/teams/{}/threads/{post}/following", self.me.id, self.team.clone().unwrap_or_default());
        self.spawn(move |api| {
            let m = if follow { reqwest::Method::PUT } else { reqwest::Method::DELETE };
            api.send_json(m, &path, &json!({})).map(|_| Ev::Info(String::new())).unwrap_or_else(err_ev)
        });
    }

    /// "Mark as Unread": the channel reads as unread from this message on.
    /// Remind: the server reminds you of the message at `at` (Unix seconds).
    pub fn set_reminder(&mut self, post: &str, at: i64) {
        let (me, id) = (self.me.id.clone(), post.to_string());
        let when = chrono::DateTime::from_timestamp(at, 0)
            .map(|t| t.with_timezone(&chrono::Local).format(if self.clock_24h() { "%a, %H:%M" } else { "%a, %-I:%M %p" }).to_string())
            .unwrap_or_default();
        self.spawn(move |api| api.set_reminder(&me, &id, at).map(|_| Ev::Info(format!("Reminder set for {when}"))).unwrap_or_else(err_ev));
    }

    pub fn mark_unread(&mut self, post: &str) {
        let Some(cid) = self.find_post(post).map(|p| p.channel_id.clone()) else { return };
        let path = format!("users/{}/posts/{post}/set_unread", self.me.id);
        self.spawn(move |api| match api.send_json(reqwest::Method::POST, &path, &json!({})) {
            Ok(v) => Ev::Unread(cid, v["msg_count"].as_i64().unwrap_or(0), v["mention_count"].as_i64().unwrap_or(0)),
            Err(e) => err_ev(e),
        });
    }

    pub fn is_saved(&self, post: &str) -> bool {
        self.pref("flagged_post", post) == Some("true")
    }

    /// "Save Message" (the web app's saved messages, kept as `flagged_post` preferences).
    pub fn set_saved(&mut self, post: &str, save: bool) {
        if save {
            self.set_pref("flagged_post", post, "true");
            return;
        }
        self.delete_pref("flagged_post", post);
    }

    /// The user's theme for the current team (a team-specific one wins), if any.
    pub fn theme(&self) -> Option<crate::theme::Theme> {
        let team = self.team.clone().unwrap_or_default();
        self.pref("theme", &team).or_else(|| self.pref("theme", "")).and_then(crate::theme::Theme::from_json)
    }

    /// Hide join/leave messages ("Enable Join/Leave Messages" off).
    pub fn hide_join_leave(&self) -> bool {
        self.pref("advanced_settings", "join_leave") == Some("false")
    }

    pub fn clock_24h(&self) -> bool {
        self.pref("display_settings", "use_military_time") != Some("false")
    }

    pub fn find_post(&self, id: &str) -> Option<&Post> {
        self.posts.values().flat_map(|v| v.iter()).find(|p| p.id == id)
    }

    fn post_mut(&mut self, id: &str) -> Option<&mut Post> {
        self.posts.values_mut().flat_map(|v| v.iter_mut()).find(|p| p.id == id)
    }

    fn set_reaction(&mut self, r: Reaction, add: bool) {
        if let Some(p) = self.post_mut(&r.post_id) {
            let list = &mut p.metadata.reactions;
            list.retain(|x| !(x.user_id == r.user_id && x.emoji_name == r.emoji_name));
            if add {
                list.push(r);
            }
        }
    }

    pub fn toggle_reaction(&mut self, post: &str, emoji: &str) {
        let mine = self
            .find_post(post)
            .is_some_and(|p| p.metadata.reactions.iter().any(|r| r.user_id == self.me.id && r.emoji_name == emoji));
        let r = Reaction { user_id: self.me.id.clone(), post_id: post.into(), emoji_name: emoji.into() };
        self.set_reaction(r, !mine);
        let (me, post, emoji) = (self.me.id.clone(), post.to_string(), emoji.to_string());
        self.spawn(move |api| {
            let res = if mine { api.unreact(&post, &emoji) } else { api.react(&me, &post, &emoji) };
            res.map(|_| Ev::Info(String::new())).unwrap_or_else(err_ev)
        });
    }

    pub fn save_edit(&mut self) {
        let Some((id, text)) = self.editing.take() else { return };
        if text.trim().is_empty() {
            self.deleting = Some(id);
            return;
        }
        self.spawn(move |api| api.edit_post(&id, text.trim()).map(Ev::Sent).unwrap_or_else(err_ev));
    }

    pub fn confirm_delete(&mut self) {
        let Some(id) = self.deleting.take() else { return };
        let cid = self.find_post(&id).map(|p| p.channel_id.clone()).unwrap_or_default();
        self.spawn(move |api| api.delete_post(&id).map(|_| Ev::Deleted(cid.clone(), id.clone())).unwrap_or_else(err_ev));
    }

    pub fn set_pinned(&mut self, id: &str, pin: bool) {
        if let Some(p) = self.post_mut(id) {
            p.is_pinned = pin;
        }
        let id = id.to_string();
        self.spawn(move |api| api.pin(&id, pin).map(|_| Ev::Info(String::new())).unwrap_or_else(err_ev));
    }

    /// Link to a message, as the web app's "Copy Link": <server>/<team>/pl/<post id>.
    pub fn permalink(&self, id: &str) -> String {
        let team = self.teams.iter().find(|t| Some(&t.id) == self.team.as_ref()).map(|t| t.name.as_str()).unwrap_or("_redirect");
        format!("{}/{team}/pl/{id}", self.api.base)
    }

    /// Profile card for a user id or @username.
    pub fn show_profile(&mut self, key: &str, at: egui::Pos2) {
        let key = key.trim_start_matches('@').to_string();
        let id = self.user_by_key(&key).map(|u| u.id.clone());
        let k = key.clone();
        // always refresh: the card shows the latest status, time zone and email
        self.spawn(move |api| {
            let user = match id {
                Some(id) => api.get::<User>(&format!("users/{id}")),
                None => api.user_by_username(&k),
            };
            match user {
                Ok(u) => {
                    let st: Value = api.get(&format!("users/{}/status", u.id)).unwrap_or_default();
                    let status = st["status"].as_str().unwrap_or("offline").to_string();
                    Ev::Profile(u, status, st["last_activity_at"].as_i64().unwrap_or(0))
                }
                Err(e) => err_ev(e),
            }
        });
        self.profile = Some((key, at));
    }

    pub fn user_by_key(&self, key: &str) -> Option<&User> {
        self.users.get(key).or_else(|| self.users.values().find(|u| u.username == key))
    }

    /// Opens (or creates) the direct message channel with a user.
    pub fn open_dm(&mut self, user_id: &str) {
        self.profile = None;
        let need = if user_id == self.me.id { 2 } else { 1 };
        if let Some(c) = self.channels.iter().find(|c| c.kind == "D" && c.name.split("__").filter(|x| *x == user_id).count() >= need) {
            let id = c.id.clone();
            self.open_channel(&id);
            return;
        }
        let (me, other) = (self.me.id.clone(), user_id.to_string());
        self.spawn(move |api| api.direct_channel(&me, &other).map(Ev::DmReady).unwrap_or_else(err_ev));
    }

    /// `new_reply`: a reply that just arrived, so its root's reply count goes up.
    fn add_post(&mut self, p: Post, new_reply: bool) {
        let list = self.posts.entry(p.channel_id.clone()).or_default();
        if let Some(old) = list.iter_mut().find(|x| x.id == p.id) {
            *old = p;
        } else {
            let root = p.root_id.clone();
            list.push(p);
            list.sort_by_key(|x| x.create_at);
            if let Some(r) = list.iter_mut().find(|x| x.id == root && new_reply) {
                r.reply_count += 1;
            }
        }
    }

    /// Applies a background result. Returns a desktop notification to show, if any.
    pub fn apply(&mut self, ev: Ev, focused_here: bool) -> Option<Note> {
        match ev {
            Ev::LoggedIn(token, me) => {
                self.sso_alive = None;
                self.api.token = Some(token);
                self.me = me;
                self.expired = false;
                self.password.clear();
                self.pat.clear();
                self.load();
            }
            Ev::LoginFailed(e) => {
                self.sso_alive = None;
                self.phase = Phase::SignedOut;
                // empty = cancelled by the user
                self.error = Some(e).filter(|e| !e.is_empty());
            }
            Ev::LoginOptions(sso, email, version, report) => {
                self.server_version = version;
                self.report_link = report;
                self.sso = sso;
                self.email_login = email;
            }
            Ev::Loaded { me, teams, channels, members, prefs, refresh } => {
                self.merge_prefs(prefs);
                self.me = me.clone();
                self.users.insert(me.id.clone(), me);
                self.teams = teams;
                self.channels = channels;
                self.members = members.into_iter().map(|m| (m.channel_id.clone(), m)).collect();
                let dm_users: Vec<String> = self
                    .channels
                    .iter()
                    .filter(|c| c.kind == "D")
                    .flat_map(|c| c.name.split("__").map(String::from).collect::<Vec<_>>())
                    .collect();
                self.want_users(dm_users);
                if refresh {
                    if let Some(to) = self.goto.take() {
                        self.go_to(&to);
                        return None;
                    }
                    // the open channel was read on screen while the connection was down
                    if let Some(c) = self.channel.clone().filter(|_| focused_here) {
                        self.mark_viewed(&c);
                    }
                    return None;
                }
                self.phase = Phase::Ready;
                self.expired = false;
                self.error = None;
                // first load: the team and channel open when the app was last closed
                if self.team.is_none() {
                    let last = crate::config::LastOpen::get(&self.url);
                    if self.teams.iter().any(|t| t.id == last.team) {
                        self.channel = last.channels.get(&last.team).cloned().filter(|c| self.channels.iter().any(|x| &x.id == c));
                        self.team = Some(last.team);
                    }
                }
                // nothing saved yet (first start): the channel with the newest viewed messages
                if self.team.is_none() {
                    self.channel = self.last_viewed(None);
                    self.team = self.current_channel().map(|c| c.team_id.clone()).filter(|t| !t.is_empty());
                }
                let team = self
                    .team
                    .clone()
                    .filter(|t| self.teams.iter().any(|x| &x.id == t))
                    .or_else(|| self.teams.first().map(|t| t.id.clone()));
                if let Some(t) = team {
                    match self.channel.clone().filter(|c| self.channels.iter().any(|x| &x.id == c)) {
                        Some(c) => {
                            self.team = Some(t);
                            self.open_channel(&c);
                        }
                        None => self.select_team(&t),
                    }
                }
                self.start_ws();
            }
            Ev::Users(us) => {
                for u in us {
                    self.users.insert(u.id.clone(), u);
                }
            }
            Ev::Posts(cid, mut ps) => {
                self.want_users(ps.iter().map(|p| p.user_id.clone()).collect::<Vec<_>>());
                if self.channel.as_deref() == Some(&cid) {
                    self.pin_bottom_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(3));
                    // a linked message older than the newest page: show it in its thread pane
                    if let Some((id, _)) = self.jump.clone().filter(|(id, _)| !ps.iter().any(|p| &p.id == id)) {
                        if self.thread.is_none() {
                            self.open_thread(&id);
                        }
                    }
                }
                // this page has no thread replies: keep those of the thread that's open
                if let (Some(root), Some(old)) = (&self.thread, self.posts.remove(&cid)) {
                    let have: HashSet<String> = ps.iter().map(|p| p.id.clone()).collect();
                    ps.extend(old.into_iter().filter(|p| (&p.root_id == root || &p.id == root) && !have.contains(&p.id)));
                    ps.sort_by_key(|p| p.create_at);
                }
                self.posts.insert(cid, ps);
            }
            Ev::Thread(ps) => {
                self.want_users(ps.iter().map(|p| p.user_id.clone()).collect::<Vec<_>>());
                for p in ps {
                    self.add_post(p, false);
                }
            }
            Ev::Sent(p) => self.add_post(p, true),
            Ev::Image(key, img) => {
                let pic = match img {
                    Some(i) => Pic::Ready(self.bus.ctx.load_texture(&key, i, egui::TextureOptions::LINEAR)),
                    None => Pic::Failed,
                };
                self.images.insert(key, pic);
            }
            Ev::Left(cid) => {
                self.channels.retain(|c| c.id != cid);
                self.members.remove(&cid);
                self.after_removed(&cid);
            }
            Ev::Unread(cid, msgs, mentions) => {
                if let Some(m) = self.members.get_mut(&cid) {
                    m.msg_count = msgs;
                    m.mention_count = mentions;
                }
            }
            Ev::Profile(u, status, last) => {
                self.statuses.insert(u.id.clone(), (status, last));
                self.users.insert(u.id.clone(), u);
            }
            Ev::DmReady(c) => {
                let id = c.id.clone();
                if !self.channels.iter().any(|x| x.id == id) {
                    self.members.insert(id.clone(), Member { channel_id: id.clone(), msg_count: c.total_msg_count, mention_count: 0, last_viewed_at: 0, notify_props: Value::Null });
                    self.channels.push(c);
                }
                self.open_channel(&id);
            }
            Ev::Deleted(cid, id) => {
                if let Some(list) = self.posts.get_mut(&cid) {
                    list.retain(|x| x.id != id && x.root_id != id);
                }
                if self.thread.as_deref() == Some(&id) {
                    self.thread = None;
                }
            }
            Ev::Call(id, status) => {
                let ours = self.in_call.as_ref().is_some_and(|(h, _)| h.id == id);
                if ours {
                    if let crate::call::Status::Ended(why) = &status {
                        self.mic_on = false;
                        if !why.is_empty() {
                            self.error = Some(why.clone());
                        }
                        self.in_call = None;
                    } else if let Some((_, s)) = self.in_call.as_mut() {
                        *s = status;
                    }
                }
            }
            Ev::SearchDone(asked, found) => {
                // an earlier search's late answer is dropped
                if asked == self.search.asked {
                    if let Ok(v) = &found {
                        self.want_users(v.iter().map(|p| p.user_id.clone()).collect::<Vec<_>>());
                    }
                    self.search.busy = false;
                    self.search.found = Some(found);
                }
            }
            Ev::Commands(typed, list) => {
                if typed == self.mention_asked {
                    self.commands = list;
                }
            }
            Ev::CommandDone(to) => {
                if !to.is_empty() && !self.go_to(&to) {
                    // a channel just joined: it's in the list after a refresh
                    self.goto = Some(to);
                    self.fetch_all(true);
                }
            }
            Ev::CommandFailed(channel, root, text, _) => {
                let draft = if root.is_empty() { self.drafts.entry(channel).or_default() } else { &mut self.thread_draft };
                if draft.is_empty() {
                    *draft = text;
                }
            }
            Ev::NoteClicked(p) => self.go_to_post(*p),
            Ev::Permalink(post, link) => {
                let channel = post.as_ref().and_then(|p| self.channels.iter().find(|c| c.id == p.channel_id).cloned());
                let (Some(p), Some(c)) = (post, channel) else {
                    // not a channel this account is in (or no longer there): the web app can say why
                    self.bus.ctx.open_url(egui::OpenUrl::new_tab(link));
                    return None;
                };
                if !c.team_id.is_empty() {
                    self.team = Some(c.team_id.clone());
                }
                self.open_channel(&c.id);
                if !p.root_id.is_empty() {
                    self.open_thread(&p.root_id);
                }
                self.jump = Some((p.id, Instant::now() + Duration::from_secs(5)));
            }
            Ev::CallMic(id, on) => {
                if self.in_call.as_ref().is_some_and(|(h, _)| h.id == id) {
                    self.mic_on = on.unwrap_or(false);
                }
            }
            Ev::Calls { all, list } => {
                if all {
                    self.calls_on = true;
                    self.calls.clear();
                }
                for (cid, users) in list {
                    if users.is_empty() {
                        self.calls.remove(&cid);
                    } else {
                        self.want_users(users.clone());
                        self.calls.insert(cid, users);
                    }
                }
            }
            Ev::WsUp(up) => {
                // a reconnect, not the first connect: events sent meanwhile were missed
                if up && self.ws_was_up {
                    self.catch_up();
                }
                self.ws_was_up |= up;
                self.ws_up = up;
            }
            Ev::Expired => {
                self.expired = true;
                self.stop_ws();
                self.phase = Phase::SignedOut;
                self.error = Some("Session Expired: Please sign in to continue receiving notifications.".into());
            }
            Ev::Error(e) => {
                if self.phase == Phase::Loading {
                    self.phase = Phase::SignedOut;
                }
                self.error = Some(e);
            }
            Ev::Info(_) => {}
            Ev::Ws(v) => return self.apply_ws(v, focused_here),
        }
        None
    }

    fn apply_ws(&mut self, v: Value, focused_here: bool) -> Option<Note> {
        let event = v["event"].as_str().unwrap_or_default();
        let data = &v["data"];
        let post_of = |d: &Value| d["post"].as_str().and_then(|s| serde_json::from_str::<Post>(s).ok());
        match event {
            "custom_com.mattermost.calls_user_voice_on" => {
                self.talking.insert(data["userID"].as_str()?.to_string());
            }
            "custom_com.mattermost.calls_user_voice_off" | "custom_com.mattermost.calls_user_muted" => {
                self.talking.remove(data["userID"].as_str()?);
            }
            "custom_com.mattermost.calls_user_unmuted" => {}
            // something changed about a call (started, ended, someone joined or left): ask again
            e if e.starts_with("custom_com.mattermost.calls_") => {
                let cid = v["broadcast"]["channel_id"].as_str().or(data["channelID"].as_str()).filter(|c| !c.is_empty())?.to_string();
                self.spawn(move |api| match api.plugin_get(&format!("{CALLS}/{cid}")) {
                    Ok(c) => Ev::Calls { all: false, list: vec![(cid, call_users(&c["call"]))] },
                    Err(_) => Ev::Info(String::new()),
                });
            }
            "typing" => {
                let (cid, user) = (v["broadcast"]["channel_id"].as_str()?, data["user_id"].as_str()?);
                if user != self.me.id {
                    self.want_users([user.to_string()]);
                    let root = data["parent_id"].as_str().unwrap_or_default();
                    self.typing.insert((cid.into(), root.into(), user.into()), Instant::now());
                    // wake up again to take the line away when nobody types any more
                    self.bus.ctx.request_repaint_after(TYPING_LASTS);
                }
            }
            "posted" => {
                let p = post_of(data)?;
                let cid = p.channel_id.clone();
                self.typing.retain(|(c, _, u), at| !(c == &cid && u == &p.user_id) && at.elapsed() < TYPING_LASTS);
                let mine = p.user_id == self.me.id;
                self.want_users([p.user_id.clone()]);
                let sender = data["sender_name"].as_str().unwrap_or_default().trim_start_matches('@').to_string();
                let text = p.message.clone();
                let about = p.clone();
                self.add_post(p, true);
                if let Some(c) = self.channels.iter_mut().find(|c| c.id == cid) {
                    c.total_msg_count += 1;
                } else {
                    // a new channel or DM appeared: refresh the lists
                    self.fetch_all(true);
                    return None;
                }
                let viewing = focused_here && self.channel.as_deref() == Some(&cid);
                if !viewing && !mine && self.channel.as_deref() == Some(&cid) {
                    // read up to here; the line shows above this message when the window is back
                    if let Some(m) = self.members.get(&cid) {
                        if self.new_messages.as_ref().is_none_or(|(c, _)| c != &cid) {
                            self.new_messages = Some((cid.clone(), m.last_viewed_at));
                        }
                    }
                }
                if mine || viewing {
                    if let Some(m) = self.members.get_mut(&cid) {
                        m.msg_count += 1;
                    }
                    if viewing && !mine {
                        self.mark_viewed(&cid);
                    }
                    return None;
                }
                let kind = data["channel_type"].as_str().unwrap_or_default();
                let mentioned = data["mentions"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
                    .is_some_and(|m| m.contains(&self.me.id));
                if mentioned || kind == "D" {
                    if let Some(m) = self.members.get_mut(&cid) {
                        m.mention_count += 1;
                    }
                    let title = match kind {
                        "D" => sender.clone(),
                        _ => data["channel_display_name"].as_str().unwrap_or_default().to_string(),
                    };
                    let body = if kind == "D" { text } else { format!("@{sender}: {text}") };
                    return Some((title, body, about));
                }
            }
            "post_edited" => {
                if let Some(p) = post_of(data) {
                    self.add_post(p, false);
                }
            }
            "reaction_added" | "reaction_removed" => {
                if let Some(r) = data["reaction"].as_str().and_then(|s| serde_json::from_str::<Reaction>(s).ok()) {
                    self.set_reaction(r, event == "reaction_added");
                }
            }
            "post_deleted" => {
                if let Some(p) = post_of(data) {
                    if let Some(list) = self.posts.get_mut(&p.channel_id) {
                        list.retain(|x| x.id != p.id);
                    }
                }
            }
            "preferences_changed" | "preferences_deleted" => {
                if let Some(list) = data["preferences"].as_str().and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok()) {
                    if event == "preferences_changed" {
                        self.merge_prefs(list);
                    } else {
                        for p in list {
                            self.prefs.remove(&format!("{}/{}", p["category"].as_str().unwrap_or(""), p["name"].as_str().unwrap_or("")));
                        }
                    }
                }
            }
            "channel_member_updated" => {
                if let Some(m) = data["channelMember"].as_str().and_then(|s| serde_json::from_str::<Member>(s).ok()) {
                    if let Some(old) = self.members.get_mut(&m.channel_id) {
                        old.notify_props = m.notify_props;
                    }
                }
            }
            // read elsewhere (the phone, the browser, or this app): newer servers send one
            // event for several channels
            "channel_viewed" | "multiple_channels_viewed" => {
                let ids: Vec<String> = match data["channel_times"].as_object() {
                    Some(times) => times.keys().cloned().collect(),
                    None => data["channel_id"].as_str().map(String::from).into_iter().collect(),
                };
                for cid in ids {
                    let total = self.channels.iter().find(|c| c.id == cid).map(|c| c.total_msg_count);
                    if let (Some(m), Some(t)) = (self.members.get_mut(&cid), total) {
                        m.msg_count = t;
                        m.mention_count = 0;
                    }
                }
            }
            // an answer only this person sees (slash commands reply this way)
            "ephemeral_message" => {
                let p = post_of(data)?;
                self.want_users([p.user_id.clone()]);
                self.add_post(p, false);
            }
            "open_dialog" => self.bus.send(self.sid, Ev::Error("This command opens a form, which this app can't show yet. Run it in the browser.".into())),
            "user_added" | "channel_created" | "direct_added" | "group_added" => self.fetch_all(true),
            "added_to_team" | "leave_team" | "user_removed" | "channel_deleted" => {
                self.load();
            }
            _ => {}
        }
        None
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel_sso();
        self.stop_ws();
    }
}

/// Decode a picture upright: phone photos keep the camera's sideways pixels plus an EXIF
/// "rotate me" tag, which browsers obey and `image::load_from_memory` doesn't.
fn decode_image(bytes: &[u8]) -> Option<image::DynamicImage> {
    use image::ImageDecoder;
    let mut dec = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
    let turn = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(dec).ok()?;
    img.apply_orientation(turn);
    Some(img)
}

const CALLS: &str = "com.mattermost.calls";

/// A desktop notification to show: title, text, and the message it's about.
pub type Note = (String, String, Post);

/// Slash commands the web app does itself and this app has no counterpart for.
const NOT_HERE: [&str; 6] = ["marketplace", "collapse", "expand", "call stats", "call logs", "call experimental"];

/// The search pane: what's typed, and what the last search brought.
#[derive(Default)]
pub struct Search {
    pub open: bool,
    pub typed: String,
    /// Put the cursor in the search box next frame.
    pub focus: bool,
    /// Showing Recent Mentions rather than a typed search.
    pub mentions: bool,
    /// The terms being searched or shown.
    pub asked: String,
    pub busy: bool,
    pub found: Option<Result<Vec<Post>, String>>,
}

/// One row of "Find Channels": a channel, or a person (with or without a conversation yet).
pub struct Found {
    pub channel: Option<String>,
    pub person: Option<String>,
    pub title: String,
    pub about: String,
    pub unread: bool,
    pub private: bool,
}

fn full_name(u: &User) -> String {
    format!("{} {}", u.first_name, u.last_name).trim().to_string()
}

/// Who is in a call, from the Calls plugin's channel state (`sessions` since 1.0, `users` before).
pub fn call_users(call: &Value) -> Vec<String> {
    let mut v: Vec<String> = match call["sessions"].as_array() {
        Some(a) => a.iter().filter_map(|s| s["user_id"].as_str().map(String::from)).collect(),
        None => call["users"].as_array().map(|a| a.iter().filter_map(|u| u.as_str().map(String::from)).collect()).unwrap_or_default(),
    };
    v.dedup();
    // a call with nobody listed is still a call (its state can lag a moment)
    if v.is_empty() && call["id"].as_str().is_some_and(|i| !i.is_empty()) {
        v.push(String::new());
    }
    v
}

/// The message id in a link to a message on this server (`<server>/<team>/pl/<id>`).
pub fn permalink_id(server: &str, link: &str) -> Option<String> {
    let rest = link.strip_prefix(server.trim_end_matches('/'))?;
    let mut parts = rest.trim_start_matches('/').split(['?', '#']).next()?.split('/');
    let (_team, pl, id) = (parts.next()?, parts.next()?, parts.next()?);
    let ok = pl == "pl" && id.len() == 26 && id.chars().all(|c| c.is_ascii_alphanumeric()) && parts.next().is_none_or(str::is_empty);
    ok.then(|| id.to_string())
}

impl Session {
    /// Go to the message a link points to, inside the app.
    pub fn open_permalink(&mut self, id: &str, link: &str) {
        let (id, link) = (id.to_string(), link.to_string());
        self.spawn(move |api| Ev::Permalink(api.get::<Post>(&format!("posts/{id}")).ok(), link));
    }

    /// What a message box is completing now ("@na" or "/aw"); asks the server once for each.
    pub fn set_mention(&mut self, boxed: &'static str, query: Option<String>) {
        match query {
            Some(q) => {
                if q != self.mention_asked {
                    self.mention_asked = q.clone();
                    match q.strip_prefix('@') {
                        Some(name) => self.ask_people(name),
                        None => {
                            let (team, cid) = (self.command_team(), self.channel.clone().unwrap_or_default());
                            let root = self.thread.clone().filter(|_| boxed == "thread_box").unwrap_or_default();
                            let typed = q.clone();
                            self.spawn(move |api| Ev::Commands(typed.clone(), api.command_suggestions(&team, &cid, &root, &typed).unwrap_or_default()));
                        }
                    }
                }
                self.mention = Some((boxed, q));
            }
            None => {
                if self.mention.as_ref().is_some_and(|(b, _)| *b == boxed) {
                    self.mention = None;
                }
            }
        }
    }

    /// Ask the server for people whose username or name starts with this; they land in `users`.
    pub fn ask_people(&mut self, name: &str) {
        let cid = self.channel.clone().unwrap_or_default();
        let name: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
        let path = format!("users/autocomplete?in_team={}&in_channel={cid}&name={name}&limit=25", self.command_team());
        self.spawn(move |api| {
            let v = api.get::<Value>(&path).unwrap_or_default();
            let list = ["users", "out_of_channel"].iter().flat_map(|k| v[*k].as_array().cloned().unwrap_or_default());
            Ev::Users(list.filter_map(|u| serde_json::from_value(u).ok()).collect())
        });
    }

    /// The open channel's team; in direct messages, the team being looked at.
    fn command_team(&self) -> String {
        self.current_channel().map(|c| c.team_id.clone()).filter(|t| !t.is_empty()).or(self.team.clone()).unwrap_or_default()
    }

    /// What to offer a message box, as (text to put in, about it). For "@na": @all, @channel,
    /// @here, then people whose username or name starts with it (usernames first). For "/aw":
    /// the server's slash commands, without those this app can't do.
    pub fn mention_matches(&self, boxed: &str) -> Vec<(String, String)> {
        let Some((_, q)) = self.mention.as_ref().filter(|(b, _)| *b == boxed) else { return vec![] };
        let Some(q) = q.strip_prefix('@') else {
            let q = q.to_lowercase();
            return self
                .commands
                .iter()
                .filter(|(c, ..)| !NOT_HERE.contains(&c.as_str()) && format!("/{}", c.to_lowercase()).starts_with(&q))
                .map(|(c, hint, about)| (format!("/{c}"), [hint.as_str(), about.as_str()].iter().filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join("  ")))
                .collect();
        };
        let mut v: Vec<(u8, String, String)> = vec![];
        for (name, about) in [("all", "Notifies everyone in this channel"), ("channel", "Notifies everyone in this channel"), ("here", "Notifies everyone online in this channel")] {
            if name.starts_with(q) && self.current_channel().is_some_and(|c| c.kind != "D") {
                v.push((0, name.into(), about.into()));
            }
        }
        for u in self.users.values().filter(|u| u.delete_at == 0 && !u.username.is_empty()) {
            let full = full_name(u);
            let rank = if u.username.starts_with(q) {
                1
            } else if full.to_lowercase().split_whitespace().any(|w| w.starts_with(q)) {
                2
            } else {
                continue;
            };
            v.push((rank, u.username.clone(), full));
        }
        v.sort();
        v.into_iter().take(8).map(|(_, n, f)| (format!("@{n}"), f)).collect()
    }

    /// Run a slash command: here when it's about this app, as the web app does, else on the server.
    fn run_command(&mut self, channel: &str, text: &str, root: &str) {
        let mut words = text.split_whitespace();
        let name = words.next().unwrap_or_default();
        let (cmd, sub) = (name.to_lowercase(), words.next().unwrap_or_default());
        let fail = |s: &Session, why: &str| s.bus.send(s.sid, Ev::CommandFailed(channel.into(), root.into(), text.into(), why.into()));
        let kind = self.channels.iter().find(|c| c.id == channel).map(|c| c.kind.clone()).unwrap_or_default();
        match (cmd.as_str(), sub) {
            ("/settings", _) => self.ask_app = Some("settings"),
            ("/shortcuts", _) => self.ask_app = Some("shortcuts"),
            ("/search", _) => {
                self.open_search(text[name.len()..].trim());
                self.run_search();
            }
            ("/logout", _) => self.ask_app = Some("logout"),
            ("/leave", _) if !root.is_empty() => fail(self, "/leave doesn't work in threads. Use it in the channel instead."),
            // private channels ask first
            ("/leave", _) if kind == "P" => self.leaving = Some(channel.to_string()),
            ("/leave", _) if kind == "D" || kind == "G" => self.close_conversation(channel),
            ("/leave", _) => self.leave_channel(channel),
            ("/call", "start" | "join") if self.in_call.as_ref().is_some_and(|(h, _)| h.channel == channel) => fail(self, "You're already in this call."),
            ("/call", "start" | "join") => self.join_call(channel),
            ("/call", "leave") => self.leave_call(),
            _ if NOT_HERE.iter().any(|n| !n.contains(' ') && cmd[1..] == **n) || (cmd == "/call" && NOT_HERE.contains(&format!("call {sub}").as_str())) => {
                fail(self, &format!("{} isn't available in this app yet.", if cmd == "/call" { format!("/call {sub}") } else { cmd.clone() }))
            }
            _ => {
                let team = self.channels.iter().find(|c| c.id == channel).map(|c| c.team_id.clone()).filter(|t| !t.is_empty()).or(self.team.clone()).unwrap_or_default();
                let (c, r, t) = (channel.to_string(), root.to_string(), text.to_string());
                let command = format!("{cmd}{}", &text[name.len()..]);
                self.spawn(move |api| match api.run_command(&team, &c, &r, &command) {
                    Ok(v) => Ev::CommandDone(v["goto_location"].as_str().unwrap_or_default().to_string()),
                    Err(ApiError::Other(why)) => Ev::CommandFailed(c.clone(), r.clone(), t.clone(), why),
                    Err(e) => err_ev(e),
                });
            }
        }
    }

    /// Show the search pane with these terms in its box.
    pub fn open_search(&mut self, typed: &str) {
        self.thread = None;
        self.search.open = true;
        self.search.focus = true;
        self.search.typed = typed.to_string();
    }

    /// Ctrl+F: search in the open channel, as in the web app.
    pub fn search_here(&mut self) {
        let place = self.current_channel().map(|c| match c.kind.as_str() {
            "D" => format!("in:@{} ", self.user_name(c.name.split("__").find(|id| *id != self.me.id).unwrap_or(&self.me.id))),
            "G" => format!("in:@{} ", c.display_name.replace(' ', "")),
            _ => format!("in:{} ", c.name),
        });
        self.open_search(&place.unwrap_or_default());
    }

    pub fn run_search(&mut self) {
        let terms = self.search.typed.trim().to_string();
        if terms.is_empty() {
            return;
        }
        self.search.mentions = false;
        self.start_search(terms, false);
    }

    /// Ctrl+Shift+M: messages that mention this person.
    pub fn recent_mentions(&mut self) {
        self.open_search("");
        self.search.mentions = true;
        self.start_search(format!("@{}", self.me.username), true);
    }

    fn start_search(&mut self, terms: String, any: bool) {
        self.search.asked = terms.clone();
        self.search.busy = true;
        self.search.found = None;
        let team = self.command_team();
        self.spawn(move |api| match api.search_posts(&team, &terms, any) {
            Ok(v) => Ev::SearchDone(terms.clone(), Ok(v)),
            Err(ApiError::Other(why)) => Ev::SearchDone(terms.clone(), Err(why)),
            Err(e) => err_ev(e),
        });
    }

    /// Go to a message a search found.
    pub fn go_to_post(&mut self, p: Post) {
        let team = self.teams.iter().find(|t| Some(&t.id) == self.team.as_ref()).map(|t| t.name.clone()).unwrap_or_default();
        let link = format!("{}/{team}/pl/{}", self.url.trim_end_matches('/'), p.id);
        self.apply(Ev::Permalink(Some(p), link), true);
    }

    /// The sidebar's lists as shown: favorites, channels of this team, direct messages.
    pub fn sidebar(&self) -> [Vec<&Channel>; 3] {
        let team = self.team.as_deref().unwrap_or_default();
        let direct = |c: &Channel| c.kind == "D" || c.kind == "G";
        let by_title = |c: &&Channel| self.channel_title(c).to_lowercase();
        let mut favs: Vec<_> = self.channels.iter().filter(|c| (c.team_id == team || direct(c)) && self.is_favorite(&c.id)).collect();
        favs.sort_by_key(by_title);
        let mut chans: Vec<_> = self.channels.iter().filter(|c| !direct(c) && c.team_id == team && !self.is_favorite(&c.id)).collect();
        chans.sort_by_key(by_title);
        // closed conversations stay out of the list until a new message arrives
        let mut dms: Vec<_> = self.channels.iter().filter(|c| direct(c) && !self.is_favorite(&c.id) && (!self.is_hidden(c) || self.channel.as_deref() == Some(&c.id))).collect();
        dms.sort_by_key(|c| std::cmp::Reverse(c.last_post_at));
        // "Number of direct messages to show" (Sidebar settings), 40 by default
        dms.truncate(self.pref("sidebar_settings", "limit_visible_dms_gms").and_then(|v| v.parse().ok()).unwrap_or(40));
        [favs, chans, dms]
    }

    /// Alt+Up / Alt+Down: the channel above or below in the sidebar; with Shift, the next unread one.
    pub fn step_sidebar(&mut self, down: bool, unread: bool) {
        let ids: Vec<(String, bool)> = self.sidebar().concat().iter().map(|c| (c.id.clone(), self.mentions(c) > 0 || (self.unread(c) && !self.is_muted(&c.id)))).collect();
        let n = ids.len();
        let Some(at) = ids.iter().position(|(id, _)| Some(id) == self.channel.as_ref()) else { return };
        let next = (1..n).map(|k| if down { (at + k) % n } else { (at + n - k) % n }).find(|i| !unread || ids[*i].1);
        if let Some(i) = next {
            self.open_channel(&ids[i].0.clone());
        }
    }

    /// Up in an empty message box edits your last message there; `root`: in that thread.
    pub fn last_own_post(&self, channel: &str, root: &str) -> Option<String> {
        let own = |p: &&Post| p.user_id == self.me.id && p.delete_at == 0 && p.kind.is_empty() && p.root_id == root;
        self.posts.get(channel)?.iter().rev().find(own).map(|p| p.id.clone())
    }

    /// Go where a slash command says: a channel or person on this server, else the browser.
    /// False when it's a channel that isn't in the list (yet).
    fn go_to(&mut self, to: &str) -> bool {
        let path = to.strip_prefix(self.url.trim_end_matches('/')).unwrap_or(to).to_string();
        if path.starts_with("https://") || path.starts_with("http://") {
            self.bus.ctx.open_url(egui::OpenUrl::new_tab(path));
            return true;
        }
        let parts: Vec<&str> = path.split(['?', '#']).next().unwrap_or_default().trim_matches('/').split('/').collect();
        let [team, place, name] = parts[..] else { return true };
        if let (Some(user), "messages") = (name.strip_prefix('@'), place) {
            let (me, user) = (self.me.id.clone(), user.to_string());
            self.spawn(move |api| api.user_by_username(&user).and_then(|u| api.direct_channel(&me, &u.id)).map(Ev::DmReady).unwrap_or_else(err_ev));
            return true;
        }
        let team = self.teams.iter().find(|t| t.name == team).map(|t| t.id.clone()).unwrap_or_default();
        let Some(id) = self.channels.iter().find(|c| (c.name == name || c.id == name) && (c.team_id.is_empty() || c.team_id == team)).map(|c| c.id.clone()) else { return false };
        self.go_to_channel(&id);
        true
    }

    /// Open a channel in whichever team it belongs to.
    pub fn go_to_channel(&mut self, id: &str) {
        if let Some(t) = self.channels.iter().find(|c| c.id == id).map(|c| c.team_id.clone()).filter(|t| !t.is_empty()) {
            self.team = Some(t);
        }
        self.open_channel(id);
    }

    /// "Find Channels": channels and people by any word of their name, best match first; with
    /// nothing typed, unread ones and then the most recently read.
    pub fn find(&self, typed: &str) -> Vec<Found> {
        let q = typed.trim().trim_start_matches(['@', '~']).to_lowercase();
        let rank = |text: &str| -> Option<u8> {
            let t = text.to_lowercase();
            if t.starts_with(&q) {
                Some(0)
            } else if t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
                Some(1)
            } else {
                t.contains(&q).then_some(2)
            }
        };
        let mut v: Vec<((u8, bool, i64, String), Found)> = vec![];
        let mut have = HashSet::new();
        for c in &self.channels {
            let title = self.channel_title(c);
            let mut about = String::new();
            let mut person = None;
            if c.kind == "D" {
                let other = c.name.split("__").find(|id| *id != self.me.id).unwrap_or(&self.me.id);
                have.insert(other.to_string());
                about = self.users.get(other).map(full_name).unwrap_or_default();
                person = Some(other.to_string());
            } else if self.teams.len() > 1 {
                about = self.teams.iter().find(|t| t.id == c.team_id).map(|t| t.display_name.clone()).unwrap_or_default();
            }
            if q.is_empty() && self.channel.as_deref() == Some(&c.id) {
                continue;
            }
            let by_name = person.as_ref().and_then(|_| rank(&about));
            let Some(r) = rank(&title).into_iter().chain(by_name).min() else { continue };
            let seen = self.members.get(&c.id).map_or(0, |m| m.last_viewed_at);
            let unread = self.unread(c);
            v.push(((r, q.is_empty() && !unread, -seen, title.clone()), Found { channel: Some(c.id.clone()), person, title, about, unread, private: c.kind == "P" }));
        }
        if !q.is_empty() {
            for u in self.users.values().filter(|u| u.delete_at == 0 && !u.username.is_empty() && !have.contains(&u.id)) {
                let about = full_name(u);
                let Some(r) = rank(&u.username).into_iter().chain(rank(&about)).min() else { continue };
                v.push(((r, false, 0, u.username.clone()), Found { channel: None, person: Some(u.id.clone()), title: u.username.clone(), about, unread: false, private: false }));
            }
        }
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v.into_iter().take(10).map(|(_, f)| f).collect()
    }

    /// Join (or start) the call in a channel, inside the app; leaves any other call first.
    pub fn join_call(&mut self, channel: &str) {
        let (url, token) = (self.api.websocket_url(), self.token().unwrap_or_default());
        self.leave_call();
        let h = crate::call::join(url, token, channel.to_string(), self.bus.clone(), self.sid);
        self.in_call = Some((h, crate::call::Status::Joining));
    }

    pub fn leave_call(&mut self) {
        self.in_call = None;
        self.mic_on = false;
        self.talking.clear();
    }

    /// Mute or unmute in the call this app is in.
    pub fn toggle_mic(&mut self) {
        if let Some((h, _)) = &self.in_call {
            h.mute(self.mic_on);
        }
    }

    /// The web app's address for joining (or starting) a call in a channel, which the Calls
    /// plugin acts on (`?join_call=true`); older plugins just open the channel there.
    pub fn call_link(&self, channel: &str) -> Option<String> {
        let team = self.team.as_ref().and_then(|t| self.teams.iter().find(|x| &x.id == t))?;
        Some(format!("{}/{}/channels/{}?join_call=true", self.url, team.name, channel))
    }
}

const TYPING_LASTS: Duration = Duration::from_secs(5);
const WS_PING_EVERY: Duration = Duration::from_secs(30);
const WS_DEAD_AFTER: Duration = Duration::from_secs(75);

pub(crate) fn websocket_loop(url: String, token: String, alive: Arc<AtomicBool>, bus: Bus, sid: u64) {
    use tungstenite::client::IntoClientRequest;
    use tungstenite::{Message, stream::MaybeTlsStream};
    let seq = Mutex::new(1u64);
    while alive.load(Ordering::Relaxed) {
        let Ok(mut req) = url.as_str().into_client_request() else { return };
        if let Ok(h) = format!("Bearer {token}").parse() {
            req.headers_mut().insert("Authorization", h);
        }
        match tungstenite::connect(req) {
            Ok((mut ws, _)) => {
                let timeout = Some(Duration::from_secs(5));
                match ws.get_mut() {
                    MaybeTlsStream::Plain(s) => {
                        let _ = s.set_read_timeout(timeout);
                    }
                    MaybeTlsStream::Rustls(s) => {
                        let _ = s.get_mut().set_read_timeout(timeout);
                    }
                    _ => {}
                }
                let mut n = seq.lock().unwrap();
                let auth = json!({"seq": *n, "action": "authentication_challenge", "data": {"token": token}});
                *n += 1;
                drop(n);
                let _ = ws.send(Message::text(auth.to_string()));
                bus.send(sid, Ev::WsUp(true));
                // A connection lost to sleep or a network change can stay silently open forever,
                // so ping it and give up when nothing at all comes back.
                let mut last_rx = Instant::now();
                let mut last_ping = Instant::now();
                while alive.load(Ordering::Relaxed) {
                    if last_rx.elapsed() > WS_DEAD_AFTER {
                        break;
                    }
                    if last_ping.elapsed() > WS_PING_EVERY {
                        last_ping = Instant::now();
                        if ws.send(Message::Ping(Vec::new().into())).is_err() {
                            break;
                        }
                    }
                    let msg = ws.read();
                    if msg.is_ok() {
                        last_rx = Instant::now();
                    }
                    match msg {
                        Ok(Message::Text(t)) => {
                            if let Ok(v) = serde_json::from_str::<Value>(t.as_str()) {
                                if v.get("event").is_some() {
                                    bus.send(sid, Ev::Ws(v));
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(tungstenite::Error::Io(e))
                            if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                        Err(_) => break,
                    }
                }
                let _ = ws.close(None);
                bus.send(sid, Ev::WsUp(false));
            }
            Err(tungstenite::Error::Http(r)) if r.status() == 401 => {
                bus.send(sid, Ev::Expired);
                return;
            }
            Err(_) => {}
        }
        for _ in 0..10 {
            if !alive.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Post;

    /// A signed-in session with two channels and a DM, talking to nowhere (background calls
    /// fail quietly; their results are dropped).
    fn session() -> Session {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut s = Session::new(1, "http://127.0.0.1:9", None, Bus { tx, ctx: egui::Context::default() });
        s.me = User { id: "me".into(), username: "me".into(), ..Default::default() };
        s.phase = Phase::Ready;
        s.team = Some("t1".into());
        let ch = |id: &str, kind: &str, name: &str| -> Channel {
            serde_json::from_value(json!({"id": id, "team_id": if kind == "D" { "" } else { "t1" }, "type": kind, "name": name, "display_name": id, "total_msg_count": 5})).unwrap()
        };
        s.channels = vec![ch("general", "O", "general"), ch("random", "O", "random"), ch("dm", "D", "me__bob")];
        for c in &s.channels {
            s.members.insert(c.id.clone(), Member { channel_id: c.id.clone(), msg_count: 5, mention_count: 0, last_viewed_at: 0, notify_props: Value::Null });
        }
        s.channel = Some("general".into());
        s
    }

    fn post(id: &str, channel: &str, user: &str, root: &str, text: &str) -> Value {
        json!({"id": id, "channel_id": channel, "user_id": user, "root_id": root, "message": text, "create_at": 1})
    }

    fn posted(p: Value, kind: &str, mentions: &[&str], sender: &str) -> Ev {
        Ev::Ws(json!({"event": "posted", "data": {
            "post": p.to_string(), "channel_type": kind, "sender_name": format!("@{sender}"),
            "channel_display_name": "Random", "mentions": serde_json::to_string(mentions).unwrap()}}))
    }

    /// "bob is typing..." shows under the box of the channel (or thread) he types in,
    /// and goes away once his message arrives.
    #[test]
    fn shows_who_is_typing() {
        let mut s = session();
        for n in ["bob", "carol"] {
            s.users.insert(n.into(), User { id: n.into(), username: n.into(), ..Default::default() });
        }
        let typing = |user: &str, root: &str| Ev::Ws(json!({"event": "typing", "data": {"user_id": user, "parent_id": root}, "broadcast": {"channel_id": "general"}}));
        assert_eq!(s.typing_text("general", ""), None);
        s.apply(typing("bob", ""), true);
        s.apply(typing("me", ""), true);
        assert_eq!(s.typing_text("general", "").as_deref(), Some("bob is typing..."));
        assert_eq!(s.typing_text("random", ""), None);
        s.apply(typing("carol", ""), true);
        assert_eq!(s.typing_text("general", "").as_deref(), Some("bob and carol are typing..."));
        s.apply(typing("bob", "root1"), true);
        assert_eq!(s.typing_text("general", "root1").as_deref(), Some("bob is typing..."));
        s.apply(posted(post("p1", "general", "carol", "", "hi"), "O", &[], "carol"), true);
        assert_eq!(s.typing_text("general", "").as_deref(), Some("bob is typing..."));
    }

    /// After the live connection comes back, missed messages show up as unread counts
    /// without moving the person away from the channel they're reading.
    #[test]
    fn reconnect_catches_up_quietly() {
        let mut s = session();
        s.apply(Ev::WsUp(true), true);
        s.apply(Ev::WsUp(false), true);
        assert!(!s.ws_up);
        s.apply(Ev::WsUp(true), true);
        assert!(s.ws_up);
        let mut channels = s.channels.clone();
        channels[1].total_msg_count = 9;
        let members: Vec<Member> = s.members.values().cloned().collect();
        let (me, teams) = (s.me.clone(), s.teams.clone());
        s.apply(Ev::Loaded { me, teams, channels, members, prefs: vec![], refresh: true }, true);
        assert_eq!(s.channel.as_deref(), Some("general"));
        assert_eq!(s.phase, Phase::Ready);
        assert!(s.unread(&s.channels[1].clone()));
        assert!(s.ws_alive.is_none(), "a catch-up doesn't open a second live connection");
    }

    #[test]
    fn mention_elsewhere_counts_and_notifies() {
        let mut s = session();
        let note = s.apply(posted(post("p1", "random", "bob", "", "hi @me"), "O", &["me"], "bob"), true);
        assert_eq!(note.map(|n| (n.0, n.1)), Some(("Random".into(), "@bob: hi @me".into())));
        let random = s.channels.iter().find(|c| c.id == "random").unwrap();
        assert!(s.unread(random));
        assert_eq!(s.mentions(random), 1);
        assert_eq!(s.total_mentions(), 1);
    }

    #[test]
    fn plain_message_elsewhere_is_unread_without_notification() {
        let mut s = session();
        assert!(s.apply(posted(post("p1", "random", "bob", "", "hello"), "O", &[], "bob"), true).is_none());
        let random = s.channels.iter().find(|c| c.id == "random").unwrap();
        assert!(s.unread(random));
        assert_eq!(s.mentions(random), 0);
    }

    #[test]
    fn message_in_the_open_channel_is_read_at_once() {
        let mut s = session();
        assert!(s.apply(posted(post("p1", "general", "bob", "", "hi @me"), "O", &["me"], "bob"), true).is_none());
        let general = s.channels.iter().find(|c| c.id == "general").unwrap();
        assert!(!s.unread(general));
        assert_eq!(s.posts["general"].len(), 1);
    }

    #[test]
    fn open_channel_in_a_window_without_focus_still_notifies() {
        let mut s = session();
        assert!(s.apply(posted(post("p1", "general", "bob", "", "hi @me"), "O", &["me"], "bob"), false).is_some());
    }

    #[test]
    fn own_messages_never_notify_or_unread() {
        let mut s = session();
        assert!(s.apply(posted(post("p1", "random", "me", "", "@me note to self"), "O", &["me"], "me"), true).is_none());
        let random = s.channels.iter().find(|c| c.id == "random").unwrap();
        assert!(!s.unread(random));
    }

    #[test]
    fn direct_message_notifies_with_the_sender_as_title() {
        let mut s = session();
        let note = s.apply(posted(post("p1", "dm", "bob", "", "lunch?"), "D", &[], "bob"), true);
        let (title, body, about) = note.unwrap();
        assert_eq!((title.as_str(), body.as_str()), ("bob", "lunch?"));
        // clicking the notification opens that message
        s.open_channel("general");
        s.apply(Ev::NoteClicked(Box::new(about)), true);
        assert_eq!(s.channel.as_deref(), Some("dm"));
        assert_eq!(s.jump.as_ref().map(|j| j.0.as_str()), Some("p1"));
    }

    #[test]
    fn reply_counts_once_even_when_it_arrives_twice() {
        let mut s = session();
        s.posts.insert("general".into(), vec![serde_json::from_value::<Post>(post("root", "general", "bob", "", "q")).unwrap()]);
        let reply: Post = serde_json::from_value(post("r1", "general", "me", "root", "a")).unwrap();
        s.apply(Ev::Sent(reply), true);
        s.apply(posted(post("r1", "general", "me", "root", "a"), "O", &[], "me"), true);
        assert_eq!(s.find_post("root").unwrap().reply_count, 1);
    }

    #[test]
    fn reactions_come_and_go() {
        let mut s = session();
        s.posts.insert("general".into(), vec![serde_json::from_value::<Post>(post("p1", "general", "bob", "", "q")).unwrap()]);
        let r = json!({"user_id": "bob", "post_id": "p1", "emoji_name": "+1"}).to_string();
        s.apply(Ev::Ws(json!({"event": "reaction_added", "data": {"reaction": r}})), true);
        s.apply(Ev::Ws(json!({"event": "reaction_added", "data": {"reaction": r}})), true);
        assert_eq!(s.find_post("p1").unwrap().metadata.reactions.len(), 1);
        s.apply(Ev::Ws(json!({"event": "reaction_removed", "data": {"reaction": r}})), true);
        assert!(s.find_post("p1").unwrap().metadata.reactions.is_empty());
    }

    #[test]
    fn viewing_elsewhere_clears_unread() {
        let mut s = session();
        s.apply(posted(post("p1", "random", "bob", "", "hi @me"), "O", &["me"], "bob"), true);
        s.apply(Ev::Ws(json!({"event": "channel_viewed", "data": {"channel_id": "random"}})), true);
        assert_eq!(s.total_mentions(), 0);
        assert!(!s.any_unread());
    }

    /// The notification sound follows the user's server settings, Bing when none is chosen.
    #[test]
    fn notification_sound_setting() {
        let mut s = session();
        s.set_notify_props(&[("desktop_sound", "false")]);
        assert_eq!(s.notification_sound().as_deref(), Some("Bing"), "settings not loaded: nothing sent or changed");
        s.me.notify_props = json!({"desktop": "mention", "desktop_sound": "true"});
        assert_eq!(s.notification_sound().as_deref(), Some("Bing"));
        s.set_notify_props(&[("desktop_sound", "true"), ("desktop_notification_sound", "Ripple")]);
        assert_eq!(s.notification_sound().as_deref(), Some("Ripple"));
        assert_eq!(s.me.notify_props["desktop"], "mention", "other settings kept");
        s.set_notify_props(&[("desktop_sound", "false")]);
        assert_eq!(s.notification_sound(), None);
    }

    /// Opening a channel with unread messages notes where they start; a read channel has no line.
    #[test]
    fn new_messages_line() {
        let mut s = session();
        s.members.get_mut("random").unwrap().msg_count = 3;
        s.members.get_mut("random").unwrap().last_viewed_at = 500;
        s.open_channel("random");
        assert_eq!(s.new_messages, Some(("random".into(), 500)));
        assert!(!s.any_unread(), "opening it reads it");
        s.open_channel("general");
        assert_eq!(s.new_messages, None);
        // a message while the window is in the background marks the open channel too
        s.members.get_mut("general").unwrap().last_viewed_at = 700;
        s.apply(posted(post("p9", "general", "bob", "", "hi"), "O", &[], "bob"), false);
        assert_eq!(s.new_messages, Some(("general".into(), 700)));
    }

    /// A sideways phone photo (EXIF orientation 6, "rotate 90° clockwise") comes out upright.
    #[test]
    fn photos_follow_their_exif_orientation() {
        use image::ImageEncoder;
        // minimal EXIF: little-endian TIFF header, one IFD entry Orientation (0x0112) = 6
        let exif = [b"II*\0".as_slice(), &[8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]].concat();
        let mut jpeg = vec![];
        let mut enc = image::codecs::jpeg::JpegEncoder::new(&mut jpeg);
        enc.set_exif_metadata(exif).unwrap();
        enc.write_image(&vec![128u8; 40 * 20 * 3], 40, 20, image::ExtendedColorType::Rgb8).unwrap();
        let img = decode_image(&jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (20, 40));
    }

    /// Calls: who is in a call, from both plugin answer shapes; the join link goes to the web app.
    #[test]
    fn calls_state() {
        assert_eq!(call_users(&json!({"id": "c1", "sessions": [{"user_id": "bob"}, {"user_id": "carol"}]})), ["bob", "carol"]);
        assert_eq!(call_users(&json!({"id": "c1", "users": ["bob"]})), ["bob"]);
        assert_eq!(call_users(&json!({"id": "c1", "users": []})), [""], "a call nobody is listed in yet");
        assert!(call_users(&Value::Null).is_empty(), "no call");
        let mut s = session();
        s.teams = vec![serde_json::from_value(json!({"id": "t1", "name": "bsw", "display_name": "BSW"})).unwrap()];
        s.apply(Ev::Calls { all: true, list: vec![("general".into(), vec!["bob".into()])] }, true);
        assert!(s.calls_on);
        assert_eq!(s.calls["general"], ["bob"]);
        s.apply(Ev::Calls { all: false, list: vec![("general".into(), vec![])] }, true);
        assert!(s.calls.is_empty(), "the call ended");
        assert_eq!(s.call_link("general").as_deref(), Some("http://127.0.0.1:9/bsw/channels/general?join_call=true"));
    }

    /// A call's news only counts for that call: an earlier call ending doesn't end a newer one.
    #[test]
    fn call_status_follows_the_current_call() {
        use crate::call::Status;
        let mut s = session();
        s.join_call("general");
        let first = s.in_call.as_ref().unwrap().0.id;
        s.join_call("general");
        let second = s.in_call.as_ref().unwrap().0.id;
        s.apply(Ev::Call(first, Status::Ended(String::new())), true);
        assert!(s.in_call.is_some(), "the old call ending leaves the new one alone");
        s.apply(Ev::Call(second, Status::Connected), true);
        assert_eq!(s.in_call.as_ref().unwrap().1, Status::Connected);
        s.apply(Ev::Call(second, Status::Ended("dropped".into())), true);
        assert!(s.in_call.is_none());
        assert_eq!(s.error.as_deref(), Some("dropped"));
    }

    /// Who is talking follows the server; the microphone follows the call engine, for this call only.
    #[test]
    fn talking_and_muting() {
        let mut s = session();
        let says = |event: &str, user: &str| Ev::Ws(json!({"event": format!("custom_com.mattermost.calls_{event}"), "data": {"userID": user, "session_id": "x"}, "broadcast": {"channel_id": "general"}}));
        s.apply(says("user_voice_on", "bob"), true);
        s.apply(says("user_voice_on", "carol"), true);
        s.apply(says("user_muted", "carol"), true);
        assert!(s.talking.contains("bob") && !s.talking.contains("carol"));
        s.apply(says("user_voice_off", "bob"), true);
        assert!(s.talking.is_empty());
        s.join_call("general");
        let id = s.in_call.as_ref().unwrap().0.id;
        s.apply(Ev::CallMic(id + 1, Ok(true)), true);
        assert!(!s.mic_on, "another call's");
        s.apply(Ev::CallMic(id, Ok(true)), true);
        assert!(s.mic_on);
        s.apply(Ev::CallMic(id, Err("unplugged".into())), true);
        assert!(!s.mic_on);
    }

    /// Links to a message on this server open it here: its channel, its thread for a reply.
    #[test]
    fn message_links_open_in_the_app() {
        let id = "ga6faddy1j8rbgmzau1jogku3a";
        let server = "https://chat.example.com";
        assert_eq!(permalink_id(server, &format!("{server}/bsw/pl/{id}")).as_deref(), Some(id));
        assert_eq!(permalink_id("https://chat.example.com/", &format!("{server}/bsw/pl/{id}?x=1")).as_deref(), Some(id));
        assert_eq!(permalink_id(server, &format!("https://other.example.com/bsw/pl/{id}")), None, "another server");
        assert_eq!(permalink_id(server, &format!("{server}/bsw/channels/town-square")), None);
        assert_eq!(permalink_id(server, &format!("{server}/bsw/pl/short")), None);
        let mut s = session();
        let reply: Post = serde_json::from_value(post("p2", "random", "bob", "p1", "hi")).unwrap();
        s.apply(Ev::Permalink(Some(reply), String::new()), true);
        assert_eq!(s.channel.as_deref(), Some("random"));
        assert_eq!(s.thread.as_deref(), Some("p1"), "a reply opens its thread");
        assert_eq!(s.jump.as_ref().map(|j| j.0.as_str()), Some("p2"));
        let elsewhere: Post = serde_json::from_value(post("p3", "not-mine", "bob", "", "hi")).unwrap();
        s.apply(Ev::Permalink(Some(elsewhere), "https://x/t/pl/p3".into()), true);
        assert_eq!(s.channel.as_deref(), Some("random"), "a channel we're not in stays for the browser");
    }

    /// "@na" offers the specials and the people whose username or name starts with it.
    #[test]
    fn mention_suggestions() {
        let mut s = session();
        for (id, first) in [("nadia", "Ann"), ("bob", "Nathan"), ("carol", "")] {
            s.users.insert(id.into(), User { id: id.into(), username: id.into(), first_name: first.into(), ..Default::default() });
        }
        s.set_mention("main_box", Some("@na".into()));
        let names: Vec<String> = s.mention_matches("main_box").into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["@nadia", "@bob"], "username first, then by name");
        assert!(s.mention_matches("thread_box").is_empty(), "only the box being typed in");
        s.set_mention("main_box", Some("@a".into()));
        assert_eq!(s.mention_matches("main_box")[0].0, "@all");
        s.set_mention("main_box", None);
        assert!(s.mention_matches("main_box").is_empty());
    }

    /// "/" offers the server's commands that work here, and only those that go on from what's typed.
    #[test]
    fn slash_command_suggestions() {
        let mut s = session();
        let cmd = |c: &str, hint: &str| (c.to_string(), hint.to_string(), format!("about {c}"));
        s.set_mention("main_box", Some("/".into()));
        s.apply(Ev::Commands("/".into(), vec![cmd("away", ""), cmd("echo", "[text]"), cmd("marketplace", "")]), true);
        assert_eq!(s.mention_matches("main_box"), [("/away".into(), "about away".into()), ("/echo".into(), "[text]  about echo".into())], "no /marketplace: this app can't");
        s.set_mention("main_box", Some("/EC".into()));
        assert_eq!(s.mention_matches("main_box").len(), 1);
        s.set_mention("main_box", Some("/echo hi".into()));
        assert!(s.mention_matches("main_box").is_empty(), "never offers to undo what's typed");
        s.apply(Ev::Commands("/".into(), vec![]), true);
        assert_eq!(s.commands.len(), 3, "a late answer for something typed earlier is ignored");
    }

    /// Commands about the app run here; a command that fails goes back to the message box.
    #[test]
    fn slash_commands_run() {
        let mut s = session();
        s.send("general", "/settings", "");
        assert_eq!(s.ask_app.take(), Some("settings"));
        s.channels[0].kind = "P".into();
        s.send("general", "/leave", "");
        assert_eq!(s.leaving.as_deref(), Some("general"), "a private channel asks first");
        s.send("general", "/call start", "");
        assert!(s.in_call.is_some());
        s.send("general", "/call leave", "");
        assert!(s.in_call.is_none());
        s.apply(Ev::CommandFailed("general".into(), String::new(), "/nope".into(), "not found".into()), true);
        assert_eq!(s.drafts["general"], "/nope");
        s.teams = vec![serde_json::from_value(json!({"id": "t1", "name": "bsw", "display_name": "BSW"})).unwrap()];
        s.apply(Ev::CommandDone("http://127.0.0.1:9/bsw/channels/random".into()), true);
        assert_eq!(s.channel.as_deref(), Some("random"), "goes where the command says");
        s.apply(Ev::CommandDone("/bsw/channels/brand-new".into()), true);
        assert_eq!(s.goto.as_deref(), Some("/bsw/channels/brand-new"), "waits for the channel list");
    }

    /// Search: /search and Ctrl+F fill the box, late answers are dropped, a result opens in place.
    #[test]
    fn search_messages() {
        let mut s = session();
        s.users.insert("bob".into(), User { id: "bob".into(), username: "bob".into(), ..Default::default() });
        s.send("general", "/search from:bob plan", "");
        assert!(s.search.open && s.search.busy);
        assert_eq!(s.search.asked, "from:bob plan");
        let hit: Post = serde_json::from_value(post("p7", "random", "bob", "", "the plan")).unwrap();
        s.apply(Ev::SearchDone("older search".into(), Ok(vec![])), true);
        assert!(s.search.busy, "another search's answer");
        s.apply(Ev::SearchDone("from:bob plan".into(), Ok(vec![hit.clone()])), true);
        assert!(!s.search.busy);
        s.go_to_post(hit);
        assert_eq!(s.channel.as_deref(), Some("random"));
        assert_eq!(s.jump.as_ref().map(|j| j.0.as_str()), Some("p7"));
        assert!(s.search.open, "the results stay");
        s.search_here();
        assert_eq!(s.search.typed, "in:random ");
        s.open_channel("dm");
        s.search_here();
        assert_eq!(s.search.typed, "in:@bob ");
    }

    /// A channel page arriving after its open thread leaves the thread's replies alone.
    #[test]
    fn channel_reload_keeps_the_open_thread() {
        let mut s = session();
        let p = |id: &str, root: &str| serde_json::from_value::<Post>(post(id, "general", "bob", root, "x")).unwrap();
        s.thread = Some("root".into());
        s.apply(Ev::Thread(vec![p("root", ""), p("reply", "root")]), true);
        s.apply(Ev::Posts("general".into(), vec![p("root", ""), p("other", "")]), true);
        let mut ids: Vec<_> = s.posts["general"].iter().map(|p| p.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["other", "reply", "root"]);
        s.thread = None;
        s.apply(Ev::Posts("general".into(), vec![p("root", "")]), true);
        assert_eq!(s.posts["general"].len(), 1);
    }

    /// Alt+Up/Down follow the sidebar from top to bottom; with Shift only unread channels count.
    #[test]
    fn keyboard_through_the_sidebar() {
        let mut s = session();
        s.users.insert("bob".into(), User { id: "bob".into(), username: "bob".into(), ..Default::default() });
        s.step_sidebar(true, false);
        assert_eq!(s.channel.as_deref(), Some("random"));
        s.step_sidebar(true, false);
        assert_eq!(s.channel.as_deref(), Some("dm"));
        s.step_sidebar(true, false);
        assert_eq!(s.channel.as_deref(), Some("general"), "round to the top");
        s.step_sidebar(true, true);
        assert_eq!(s.channel.as_deref(), Some("general"), "nothing unread");
        s.members.get_mut("dm").unwrap().msg_count = 1;
        s.step_sidebar(true, true);
        assert_eq!(s.channel.as_deref(), Some("dm"));
        let mine = |id: &str, root: &str| serde_json::from_value::<Post>(post(id, "dm", "me", root, "x")).unwrap();
        s.posts.insert("dm".into(), vec![mine("a", ""), mine("b", "a")]);
        assert_eq!(s.last_own_post("dm", "").as_deref(), Some("a"));
        assert_eq!(s.last_own_post("dm", "a").as_deref(), Some("b"));
    }

    #[test]
    fn find_channels() {
        let mut s = session();
        s.users.insert("bob".into(), User { id: "bob".into(), username: "bob".into(), first_name: "Robert".into(), ..Default::default() });
        s.users.insert("rosa".into(), User { id: "rosa".into(), username: "rosa".into(), ..Default::default() });
        s.members.get_mut("random").unwrap().last_viewed_at = 5;
        s.members.get_mut("dm").unwrap().last_viewed_at = 9;
        let titles = |s: &Session, q: &str| s.find(q).into_iter().map(|f| f.title).collect::<Vec<_>>();
        assert_eq!(titles(&s, ""), ["bob", "random"], "recent first, without the open one");
        s.members.get_mut("random").unwrap().msg_count = 1;
        assert_eq!(titles(&s, ""), ["random", "bob"], "unread before that");
        assert_eq!(titles(&s, "ro"), ["bob", "rosa"], "people by name too");
        assert_eq!(titles(&s, "~RAN"), ["random"]);
        assert!(s.find("zzz").is_empty());
    }

    /// A message that came while the window was in the background is read once the window
    /// comes to the front; reading on another device clears it too.
    #[test]
    fn read_on_focus_or_elsewhere() {
        let mut s = session();
        s.apply(posted(post("p1", "general", "bob", "", "hi"), "O", &[], "bob"), false);
        assert!(s.any_unread(), "the window was in the background");
        s.window_focused();
        assert!(!s.any_unread());
        s.apply(posted(post("p2", "dm", "bob", "", "hey"), "D", &[], "bob"), true);
        assert_eq!(s.total_mentions(), 1);
        s.apply(Ev::Ws(json!({"event": "multiple_channels_viewed", "data": {"channel_times": {"dm": 1}}})), true);
        assert_eq!(s.total_mentions(), 0);
        assert!(!s.any_unread());
    }

    #[test]
    fn dm_title_is_the_other_person() {
        let mut s = session();
        s.users.insert("bob".into(), User { id: "bob".into(), username: "bob".into(), ..Default::default() });
        let dm = s.channels.iter().find(|c| c.id == "dm").unwrap().clone();
        assert_eq!(s.channel_title(&dm), "bob");
    }

    #[test]
    fn preferences_change_live() {
        let mut s = session();
        assert!(!s.hide_join_leave());
        assert!(s.clock_24h());
        let prefs = json!([{"category": "advanced_settings", "name": "join_leave", "value": "false"},
                           {"category": "display_settings", "name": "use_military_time", "value": "false"}]);
        s.apply(Ev::Ws(json!({"event": "preferences_changed", "data": {"preferences": prefs.to_string()}})), true);
        assert!(s.hide_join_leave());
        assert!(!s.clock_24h());
    }

    #[test]
    fn tabs_open_switch_and_close() {
        let mut s = session();
        s.open_channel("general");
        assert_eq!(s.tabs, ["general"]);
        s.open_in_new_tab("random");
        assert_eq!((s.tabs.clone(), s.tab), (vec!["general".to_string(), "random".to_string()], 1));
        // switching channel inside a tab changes that tab only
        s.open_channel("dm");
        assert_eq!(s.tabs, ["general", "dm"]);
        s.select_tab(0);
        assert_eq!(s.channel.as_deref(), Some("general"));
        s.close_tab(0);
        assert_eq!((s.tabs.clone(), s.tab, s.channel.clone()), (vec!["dm".to_string()], 0, Some("dm".to_string())));
        s.close_tab(0);
        assert_eq!(s.tabs, ["dm"], "the last tab stays");
    }

    #[test]
    fn closed_conversation_hides_until_a_new_message() {
        let mut s = session();
        s.prefs.insert("direct_channel_show/bob".into(), "false".into());
        let dm = s.channels.iter().find(|c| c.id == "dm").unwrap().clone();
        assert!(s.is_hidden(&dm));
        s.apply(posted(post("p1", "dm", "bob", "", "ping"), "D", &[], "bob"), true);
        let dm = s.channels.iter().find(|c| c.id == "dm").unwrap().clone();
        assert!(!s.is_hidden(&dm));
    }

    #[test]
    fn muted_and_favorite_channels() {
        let mut s = session();
        assert!(!s.is_muted("random") && !s.is_favorite("random"));
        s.set_muted("random", true);
        s.set_favorite("random", true);
        assert!(s.is_muted("random") && s.is_favorite("random"));
        s.set_favorite("random", false);
        assert!(!s.is_favorite("random"));
    }

    #[test]
    fn expired_session_signs_out() {
        let mut s = session();
        s.apply(Ev::Expired, true);
        assert_eq!(s.phase, Phase::SignedOut);
        assert!(s.expired);
    }
}
