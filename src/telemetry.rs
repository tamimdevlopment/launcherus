//! Records only the game's bound keys, only while the game's own window is in front.
//!
//! Implemented on Windows (`GetAsyncKeyState` + `GetForegroundWindow`) and Linux/X11
//! (`XQueryKeymap` + `_NET_ACTIVE_WINDOW`). Both ask the operating system "is this one
//! specific, pre-declared key down right now?" for a small, fixed set of keys taken from
//! the game's `key_mapping` — never a raw stream of every key event on the system. On
//! Windows no special permission is needed for this; on X11 none is needed either, which
//! is why these two are implemented. There is no equivalent bounded query on macOS or on
//! Wayland: the only system APIs that can answer "is key K down" there (Accessibility /
//! Input Monitoring on macOS, a global evdev or compositor-level grab on Wayland) hand the
//! caller every key system-wide and ask the application to filter afterwards. That is a
//! system-wide input hook, which this project does not implement, so `start()` below is a
//! no-op stub on those targets — present so the rest of the app compiles the same way
//! everywhere, and so a future bounded API on those platforms (if one appears) only needs
//! a new `capture`-like function here, not changes anywhere else.
//!
//! Events stay in memory (never written to a file) and are dropped if the session is
//! discarded (consent withdrawn, or the recorder is torn down before it finishes).
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Duration;

pub const MAX_UPLOAD: usize = 50 * 1024 * 1024;
const TARGET_W: u32 = 336;
const TARGET_H: u32 = 336;
const VIDEO_FPS: u32 = 5;

pub struct CaptureOutput {
    pub events: String,
    pub video_mp4: Vec<u8>,
    pub frame_timestamps_ms: Vec<u64>,
}

/// key -> action, from a game's JSON ({"W":"move"}) or INI (W=move) config.
pub fn parse_mapping(text: &str) -> HashMap<String, String> {
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) {
        return map.into_iter()
            .filter_map(|(k, v)| v.as_str().map(|a| (k.to_uppercase(), a.to_string())))
            .collect();
    }
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with([';', '#', '[']))
        .filter_map(|l| l.split_once('='))
        .map(|(k, a)| (k.trim().to_uppercase(), a.trim().to_string()))
        .collect()
}

/// Keys that are not in the mapping are never recorded.
pub fn line(map: &HashMap<String, String>, unix_ms: u64, key: &str, hold_ms: u64, delta_ms: u64, mouse: Option<(f32, f32)>) -> Option<String> {
    let action = map.get(&key.to_uppercase())?;
    let mouse_xy = mouse.map(|(x, y)| {
        let rx = (x * 10_000.0).round() / 10_000.0;
        let ry = (y * 10_000.0).round() / 10_000.0;
        json!([rx, ry])
    }).unwrap_or(Value::Null);
    Some(json!({"unix_ms":unix_ms,"key":key.to_uppercase(),"action":action,"hold_ms":hold_ms,"delta_ms":delta_ms,"Mouse_xy":mouse_xy}).to_string())
}


pub fn compress(jsonl: &str) -> Result<Vec<u8>, String> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(jsonl.as_bytes()).map_err(|e| e.to_string())?;
    let out = gz.finish().map_err(|e| e.to_string())?;
    if out.len() > MAX_UPLOAD { Err("TELEMETRY_TOO_LARGE".into()) } else { Ok(out) }
}
pub fn pack_session(jsonl: &str, video_mp4: &[u8]) -> Result<Vec<u8>, String> {
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    let buf = std::io::Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(buf);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Zstd);

    zip.start_file("telemetry.jsonl", opts).map_err(|e| e.to_string())?;
    zip.write_all(jsonl.as_bytes()).map_err(|e| e.to_string())?;

    if !video_mp4.is_empty() {
        zip.start_file("video.mp4", opts).map_err(|e| e.to_string())?;
        zip.write_all(video_mp4).map_err(|e| e.to_string())?;
    }

    let out = zip.finish().map_err(|e| e.to_string())?.into_inner();
    if out.len() > MAX_UPLOAD { Err("TELEMETRY_TOO_LARGE".into()) } else { Ok(out) }
}

fn rgb_to_yuv420(rgb: &[u8], w: usize, h: usize) -> Vec<u8> {
    let frame_size = w * h;
    let mut yuv = vec![0u8; frame_size + frame_size / 2];
    let (y_plane, uv_plane) = yuv.split_at_mut(frame_size);
    let (u_plane, v_plane) = uv_plane.split_at_mut(frame_size / 4);

    for j in 0..h {
        for i in 0..w {
            let idx = (j * w + i) * 3;
            let (r, g, b) = (rgb[idx] as i32, rgb[idx + 1] as i32, rgb[idx + 2] as i32);
            let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y_plane[j * w + i] = y.clamp(0, 255) as u8;

            if j % 2 == 0 && i % 2 == 0 {
                let uv_idx = (j / 2) * (w / 2) + (i / 2);
                let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                u_plane[uv_idx] = u.clamp(0, 255) as u8;
                v_plane[uv_idx] = v.clamp(0, 255) as u8;
            }
        }
    }
    yuv
}

