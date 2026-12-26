# Implementation Report — Scrollback "Drill" Prototype

## Changed
- `Cargo.toml`, `.gitignore`, `Cargo.lock`: Rust 1.98 (edition 2024) crate with exact plan dependencies and `dev`/`release` profiles (`lto = "thin"`, `strip = true`).
- `src/lib.rs`: `#![forbid(unsafe_code)]`, exports `app`, `import`, `model`, `parse`, `sample`, `song`, `theme`, `ui`.
- `src/parse.rs`: Android/iPhone WhatsApp parser, 12h/24h, bidi/control/ANSI stripping, whole-file date-order inference with override, media detection.
- `src/import.rs`: Safe `.zip`/`.txt` loader (`read_zip`), selects `_chat.txt` > `WhatsApp Chat*` > largest `.txt`, never unpacks media, 256 MiB cap on actual bytes read, lossy UTF-8, BOM strip, chat-name extraction.
- `src/model.rs`, `src/sample.rs`: Stable timestamp sort + contiguous day-range `BTreeMap` index, `years`/`months`/`days`/`day`/`shares`/`loudest_day`/`on_this_day`; repeatable 3-chat sample (~20k msgs in Hostel Gang, 2019–2026).
- `src/theme.rs`: Read-only Caelestia `scheme.json` loader (`colours` object, case-insensitive hex without `#`), mtime-polled live reload keeping old theme on broken reads, 16-color fallback with 3-step `heat`.
- `src/app.rs`, `src/ui.rs`: Keyboard-driven `App` state + cached width-aware wrapping; `ratatui` Drill renderer (17/14/20/22 columns, 4-row block digits, heat bars, top-4 speakers, up-to-2 on-this-day, song line, responsive breakpoints down to `1 × 1`, `Color::Reset` background).
- `src/song.rs`: Unnamed `UnixStream::pair()` `mpv` IPC (`fd://0`, zero socket files on disk), bounded non-blocking read/write buffers, graceful `songs need a working mpv` / `songs aren't supported yet` degradation, child reaping on `stop()`/`Drop`.
- `src/main.rs`, `README.md`: `lexopt` CLI, load-before-alt-screen, `ratatui::init`/`restore`, 1 s idle / 250 ms playing poll loop, 1 s theme refresh, usage & limits docs.

## Decisions
- Parsed Caelestia keys under `"colours"` with case-insensitive 6-digit hex (verified read-only against host `~/.local/state/caelestia/scheme.json`).
- Used `ratatui::crossterm` (no extra `crossterm` crate) and `serde_json::Value` (no derive proc-macros).
- `Player::view(&self, year)` returns `Option<SongView<'_>>` (`None` when `--songs` is omitted).
- Created one gitignored synthetic `test-chat.zip` (61 KB, 11,195 lines) for manual testing; no real chats opened.
- Left `.superpowers/` gitignored instead of running a recursive delete (honoring Global Constraints).

## Tests & Measurements
- `cargo fmt --check`: pass (0 diffs).
- `cargo clippy --offline -j 4 --all-targets -- -D warnings`: pass (0 warnings).
- `cargo test -j 4 --offline`: 86 passed, 0 failed (73 lib + 13 bin).
- Static write/network grep on `src`: 0 matches outside `#[cfg(test)]`.
- Whole-branch review (`bc0c1fa..35d3bba`): Approved (0 Critical, 0 Important).
- Release binary: `2.8 MB` (`target/release/scrollback`, stripped, thin LTO); `target/`: `854 MB`.
- PTY `--demo` (132×38): startup `9.5 ms`, peak `VmHWM` `5,436 kB`, 10 s idle CPU `0.0 s`, exited `0`, left alt-screen.
- PTY `test-chat.zip` (132×38): startup `40.7 ms`, peak `VmHWM` `7,440 kB`, idle CPU `0.0 s`, exited `0`, left alt-screen.
- Live Arch Caelestia theme PTY check: `rc=0`, rendered exact `primary` (`182;223;255`), `tertiary` (`255;173;228`), `onSurface` (`213;231;255`), left alt-screen.
- Real `mpv v0.42.0` IPC & PTY check (`--ao=null` and host audio, silent WAVs): `observe_property` (`time-pos`, `duration`, `pause`), pause/resume, progress ticks (`00:00/00:05` → `00:01/00:05` → `00:02/00:05`), year switching (`2026.wav` → `2025.wav` → `no song for 2024` stopping `mpv`), EOF/`quit` exit `0`, left alt-screen, 0 stray `mpv` processes.

## Unresolved
- Non-Unix (`#[cfg(not(unix))]`) compilation verified by code inspection only (no non-Unix toolchain installed).
