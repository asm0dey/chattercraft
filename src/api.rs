//! Mattermost REST API v4 client (blocking; called from worker threads) and server URL checks.
use crate::config::ServerEntry;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

#[derive(Deserialize, Clone, Debug, Default)]
pub struct User {
    pub id: String,
    #[serde(default)]
    pub username: String,
    /// Set once the account is deactivated.
    #[serde(default)]
    pub delete_at: i64,
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub last_name: String,
    #[serde(default)]
    pub position: String,
    #[serde(default)]
    pub email: String,
    /// {useAutomaticTimezone, automaticTimezone, manualTimezone}
    #[serde(default)]
    pub timezone: serde_json::Value,
    /// Notification settings (only for the signed-in user): desktop_sound, desktop_notification_sound...
    #[serde(default)]
    pub notify_props: serde_json::Value,
    /// holds `customStatus` (a JSON string: emoji, text)
    #[serde(default)]
    pub props: serde_json::Value,
}

impl User {
    /// The user's time zone name (IANA), as the profile card's "Local Time" uses it.
    pub fn time_zone(&self) -> Option<String> {
        let t = &self.timezone;
        let auto = t["useAutomaticTimezone"].as_str() != Some("false");
        let name = if auto { t["automaticTimezone"].as_str() } else { t["manualTimezone"].as_str() };
        name.filter(|n| !n.is_empty()).map(String::from)
    }

    /// Custom status: (emoji name, text).
    pub fn custom_status(&self) -> Option<(String, String)> {
        let v: serde_json::Value = serde_json::from_str(self.props["customStatus"].as_str()?).ok()?;
        let (e, t) = (v["emoji"].as_str().unwrap_or(""), v["text"].as_str().unwrap_or(""));
        (!e.is_empty() || !t.is_empty()).then(|| (e.to_string(), t.to_string()))
    }
}

