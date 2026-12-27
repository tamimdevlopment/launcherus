//! Hybrid download (torrent first, direct fallback), SHA-256 check and unzip.
use librqbit::{AddTorrent, AddTorrentOptions, Session};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::STANDARD, Engine};

#[derive(Default)]
pub struct Progress {
    pub percent: AtomicU64,
    pub paused: AtomicBool,
    pub cancelled: AtomicBool,
}

#[derive(Clone, Default)]
pub struct Links {
    pub torrent: Option<String>,
    pub direct: Option<String>,
    pub sha256: String,
    pub license: Option<String>,
}

pub fn dir(root: &Path, id: u64) -> PathBuf {
    root.join(id.to_string())
}

/// The server-provided executable path must stay inside the game folder.
pub fn executable(root: &Path, id: u64, relative: &str) -> Option<PathBuf> {
    let safe = !relative.is_empty()
        && Path::new(relative).components().all(|c| matches!(c, Component::Normal(_)));
    safe.then(|| dir(root, id).join(relative))
}
pub fn uninstall(root: &Path, id: u64) -> Result<(), String> {
    std::fs::remove_dir_all(dir(root, id)).map_err(text)
}
fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn sha256_of(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(text)?;
    let (mut hash, mut buf) = (Sha256::new(), vec![0u8; 65536]);
    loop {
        let n = file.read(&mut buf).map_err(text)?;
        if n == 0 { break; }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn find_zip(folder: &Path) -> Option<PathBuf> {
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_zip(&path) { return Some(found); }
        } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")) {
            return Some(path);
        }
    }
    None
}

