# IMPLEMENTATION_REPORT

## Changed
- `src/tape.rs`: made `Dots` `pub(crate)` with `line()` and wide-char-safe `draw_blank()`.
- `src/dream.rs`: made `deleted()` `pub(crate)` for reuse by deleted-message burn.
- `src/lib.rs`: added `pub mod dial;` and `pub mod motion;`.
- `src/onboard.rs`: made `LOGO`/`SMALL_LOGO` `pub(crate)`; added `draw_open_buf` returning `logo_rect`.
- `src/dial.rs`: new "One full turn" intro/loading/widening dial, year labels (<=12 non-overlap), 60 s idle stop, foldback.
- `src/motion.rs`: new state, `classify_day_change`, `Snapshot`/`copy_rect`, day slide, silence, time jump, new year, ash burn, voice bar.
- `src/song.rs`: widened `unix_ipc` items to `pub(crate)` only (no behavior change).
- `src/media.rs`: Unix audio via `unix_ipc::Session`, `play_for`, `take_position_changed`, `active_voice`, bg `ffmpeg` 30-peak waveform (`EVEN_BARS` fallback).
- `src/pet.rs`: added optional `words` override on `Pet` for New Year and deleted-shock lines.
- `src/app.rs`: single `(chat, date)` transition trigger in `App::key`, rapid-key skip (<250 ms), resize cancel, `SMOOTH` pace while active, voice state.
- `src/ui.rs`: `pub(crate)` `DIGITS`/`draw_big_time`; integrated transitions, New Year, ash/`⊘ gone`, voice bar, clock/pet overrides, hiding images mid-transition.
- `src/main.rs`: background `load_chats` worker thread, `Dial` lifecycle (CLI/`--demo` skip intro, `o` waits, input finishes opening, new-chat Sides widens), voice IPC polling.
- `README.md`: documented the intro, six chat motions, and `mpv`/`ffmpeg` voice-note behavior.

## Decisions
- Reused `tape::Dots`, `dream::deleted`, `ui::DIGITS`/`draw_big_time`, `theme::blend`, and `song::unix_ipc::Session`; zero new deps, no layout/stats/CLI changes.
- `Dots::draw_blank` and `motion::is_blank_cell` guard against trailing wide-char cells so fireworks never split CJK/emoji even when `Buffer::set_string` leaves `CellDiffOption::None`.
- Pressing a key during `Opening`, `FoldBack`, or `Widen(Read)` ends it and handles the key; keys during `Unfold`/`Loading`/`Fill`/`Widen(Sides)` only skip.
- Lead ran Step 0, then A/B/C in parallel; after server restart (low RAM), Lead fixed remaining test/lint issues, wired `main.rs`/D, and ran checks with `CARGO_BUILD_JOBS=1` / `--test-threads=1`.

## Tests
- `cargo fmt --check`: exit 0.
- `CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true cargo clippy --all-targets -- -D warnings`: exit 0 (0 warnings).
- `CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true cargo test --lib -- --test-threads=1`: 165 passed, 0 failed.
- `CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true cargo test --bin tau -- --test-threads=1`: 21 passed, 0 failed.
- `CARGO_BUILD_JOBS=1 CARGO_NET_OFFLINE=true ./build.sh release`: built `target/release/tau` (5.4M), exit 0.
- Pty smoke test (`120x36`, `./target/release/tau --demo`, DA1/DSR reply, then `q`): exit 0, `HAS_ALT=True`, `HAS_HOSTEL=True`, `NO_INTRO=True`.
- `./target/release/tau --demo --stats`: printed expected stats cleanly.

## Skills & Subagents
- Skills read: `writing-plans`, `subagent-driven-development`, `dispatching-parallel-agents`, `test-driven-development`, `ponytail`, `verification-before-completion`.
- Subagents: A (Intro: `dial.rs`, `onboard.rs`), B (Effects: `motion.rs`), C (Voice: `media.rs`, `song.rs`, completed cleanly). After restart under low RAM, Lead finished A's `main.rs`, D (integration + `README.md`), diff review/fixes, and verification sequentially.

## Unresolved
- `code-review-and-quality` / `performance-optimization` separate read-only reviewer subagent was not re-spawned after restart due to low RAM; Lead reviewed compiler/clippy/tests/diff directly.
- Real interactive `mpv` audio playback in a desktop terminal was not manually listened to (verified via `UnixStream::pair()` IPC and missing-`mpv` tests).
- `target/` exceeds 1.5 GB (warning from `build.sh`; left intact because `./build.sh clean` was forbidden).
