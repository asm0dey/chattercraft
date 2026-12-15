//! Updates from the project's GitHub releases, the way Kinglet does them: find a newer one, then
//! download it, check its SHA-256 and put the new program in place of this one.
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/asm0dey/chattercraft/releases/latest";
/// Work folder beside the program, so the swap is a rename on the same disk. On Windows the old
/// program waits in it until the next start, as a running one can't be deleted.
const WORK: &str = ".chattercraft-update";
/// Given to the new program: let the old one finish first.
pub const AFTER: &str = "--after-update";

/// The program's path as it was at start: once it's replaced, the system may name a deleted file.
pub fn exe() -> PathBuf {
    static EXE: OnceLock<PathBuf> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().unwrap_or_else(|_| "chattercraft".into())).clone()
}

/// What an update replaces: the program, or on a Mac the whole app it's in.
fn installed() -> PathBuf {
    let exe = exe();
    let app = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf);
    app.filter(|_| cfg!(target_os = "macos")).unwrap_or(exe)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    file: String,
    url: String,
    sha256: String,
}

fn get(url: &str) -> Result<reqwest::blocking::Response, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent("Chattercraft")
        .build()
        .and_then(|c| c.get(url).send())
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Couldn't reach GitHub: {e}"))
}

/// Whether version `a` ("0.1.10") comes after `b` ("0.1.9").
fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

/// The latest release, when it's newer than this program.
pub fn latest() -> Result<Option<Release>, String> {
    latest_after(LATEST, env!("CARGO_PKG_VERSION"))
}

fn latest_after(url: &str, current: &str) -> Result<Option<Release>, String> {
    let v: Value = get(url)?.json().map_err(|e| e.to_string())?;
    let version = v["tag_name"].as_str().ok_or("No release found.")?.trim_start_matches('v').to_string();
    if !newer(&version, current) {
        return Ok(None);
    }
    let file = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "chattercraft-linux-x86_64.tar.gz",
        ("macos", "aarch64") => "chattercraft-macos-arm64.zip",
        ("windows", "x86_64") => "chattercraft-windows-x86_64.zip",
        (os, arch) => return Err(format!("Chattercraft {version} has no download for this computer ({os}, {arch}).")),
    };
    let asset = v["assets"].as_array().and_then(|a| a.iter().find(|a| a["name"] == file)).cloned().unwrap_or_default();
    let (Some(url), Some(sha256)) = (asset["browser_download_url"].as_str(), asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:"))) else {
        return Err(format!("Chattercraft {version} has no checked download for this computer."));
    };
    Ok(Some(Release { page: v["html_url"].as_str().unwrap_or_default().into(), file: file.into(), url: url.into(), sha256: sha256.to_lowercase(), version }))
}

/// Why this copy can't replace itself, if it can't.
pub fn blocker() -> Option<String> {
    let place = installed();
    if place.components().any(|c| c.as_os_str() == "target") || (cfg!(target_os = "macos") && place == exe()) {
        return Some("this copy was built from source, so update it with git pull and a new build".into());
    }
    // macOS runs a freshly downloaded app from a read-only copy until it's moved
    if place.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return Some("drag Chattercraft into Applications and open it from there first".into());
    }
    let dir = place.parent()?;
    let probe = dir.join(".chattercraft-write-test");
    match std::fs::write(&probe, "") {
        Ok(()) => {
            let _ = std::fs::remove_file(probe);
            None
        }
        Err(_) => Some(format!("{} isn't writable by you, so install the new release by hand", dir.display())),
    }
}

/// Downloads the release, checks it and replaces this program, which goes on running until it's
/// restarted. When anything fails, the old program stays.
pub fn install(rel: &Release) -> Result<(), String> {
    install_to(rel, &installed())
}