/// Returns an error if the swarm makes no progress for 60 seconds.
async fn torrent(source: &str, folder: &Path, progress: &Progress) -> Result<(), String> {
    let session = Session::new(folder.to_path_buf()).await.map_err(text)?;
    let options = AddTorrentOptions { overwrite: true, ..Default::default() };
    let add = session.add_torrent(AddTorrent::from_url(source.to_string()), Some(options));
    let handle = tokio::time::timeout(Duration::from_secs(60), add).await
        .map_err(|_| "TORRENT_TIMEOUT".to_string())?
        .map_err(text)?
        .into_handle()
        .ok_or("TORRENT_NO_HANDLE")?;
    let (mut last, mut idle, mut paused) = (0u64, 0u32, false);
    let result = loop {
        if progress.cancelled.load(Ordering::Relaxed) { break Err("CANCELLED".to_string()); }
        let wanted = progress.paused.load(Ordering::Relaxed);
        if wanted != paused {
            let changed = if wanted { session.pause(&handle).await } else { session.unpause(&handle).await };
            if changed.is_ok() { paused = wanted; }
        }
        let stats = handle.stats();
        if stats.total_bytes > 0 {
            progress.percent.store(stats.progress_bytes * 100 / stats.total_bytes, Ordering::Relaxed);
        }
        if stats.finished { break Ok(()); }
        if let Some(e) = stats.error { break Err(e); }
        if paused || stats.progress_bytes > last { idle = 0; } else { idle += 1; }
        last = stats.progress_bytes;
        if idle >= 120 { break Err("TORRENT_STALLED".to_string()); }
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    session.stop().await; // no seeding after the download ends
    result
}

/// Resumes with a Range request if the connection drops.
fn direct(url: &str, part: &Path, progress: &Progress) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder().timeout(None).build().map_err(text)?;
    let mut file = std::fs::File::create(part).map_err(text)?;
    let (mut buf, mut done, mut total, mut failures) = (vec![0u8; 65536], 0u64, 0u64, 0u32);
    loop {
        let mut request = client.get(url);
        if done > 0 { request = request.header("Range", format!("bytes={done}-")); }
        let error = match request.send().and_then(|r| r.error_for_status()) {
            Ok(mut res) => {
                if done > 0 && res.status().as_u16() != 206 {
                    // Range ignored: start over.
                    file = std::fs::File::create(part).map_err(text)?;
                    done = 0;
                }
                if done == 0 { total = res.content_length().unwrap_or(0); }
                loop {
                    if progress.cancelled.load(Ordering::Relaxed) { return Err("CANCELLED".into()); }
                    while progress.paused.load(Ordering::Relaxed) {
                        if progress.cancelled.load(Ordering::Relaxed) { return Err("CANCELLED".into()); }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    match res.read(&mut buf) {
                        Ok(0) if total == 0 || done >= total => return Ok(()),
                        Ok(0) => break "CONNECTION_CLOSED".to_string(),
                        Ok(n) => {
                            file.write_all(&buf[..n]).map_err(text)?;
                            done += n as u64;
                            failures = 0;
                            if total > 0 { progress.percent.store(done * 100 / total, Ordering::Relaxed); }
                        }
                        Err(e) => break e.to_string(),
                    }
                }
            }
            Err(e) => e.to_string(),
        };
        failures += 1;
        if failures > 5 { return Err(error); }
        std::thread::sleep(Duration::from_secs(2));
    }
}
/// Files encrypted by encrypt_game.py are nonce(12) + AES-256-GCM ciphertext.
fn decrypt(path: &Path, key_b64: &str) -> Result<(), String> {
    let key = STANDARD.decode(key_b64).map_err(text)?;
    let cipher = Aes256Gcm::new_from_slice(&key).map_err(text)?;
    let raw = std::fs::read(path).map_err(text)?;
    if raw.len() < 12 { return Err("ENCRYPTED_FILE_TOO_SHORT".into()); }
    let (nonce, ciphertext) = raw.split_at(12);
    let plain = cipher.decrypt(Nonce::from_slice(nonce), ciphertext).map_err(|_| "DECRYPT_FAILED".to_string())?;
    std::fs::write(path, plain).map_err(text)
}
fn unpack(archive: &Path, target: &Path, sha256: &str, key_b64: Option<&str>) -> Result<(), String> {
    if let Some(key) = key_b64 { decrypt(archive, key)?; }
    if !sha256_of(archive)?.eq_ignore_ascii_case(sha256) {
        return Err("SHA256_MISMATCH".into());
    }
    let file = std::fs::File::open(archive).map_err(text)?;
    zip::ZipArchive::new(file).and_then(|mut z| z.extract(target)).map_err(text)
}
fn write_license(target: &Path, license: &Option<String>) -> Result<(), String> {
    if let Some(l) = license {
        std::fs::write(target.join(".launcherus-license.json"), l).map_err(text)?;
    }
    Ok(())
}
pub fn install(root: &Path, id: u64, links: &Links, progress: &Progress, key_b64: Option<&str>) -> Result<(), String> {
    let target = dir(root, id);
    std::fs::create_dir_all(&target).map_err(text)?;
    let work = root.join(format!("{id}.download"));
    std::fs::create_dir_all(&work).map_err(text)?;

    let from_torrent = links.torrent.as_deref().ok_or_else(|| "NO_TORRENT".to_string())
        .and_then(|source| {
            let runtime = tokio::runtime::Runtime::new().map_err(text)?;
            runtime.block_on(torrent(source, &work, progress))?;
            let archive = find_zip(&work).ok_or("ARCHIVE_NOT_FOUND")?;
            unpack(&archive, &target, &links.sha256, key_b64)
        });
    let result = from_torrent.or_else(|torrent_error| -> Result<(), String> {
        let url = links.direct.as_deref().ok_or(torrent_error)?;
        progress.percent.store(0, Ordering::Relaxed);
        let part = work.join("direct.part");
        direct(url, &part, progress)?;
        unpack(&part, &target, &links.sha256, key_b64)
    });
    let _ = std::fs::remove_dir_all(&work);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_paths_outside_game_folder() {
        let root = Path::new("games");
        assert!(executable(root, 1, "bin/game.exe").is_some());
        assert!(executable(root, 1, "../evil.exe").is_none());
        assert!(executable(root, 1, "/bin/sh").is_none());
    }
    #[test]
    fn rejects_wrong_hash() {
        let file = std::env::temp_dir().join(format!("launcherus-hash-{}", std::process::id()));
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(unpack(&file, &std::env::temp_dir(), "00", None), Err("SHA256_MISMATCH".to_string()));
        let _ = std::fs::remove_file(file);
    }
}
