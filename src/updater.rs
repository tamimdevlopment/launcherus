//! Checks GitHub releases/latest, verifies SHA256SUMS.txt, then runs the installer.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Set automatically by GitHub Actions; local builds skip update checks.
const REPO: Option<&str> = option_env!("GITHUB_REPOSITORY");

fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let mut n = v.trim_start_matches('v').split('.').map(|x| x.parse::<u64>().ok());
    Some((n.next()??, n.next()??, n.next()??))
}

pub fn newer(latest: &str, current: &str) -> bool {
    matches!((parse(latest), parse(current)), (Some(a), Some(b)) if a > b)
}

fn suffix() -> &'static str {
    if cfg!(windows) { "-Windows-x64-Setup.exe" }
    else if cfg!(all(target_os = "macos", target_arch = "aarch64")) { "-macOS-ARM64.dmg" }
    else if cfg!(target_os = "macos") { "-macOS-x64.dmg" }
    else { "-Linux-x64.deb" }
}

/// Ok(true) means the update was installed or started and the app should close.
pub fn update() -> Result<bool, String> {
    let Some(repo) = REPO else { return Ok(false) };
    let e = |x: reqwest::Error| x.to_string();
    let client = reqwest::blocking::Client::builder()
        .user_agent("Launcherus")
        .timeout(Duration::from_secs(600))
        .build().map_err(e)?;
    let get = |url: &str| client.get(url).send().and_then(|r| r.error_for_status()).map_err(e);
    let release: Value = get(&format!("https://api.github.com/repos/{repo}/releases/latest"))?
        .json().map_err(e)?;
    if !newer(release["tag_name"].as_str().unwrap_or(""), env!("CARGO_PKG_VERSION")) {
        return Ok(false);
    }
    let assets = release["assets"].as_array().ok_or("NO_ASSETS")?;
    let find = |end: &str| assets.iter()
        .find(|a| a["name"].as_str().is_some_and(|n| n.ends_with(end)))
        .and_then(|a| Some((a["name"].as_str()?, a["browser_download_url"].as_str()?)));
    let (name, url) = find(suffix()).ok_or("NO_PACKAGE")?;
    let sums = get(find("SHA256SUMS.txt").ok_or("NO_CHECKSUMS")?.1)?.text().map_err(e)?;
    let expected = sums.lines()
        .find(|l| l.ends_with(name))
        .and_then(|l| l.split_whitespace().next())
        .ok_or("NO_CHECKSUM")?;
    let bytes = get(url)?.bytes().map_err(e)?;
    let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if actual != expected {
        return Err("UPDATE_SHA256_MISMATCH".into());
    }
    let file = private_dir()?.join(name);
    std::fs::write(&file, &bytes).map_err(|x| x.to_string())?;
    install(&file)?;
    Ok(true)
}

/// Not the shared /tmp on Unix, so another user cannot swap the package before install.
fn private_dir() -> Result<PathBuf, String> {
    if cfg!(windows) {
        return Ok(std::env::temp_dir());
    }
    let dir = crate::settings::data_dir().join("update");
    std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).map_err(|x| x.to_string())?;
    }
    Ok(dir)
}

fn check(cmd: &mut Command) -> Result<(), String> {
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("UPDATE_CANCELLED_OR_FAILED".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// The operating system asks for the password or consent; the app never sees it.
#[cfg(windows)]
fn install(file: &Path) -> Result<(), String> {
    // The installer is built with PrivilegesRequired=admin, so Windows shows UAC.
    // Its [Run] entry starts the new version.
    Command::new(file).arg("/SILENT").spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn install(file: &Path) -> Result<(), String> {
    check(Command::new("pkexec").args(["apt-get", "install", "-y"]).arg(file))?;
    Command::new("/usr/bin/launcherus").spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(target_os = "macos")]
fn install(file: &Path) -> Result<(), String> {
    let mount = file.with_extension("mount");
    check(Command::new("hdiutil").arg("attach").arg(file).args(["-nobrowse", "-mountpoint"]).arg(&mount))?;
    // The path is passed as an argument and quoted by AppleScript, never spliced into the script.
    let script = [
        "on run argv",
        "set src to quoted form of (item 1 of argv)",
        "do shell script \"rm -rf /Applications/Launcherus.app.new && ditto \" & src & \" /Applications/Launcherus.app.new && rm -rf /Applications/Launcherus.app && mv /Applications/Launcherus.app.new /Applications/Launcherus.app\" with administrator privileges",
        "end run",
    ];
    let mut cmd = Command::new("osascript");
    for line in script {
        cmd.args(["-e", line]);
    }
    let copied = check(cmd.arg(mount.join("Launcherus.app")));
    let _ = check(Command::new("hdiutil").arg("detach").arg(&mount));
    copied?;
    check(Command::new("open").args(["-n", "/Applications/Launcherus.app"]))
}

#[cfg(test)]
mod tests {
    #[test]
    fn compares_versions() {
        assert!(super::newer("v1.10.0", "1.9.0"));
        assert!(!super::newer("v1.0.0", "1.0.0"));
        assert!(!super::newer("junk", "1.0.0"));
    }
}