#[derive(Deserialize, Clone, Debug)]
pub struct Team {
    pub id: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Channel {
    pub id: String,
    #[serde(default)]
    pub team_id: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub header: String,
    #[serde(default)]
    pub total_msg_count: i64,
    #[serde(default)]
    pub last_post_at: i64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Member {
    pub channel_id: String,
    #[serde(default)]
    pub msg_count: i64,
    #[serde(default)]
    pub mention_count: i64,
    #[serde(default)]
    pub last_viewed_at: i64,
    /// `mark_unread: "mention"` is a muted channel
    #[serde(default)]
    pub notify_props: Value,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct FileInfo {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub has_preview_image: bool,
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
}

/// Link preview attached by the server (`metadata.embeds`): "opengraph", "image", ...
#[derive(Deserialize, Clone, Debug, Default)]
pub struct Embed {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub data: Value,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct PostMeta {
    #[serde(default)]
    pub files: Vec<FileInfo>,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    #[serde(default)]
    pub embeds: Vec<Embed>,
    /// sizes of the pictures in the post's links, so their room is kept before they load
    #[serde(default)]
    pub images: HashMap<String, ImageSize>,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct ImageSize {
    #[serde(default)]
    pub width: i64,
    #[serde(default)]
    pub height: i64,
}

#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Reaction {
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub post_id: String,
    #[serde(default)]
    pub emoji_name: String,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Post {
    pub id: String,
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub root_id: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub create_at: i64,
    #[serde(default)]
    pub delete_at: i64,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub edit_at: i64,
    #[serde(default)]
    pub is_following: Option<bool>,
    #[serde(default)]
    pub reply_count: i64,
    #[serde(rename = "type", default)]
    pub kind: String,
    /// Extra fields by post type (a call's start_at / end_at...).
    #[serde(default)]
    pub props: serde_json::Value,
    #[serde(default)]
    pub metadata: PostMeta,
}

/// Most messages one search brings.
// shortcut: no further pages, add "Load more" when the first 100 turn out too few
pub const SEARCH_PAGE: usize = 100;

#[derive(Deserialize)]
struct PostList {
    #[serde(default)]
    order: Vec<String>,
    #[serde(default)]
    posts: HashMap<String, Post>,
}

impl PostList {
    /// Oldest first.
    fn into_vec(mut self) -> Vec<Post> {
        let mut v: Vec<Post> = self.order.iter().filter_map(|id| self.posts.remove(id)).collect();
        v.sort_by_key(|p| p.create_at);
        v
    }
}

#[derive(Debug, Clone)]
pub enum ApiError {
    Unauthorized,
    Other(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Unauthorized => write!(f, "Session expired: please sign in again."),
            ApiError::Other(s) => write!(f, "{s}"),
        }
    }
}

type R<T> = Result<T, ApiError>;

#[derive(Clone)]
pub struct Api {
    pub base: String,
    pub token: Option<String>,
    http: reqwest::blocking::Client,
}

fn client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("chattercraft/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

fn server_error(status: reqwest::StatusCode, body: &str) -> ApiError {
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return ApiError::Unauthorized;
    }
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(String::from))
        .unwrap_or_else(|| format!("Server answered {status}"));
    ApiError::Other(msg)
}

impl Api {
    pub fn new(base: &str, token: Option<String>) -> Api {
        Api { base: base.trim_end_matches('/').to_string(), token, http: client() }
    }

    fn req(&self, m: reqwest::Method, path: &str) -> reqwest::blocking::RequestBuilder {
        let mut r = self.http.request(m, format!("{}/api/v4/{}", self.base, path));
        if let Some(t) = &self.token {
            r = r.bearer_auth(t).header("X-Requested-With", "XMLHttpRequest");
        }
        r
    }

    /// What the server suggests after a "/" typed in a channel: (completed command without its
    /// "/", hint about what follows, description).
    pub fn command_suggestions(&self, team: &str, channel: &str, root: &str, input: &str) -> R<Vec<(String, String, String)>> {
        let input: String = url::form_urlencoded::byte_serialize(input.as_bytes()).collect();
        let v: serde_json::Value = self.get(&format!("teams/{team}/commands/autocomplete_suggestions?user_input={input}&channel_id={channel}&root_id={root}"))?;
        let text = |s: &serde_json::Value, k: &str| s[k].as_str().unwrap_or_default().trim().to_string();
        Ok(v.as_array().map(|a| a.iter().map(|s| (text(s, "Complete"), text(s, "Hint"), text(s, "Description"))).collect()).unwrap_or_default())
    }
    /// Runs a slash command; the answer says where to go next, if anywhere (`goto_location`).
    pub fn run_command(&self, team: &str, channel: &str, root: &str, command: &str) -> R<serde_json::Value> {
        self.post("commands/execute", &json!({"team_id": team, "channel_id": channel, "root_id": root, "command": command}))
    }
    /// Messages matching `terms` (with from:, in:, before: ... as the server reads them), newest
    /// first. `any`: one matching word is enough.
    pub fn search_posts(&self, team: &str, terms: &str, any: bool) -> R<Vec<Post>> {
        let offset = chrono::Local::now().offset().local_minus_utc();
        let body = json!({"terms": terms, "is_or_search": any, "time_zone_offset": offset, "include_deleted_channels": false, "page": 0, "per_page": SEARCH_PAGE});
        let mut v = self.post::<PostList>(&format!("teams/{team}/posts/search"), &body)?.into_vec();
        v.reverse();
        Ok(v)
    }
    /// GET from a server plugin's own API (`/plugins/<id>/...`).
    pub fn plugin_get(&self, path: &str) -> R<serde_json::Value> {
        let mut r = self.http.get(format!("{}/plugins/{}", self.base, path));
        if let Some(t) = &self.token {
            r = r.bearer_auth(t).header("X-Requested-With", "XMLHttpRequest");
        }
        self.send(r)
    }

    fn send<T: DeserializeOwned>(&self, r: reqwest::blocking::RequestBuilder) -> R<T> {
        let resp = r.send().map_err(|e| ApiError::Other(format!("Can't reach the server: {e}")))?;
        let status = resp.status();
        let body = resp.text().map_err(|e| ApiError::Other(e.to_string()))?;
        if !status.is_success() {
            return Err(server_error(status, &body));
        }
        serde_json::from_str(&body).map_err(|e| ApiError::Other(format!("Unexpected answer: {e}")))
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> R<T> {
        self.send(self.req(reqwest::Method::GET, path))
    }

    pub fn post<T: DeserializeOwned>(&self, path: &str, body: &Value) -> R<T> {
        self.send(self.req(reqwest::Method::POST, path).json(body))
    }

    /// POST /users/login; the session token comes back in the `Token` header.
    pub fn login(&self, login_id: &str, password: &str, mfa: &str) -> R<(String, User)> {
        let mut body = json!({"login_id": login_id, "password": password});
        if !mfa.trim().is_empty() {
            body["token"] = json!(mfa.trim());
        }
        let resp = self
            .req(reqwest::Method::POST, "users/login")
            .json(&body)
            .send()
            .map_err(|e| ApiError::Other(format!("Can't reach the server: {e}")))?;
        let status = resp.status();
        let token = resp.headers().get("Token").and_then(|v| v.to_str().ok()).map(String::from);
        let text = resp.text().unwrap_or_default();
        if !status.is_success() {
            return Err(match server_error(status, &text) {
                ApiError::Unauthorized => ApiError::Other(
                    serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| v["message"].as_str().map(String::from))
                        .unwrap_or_else(|| "Wrong username or password.".into()),
                ),
                e => e,
            });
        }
        let user: User = serde_json::from_str(&text).map_err(|e| ApiError::Other(e.to_string()))?;
        let token = token.ok_or_else(|| ApiError::Other("The server sent no session token.".into()))?;
        Ok((token, user))
    }

    pub fn me(&self) -> R<User> {
        self.get("users/me")
    }
    pub fn teams(&self) -> R<Vec<Team>> {
        self.get("users/me/teams")
    }
    pub fn channels(&self, team: &str) -> R<Vec<Channel>> {
        self.get(&format!("users/me/teams/{team}/channels"))
    }
    pub fn members(&self, team: &str) -> R<Vec<Member>> {
        self.get(&format!("users/me/teams/{team}/channels/members"))
    }
    pub fn posts(&self, channel: &str) -> R<Vec<Post>> {
        self.get::<PostList>(&format!("channels/{channel}/posts?per_page=60&collapsedThreads=true")).map(PostList::into_vec)
    }
    pub fn thread(&self, root: &str) -> R<Vec<Post>> {
        self.get::<PostList>(&format!("posts/{root}/thread")).map(PostList::into_vec)
    }
    pub fn users_by_ids(&self, ids: &[String]) -> R<Vec<User>> {
        self.post("users/ids", &json!(ids))
    }
    pub fn create_post(&self, channel: &str, message: &str, root: &str) -> R<Post> {
        self.post("posts", &json!({"channel_id": channel, "message": message, "root_id": root}))
    }
    pub fn send_json(&self, method: reqwest::Method, path: &str, body: &Value) -> R<Value> {
        self.send(self.req(method, path).json(body))
    }
    /// Post reminder: the server's system bot reminds `me` of the post at `at` (Unix seconds).
    pub fn set_reminder(&self, me: &str, post: &str, at: i64) -> R<Value> {
        self.post(&format!("users/{me}/posts/{post}/reminder"), &json!({"target_time": at}))
    }
    pub fn delete(&self, path: &str) -> R<Value> {
        self.send(self.req(reqwest::Method::DELETE, path))
    }
    pub fn react(&self, me: &str, post: &str, emoji: &str) -> R<Value> {
        self.post("reactions", &json!({"user_id": me, "post_id": post, "emoji_name": emoji}))
    }
    pub fn unreact(&self, post: &str, emoji: &str) -> R<Value> {
        self.delete(&format!("users/me/posts/{post}/reactions/{emoji}"))
    }
    pub fn edit_post(&self, id: &str, message: &str) -> R<Post> {
        self.send(self.req(reqwest::Method::PUT, &format!("posts/{id}/patch")).json(&json!({"message": message})))
    }
    pub fn delete_post(&self, id: &str) -> R<Value> {
        self.delete(&format!("posts/{id}"))
    }
    pub fn pin(&self, id: &str, pin: bool) -> R<Value> {
        self.post(&format!("posts/{id}/{}", if pin { "pin" } else { "unpin" }), &json!({}))
    }
    pub fn direct_channel(&self, me: &str, other: &str) -> R<Channel> {
        self.post("channels/direct", &json!([me, other]))
    }
    pub fn user_by_username(&self, name: &str) -> R<User> {
        self.get(&format!("users/username/{name}"))
    }
    pub fn view_channel(&self, channel: &str) -> R<Value> {
        self.post("channels/members/me/view", &json!({"channel_id": channel}))
    }
    pub fn download(&self, file_id: &str) -> R<Vec<u8>> {
        self.bytes(&format!("files/{file_id}"))
    }
    /// Bytes of an image: a file's preview (`file:<id>`) or a picture from a link (`url:<address>`).
    pub fn image_bytes(&self, key: &str) -> R<Vec<u8>> {
        // full size for the picture viewer: the file itself, or the same web address
        if let Some(rest) = key.strip_prefix("full:") {
            return match rest.strip_prefix("file:") {
                Some(id) => self.bytes(&format!("files/{id}")),
                None => self.image_bytes(rest),
            };
        }
        if let Some(id) = key.strip_prefix("file:") {
            return self.bytes(&format!("files/{id}/preview"));
        }
        if let Some(id) = key.strip_prefix("avatar:") {
            return self.bytes(&format!("users/{id}/image"));
        }
        if let Some(name) = key.strip_prefix("custom:") {
            let e: Value = self.get(&format!("emoji/name/{name}"))?;
            let id = e["id"].as_str().ok_or_else(|| ApiError::Other("no such emoji".into()))?;
            return self.bytes(&format!("emoji/{id}/image"));
        }
        let url = key.strip_prefix("url:").unwrap_or(key);
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(ApiError::Other("not a web address".into()));
        }
        let mut r = self.http.get(url);
        if url.starts_with(&self.base) {
            if let Some(t) = &self.token {
                r = r.bearer_auth(t);
            }
        }
        let resp = r.send().map_err(|e| ApiError::Other(e.to_string()))?;
        if !resp.status().is_success() || resp.content_length().unwrap_or(0) > 20 << 20 {
            return Err(ApiError::Other("image not available".into()));
        }
        resp.bytes().map(|b| b.to_vec()).map_err(|e| ApiError::Other(e.to_string()))
    }
    fn bytes(&self, path: &str) -> R<Vec<u8>> {
        let resp = self
            .req(reqwest::Method::GET, path)
            .send()
            .map_err(|e| ApiError::Other(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(server_error(status, ""));
        }
        resp.bytes().map(|b| b.to_vec()).map_err(|e| ApiError::Other(e.to_string()))
    }
    pub fn logout(&self) {
        let _ = self.req(reqwest::Method::POST, "users/logout").send();
    }

    pub fn websocket_url(&self) -> String {
        let ws = if let Some(rest) = self.base.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.base.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            self.base.clone()
        };
        format!("{ws}/api/v4/websocket")
    }
}

// ---------- server URL validation (handleServerURLValidation, index.js @~119000) ----------

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Missing,
    Invalid,
    UrlExists,
    NotMattermost,
    Insecure,
    UrlUpdated,
    UrlNotMatched,
    Ok,
}

#[derive(Clone, Debug)]
pub struct Validation {
    pub status: Status,
    pub url: String,
    pub suggested_name: String,
    pub message: String,
}

impl Validation {
    /// The server can be saved with these results (warnings included), as in the original.
    pub fn can_save(&self) -> bool {
        matches!(self.status, Status::Ok | Status::Insecure | Status::UrlUpdated | Status::UrlNotMatched)
    }
    pub fn is_error(&self) -> bool {
        matches!(self.status, Status::Missing | Status::Invalid | Status::UrlExists)
    }
}

/// Adds `https://` when no scheme was typed.
pub fn normalize_url(input: &str) -> Option<url::Url> {
    let t = input.trim();
    let with_scheme = if t.contains("://") { t.to_string() } else { format!("https://{t}") };
    let u = url::Url::parse(&with_scheme).ok()?;
    if (u.scheme() == "http" || u.scheme() == "https") && u.host_str().is_some() { Some(u) } else { None }
}

fn same_url(a: &str, b: &str) -> bool {
    let n = |s: &str| normalize_url(s).map(|u| u.as_str().trim_end_matches('/').to_lowercase());
    n(a).is_some() && n(a) == n(b)
}

/// Checks done before touching the network.
pub fn check_local(input: &str, existing: &[ServerEntry], editing: Option<usize>) -> Result<url::Url, Validation> {
    let fail = |status, message: &str| Validation {
        status,
        url: input.to_string(),
        suggested_name: String::new(),
        message: message.into(),
    };
    if input.trim().is_empty() {
        return Err(fail(Status::Missing, "URL is required."));
    }
    let Some(u) = normalize_url(input) else {
        return Err(fail(Status::Invalid, "URL is not formatted correctly."));
    };
    for (i, s) in existing.iter().enumerate() {
        if Some(i) != editing && same_url(&s.url, u.as_str()) {
            return Err(fail(Status::UrlExists, "A server with the same URL already exists."));
        }
    }
    Ok(u)
}

pub fn check_name(name: &str, existing: &[ServerEntry], editing: Option<usize>) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some("Name is required.");
    }
    if existing.iter().enumerate().any(|(i, s)| Some(i) != editing && s.name.trim() == name.trim()) {
        return Some("A server with the same name already exists.");
    }
    None
}