fn encode_frames_to_mp4(frames: &[Vec<u8>]) -> Vec<u8> {
    if frames.is_empty() { return Vec::new(); }
    let Ok(mut encoder) = openh264::encoder::Encoder::new() else { return Vec::new() };
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    let mut avcc_samples: Vec<(Vec<u8>, bool)> = Vec::new();

    let split_nals = |data: &[u8]| -> Vec<Vec<u8>> {
        let mut nals = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let start = if i + 4 <= data.len() && data[i..i + 4] == [0, 0, 0, 1] {
                i + 4
            } else if i + 3 <= data.len() && data[i..i + 3] == [0, 0, 1] {
                i + 3
            } else {
                i += 1;
                continue;
            };
            let mut end = start;
            while end < data.len() {
                if (end + 4 <= data.len() && data[end..end + 4] == [0, 0, 0, 1])
                    || (end + 3 <= data.len() && data[end..end + 3] == [0, 0, 1])
                {
                    break;
                }
                end += 1;
            }
            if end > start {
                nals.push(data[start..end].to_vec());
            }
            i = end;
        }
        nals
    };

    for rgb in frames {
        let yuv_bytes = rgb_to_yuv420(rgb, TARGET_W as usize, TARGET_H as usize);
        let yuv = openh264::formats::YUVBuffer::from_vec(yuv_bytes, TARGET_W as usize, TARGET_H as usize);
        if let Ok(bitstream) = encoder.encode(&yuv) {
            let raw = bitstream.to_vec();
            let mut sample_buf = Vec::new();
            let mut is_idr = false;
            for nal in split_nals(&raw) {
                let nal_type = nal[0] & 0x1F;
                if nal_type == 7 {
                    if sps.is_empty() { sps = nal; }
                } else if nal_type == 8 {
                    if pps.is_empty() { pps = nal; }
                } else {
                    if nal_type == 5 { is_idr = true; }
                    sample_buf.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    sample_buf.extend_from_slice(&nal);
                }
            }
            if !sample_buf.is_empty() {
                avcc_samples.push((sample_buf, is_idr));
            }
        }
    }

    if sps.is_empty() || pps.is_empty() || avcc_samples.is_empty() {
        return Vec::new();
    }

    let mut buf = std::io::Cursor::new(Vec::new());
    let config = mp4::Mp4Config {
        major_brand: str::parse("isom").unwrap(),
        minor_version: 512,
        compatible_brands: vec![
            str::parse("isom").unwrap(),
            str::parse("iso2").unwrap(),
            str::parse("avc1").unwrap(),
            str::parse("mp41").unwrap(),
        ],
        timescale: 1000,
    };
    let Ok(mut writer) = mp4::Mp4Writer::write_start(&mut buf, &config) else { return Vec::new() };
    let track_conf = mp4::TrackConfig {
        track_type: mp4::TrackType::Video,
        timescale: 1000,
        language: String::from("und"),
        media_conf: mp4::MediaConfig::AvcConfig(mp4::AvcConfig {
            width: TARGET_W as u16,
            height: TARGET_H as u16,
            seq_param_set: sps,
            pic_param_set: pps,
        }),
    };
    if writer.add_track(&track_conf).is_err() { return Vec::new(); }

    let sample_duration = 1000 / VIDEO_FPS;
    for (i, (pkt, is_sync)) in avcc_samples.into_iter().enumerate() {
        let sample = mp4::Mp4Sample {
            start_time: (i as u64) * (sample_duration as u64),
            duration: sample_duration,
            rendering_offset: 0,
            is_sync,
            bytes: mp4::Bytes::from(pkt),
        };
        let _ = writer.write_sample(1, &sample);
    }
    if writer.write_end().is_err() { return Vec::new(); }
    buf.into_inner()
}


/// Bindings come from key_mapping "keys", or from the game's "config_path" file (INI/JSON).
pub fn mapping(key_mapping: &Value, game_dir: &Path) -> HashMap<String, String> {
    if key_mapping["keys"].is_object() {
        return parse_mapping(&key_mapping["keys"].to_string());
    }
    let Some(relative) = key_mapping["config_path"].as_str() else { return HashMap::new() };
    if !Path::new(relative).components().all(|c| matches!(c, Component::Normal(_))) {
        return HashMap::new();
    }
    std::fs::read_to_string(game_dir.join(relative)).map(|t| parse_mapping(&t)).unwrap_or_default()
}

