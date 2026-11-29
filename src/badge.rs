//! Launcher (taskbar/dock) unread badge on Linux, sent the way the original's engine does it:
//! Electron launcher_entry.cc in com.Mattermost.Desktop — SetCount @0x646bdf0, EmitUpdate @0x646bea0.
//! D-Bus signal `Update` on `/com/canonical/unity/launcherentry`, interface
//! `com.canonical.Unity.LauncherEntry`, body ("application://<desktop file>", {count, count-visible}),
//! with count-visible = count != 0 (setne @0x646be44).
use std::sync::mpsc::{Sender, channel};

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const DESKTOP_FILE: &str = "chattercraft.desktop";
/// The macOS app bundle's identifier (Info.plist written by build-macos.sh).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const MAC_BUNDLE_ID: &str = "app.chattercraft.desktop";

pub struct Badge {
    tx: Option<Sender<i64>>,
    last: Option<i64>,
}

impl Badge {
    pub fn new() -> Badge {
        #[cfg(target_os = "linux")]
        {
            let (tx, rx) = channel::<i64>();
            std::thread::spawn(move || {
                // shortcut: no session bus (e.g. a bare X session) means no badge; the title count still shows.
                let Ok(conn) = zbus::blocking::Connection::session() else { return };
                let uri = format!("application://{DESKTOP_FILE}");
                for count in rx {
                    let mut props = std::collections::HashMap::new();
                    props.insert("count", zbus::zvariant::Value::from(count));
                    props.insert("count-visible", zbus::zvariant::Value::from(count != 0));
                    let _ = conn.emit_signal(
                        None::<&str>,
                        "/com/canonical/unity/launcherentry",
                        "com.canonical.Unity.LauncherEntry",
                        "Update",
                        &(uri.as_str(), props),
                    );
                }
            });
            Badge { tx: Some(tx), last: None }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = channel::<i64>;
            Badge { tx: None, last: None }
        }
    }

    /// Sends only when the number changes.
    pub fn set(&mut self, count: i64) {
        if self.last != Some(count) {
            self.last = Some(count);
            // macOS: the number on the Dock icon, as the original's app.dock.setBadge
            #[cfg(target_os = "macos")]
            crate::macos::set_dock_badge(&if count > 0 { count.to_string() } else { String::new() });
            if let Some(tx) = &self.tx {
                let _ = tx.send(count);
            }
        }
    }
}