struct RemoteInfo {
    version: String,
    site_url: String,
    site_name: String,
}

fn remote_info(base: &str) -> Option<RemoteInfo> {
    let api = Api::new(base, None);
    api.get::<Value>("system/ping").ok()?;
    let cfg: Value = api.get("config/client?format=old").ok()?;
    let s = |k: &str| cfg.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    Some(RemoteInfo { version: s("Version"), site_url: s("SiteURL"), site_name: s("SiteName") })
}

pub fn validate(input: &str, existing: &[ServerEntry], editing: Option<usize>) -> Validation {
    let mut u = match check_local(input, existing, editing) {
        Ok(u) => u,
        Err(v) => return v,
    };
    loop {
        let trimmed = u.as_str().trim_end_matches('/').to_string();
        let https = trimmed.replacen("http://", "https://", 1);
        let http = https.replacen("https://", "http://", 1);
        let (found, info) = match remote_info(&https) {
            Some(i) => (https, Some(i)),
            None => (http.clone(), remote_info(&http)),
        };
        let Some(info) = info else {
            // retry with the last path segment removed, as the original does
            if u.path() != "/" && !u.path().is_empty() {
                let s = trimmed.clone();
                if let Some(cut) = s.rfind('/').filter(|&c| c > s.find("://").unwrap_or(0) + 3) {
                    if let Some(nu) = normalize_url(&s[..cut]) {
                        u = nu;
                        continue;
                    }
                }
            }
            return Validation {
                status: Status::NotMattermost,
                url: trimmed,
                suggested_name: String::new(),
                message: "The server URL provided does not appear to point to a valid Mattermost server. Please verify the URL and check your connection.".into(),
            };
        };
        let host = normalize_url(&found).and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
        let suggested_name = if info.site_name.is_empty() || info.site_name == "Mattermost" {
            host.split('.').next().unwrap_or_default().to_string()
        } else {
            info.site_name.clone()
        };
        let v = |status, url: String, message: String| Validation { status, url, suggested_name: suggested_name.clone(), message };
        if found.starts_with("http://") {
            return v(Status::Insecure, found, "Your server URL is potentially insecure. For best results, use a URL with the HTTPS protocol.".into());
        }
        let site = info.site_url.trim_end_matches('/').to_string();
        if !site.is_empty() && !same_url(&site, &found) {
            if existing.iter().enumerate().any(|(i, s)| Some(i) != editing && same_url(&s.url, &site)) {
                return v(Status::UrlExists, site, "A server with the same URL already exists.".into());
            }
            return if remote_info(&site).is_some() {
                v(Status::UrlUpdated, site, format!("The server URL provided has been updated to match the configured Site URL on your Mattermost server. Server version: {}", info.version))
            } else {
                v(Status::UrlNotMatched, found, format!("The server URL does not match the configured Site URL on your Mattermost server. Server version: {}", info.version))
            };
        }
        return v(Status::Ok, found, format!("Server URL is valid. Server version: {}", info.version));
    }
}

