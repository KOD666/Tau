# Implementation Report

## Changed
- `Cargo.toml`, `Cargo.lock`: added `ratatui-image 12.0.0` (`default-features = false`, `crossterm`, no chafa) and `image 0.25` (`default-features = false`, `jpeg`, `png`, `webp`, `gif`).
- `src/lib.rs`: added `pub mod media;` to expose the new media module.
- `src/media.rs` (new): media types/classification (`GIF-*.mp4` as gif, omitted types, missing labels, basename-only lookup rejecting path traversal), zero-extraction zip/folder indexing, 64 MiB per-entry read cap, `image::Limits` decoder bounds, 128 MiB LRU cache, background worker queue dropping stale requests, `ffmpeg` stored-zip (`subfile,,start,S,end,E,,:path`) / folder poster piping, `mpv` playback wrapper (arg array, song safety flags, reap/stop), and tests.
- `src/import.rs`: added `load_with_media` and `read_zip_indexed` indexing central-directory entries by basename without reading media bytes; kept `load` and 256 MiB text-only cap intact.
- `src/model.rs`: stored `MediaSource` and precomputed newest-first `media_items` on `Chat` via `Chat::with_media` (kept `Chat::new`).
- `src/command.rs`: added `("media", "photos, videos, stickers")`.
- `src/views.rs`: added `View::Media` (filter tabs, counts, `←→↑↓`, `PgUp`/`PgDn` month, `t` filter, `Enter` open, `g` exact message jump, `Esc`/`a` close).
- `src/app.rs`: added side-panel scroll & `has_side_panel`, `:` swapping back to command list, `RowKind::MediaSlot` fixed-height slots (12 photo/video/gif, 5 sticker), `a` / `:media`, `Enter` opening nearest visible media, `Esc` closing fullscreen picture or stopping media audio, `visual_state_key`, and `Action::PlayMedia`/`StopMediaAudio`.
- `src/ui.rs`: moved `laughs`, `slang`, `longest chat`, `longest streak`, `details` (scrollable) and `funny` (2 lines/moment) into the 44-col right side panel (reflows wide, overlays narrow, year above All time, `…` truncation); added `draw_with_media`, `SlicedImage` chat rendering, overlay hiding, `View::Media` monthly wall (80×20 capable), fullscreen viewer, and deferred image rendering after `backdrop::paint`/`fill_popups`.
- `src/main.rs`: queried `MediaEngine::from_terminal()` once after `ratatui::init()` before reading events; wired `MediaPlayer` (pausing playing song first, reaping child, stopping on Esc/quit, notice when mpv missing), terminal clear on view/dream/fullscreen/day/resize transitions, and updated `--help`.
- `README.md`: documented Include media export steps, WhatsApp latest-messages note, `a`/`media`/`Enter`/`Esc`, optional `ffmpeg`, limits, and zero-extraction privacy guarantee.

## Decisions
- Kept `Message` unchanged; derived attachment names/captions/types from `Message.text`.
- Fixed `MediaSlot` heights (12 rows photo/video/gif, 5 rows sticker) when image protocol is active and entry exists so scroll and clock never jump; video/gif render a `▶ Video`/`▶ GIF` meta line below the poster so sixels never cover `▶`.
- Deferred `PendingImage` rendering after `backdrop::paint` and `fill_popups` (leaving `src/backdrop.rs` untouched) and skipped any image overlapping a dropdown or overlaying side panel.
- Paused playing song via existing `Player::toggle` before `MediaPlayer::play` (leaving `src/song.rs` untouched).
- `target/` was already >1.5 GB (warning only); left it alone rather than running `clean`.

## Tests
- `cargo fetch` ran with network access once to download `ratatui-image`/`image` transitive crates; all subsequent builds/tests ran with `CARGO_NET_OFFLINE=true`.
- `cargo fmt && CARGO_NET_OFFLINE=true ./build.sh check`: exit 0 — rustfmt clean, clippy `-D warnings` clean, **133 lib + 18 bin + 0 doc tests passed**.
- New tests passed: sparse >4 GiB stored ZIP64 (`4362076544` bytes opened in `16.15ms`, `VmHWM=13300 KiB`), mixed jpg/png/webp/mp4/opus/pdf in stored & deflated zips (Android & iPhone), stickers omitted vs `.webp`, missing/corrupt/oversized/deleted zip placeholders, path traversal rejection, 200-photo worker within 128 MiB cache budget, real `ffmpeg` poster extraction from stored `chat & 100%.zip`, side-panel docking at 80×20 & 160×45 with scrolling details and `:` swap, media wall filters/`PgDn`/`g` jump/empty notice, and overlay hiding.
- `CARGO_NET_OFFLINE=true ./build.sh release`: exit 0 — built `target/release/tau` (`5.2M`, stripped).
- Smoke checks: `./target/release/tau --help` and `--demo --stats` exited 0 with expected output.

## Unresolved
- Interactive visual QA in `foot` (live sixel rendering, scrolling/erasure, fullscreen viewer, and `mpv` window playback) could not be run from this non-GUI CLI session; verify manually in `foot`.
- Deflated video entries cannot feed `ffmpeg`'s `subfile` byte-range reader and show the `▶ Video` card without a poster frame (by design, no unpacking/temp files).
