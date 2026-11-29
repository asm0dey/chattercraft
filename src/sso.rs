//! Single sign-on (GitLab, Google, Office 365, OpenID, SAML) in the system browser, the way
//! Mattermost's mobile app does it: open `<server>/oauth/<provider>/mobile_login?redirect_to=mmauth://callback`;
//! after sign-in the server sends the browser to `mmauth://callback?MMAUTHTOKEN=…&MMCSRF=…`.
//! The OS hands that link to a second copy of this app, which passes it to the running one over a
//! private local socket.
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const CALLBACK: &str = "mmauth://callback";

fn socket_path() -> PathBuf {
    dirs::runtime_dir().unwrap_or_else(crate::config::dir).join("chattercraft-sso.sock")
}

/// Sign-in choices the server offers, from `/api/v4/config/client?format=old`: (button label, path).
pub fn providers(cfg: &serde_json::Value) -> Vec<(String, String)> {
    let on = |k: &str| cfg[k].as_str() == Some("true");
    let text = |k: &str, d: &str| cfg[k].as_str().filter(|s| !s.is_empty()).unwrap_or(d).to_string();
    let mut v = vec![];
    if on("EnableSignUpWithGitLab") {
        v.push((text("GitLabButtonText", "GitLab"), "oauth/gitlab/mobile_login".into()));
    }
    if on("EnableSignUpWithGoogle") {
        v.push(("Google".into(), "oauth/google/mobile_login".into()));
    }
    if on("EnableSignUpWithOffice365") {
        v.push(("Entra ID".into(), "oauth/office365/mobile_login".into()));
    }
    if on("EnableSignUpWithOpenId") {
        v.push((text("OpenIdButtonText", "OpenID"), "oauth/openid/mobile_login".into()));
    }
    if on("EnableSaml") {
        v.push((text("SamlLoginButtonText", "SAML"), "login/sso/saml?action=mobile".into()));
    }
    v
}

pub fn start_url(base: &str, path: &str) -> String {
    let sep = if path.contains('?') { '&' } else { '?' };
    format!("{base}/{path}{sep}redirect_to=mmauth%3A%2F%2Fcallback")
}

/// The session token from the callback link.
pub fn token_from_callback(link: &str) -> Option<String> {
    let u = url::Url::parse(link).ok()?;
    u.query_pairs().find(|(k, _)| k == "MMAUTHTOKEN").map(|(_, v)| v.into_owned()).filter(|t| !t.is_empty())
}

/// Second copy of the app, started by the browser with the callback link: hand it over and quit.
pub fn forward(link: &str) -> Result<(), String> {
    #[cfg(unix)]
    {
        let mut s = std::os::unix::net::UnixStream::connect(socket_path())
            .map_err(|_| "No sign-in is waiting. Start it from the app's sign-in screen.".to_string())?;
        s.write_all(link.as_bytes()).map_err(|e| e.to_string())
    }
    #[cfg(not(unix))]
    {
        let _ = link;
        Err("Browser sign-in isn't available on this system yet.".into())
    }
}

/// Makes the OS open `mmauth://` links with this program (Linux desktop entry + xdg-mime).
fn register_handler() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let apps = dirs::data_dir().ok_or("no data folder")?.join("applications");
        std::fs::create_dir_all(&apps).map_err(|e| e.to_string())?;
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec=\"{}\" %u\nTerminal=false\nNoDisplay=false\nCategories=Network;InstantMessaging;\nMimeType=x-scheme-handler/mmauth;\nStartupWMClass=chattercraft\n",
            crate::app::APP_NAME,
            exe.display()
        );
        std::fs::write(apps.join(crate::badge::DESKTOP_FILE), entry).map_err(|e| e.to_string())?;
        // the menu entry from before the rename (it was "native-chat")
        let _ = std::fs::remove_file(apps.join("native-chat.desktop"));
        let _ = std::process::Command::new("update-desktop-database").arg(&apps).status();
        std::process::Command::new("xdg-mime")
            .args(["default", crate::badge::DESKTOP_FILE, "x-scheme-handler/mmauth"])
            .status()
            .map_err(|e| format!("xdg-mime: {e}"))?;
    }
    // macOS registers `mmauth://` from the app bundle's Info.plist (build-macos.sh writes it);
    // the link then arrives as an Apple event (macos.rs), so only the bundle can receive it.
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        if !exe.to_string_lossy().contains(".app/Contents/MacOS/") {
            return Err("To sign in through your browser on macOS, open Chattercraft.app (made by build-macos.sh), or use a personal access token.".into());
        }
    }
    Ok(())
}

fn open_browser(url: &str) -> Result<(), String> {
    let (cmd, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else if cfg!(windows) {
        ("cmd", vec!["/C", "start", "", url])
    } else {
        ("xdg-open", vec![url])
    };
    std::process::Command::new(cmd).args(args).spawn().map(|_| ()).map_err(|e| format!("Could not open the browser: {e}"))
}

/// Opens the browser and waits (up to 10 minutes, or until `alive` turns false) for the callback.
pub fn run(base: &str, path: &str, alive: Arc<AtomicBool>) -> Result<String, String> {
    #[cfg(unix)]
    {
        let sock = socket_path();
        let _ = std::fs::remove_file(&sock);
        let listener = std::os::unix::net::UnixListener::bind(&sock).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        register_handler()?;
        open_browser(&start_url(base, path))?;
        let deadline = Instant::now() + Duration::from_secs(600);
        let result = loop {
            if !alive.load(Ordering::Relaxed) {
                break Err(String::new());
            }
            if Instant::now() > deadline {
                break Err("Sign-in timed out. Try again.".into());
            }
            match listener.accept() {
                Ok((s, _)) => {
                    let _ = s.set_nonblocking(false);
                    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut link = String::new();
                    let _ = s.take(8192).read_to_string(&mut link);
                    if let Some(t) = token_from_callback(link.trim()) {
                        break Ok(t);
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(250)),
            }
        };
        let _ = std::fs::remove_file(&sock);
        result
    }
    #[cfg(not(unix))]
    {
        let _ = (base, path, alive);
        Err("Browser sign-in isn't available on this system yet.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_and_providers() {
        assert_eq!(token_from_callback("mmauth://callback?MMAUTHTOKEN=abc123&MMCSRF=x").as_deref(), Some("abc123"));
        assert_eq!(token_from_callback("mmauth://callback?MMCSRF=x"), None);
        assert_eq!(
            start_url("https://chat.example.com", "oauth/gitlab/mobile_login"),
            "https://chat.example.com/oauth/gitlab/mobile_login?redirect_to=mmauth%3A%2F%2Fcallback"
        );
        assert!(start_url("https://c", "login/sso/saml?action=mobile").contains("?action=mobile&redirect_to="));
        let cfg = serde_json::json!({"EnableSignUpWithGitLab": "true", "EnableSaml": "false", "GitLabButtonText": ""});
        assert_eq!(providers(&cfg), vec![("GitLab".to_string(), "oauth/gitlab/mobile_login".to_string())]);
    }
}
