use crate::i18n::Lang;
use serde_json::{json, Value};
use std::path::PathBuf;

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

pub fn data_dir() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from("C:\\ProgramData\\Launcherus")
    } else {
        home().join(".launcherus")
    }
}

pub struct Settings {
    pub light: bool,
    pub lang: Lang,
    pub install_dir: PathBuf,
    pub autostart: bool,
}

impl Settings {
    pub fn load() -> Self {
        let v: Value = std::fs::read_to_string(data_dir().join("settings.json")).ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        Settings {
            light: v["light"].as_bool().unwrap_or(false),
            lang: if v["lang"] == "ar" { Lang::Ar } else { Lang::En },
            install_dir: v["install_dir"].as_str().map(PathBuf::from)
                .unwrap_or_else(|| data_dir().join("Games")),
            autostart: v["autostart"].as_bool().unwrap_or(false),
        }
    }
    pub fn save(&self) -> Result<(), String> {
        let v = json!({
            "light": self.light,
            "lang": if self.lang == Lang::Ar { "ar" } else { "en" },
            "install_dir": self.install_dir.to_string_lossy(),
            "autostart": self.autostart,
        });
        std::fs::create_dir_all(data_dir()).map_err(|e| e.to_string())?;
        std::fs::write(data_dir().join("settings.json"), v.to_string()).map_err(|e| e.to_string())
    }
}

#[cfg(windows)]
pub fn set_autostart(on: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const RUN: &str = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new("reg");
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    if on {
        cmd.args(["add", RUN, "/v", "Launcherus", "/t", "REG_SZ", "/f", "/d"])
            .arg(format!("\"{}\"", exe.display()));
    } else {
        cmd.args(["delete", RUN, "/v", "Launcherus", "/f"]);
    }
    let status = cmd.status().map_err(|e| e.to_string())?;
    if status.success() || !on { Ok(()) } else { Err("AUTOSTART_FAILED".into()) }
}

#[cfg(not(windows))]
pub fn set_autostart(on: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (path, content) = if cfg!(target_os = "macos") {
        let xml = exe.to_string_lossy().replace('&', "&amp;").replace('<', "&lt;");
        (home().join("Library/LaunchAgents/dev.launcherus.app.plist"), format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\n<key>Label</key><string>dev.launcherus.app</string>\n<key>ProgramArguments</key><array><string>{xml}</string></array>\n<key>RunAtLoad</key><true/>\n</dict></plist>\n"))
    } else {
        (home().join(".config/autostart/launcherus.desktop"), format!(
            "[Desktop Entry]\nType=Application\nName=Launcherus\nExec=\"{}\"\n", exe.display()))
    };
    if !on {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, content).map_err(|e| e.to_string())
}
const KEYRING_SERVICE: &str = "launcherus";
const KEYRING_USER: &str = "session";

/// Stored in the OS's own encrypted credential store (Credential Manager / Keychain /
/// Secret Service), not as plain text on disk, so it survives an auto-update's restart
/// without living in an unencrypted file.
const SESSION_MAX_AGE_SECS: u64 = 14 * 24 * 60 * 60; // أسبوعين

pub fn save_token(token: &str) -> Result<(), String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_secs();
    let blob = json!({ "token": token, "saved_at": now }).to_string();
    keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .and_then(|e| e.set_password(&blob))
        .map_err(|e| e.to_string())
}

pub fn load_token() -> Option<String> {
    let blob = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).ok()?.get_password().ok()?;
    let v: Value = serde_json::from_str(&blob).ok()?;
    let saved_at = v["saved_at"].as_u64()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    if now.saturating_sub(saved_at) > SESSION_MAX_AGE_SECS {
        clear_token();
        return None;
    }
    v["token"].as_str().map(String::from)
}

pub fn clear_token() {
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
        let _ = entry.delete_credential();
    }
}