/// Windows virtual-key code for a binding name. Unknown names are ignored.
#[cfg(windows)]
pub fn key_code(name: &str) -> Option<i32> {
    let name = name.to_uppercase();
    let fixed = match name.as_str() {
        // Mouse buttons (including side buttons)
        "MOUSE1" => 0x01, "MOUSE2" => 0x02, "MOUSE3" => 0x04,
        "MOUSE4" => 0x05, "MOUSE5" => 0x06,

        // Core controls & modifiers
        "BACKSPACE" => 0x08, "TAB" => 0x09, "ENTER" | "RETURN" => 0x0D,
        "SHIFT" => 0x10, "LSHIFT" => 0xA0, "RSHIFT" => 0xA1,
        "CTRL" | "CONTROL" => 0x11, "LCTRL" => 0xA2, "RCTRL" => 0xA3,
        "ALT" => 0x12, "LALT" => 0xA4, "RALT" => 0xA5,
        "PAUSE" => 0x13, "CAPSLOCK" => 0x14, "ESC" | "ESCAPE" => 0x1B,
        "SPACE" => 0x20,

        // Navigation & editing
        "PAGEUP" | "PGUP" => 0x21, "PAGEDOWN" | "PGDN" => 0x22,
        "END" => 0x23, "HOME" => 0x24,
        "LEFT" => 0x25, "UP" => 0x26, "RIGHT" => 0x27, "DOWN" => 0x28,
        "INSERT" | "INS" => 0x2D, "DELETE" | "DEL" => 0x2E,

        // Common punctuation / symbols (US layout standard OEM keys)
        "SEMICOLON" | ";" => 0xBA,
        "EQUALS" | "PLUS" | "=" => 0xBB,
        "COMMA" | "," => 0xBC,
        "MINUS" | "-" => 0xBD,
        "PERIOD" | "." => 0xBE,
        "SLASH" | "/" => 0xBF,
        "GRAVE" | "TILDE" | "`" | "~" => 0xC0,
        "LBRACKET" | "[" => 0xDB,
        "BACKSLASH" | "\\" => 0xDC,
        "RBRACKET" | "]" => 0xDD,
        "QUOTE" | "'" => 0xDE,

        // Numpad operators
        "NUMPAD*" | "MULTIPLY" => 0x6A,
        "NUMPAD+" | "ADD" => 0x6B,
        "NUMPAD-" | "SUBTRACT" => 0x6D,
        "NUMPAD." | "DECIMAL" => 0x6E,
        "NUMPAD/" | "DIVIDE" => 0x6F,
        _ => 0,
    };
    if fixed != 0 { return Some(fixed); }

    // Single ASCII alphanumeric: 'A'..'Z' (0x41..0x5A) and '0'..'9' (0x30..0x39)
    if name.len() == 1 {
        let c = name.chars().next()?;
        return c.is_ascii_alphanumeric().then_some(c as i32);
    }

    // Function keys: F1 .. F24 (VK_F1 is 0x70)
    if let Some(rest) = name.strip_prefix('F') {
        if let Ok(n) = rest.parse::<i32>() {
            if (1..=24).contains(&n) {
                return Some(0x6F + n);
            }
        }
    }

    // Numpad digits: NUMPAD0 .. NUMPAD9 (VK_NUMPAD0 is 0x60)
    if let Some(rest) = name.strip_prefix("NUMPAD") {
        if let Ok(n) = rest.parse::<i32>() {
            if (0..=9).contains(&n) {
                return Some(0x60 + n);
            }
        }
    }

    None
}


pub struct Recorder {
    stop: Arc<AtomicBool>,
    /// Set when the session must be thrown away instead of uploaded.
    discard: Arc<AtomicBool>,
    /// True while keys are actually being read; drives the on-screen indicator.
    pub active: Arc<AtomicBool>,
    pub result: Receiver<Result<(), String>>,
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}


impl Recorder {
    /// Ends the session and, unless it was discarded, uploads it.
    pub fn finish(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Proleptic Gregorian calendar date (UTC) from a Unix timestamp.
/// Howard Hinnant's `civil_from_days`, public domain; no extra dependency needed for this.
fn date_from_unix(secs: u64) -> (i64, u32, u32) {
    let days = secs as i64 / 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// A label for correlating this device's own session file. It is NOT the server's
/// authoritative session id: per the deployed Worker, that id is generated inside
/// POST /session/complete (`crypto.randomUUID()` there) and is never returned in advance
/// by /session/challenge, so the client cannot know it before the upload succeeds.
fn local_session_id(seed: u64) -> String {
    let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
    x ^= x << 13; x ^= x >> 7; x ^= x << 17;
    format!("{x:016x}")
}

fn hardware_info() -> Value {
    let os = std::env::consts::OS;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let ram_gb = unsafe {
            let mut mem: MEMORYSTATUSEX = std::mem::zeroed();
            mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut mem) != 0 {
                (mem.ullTotalPhys as f64 / 1_073_741_824.0).round() as u64
            } else { 0 }
        };

        let reg_val = |path: &str, key: &str| -> String {
            Command::new("reg")
                .args(["query", path, "/v", key])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .ok()
                .and_then(|o| {
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .find(|l| l.contains(key))
                        .and_then(|l| l.split("REG_SZ").nth(1))
                        .map(|v| v.trim().to_string())
                })
                .unwrap_or_default()
        };

        let cpu = reg_val(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString");
        let gpu = reg_val(r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0000", "DriverDesc");

        json!({
            "os": os,
            "cpu": if cpu.is_empty() { Value::Null } else { json!(cpu) },
            "gpu": if gpu.is_empty() { Value::Null } else { json!(gpu) },
            "ram_gb": ram_gb,
        })
    }

    #[cfg(target_os = "linux")]
    {
        use std::process::Command;

        let cpu = std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("model name"))
                    .and_then(|l| l.split_once(':'))
                    .map(|(_, v)| v.trim().to_string())
            })
            .unwrap_or_default();

        let ram_gb = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("MemTotal:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|kb| kb.parse::<u64>().ok())
                    .map(|kb| (kb as f64 / 1_048_576.0).round() as u64)
            })
            .unwrap_or(0);

