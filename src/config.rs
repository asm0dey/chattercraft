//! Settings file, same shape as the original desktop app's config.json (version 4).
//! Defaults follow index.js @1579233 (see MECHANICS.md).
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerEntry {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub is_predefined: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub version: u32,
    pub servers: Vec<ServerEntry>,
    pub show_unread_badge: bool,
    pub dark_mode: bool,
    pub last_active_server: usize,
    pub download_location: String,
    pub start_in_fullscreen: bool,
    pub view_limit: u32,
    /// Look for a new release of this app once a day.
    pub auto_check_for_updates: bool,
    /// Keys this rebuild doesn't act on yet; kept so the file round-trips.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_downloads() -> String {
    std::env::var("XDG_DOWNLOAD_DIR")
        .ok()
        .map(PathBuf::from)
        .or_else(dirs::download_dir)
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl Default for Config {
    fn default() -> Self {
        let linux = cfg!(target_os = "linux");
        let extra = json!({
            "showTrayIcon": true,
            "trayIconTheme": "use_system",
            "minimizeToTray": !linux,
            "notifications": {"flashWindow": if linux {0} else {2}, "bounceIcon": true, "bounceIconType": "informational"},
            "useSpellChecker": true,
            "enableHardwareAcceleration": true,
            "autostart": true,
            "hideOnStart": false,
            "spellCheckerLocales": [],
            "logLevel": "info",
            "themeSyncing": true,
            "useNativeTitleBar": false,
        });
        Config {
            version: 4,
            servers: vec![],
            show_unread_badge: true,
            dark_mode: false,
            last_active_server: 0,
            download_location: default_downloads(),
            start_in_fullscreen: false,
            view_limit: 15,
            auto_check_for_updates: true,
            extra: extra.as_object().cloned().unwrap_or_default(),
        }
    }
}

pub fn dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("chattercraft");
    // settings, sign-ins and last channels from before the rename (it was "native-chat") come along once
    let old = base.join("native-chat");
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &dir);
    }
    dir
}

/// Where the original desktop app keeps its settings, so first start can bring the servers over.
fn original_configs() -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(c) = dirs::config_dir() {
        v.push(c.join("Mattermost/config.json"));
    }
    if let Some(h) = dirs::home_dir() {
        v.push(h.join(".var/app/com.mattermost.Desktop/config/Mattermost/config.json"));
    }
    v
}

impl Config {
    pub fn load() -> Config {
        let path = dir().join("config.json");
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(c) = serde_json::from_str::<Config>(&text) {
                return c;
            }
        }
        for p in original_configs() {
            if let Ok(text) = std::fs::read_to_string(&p) {
                if let Ok(mut c) = serde_json::from_str::<Config>(&text) {
                    if c.version == 4 {
                        c.normalize();
                        c.save();
                        return c;
                    }
                }
            }
        }
        Config::default()
    }

    pub fn normalize(&mut self) {
        self.servers.sort_by_key(|s| s.order);
        for (i, s) in self.servers.iter_mut().enumerate() {
            s.order = i as u32;
        }
        // setServers keeps viewLimit >= number of servers (index.js @1588542)
        self.view_limit = self.view_limit.max(self.servers.len() as u32).max(1);
        if self.last_active_server >= self.servers.len() {
            self.last_active_server = 0;
        }
    }

    pub fn save(&self) {
        let d = dir();
        let _ = std::fs::create_dir_all(&d);
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(d.join("config.json"), text);
        }
    }
}

/// Sign-in tokens per server URL. Kept apart from config.json and readable only by the user.
#[derive(Serialize, Deserialize, Default)]
pub struct Sessions {
    pub tokens: HashMap<String, String>,
}

impl Sessions {
    pub fn load() -> Sessions {
        std::fs::read_to_string(dir().join("sessions.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    // shortcut: plain file with 0600 permissions, upgrade to the system keyring (Secret Service) later.
    pub fn save(&self) {
        let d = dir();
        let _ = std::fs::create_dir_all(&d);
        let p = d.join("sessions.json");
        if let Ok(text) = serde_json::to_string(self) {
            let _ = std::fs::write(&p, text);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
}

/// The team and channel last open on each server (per team too), so the app reopens them,
/// as the web app does from its local storage. The server keeps no such record.
#[derive(Serialize, Deserialize, Default)]
pub struct LastOpen {
    #[serde(default)]
    pub servers: HashMap<String, LastOnServer>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct LastOnServer {
    #[serde(default)]
    pub team: String,
    /// team id → channel id
    #[serde(default)]
    pub channels: HashMap<String, String>,
}

impl LastOpen {
    fn path() -> PathBuf {
        dir().join("last-open.json")
    }

    pub fn get(url: &str) -> LastOnServer {
        if cfg!(test) {
            return LastOnServer::default();
        }
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| serde_json::from_str::<LastOpen>(&t).ok())
            .and_then(|mut l| l.servers.remove(url))
            .unwrap_or_default()
    }

    pub fn remember(url: &str, team: &str, channel: &str) {
        // tests drive sessions too; they must never write the person's settings
        if cfg!(test) {
            return;
        }
        let mut all: LastOpen = std::fs::read_to_string(Self::path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let entry = all.servers.entry(url.to_string()).or_default();
        entry.team = team.to_string();
        entry.channels.insert(team.to_string(), channel.to_string());
        let _ = std::fs::create_dir_all(dir());
        if let Ok(text) = serde_json::to_string_pretty(&all) {
            let _ = std::fs::write(Self::path(), text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The original desktop app's config.json (version 4) reads as is and keeps its other keys.
    #[test]
    fn reads_the_original_config_and_keeps_unknown_keys() {
        let text = r#"{"version":4,"servers":[{"name":"B","url":"https://b.example","order":1,"isPredefined":false},
            {"name":"A","url":"https://a.example","order":0}],"showTrayIcon":true,"darkMode":true,
            "lastActiveServer":7,"viewLimit":1,"spellCheckerLocales":["en"],"futureKey":{"x":1}}"#;
        let mut c: Config = serde_json::from_str(text).unwrap();
        c.normalize();
        assert_eq!(c.servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        assert!(c.dark_mode);
        assert_eq!(c.last_active_server, 0, "out of range falls back to the first server");
        assert_eq!(c.view_limit, 2, "at least the number of servers");
        let back: serde_json::Value = serde_json::to_value(&c).unwrap();
        assert_eq!(back["futureKey"]["x"], 1);
        assert_eq!(back["showTrayIcon"], true);
    }

    #[test]
    fn defaults_match_the_original() {
        let c = Config::default();
        assert_eq!(c.version, 4);
        assert!(c.show_unread_badge);
        assert!(!c.dark_mode);
        assert_eq!(c.view_limit, 15);
        assert_eq!(c.extra["trayIconTheme"], "use_system");
    }
}
