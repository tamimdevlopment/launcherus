# Launcherus

[![Download latest](https://img.shields.io/badge/Download-Latest%20release-2ea44f?style=for-the-badge)](../../releases/latest)

| System | Package |
|---|---|
| Windows x64 | `.exe` (`*-Windows-x64-Setup.exe`) |
| macOS Apple Silicon / Intel | `.dmg` (`*-macOS-ARM64.dmg`, `*-macOS-x64.dmg`) |
| Linux x64 | `.deb` (`*-Linux-x64.deb`) |

Open-source game launcher (Rust, egui). English and Arabic, dark and light themes.

## Downloads and privacy
- Games download over BitTorrent with a direct-link fallback. While a torrent is downloading, your IP address is visible to other peers and data may be uploaded to them.
- Gameplay input telemetry (Windows only): only the keys a game binds, only while that game's window is in front. It is kept in memory, uploaded when the game closes, and can be turned off in Settings.

## Game `key_mapping` format
```json
{
  "executables": { "windows": "bin/game.exe", "linux": "game", "macos": "game" },
  "keys": { "W": "forward", "SPACE": "jump", "MOUSE1": "fire" },
  "chat_keys": ["ENTER", "ESC"]
}
```
Instead of `keys`, `config_path` may point to an INI/JSON file inside the game folder. `chat_keys` pause recording while the player types.

## Platform support
This build only runs on **Windows** and **Linux under an X11 (Xorg) session**. It refuses to start
on macOS and on Wayland sessions, with a dialog explaining why, instead of silently doing nothing.

Telemetry only ever asks the operating system "is this one named, game-bound key down right now?",
the same kind of bounded, no-special-permission question a game itself commonly makes
(`GetAsyncKeyState` on Windows, `XQueryKeymap`/`XQueryPointer` on X11). It is never a system-wide
key-event hook. macOS and Wayland have no equivalent bounded query — the only way to answer that
question there is a system-wide input hook that sees every keystroke on the machine before any
filtering happens, so this project does not implement capture on those platforms, which is why
they are not supported at all in this build.

## Telemetry session file (JSONL, before gzip)
First line — session header:
```json
{"type":"session_meta","session_id":"<local-label>","game_id":1,"anonymous_player_id":null,"country_code":null,"date":{"year":2026,"month":12,"day":25},"key_mapping":{...}}
```
`session_id` is a local label for this device's own file only. `anonymous_player_id` and
`country_code` are always `null`: per the deployed server, both are computed and stored
server-side only and are never returned to the client by any endpoint.

Every later line — one per key release:
```json
{"unix_ms":1735135200120,"key":"W","action":"forward","hold_ms":1450,"delta_ms":320}
```

The file is gzipped (10 MB cap), a nonce is requested from `POST /session/challenge`, and
`POST /session/complete` is called with exactly the fields the deployed server accepts
(`nonce`, `size_bytes`, `started_at`, `ended_at`) before the upload and the local file's
removal from memory.

## Build
GitHub Actions runs `cargo test` and builds the packages. Push a `v*` tag to publish a release.

## License
MIT. The bundled DejaVu Sans font has its own license in `assets/`.