        let gpu = Command::new("sh")
            .args(["-c", "lspci | grep -iE 'vga|3d' | head -n1 | cut -d: -f3"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();

        json!({
            "os": os,
            "cpu": if cpu.is_empty() { Value::Null } else { json!(cpu) },
            "gpu": if gpu.is_empty() { Value::Null } else { json!(gpu) },
            "ram_gb": ram_gb,
        })
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        json!({ "os": os, "cpu": Value::Null, "gpu": Value::Null, "ram_gb": 0 })
    }
}


/// Builds the session_meta header line, then every event line, gzips the result, requests
/// the 30-second nonce, calls /session/complete, and uploads to the presigned URL.
///
/// `anonymous_player_id` and `country_code` are written as `null`: per the deployed
/// Worker's code, both are computed and stored server-side only (the pseudonym is an HMAC
/// the server keeps secret; the country comes from Cloudflare's request metadata at
/// registration) and are never sent back to the client by any endpoint, so inventing a
/// value here would not match the real API.
fn send(token: &str, game_id: u64, pid: u32, started: u64, map: &HashMap<String, String>, key_mapping: &Value, cap: CaptureOutput) -> Result<(), String> {
    let _ = std::fs::OpenOptions::new().create(true).append(true)
    .open(queue_dir().join("debug_trace.txt"))
    .and_then(|mut f| writeln!(f, "SEND_CALLED: events_len={}, video_len={}", cap.events.len(), cap.video_mp4.len()));
    if cap.events.is_empty() && cap.video_mp4.is_empty() { return Ok(()); }
    let (year, month, day) = date_from_unix(started);
    let meta = json!({
        "type": "session_meta",
        "session_id": local_session_id(started ^ (pid as u64) ^ (unix_ms() as u64)),
        "game_id": game_id,
        "anonymous_player_id": Value::Null,
        "country_code": Value::Null,
        "date": {"year": year, "month": month, "day": day},
        "hardware": hardware_info(),
        "video": {
            "fps": VIDEO_FPS,
            "width": TARGET_W,
            "height": TARGET_H,
            "frame_timestamps_ms": cap.frame_timestamps_ms,
        },
        "key_mapping": key_mapping,
    });
    let mut jsonl = meta.to_string();
    jsonl.push('\n');
    jsonl.push_str(&cap.events);
    let _ = map;

    let events_count = jsonl.lines().count();
    let body = match pack_session(&jsonl, &cap.video_mp4) {
        Ok(b) => b,
        Err(e) => {
            let _ = std::fs::write(queue_dir().join("last_error.txt"), format!("PACK_ERR: {e}"));
            return Err(e);
        }
    };
    let ended = (unix_ms() / 1000).min(started + 86_400);
    if let Err(e) = upload_session(token, game_id, started, ended, events_count, body.clone()) {
        let _ = std::fs::write(queue_dir().join("last_error.txt"), format!("UPLOAD_ERR: {e}"));
        queue(game_id, started, ended, events_count, &body);
    }
    Ok(())
}


fn upload_session(token: &str, game_id: u64, started: u64, ended: u64, events_count: usize, body: Vec<u8>) -> Result<(), String> {
    let challenge = crate::api::challenge(token, game_id)?;
    let nonce = challenge["nonce"].as_str().ok_or("NO_NONCE")?;
    let reply = crate::api::complete(token, nonce, body.len(), started, ended, events_count)?;
    crate::api::upload(&reply["upload"], body)
}

fn queue_dir() -> std::path::PathBuf {
    let d = crate::settings::data_dir().join("pending_telemetry");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn queue(game_id: u64, started: u64, ended: u64, events_count: usize, body: &[u8]) {
    let name = format!("{game_id}-{started}-{ended}-{events_count}-{}.zst", unix_ms());
    let _ = std::fs::write(queue_dir().join(name), body);
}


/// Called once when the launcher starts: uploads anything saved while offline,
/// deleting each file locally only after the server confirms it arrived.
pub fn flush_pending(token: &str) {
    let Ok(entries) = std::fs::read_dir(queue_dir()) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        let parts: Vec<&str> = stem.split('-').collect();
        if parts.len() < 4 { continue; }
        let (Ok(game_id), Ok(started), Ok(ended), Ok(events_count)) = (
            parts[0].parse::<u64>(), parts[1].parse::<u64>(), parts[2].parse::<u64>(), parts[3].parse::<usize>(),
        ) else { continue };
        let Ok(body) = std::fs::read(&path) else { continue };
        if upload_session(token, game_id, started, ended, events_count, body).is_ok() {
            let _ = std::fs::remove_file(&path);
        }
    }
}
/// Shared event loop. Platform code supplies only two bounded questions —
/// "is the game's window in front right now?" and "is this one named key down right
/// now?" — for the fixed set of keys in `map` and `chat_keys`. This function never
/// receives, and the platform code never hands it, a stream of raw key events.
fn record(
    map: &HashMap<String, String>,
    chat_keys: &[String],
    stop: &AtomicBool,
    active: &AtomicBool,
    mut window_ok: impl FnMut() -> bool,
    mut is_down: impl FnMut(&str) -> bool,
    mut cursor: impl FnMut() -> Option<(f32, f32)>,
    mut grab_frame: impl FnMut() -> Option<Vec<u8>>,
) -> CaptureOutput {
    let names: Vec<&String> = map.keys().collect();
    let mut held: HashMap<String, (u64, u64, Option<(f32, f32)>)> = HashMap::new();
    let mut chat_down = vec![false; chat_keys.len()];
    let (mut typing, mut last_press, mut out) = (false, 0u64, String::new());
    let mut last_frame = 0u64;
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut frame_timestamps_ms: Vec<u64> = Vec::new();
    let frame_interval_ms = 1000 / VIDEO_FPS as u64;

    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(10));
        if !window_ok() {
            held.clear();
            active.store(false, Ordering::Relaxed);
            continue;
        }
        for (i, key) in chat_keys.iter().enumerate() {
            let now_down = is_down(key);
            if now_down && !chat_down[i] {
                typing = if key.eq_ignore_ascii_case("ESC") { false } else { !typing };
                held.clear();
            }
            chat_down[i] = now_down;
        }
        active.store(!typing, Ordering::Relaxed);
        if typing { continue; }