fn install_to(rel: &Release, place: &Path) -> Result<(), String> {
    let work = place.parent().ok_or("No folder for the program.")?.join(WORK);
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let result = (|| {
        let bytes = get(&rel.url)?.bytes().map_err(|e| format!("The download broke off: {e}"))?;
        let got: String = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if got != rel.sha256 {
            return Err("The download doesn't match its checksum, so nothing was changed.".to_string());
        }
        let pack = work.join(&rel.file);
        std::fs::write(&pack, &bytes).map_err(|e| e.to_string())?;
        // each system's own unpacker; Windows' tar reads zip files too
        let unpacked = if cfg!(target_os = "macos") {
            Command::new("ditto").args(["-x", "-k"]).arg(&pack).arg(&work).status()
        } else {
            Command::new("tar").arg("-xf").arg(&pack).arg("-C").arg(&work).status()
        };
        if !unpacked.is_ok_and(|s| s.success()) {
            return Err("Couldn't unpack the download, so nothing was changed.".into());
        }
        let (new, program) = if cfg!(target_os = "macos") {
            (work.join("Chattercraft.app"), work.join("Chattercraft.app/Contents/MacOS/chattercraft"))
        } else if cfg!(windows) {
            (work.join("chattercraft.exe"), work.join("chattercraft.exe"))
        } else {
            (work.join("chattercraft/chattercraft"), work.join("chattercraft/chattercraft"))
        };
        // it has to run on this system (a too old one may lack what it needs) before it replaces this one
        let says = Command::new(&program).arg("--version").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        if !says.contains(&rel.version) {
            return Err(format!("Chattercraft {} doesn't start on this computer, so nothing was changed.", rel.version));
        }
        swap(&new, place, &work.join("old")).map_err(|e| format!("Couldn't replace the program: {e}"))
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Puts `new` in the place of `current`.
fn swap(new: &Path, current: &Path, old: &Path) -> std::io::Result<()> {
    if cfg!(target_os = "linux") {
        // one step: there's always a whole program in place
        return std::fs::rename(new, current);
    }
    // a Mac app is a folder, and Windows won't overwrite a running program, but both can be moved away
    std::fs::rename(current, old)?;
    std::fs::rename(new, current).inspect_err(|_| {
        let _ = std::fs::rename(old, current);
    })
}

/// Remove what an update left behind (the old program on Windows).
pub fn clean_up() {
    if let Some(dir) = installed().parent() {
        let _ = std::fs::remove_dir_all(dir.join(WORK));
    }
}

/// Starts the (new) program; the caller then closes this one.
pub fn restart() -> std::io::Result<()> {
    if cfg!(target_os = "macos") {
        return Command::new("open").arg("-n").arg(installed()).args(["--args", AFTER]).spawn().map(|_| ());
    }
    Command::new(exe()).arg(AFTER).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("0.1.10", "0.1.9"));
        assert!(newer("1.0.0", "0.9.9"));
        assert!(!newer("0.1.2", "0.1.2"));
        assert!(!newer("0.1.1", "0.1.2"));
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("chattercraft-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Not a check of its own: the program that keeps running in the next one.
    #[test]
    #[ignore]
    fn sleeper() {
        if std::env::var_os("CHATTERCRAFT_SLEEPER").is_some() {
            std::thread::sleep(Duration::from_secs(30));
        }
    }

    /// A program can be replaced while it runs, on every system.
    #[test]
    fn a_running_program_is_replaced() {
        let dir = temp("swap");
        let (current, new) = (dir.join("program.exe"), dir.join("new.exe"));
        std::fs::copy(std::env::current_exe().unwrap(), &current).unwrap();
        std::fs::write(&new, "new").unwrap();
        let mut running = Command::new(&current).args(["--ignored", "--exact", "update::tests::sleeper"]).env("CHATTERCRAFT_SLEEPER", "1").stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(running.try_wait().unwrap().is_none(), "it runs");
        swap(&new, &current, &dir.join("old")).unwrap();
        assert_eq!(std::fs::read(&current).unwrap(), b"new");
        assert!(running.try_wait().unwrap().is_none(), "and goes on running");
        running.kill().unwrap();
        running.wait().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A pretend GitHub on this computer, with one release of a program that says its version.
    #[cfg(unix)]
    fn pretend_release(dir: &Path, says: &str, digest: Option<&str>) -> String {
        use std::io::{Read, Write};
        use std::os::unix::fs::PermissionsExt;
        let mac = cfg!(target_os = "macos");
        let (top, inside, file) = if mac { ("Chattercraft.app", "Chattercraft.app/Contents/MacOS", "chattercraft-macos-arm64.zip") } else { ("chattercraft", "chattercraft", "chattercraft-linux-x86_64.tar.gz") };
        std::fs::create_dir_all(dir.join(inside)).unwrap();
        let program = dir.join(inside).join("chattercraft");
        std::fs::write(&program, format!("#!/bin/sh\necho 'Chattercraft {says}'\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let packed = if mac { Command::new("ditto").args(["-c", "-k", "--keepParent", top, file]).current_dir(dir).status() } else { Command::new("tar").args(["-czf", file, top]).current_dir(dir).status() };
        assert!(packed.unwrap().success());
        let pack = std::fs::read(dir.join(file)).unwrap();
        let real: String = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &pack).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        let answer = serde_json::json!({"tag_name": "v9.9.9", "html_url": "https://example.com", "assets": [
            {"name": file, "browser_download_url": format!("{base}/{file}"), "digest": format!("sha256:{}", digest.unwrap_or(&real))}]});
        std::thread::spawn(move || {
            for mut c in server.incoming().flatten() {
                let mut buf = [0; 2000];
                let n = c.read(&mut buf).unwrap_or(0);
                let body = if buf[..n].starts_with(b"GET /latest") { answer.to_string().into_bytes() } else { pack.clone() };
                let _ = c.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes());
                let _ = c.write_all(&body);
            }
        });
        format!("{base}/latest")
    }

    /// The whole way: find it, download, check, swap; and a bad one changes nothing.
    #[cfg(any(all(target_os = "linux", target_arch = "x86_64"), all(target_os = "macos", target_arch = "aarch64")))]
    #[test]
    fn updates_itself_from_a_release() {
        let place_in = |dir: &Path| {
            let place = dir.join("apps").join(if cfg!(target_os = "macos") { "Chattercraft.app" } else { "chattercraft" });
            let program = if cfg!(target_os = "macos") { place.join("Contents/MacOS/chattercraft") } else { place.clone() };
            std::fs::create_dir_all(program.parent().unwrap()).unwrap();
            std::fs::write(&program, "old").unwrap();
            (place, program)
        };
        let try_it = |name: &str, says: &str, digest: Option<&str>| {
            let dir = temp(name);
            let url = pretend_release(&dir, says, digest);
            assert_eq!(latest_after(&url, "9.9.9").unwrap(), None, "nothing newer");
            let rel = latest_after(&url, "0.2.0").unwrap().expect("a newer one");
            let (place, program) = place_in(&dir);
            let result = install_to(&rel, &place);
            assert!(!place.parent().unwrap().join(WORK).exists(), "nothing left over");
            let now = std::fs::read(&program).unwrap();
            let _ = std::fs::remove_dir_all(dir);
            (result, now)
        };
        let (result, now) = try_it("good", "9.9.9", None);
        result.unwrap();
        assert!(now.starts_with(b"#!/bin/sh"), "the new program is in place");
        let (result, now) = try_it("tampered", "9.9.9", Some("00"));
        assert!(result.unwrap_err().contains("checksum"));
        assert_eq!(now, b"old");
        let (result, now) = try_it("broken", "something else", None);
        assert!(result.unwrap_err().contains("doesn't start"));
        assert_eq!(now, b"old");
    }

    /// `cargo test live_release -- --ignored`: a whole update from the real latest release (0.3.0
    /// or later). Not on GitHub's own machines, which share its limit on questions.
    #[test]
    #[ignore]
    fn live_release_installs() {
        if std::env::var_os("CI").is_some() {
            return;
        }
        let rel = latest_after(LATEST, "0.2.0").unwrap().expect("a release after 0.2.0");
        assert_eq!(latest_after(LATEST, &rel.version).unwrap(), None);
        let dir = temp("live");
        let mac = cfg!(target_os = "macos");
        let place = dir.join(if mac { "Chattercraft.app" } else if cfg!(windows) { "chattercraft.exe" } else { "chattercraft" });
        let program = if mac { place.join("Contents/MacOS/chattercraft") } else { place.clone() };
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "old").unwrap();
        install_to(&rel, &place).unwrap();
        let says = Command::new(&program).arg("--version").output().unwrap();
        assert!(String::from_utf8_lossy(&says.stdout).contains(&rel.version));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