/// The local test server's alice (signed in) and bob, made on first use: the first account on
/// a fresh server may sign up without an invite. See `tests::validates_local_server`.
#[cfg(test)]
pub(crate) fn local_test_users() -> (Api, User, User) {
    const URL: &str = "http://127.0.0.1:8065";
    const PW: &str = "Passw0rd!123";
    let anon = Api::new(URL, None);
    // tests run side by side: another one may have just made them, so a failed create is fine
    if anon.login("alice", PW, "").is_err() {
        let _ = anon.post::<Value>("users", &json!({"email": "alice@example.com", "username": "alice", "password": PW}));
    }
    let mut login = anon.login("alice", PW, "");
    for _ in 0..20 {
        if login.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        login = anon.login("alice", PW, "");
    }
    let (token, me) = login.expect("login");
    let api = Api::new(URL, Some(token));
    if api.user_by_username("bob").is_err() {
        let _ = api.post::<Value>("users", &json!({"email": "bob@example.com", "username": "bob", "password": PW}));
    }
    let bob = api.user_by_username("bob").unwrap();
    (api, me, bob)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(name: &str, url: &str) -> ServerEntry {
        ServerEntry { name: name.into(), url: url.into(), order: 0, is_predefined: false }
    }
    #[test]
    fn local_checks() {
        let ex = vec![entry("Work", "https://chat.example.com")];
        assert_eq!(check_local("", &ex, None).unwrap_err().status, Status::Missing);
        assert_eq!(check_local("chat.example.com/", &ex, None).unwrap_err().status, Status::UrlExists);
        assert!(check_local("chat.example.com", &ex, Some(0)).is_ok());
        assert_eq!(check_local("ftp://x", &ex, None).unwrap_err().status, Status::Invalid);
        assert_eq!(normalize_url("other.org").unwrap().as_str(), "https://other.org/");
        assert_eq!(check_name("Work", &ex, None), Some("A server with the same name already exists."));
        assert_eq!(check_name(" ", &ex, None), Some("Name is required."));
    }

    /// Against a real server on 127.0.0.1:8065, set up with sample users and messages if it is
    /// empty: `docker run -p 8065:8065 mattermost/mattermost-preview`, then
    /// `cargo test -- --include-ignored` (the CI workflow does this).
    #[test]
    #[ignore]
    fn validates_local_server() {
        const URL: &str = "http://127.0.0.1:8065";
        const PW: &str = "Passw0rd!123";
        let v = validate("127.0.0.1:8065", &[], None);
        assert_eq!(v.status, Status::Insecure, "{v:?}");
        assert_eq!(v.url, URL);
        assert_eq!(validate("127.0.0.1:1", &[], None).status, Status::NotMattermost);
        let (api, me, bob) = super::local_test_users();
        assert_eq!(me.username, "alice");
        assert!(Api::new(URL, None).login("alice", "wrong", "").is_err());
        if api.teams().unwrap().is_empty() {
            api.post::<Value>("teams", &json!({"name": "design-studio", "display_name": "Design Studio", "type": "O"})).expect("team");
        }
        let team = &api.teams().unwrap()[0];
        let _ = api.post::<Value>(&format!("teams/{}/members", team.id), &json!({"team_id": team.id, "user_id": bob.id}));
        let ch = api.channels(&team.id).unwrap();
        let ts = ch.iter().find(|c| c.name == "town-square").unwrap();
        if !api.posts(&ts.id).unwrap().iter().any(|p| p.message.starts_with("Good morning")) {
            let root = api.create_post(&ts.id, "Good morning! The new build is up on staging.", "").unwrap();
            api.create_post(&ts.id, "Great, ping me if anything breaks.", &root.id).unwrap();
        }
        let root = api.posts(&ts.id).unwrap().into_iter().find(|p| p.message.starts_with("Good morning")).unwrap();
        assert!(api.thread(&root.id).unwrap().len() >= 2);
        let me = api.me().unwrap();
        api.react(&me.id, &root.id, "+1").unwrap();
        assert!(api.posts(&ts.id).unwrap().iter().any(|p| p.id == root.id && p.metadata.reactions.iter().any(|r| r.emoji_name == "+1")));
        api.unreact(&root.id, "+1").unwrap();
        api.pin(&root.id, true).unwrap();
        let mine = api.create_post(&ts.id, "typo", "").unwrap();
        assert_eq!(api.edit_post(&mine.id, "fixed").unwrap().message, "fixed");
        api.delete_post(&mine.id).unwrap();
        api.set_reminder(&me.id, &root.id, chrono::Utc::now().timestamp() + 1800).expect("reminder");
        assert_eq!(api.direct_channel(&me.id, &bob.id).unwrap().kind, "D");
        assert!(api.posts(&ts.id).unwrap().iter().any(|p| p.id == root.id && p.reply_count >= 1));
    }

    /// Slash commands against the local server: suggestions, running one, and an unknown one.
    #[test]
    #[ignore]
    fn slash_commands_on_the_local_server() {
        let (api, me, bob) = super::local_test_users();
        let dm = api.direct_channel(&me.id, &bob.id).unwrap();
        // the team may be in the making by the test running alongside
        let team = (0..40).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(250));
            api.teams().ok()?.into_iter().next()
        });
        let team = team.expect("a team").id;
        let offered = api.command_suggestions(&team, &dm.id, "", "/aw").unwrap();
        assert!(offered.iter().any(|(c, ..)| c == "away"), "{offered:?}");
        let word = format!("ran-{}", chrono::Utc::now().timestamp_millis());
        api.run_command(&team, &dm.id, "", &format!("/shrug {word}")).unwrap();
        let posted = (0..20).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(250));
            api.posts(&dm.id).unwrap().iter().any(|p| p.message.contains(&word) && !p.message.starts_with('/'))
        });
        assert!(posted, "/shrug posts its message");
        // search finds it, newest first, and the in: filter holds
        let hits = (0..40).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(250));
            api.search_posts(&team, &word, false).unwrap().iter().any(|p| p.message.contains(&word))
        });
        assert!(hits, "search finds the message");
        assert!(!api.search_posts(&team, &format!("in:@bob {word}"), false).unwrap().is_empty());
        assert!(api.search_posts(&team, &format!("in:town-square {word}"), false).unwrap().is_empty());
        let ApiError::Other(why) = api.run_command(&team, &dm.id, "", "/no-such-command").unwrap_err() else { panic!() };
        assert!(why.contains("not found"), "{why}");
    }
}