        let now = unix_ms();
        if now.saturating_sub(last_frame) >= frame_interval_ms {
            if let Some(rgb) = grab_frame() {
                last_frame = now;
                frames.push(rgb);
                frame_timestamps_ms.push(now);
            }
        }

        for name in &names {
            if chat_keys.iter().any(|c| c.eq_ignore_ascii_case(name)) { continue; }
            let now = unix_ms();
            if is_down(name) {
                held.entry((*name).clone()).or_insert_with(|| {
                    let delta = if last_press == 0 { 0 } else { now.saturating_sub(last_press) };
                    last_press = now;
                    (now, delta, cursor())
                });
            } else if let Some((pressed, delta, mouse)) = held.remove(*name) {
                if let Some(event) = line(map, pressed, name, now.saturating_sub(pressed), delta, mouse) {
                    if out.len() + event.len() < MAX_UPLOAD {
                        out.push_str(&event);
                        out.push('\n');
                    }
                }
            }
        }
    }

    let video_mp4 = encode_frames_to_mp4(&frames);
    CaptureOutput { events: out, video_mp4, frame_timestamps_ms }
}


#[cfg(windows)]
fn capture(pid: u32, map: &HashMap<String, String>, chat_keys: &[String], stop: &AtomicBool, active: &AtomicBool) -> CaptureOutput {
    use image::{imageops::FilterType, RgbImage};
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC,
        DeleteObject, GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
        BI_RGB, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId};

    let is_game_pid = |target: u32| -> bool {
     if target == 0 { return false; }
     if target == pid { return true; }
     use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
     use windows_sys::Win32::System::Diagnostics::ToolHelp::{
         CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
     };
     unsafe {
         let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
         if snap == INVALID_HANDLE_VALUE { return false; }
         let mut entry: PROCESSENTRY32W = std::mem::zeroed();
         entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

         let mut parents = Vec::new();
         if Process32FirstW(snap, &mut entry) != 0 {
             loop {
                 parents.push((entry.th32ProcessID, entry.th32ParentProcessID));
                 if Process32NextW(snap, &mut entry) == 0 { break; }
             }
         }
         CloseHandle(snap);

         let mut curr = target;
         for _ in 0..5 {
             if let Some(&(_, parent)) = parents.iter().find(|&&(id, _)| id == curr) {
                 if parent == pid { return true; }
                 if parent == 0 || parent == curr { break; }
                 curr = parent;
             } else {
                 break;
             }
         }
         false
     }
 };

        let games_root = crate::settings::data_dir().join("Games");
        let window_ok = || {
            use windows_sys::Win32::Foundation::CloseHandle;
            use windows_sys::Win32::System::Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
            };
            unsafe {
                let mut front = 0u32;
                GetWindowThreadProcessId(GetForegroundWindow(), &mut front);
                if front == 0 { return false; }
                if is_game_pid(front) { return true; }
    
                let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, front);
                if handle.is_null() { return false; }
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) != 0;
                CloseHandle(handle);
                if !ok { return false; }
    
                let exe_path = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
                exe_path.starts_with(&games_root)
            }
        };
    let is_down = |name: &str| {
        key_code(name).is_some_and(|code| unsafe { GetAsyncKeyState(code) } as u16 & 0x8000 != 0)
    };
    let cursor = || -> Option<(f32, f32)> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() { return None; }
            let mut p = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut p) == 0 { return None; }

            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetClientRect(hwnd, &mut rect) == 0 { return None; }
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            if w <= 0 || h <= 0 { return None; }

            let mut top_left = POINT { x: 0, y: 0 };
            if ClientToScreen(hwnd, &mut top_left) == 0 { return None; }

            let nx = (p.x - top_left.x) as f32 / w as f32;
            let ny = (p.y - top_left.y) as f32 / h as f32;
            ((0.0..=1.0).contains(&nx) && (0.0..=1.0).contains(&ny)).then_some((nx, ny))
        }
    };
    let grab_frame = || -> Option<Vec<u8>> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() { return None; }
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetClientRect(hwnd, &mut rect) == 0 { return None; }
            let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
            if w <= 0 || h <= 0 { return None; }

            let hdc_win = GetDC(hwnd);
            if hdc_win.is_null() { return None; }
            let hdc_mem = CreateCompatibleDC(hdc_win);
            let hbm = CreateCompatibleBitmap(hdc_win, w, h);
            let old = SelectObject(hdc_mem, hbm);
            let ok = BitBlt(hdc_mem, 0, 0, w, h, hdc_win, 0, 0, SRCCOPY) != 0;

            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                bmiColors: [std::mem::zeroed()],
            };
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            let copied = ok && GetDIBits(hdc_mem, hbm, 0, h as u32, bgra.as_mut_ptr() as *mut _, &mut bmi, DIB_RGB_COLORS) != 0;

            SelectObject(hdc_mem, old);
            DeleteObject(hbm);
            DeleteDC(hdc_mem);
            ReleaseDC(hwnd, hdc_win);
            if !copied { return None; }

            let mut rgb = Vec::with_capacity((w * h * 3) as usize);
            for px in bgra.chunks_exact(4) { rgb.extend_from_slice(&[px[2], px[1], px[0]]); }
            let img = RgbImage::from_raw(w as u32, h as u32, rgb)?;
            Some(image::imageops::resize(&img, TARGET_W, TARGET_H, FilterType::Triangle).into_raw())
        }
    };
    record(map, chat_keys, stop, active, window_ok, is_down, cursor, grab_frame)
}



/// Linux/X11 only. Nothing here runs under Wayland: main.rs refuses to start the whole
/// app in that case (see its doc comment), because this module has no bounded key-state
/// query to fall back to there.
#[cfg(target_os = "linux")]
mod x11 {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};

    #[cfg(target_os = "linux")]
    fn keysym_of(name: &str) -> Option<u32> {
        let name = name.to_uppercase();
        let fixed = match name.as_str() {
            "BACKSPACE" => 0xff08, "TAB" => 0xff09, "ENTER" | "RETURN" => 0xff0d,
            "SHIFT" | "LSHIFT" => 0xffe1, "RSHIFT" => 0xffe2,
            "CTRL" | "CONTROL" | "LCTRL" => 0xffe3, "RCTRL" => 0xffe4,
            "CAPSLOCK" => 0xffe5,
            "ALT" | "LALT" => 0xffe9, "RALT" => 0xffea,
            "PAUSE" => 0xff13, "ESC" | "ESCAPE" => 0xff1b, "SPACE" => 0x0020,
    
            "HOME" => 0xff50, "LEFT" => 0xff51, "UP" => 0xff52,
            "RIGHT" => 0xff53, "DOWN" => 0xff54,
            "PAGEUP" | "PGUP" => 0xff55, "PAGEDOWN" | "PGDN" => 0xff56,
            "END" => 0xff57, "INSERT" | "INS" => 0xff63, "DELETE" | "DEL" => 0xffff,
    
            "SEMICOLON" | ";" => 0x003b,
            "EQUALS" | "PLUS" | "=" => 0x003d,
            "COMMA" | "," => 0x002c,
            "MINUS" | "-" => 0x002d,
            "PERIOD" | "." => 0x002e,
            "SLASH" | "/" => 0x002f,
            "GRAVE" | "TILDE" | "`" | "~" => 0x0060,
            "LBRACKET" | "[" => 0x005b,
            "BACKSLASH" | "\\" => 0x005c,
            "RBRACKET" | "]" => 0x005d,
            "QUOTE" | "'" => 0x0027,
    
            "NUMPAD*" | "MULTIPLY" => 0xffaa,
            "NUMPAD+" | "ADD" => 0xffab,
            "NUMPAD-" | "SUBTRACT" => 0xffad,
            "NUMPAD." | "DECIMAL" => 0xffae,
            "NUMPAD/" | "DIVIDE" => 0xffaf,
            _ => 0,
        };
        if fixed != 0 { return Some(fixed); }
    
        if name.len() == 1 {
            let c = name.chars().next()?.to_ascii_lowercase();
            return c.is_ascii_alphanumeric().then_some(c as u32);
        }
    
        // F1 .. F24 (XK_F1 is 0xffbe)
        if let Some(rest) = name.strip_prefix('F') {
            if let Ok(n) = rest.parse::<u32>() {
                if (1..=24).contains(&n) {
                    return Some(0xffbd + n);
                }
            }
        }
    
        // NUMPAD0 .. NUMPAD9 (XK_KP_0 is 0xffb0)
        if let Some(rest) = name.strip_prefix("NUMPAD") {
            if let Ok(n) = rest.parse::<u32>() {
                if (0..=9).contains(&n) {
                    return Some(0xffb0 + n);
                }
            }
        }
    
        None
    }


    pub fn capture(pid: u32, map: &HashMap<String, String>, chat_keys: &[String], stop: &AtomicBool, active: &AtomicBool) -> CaptureOutput {
        let empty = || CaptureOutput {
            events: String::new(),
            video_mp4: Vec::new(),
            frame_timestamps_ms: Vec::new(),
        };
        let Ok((conn, screen_num)) = x11rb::connect(None) else { return empty() };
        let root = conn.setup().roots[screen_num].root;
        let (Some(net_active), Some(net_pid)) = (
            conn.intern_atom(false, b"_NET_ACTIVE_WINDOW").ok().and_then(|c| c.reply().ok()),
            conn.intern_atom(false, b"_NET_WM_PID").ok().and_then(|c| c.reply().ok()),
        ) else { return empty() };
        let (net_active, net_pid) = (net_active.atom, net_pid.atom);

        // Keysym -> keycode, resolved once from the server's current keyboard layout.
        let (min_kc, max_kc) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let Some(km) = conn.get_keyboard_mapping(min_kc, max_kc - min_kc + 1).ok().and_then(|c| c.reply().ok()) else {
            return empty();
        };
        let per = km.keysyms_per_keycode.max(1) as usize;
        let keycode_of = |keysym: u32| -> Option<u8> {
            km.keysyms.chunks(per).enumerate()
                .find(|(_, syms)| syms.contains(&keysym))
                .map(|(i, _)| min_kc + i as u8)
        };
        let keycodes: HashMap<String, u8> = map.keys().chain(chat_keys.iter())
            .filter_map(|name| Some((name.clone(), keycode_of(keysym_of(name)?)?)))
            .collect();

        let focused_pid = || -> Option<u32> {
            let active = conn.get_property(false, root, net_active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
            let window = active.value32()?.next()?;
            if window == 0 { return None; }
            let prop = conn.get_property(false, window, net_pid, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()?;
            let x = prop.value32()?.next(); x
        };
        let window_ok = || focused_pid() == Some(pid);

        let is_down = |name: &str| -> bool {
            if let Some(&code) = keycodes.get(name) {
                return conn.query_keymap().ok().and_then(|c| c.reply().ok())
                    .is_some_and(|r| r.keys[code as usize / 8] & (1 << (code % 8)) != 0);
            }
            // Mouse buttons are not keyboard keys: read the pointer's button mask instead.
            // Button1=left, Button2=middle, Button3=right on the wire; kept here in the
            // same left/right/middle order as the Windows VK_*BUTTON numbering above.
            let bit: u16 = match name.to_uppercase().as_str() {
                "MOUSE1" => 1 << 8,
                "MOUSE3" => 1 << 9,
                "MOUSE2" => 1 << 10,
                "MOUSE4" => 1 << 11,
                "MOUSE5" => 1 << 12,
                _ => return false,
            };
            conn.query_pointer(root).ok().and_then(|c| c.reply().ok()).is_some_and(|r| (u16::from(r.mask) & (bit as u16)) != 0)
        };
        let cursor = || -> Option<(f32, f32)> {
            let active = conn.get_property(false, root, net_active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
            let window = active.value32()?.next()?;
            if window == 0 { return None; }
        
            let geom = conn.get_geometry(window).ok()?.reply().ok()?;
            let ptr = conn.query_pointer(window).ok()?.reply().ok()?;
            if geom.width == 0 || geom.height == 0 { return None; }
        
            let nx = ptr.win_x as f32 / geom.width as f32;
            let ny = ptr.win_y as f32 / geom.height as f32;
            ((0.0..=1.0).contains(&nx) && (0.0..=1.0).contains(&ny)).then_some((nx, ny))
        };
        let grab_frame = || -> Option<Vec<u8>> {
            use image::{imageops::FilterType, RgbImage};
            use x11rb::protocol::xproto::ImageFormat;
            let active = conn.get_property(false, root, net_active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
            let window = active.value32()?.next()?;
            if window == 0 { return None; }
            let geom = conn.get_geometry(window).ok()?.reply().ok()?;
            if geom.width == 0 || geom.height == 0 { return None; }
            let img_reply = conn.get_image(ImageFormat::Z_PIXMAP, window, 0, 0, geom.width, geom.height, !0).ok()?.reply().ok()?;
            let mut rgb = Vec::with_capacity((geom.width as usize) * (geom.height as usize) * 3);
            for px in img_reply.data.chunks_exact(4) { rgb.extend_from_slice(&[px[2], px[1], px[0]]); }
            let img = RgbImage::from_raw(geom.width as u32, geom.height as u32, rgb)?;
            Some(image::imageops::resize(&img, TARGET_W, TARGET_H, FilterType::Triangle).into_raw())
        };
        record(map, chat_keys, stop, active, window_ok, is_down, cursor, grab_frame)
    }
}

/// Spawns the background thread shared by every supported platform: run `capture`, then
/// upload what it returned unless the session was discarded or nothing was recorded.
fn spawn(
    token: String,
    game_id: u64,
    pid: u32,
    map: HashMap<String, String>,
    chat_keys: Vec<String>,
    key_mapping: Value,
    capture: fn(u32, &HashMap<String, String>, &[String], &AtomicBool, &AtomicBool) -> CaptureOutput,
) -> Option<Recorder> {
    if map.is_empty() { return None; }
    let _ = std::fs::write(queue_dir().join("debug_trace.txt"), format!("STARTED: keys={}\n", map.len()));
    let stop = Arc::new(AtomicBool::new(false));
    let active = Arc::new(AtomicBool::new(false));
    let discard = Arc::new(AtomicBool::new(false));
    let (tx, result) = channel();
    let (stop_flag, active_flag, discard_flag) = (stop.clone(), active.clone(), discard.clone());
    std::thread::spawn(move || {
        let started = unix_ms() / 1000;
        let cap = capture(pid, &map, &chat_keys, &stop_flag, &active_flag);
        active_flag.store(false, Ordering::Relaxed);
        if !discard_flag.load(Ordering::Relaxed) {
            let res = send(&token, game_id, pid, started, &map, &key_mapping, cap);
            if let Err(ref e) = res {
                let _ = std::fs::write(queue_dir().join("last_error.txt"), e);
            }
            let _ = tx.send(res);
        }
    });
    Some(Recorder { stop, discard, active, result })
}


#[cfg(windows)]
pub fn start(token: String, game_id: u64, pid: u32, map: HashMap<String, String>, chat_keys: Vec<String>, key_mapping: Value) -> Option<Recorder> {
    spawn(token, game_id, pid, map, chat_keys, key_mapping, capture)
}

#[cfg(target_os = "linux")]
pub fn start(token: String, game_id: u64, pid: u32, map: HashMap<String, String>, chat_keys: Vec<String>, key_mapping: Value) -> Option<Recorder> {
    spawn(token, game_id, pid, map, chat_keys, key_mapping, x11::capture)
}

/// macOS and anything else main.rs did not already refuse to start: no bounded key-state
/// query exists here (see the module doc comment), so recording never starts.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn start(_token: String, _game_id: u64, _pid: u32, _map: HashMap<String, String>, _chat_keys: Vec<String>, _key_mapping: Value) -> Option<Recorder> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_mapped_keys_are_recorded() {
        let map = parse_mapping("[keys]\nw = forward\n");
        assert!(line(&map, 1, "W", 2, 3, None).unwrap().contains("forward"));
        assert!(line(&map, 1, "P", 2, 3, None).is_none());
    }
    #[test]
    fn json_mapping_and_gzip() {
        assert_eq!(parse_mapping(r#"{"space":"jump"}"#)["SPACE"], "jump");
        assert_eq!(&compress("x\n").unwrap()[..2], &[0x1f, 0x8b]);
    }
    #[cfg(windows)]
    #[test]
    fn windows_key_codes() {
        assert_eq!(key_code("w"), Some(0x57));
        assert_eq!(key_code("F1"), Some(0x70));
        assert_eq!(key_code("F11"), Some(0x7A));
        assert_eq!(key_code("F24"), Some(0x87));
        assert_eq!(key_code("LSHIFT"), Some(0xA0));
        assert_eq!(key_code("NUMPAD5"), Some(0x65));
        assert_eq!(key_code("MOUSE4"), Some(0x05));
        assert_eq!(key_code("volume"), None);
    }
    #[test]
    fn calendar_date_matches_known_epoch_day() {
        assert_eq!(date_from_unix(1_735_084_800), (2024, 12, 25)); // 2024-12-25 00:00:00 UTC
    }
}
