# Scrollback "Drill" Prototype Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development (this plan's chosen method). Steps use checkbox (`- [ ]`) syntax. The run prompt is Appendix A, the loop prompt is Appendix B.

## Context

Scrollback turns WhatsApp exports into a private, local memory lane. After several mockups the user chose **Drill** (design 1 in `~/Pictures/Temp/scrollback/consoles.html`): columns for chats, years, months and days, with the chosen day beside them. This plan builds it as a real terminal app that opens a real export, wears the desktop's live Caelestia colours, and leaves nothing behind.

**On approval, the only action is:** save this document as `/home/arya/Projects/scrollback/plan.md`. No app code is written until the user pastes Appendix B.

**Goal:** `scrollback chat.zip` opens a fast, good-looking, keyboard-driven Drill view of a real WhatsApp export.

**Architecture:** One Rust crate, a library plus a thin binary. Pure layers (parse → model → app state) know nothing about the terminal; `ui` only draws state; `theme` and `song` are the only code that talks to the desktop. Everything is held in memory.

**Tech stack:** Rust 1.98 (edition 2024), ratatui 0.30.2, zip 9.10, chrono 0.4.46, serde, serde_json, regex, unicode-width, lexopt, anyhow.

**Spec:** this file plus Drill in `consoles.html`. Where they differ, this file wins.

## Decided with the user

- **Saves nothing.** The export is read into memory every time. The encrypted vault is the next version.
- **Year songs play through the installed `mpv`.**
- **Colours come from the desktop's dynamic theme**, read-only.

## One thing only the user can fix

`mpv` does not start on this PC: it needs `libsndio.so.9`, but sndio was manually downgraded to 1.10.0 on 21 Nov 2026 (the repo has 1.11.0). `ffplay` is broken the same way. A full update (`sudo pacman -Syu`) should restore it, but may affect whatever that downgrade was for. **Agents must not touch this.** The app must work without mpv and say plainly that songs can't play.

## Global Constraints

**The PC**
- Write only inside `/home/arya/Projects/scrollback`. Two exceptions: Cargo's own download cache in `~/.cargo`, and Claude Code's own session files.
- Never edit, create or delete anything in `~/.config`, `~/.local`, `/etc` or any dotfile. `~/.local/state/caelestia/scheme.json` is read-only input.
- Never run `sudo`, `pacman`, `yay`, `cargo install`, `rustup`, `git config --global`, `git clean`, or a recursive delete. `cargo clean` inside the project is allowed.
- Never open the user's real chats. Tests use made-up text built in the test code.
- 7.4 GB RAM, about half in use: one Cargo command at a time, always `-j 4`. Only one implementer subagent at a time; read-only reviewers may overlap.
- Before each task check `df -h .` and `du -sh target`. Stop below 10 GB free. Above 1.5 GB in `target`, run `cargo clean`.
- No servers, watchers or background processes left running. Every run of the app in a test is wrapped in `timeout`.

**The app**
- No network code. No file writes, temp files, sockets on disk, logs or config files.
- Dependencies are exactly those listed. `zip` uses `default-features = false, features = ["deflate-flate2-zlib-rs"]`; `chrono` uses `default-features = false, features = ["std"]`. Anything else needs the user.
- `#![forbid(unsafe_code)]`. No `unwrap`/`expect` outside tests. No TODOs or stubs.
- Local git commits only. No remote, no push. `Ieda.md` and the existing HTML file are never modified or committed.

## Files

| File | Responsibility |
|---|---|
| `Cargo.toml`, `.gitignore` | Crate, profiles; ignore `target/`, `.superpowers/`, `*.zip`, `*.txt`, `*.html`, `Ieda.md` |
| `src/parse.rs` | Export text → messages |
| `src/import.rs` | `.zip`/`.txt` → text, chat name |
| `src/model.rs` | Chat index and every count the screen shows |
| `src/sample.rs` | Made-up chat for `--demo` and tests |
| `src/theme.rs` | Caelestia colours, fallback, live reload |
| `src/app.rs` | Selection state and keys, no drawing |
| `src/ui.rs` | Drawing only |
| `src/song.rs` | mpv control |
| `src/lib.rs`, `src/main.rs` | Modules; arguments, terminal start and stop, event loop |
| `README.md` | How to export, run, keys, limits |

## Review Focus

1. **Escape codes inside a message** could take over the terminal: control characters are stripped at parse time (Task 1).
2. **Ambiguous dates** such as `03/04/21`: order is worked out from the whole file and can be overridden (Task 1).
3. **A huge or hostile zip**: only the chat text is read, with a 256 MiB cap; media is never unpacked (Task 2).
4. **A small or resized window**, down to 1 × 1: never panics (Task 5).
5. **The theme file half-written or missing** during a wallpaper change: keep the last good colours (Task 4).

---

### Task 1: Read WhatsApp text

**Files:** create `Cargo.toml`, `.gitignore`, `src/lib.rs`, `src/main.rs`, `src/parse.rs` (tests inline)

**Produces:**
```rust
pub enum DateOrder { Dmy, Mdy, Ymd }
pub enum Kind { Text, Media }
pub struct Message { pub at: NaiveDateTime, pub who: u16, pub text: Box<str>, pub kind: Kind }
pub struct Parsed { pub people: Vec<String>, pub messages: Vec<Message>, pub order: DateOrder, pub order_guessed: bool }
pub fn parse(text: &str, order: Option<DateOrder>) -> anyhow::Result<Parsed>
```

- [ ] `git init -b main` in the project, commit `.gitignore` and `plan.md`, then `git switch -c drill-prototype`. Work in this folder; a second worktree would double the build files.
- [ ] Set profiles: `dev` with `debug = "line-tables-only"`; `release` with `lto = "thin"`, `strip = true`.
- [ ] Write failing tests:
  - Android `12/08/21, 9:14 pm - Riya: who ate my maggi` → 2021-08-12 21:14, Riya.
  - iPhone `[13/08/2022, 10:00:05 AM] Dev: hahaha` → 10:00:05, including a leading U+200E and U+202F before `AM`.
  - 24-hour, and dates using `.` or `-`, and year-first dates.
  - `12:05 am` → 00:05; `12:05 pm` → 12:05.
  - A second line without a date joins the previous message with `\n`.
  - Lines with no `sender: ` (encryption notice, "added you") are skipped and don't join the previous message.
  - `<Media omitted>`, `image omitted`, `<attached: x.jpg>`, `x.jpg (file attached)` → `Kind::Media`.
  - A first number over 12 anywhere → `Dmy`; a second number over 12 → `Mdy`; neither → the order with fewer backward time jumps, ties `Dmy`, `order_guessed = true`; the override always wins.
  - `\x1b[2J` and other control characters are removed from text and names; `\n` stays; tab becomes a space.
  - Text with no messages → an error that says WhatsApp's export was not recognised.
- [ ] Run `cargo test -j 4 parse`; expect failures. Implement. Run again; expect all to pass.
- [ ] Commit `feat: parse WhatsApp exports`.

### Task 2: Open files safely

**Files:** create `src/import.rs`

**Consumes:** `parse`. **Produces:** `pub fn load(path: &Path, order: Option<DateOrder>) -> anyhow::Result<(String, Parsed)>` (chat name, messages)

- [ ] Write failing tests, building zips in memory (split out `fn read_zip<R: Read + Seek>(r: R, cap: u64) -> Result<(String, String)>`):
  - Picks `_chat.txt` or `WhatsApp Chat*.txt`; otherwise the largest `.txt`; no `.txt` → clear error.
  - Media entries are never read.
  - Text over the cap → error, enforced on bytes really read, not the size the zip claims. The real cap is 256 MiB, also for plain `.txt`.
  - Invalid UTF-8 is replaced, not fatal. A leading byte-order mark is dropped.
  - Names: `WhatsApp Chat with Hostel Gang.txt` and `WhatsApp Chat - Hostel Gang.zip` → `Hostel Gang`. For `_chat.txt`, use the zip's name.
- [ ] Implement, `cargo test -j 4 import` passes, commit `feat: open exports from zip or txt`.

### Task 3: Counts and the sample chat

**Files:** create `src/model.rs`, `src/sample.rs`

**Consumes:** `Parsed`. **Produces:**
```rust
pub struct Chat { pub name: String, pub people: Vec<String>, /* private: sorted messages, day ranges */ }
impl Chat {
  pub fn new(name: String, p: Parsed) -> Chat
  pub fn years(&self) -> Vec<(i32, usize)>                      // only years with messages
  pub fn months(&self, year: i32) -> [usize; 12]
  pub fn days(&self, year: i32, month: u32) -> Vec<(NaiveDate, usize)>  // every day, zeros included
  pub fn day(&self, date: NaiveDate) -> &[Message]
  pub fn shares(&self, date: NaiveDate) -> Vec<(u16, usize)>     // most first
  pub fn loudest_day(&self, year: i32) -> Option<NaiveDate>      // earliest wins a tie
  pub fn on_this_day(&self, date: NaiveDate) -> Vec<&Message>    // first text message per earlier year, newest year first
}
pub fn sample() -> Vec<Chat>   // repeatable, no random crate
```

- [ ] Write failing tests: each function on a small hand-made chat; messages out of order in the file end up sorted with equal times kept in file order; 29 February has no false match in other years; an empty day returns an empty slice.
- [ ] Sample: three made-up chats, one covering 2019 to 2026 with four people and about 20,000 messages, reusing the mockup's jokes.
- [ ] Implement, `cargo test -j 4 model sample` equivalents pass (run the two filters separately), commit `feat: index chats by day`.

### Task 4: Live desktop colours

**Files:** create `src/theme.rs`

**Produces:**
```rust
pub struct Theme { pub ink, pub muted, pub line, pub soft, pub accent, pub on_accent, pub heat: Color, pub people: [Color; 6] }
pub fn heat(&self, t: f32) -> Color      // soft → heat, t clamped to 0..=1
pub struct ThemeSource; // new(path: Option<PathBuf>), current(&self) -> &Theme, refresh(&mut self) -> bool
```

| Role | Caelestia key |
|---|---|
| background | terminal default (`Color::Reset`), so foot's transparency stays |
| ink / muted / line | `onSurface` / `onSurfaceVariant` / `outlineVariant` |
| soft (inactive selection) | `surfaceContainerHighest` |
| accent / on_accent (active selection) | `primary` / `onPrimary` |
| heat (loud days) | `tertiary` |
| people | `primary`, `tertiary`, `success`, `secondary`, `error`, `term3` |

- [ ] Path: `--theme FILE`, else `$XDG_STATE_HOME/caelestia/scheme.json`, else `~/.local/state/caelestia/scheme.json`. Values are hex without `#`.
- [ ] `refresh` checks the file's modified time and rereads only when it changed; the event loop calls it once a second. No file-watching library.
- [ ] Write failing tests: a trimmed copy of the real JSON maps to the roles above; missing key, broken JSON and bad hex are errors; `refresh` after a broken read keeps the old theme and tries again next time; no file, or `COLORTERM` not `truecolor`/`24bit`, → the terminal's own 16 colours, with `heat` in three steps.
- [ ] Implement, tests pass, commit `feat: follow the Caelestia theme`.

### Task 5: The Drill screen

**Files:** create `src/app.rs`, `src/ui.rs`

**Consumes:** `Chat`, `Theme`. **Produces:**
```rust
pub enum Column { Chats, Years, Months, Days, Preview }
pub enum Action { None, Quit, ToggleSong }
pub struct App { pub chats: Vec<Chat>, pub focus: Column, pub chat: usize, pub date: NaiveDate, pub scroll: usize, pub notice: Option<String> }
impl App { pub fn new(chats: Vec<Chat>) -> App; pub fn key(&mut self, k: KeyEvent) -> Action }
pub struct SongView<'a> { pub label: &'a str, pub playing: bool, pub at: f64, pub length: f64 }
pub fn draw(f: &mut Frame, app: &mut App, theme: &Theme, song: Option<&SongView>)
```

**Keys:** `←→`/`h l` column · `↑↓`/`j k` move, or scroll when the preview is focused · `PgUp PgDn` scroll the preview · `g` loudest day of the year · `Space` song · `q`, `Esc`, `Ctrl-C` quit. Ignore key-release events.

**Selection:** start on the loudest day of the latest year, focus on Days. Changing year keeps the month and day if that day has messages, else goes to that year's loudest day. Changing month goes to its first day with messages, else the 1st. Changing chat behaves like start. Moves stop at the ends.

**Layout (132 × 38 reference):** header with `scrollback`, the path `Hostel Gang / 2022 / Sep / 12`, and `read-only, offline` on the right. Columns 17, 14, 20 and 22 wide with thin separators; the preview takes the rest. Year and month bars and day counts are tinted by `heat`. The active column's selection is accent-filled; other columns' selections are `soft` with accent text. Preview, top to bottom: day number in 4-row block digits beside weekday, month and count; the chat (time, coloured name, wrapped text, media in `muted`); "who talked" bars, top 4; "on this day", up to 2; the song line. The footer lists only keys that work.

| Window | Shows |
|---|---|
| 120 wide or more | all columns |
| 80 to 119 | focused column, the one before it, preview |
| under 80 wide or 20 tall | `Make the window at least 80 × 20` |
| under 32 / 26 tall | drop "on this day" / then "who talked" |

- [ ] Write failing state tests for every key and selection rule above.
- [ ] Write failing drawing tests with ratatui's `TestBackend`: the header path, chosen day's messages and accent selection at 132 × 38; the three-part layout at 100 × 30; the message at 79 × 20; no panic at 1 × 1, 0 messages in a day, or a 5,000-character message; wide characters and emoji don't shift columns.
- [ ] Wrap by display width. Only lay out the selected day, and cache its wrapped lines until the day or width changes.
- [ ] Implement, tests pass, commit `feat: draw the Drill view`.

### Task 6: Run it for real

**Files:** complete `src/main.rs`; create `README.md`

**Usage:** `scrollback FILE... [--songs DIR] [--dates dmy|mdy|ymd] [--theme FILE]`, `scrollback --demo`, `--help`, `--version`

- [ ] Files load before the terminal switches screens. A file that fails is named on stderr with its reason; exit code 1 only if none load. No arguments prints help. When the date order was guessed, show `dates read as day/month, change with --dates` in the footer until the first key.
- [ ] Use `ratatui::init`/`restore`, so a panic also restores the terminal. Handle errors by restoring first, then printing.
- [ ] Loop: draw only after a key, resize, theme change or song tick. Wait up to 1 s for input when idle, 250 ms while a song plays.
- [ ] Check in a pretend terminal: `(sleep 1; printf 'jjhhgq') | timeout 10 script -qec 'stty cols 132 rows 38; ./target/debug/scrollback --demo' /dev/null` exits 0 and its output ends by leaving the alternate screen.
- [ ] README: exporting from WhatsApp, running, keys, what it never does, known limits (WhatsApp trims long exports; a notice containing `: ` can look like a message).
- [ ] Commit `feat: runnable prototype`.

### Task 7: Year songs

**Files:** create `src/song.rs`; connect it in `main.rs`

**Produces:** `Player::new(dir: Option<PathBuf>)`, `toggle(year)`, `year_changed(year)`, `tick()`, `view(year) -> SongView`, `stop()`, also on drop.

- [ ] A song is `DIR/<year>.<mp3|m4a|ogg|opus|flac|wav>`. No `--songs` → no song line. No file → `no song for 2022`. Changing year while playing switches song, or stops.
- [ ] Start `mpv --no-config --no-video --no-terminal --load-scripts=no --no-resume-playback --input-ipc-client=fd://0 -- FILE`, passing one end of `UnixStream::pair()` as its stdin. This needs no socket file, and mpv quits when the connection closes. Read replies without blocking. Put this behind `#[cfg(unix)]`; elsewhere the line says songs aren't supported yet.
- [ ] Write failing tests against a fake mpv on the other end of the pair: pause toggles; `time-pos` and `duration` update the view; a closed connection becomes "stopped"; garbage lines are ignored. Plus: song lookup, and a player that can't start gives `songs need a working mpv` with the app still running.
- [ ] If `mpv --version` works, check once with `--ao=null` that no mpv process remains after quitting. If it is still broken, record "not checked with real mpv" and continue.
- [ ] Commit `feat: play a song for each year`.

### Task 8: Final checks

- [ ] One at a time: `cargo fmt --check`, `cargo clippy -j 4 --all-targets -- -D warnings`, `cargo test -j 4`, `cargo build -j 4 --release`.
- [ ] No writes or network: `grep -rnE 'fs::write|File::create|OpenOptions|create_dir|remove_(file|dir)|TcpStream|UdpSocket' src` finds nothing outside tests.
- [ ] Measure and report, with no invented targets: release binary size; start-up time and peak memory with the sample (`/proc/<pid>/status`, `VmHWM`); CPU time over 10 idle seconds.
- [ ] Whole-branch review, fix what it finds, then write `IMPLEMENTATION_REPORT.md` and commit.

## Verification

The user runs `./target/release/scrollback --demo`, then their own export. Then they change the wallpaper: the colours should follow within about a second without a restart. After quitting, `git status` is clean and no `mpv` process remains.

## Not in this version

Saving or passwords, search, mouse, media viewing, highlights, other designs, a Windows build, the web version.

---

## Appendix A: Run prompt

```
Build the Scrollback "Drill" prototype by executing /home/arya/Projects/scrollback/plan.md, Tasks 1-8, in order.

Read first
- plan.md in full. "Global Constraints" binds every command you and every subagent run.
- The design: function 'Drill' in /home/arya/Pictures/Temp/scrollback/consoles.html (search for ['Drill'). Read that function only; the file embeds large fonts.

Skills
- superpowers:subagent-driven-development drives the run. Keep its ledger. Work on branch drill-prototype in the project folder instead of a worktree.
- superpowers:test-driven-development in every implementer.
- superpowers:systematic-debugging for any failure not explained on first read.
- superpowers:verification-before-completion before any task is called done.
- Skip web design skills: this is a terminal app.

Subagents
- One fresh implementer per task, one at a time. Give it only its task, Global Constraints and the Interfaces it consumes.
- One fresh read-only reviewer per task: plan compliance, then code quality. Fix and re-review before moving on.
- Cheapest capable model for Tasks 1-4, standard for 5-7, most capable for the final review.

Scope
- In: the files in plan.md's "Files" table and IMPLEMENTATION_REPORT.md.
- Out: Ieda.md, the existing HTML files, everything in "Not in this version", and every path outside the project.

STOP and ask before: a dependency not in the plan, a write outside the project, deleting anything you did not create, or anything needing sudo. Broken mpv is known: do not repair it.
Settle other ambiguities yourself, preferring the simpler choice, and record them in the ledger.
Never claim a result you did not observe.

Acceptance
- scrollback --demo and a made-up .zip and .txt export open in the Drill view with every key in Task 5 working.
- Colours come from ~/.local/state/caelestia/scheme.json and change while running; with the file missing the app still runs.
- Bad, empty or oversized files give a clear message, and the terminal is usable after quit, error or panic.
- With mpv broken or absent the app runs and says songs can't play.
- Task 8's checks pass; nothing outside the project changed except Cargo's cache; Ieda.md and the HTML files are untouched.

When done, write IMPLEMENTATION_REPORT.md (≤40 lines): Changed (file: what, why) · Decisions · Tests (ran, result, measurements) · Unresolved (or "none").
```

## Appendix B: Loop prompt

Open Claude Code in `/home/arya/Projects/scrollback` and paste this as one message. It continues after interruptions and stops by itself.

```
/loop Finish the Scrollback Drill prototype. Each time you wake:

1. Recover: read plan.md (Global Constraints and Appendix A), the subagent-driven-development ledger, `git log --oneline -15` and `git status --short`. Trust them over memory. Never redo a task the ledger marks complete.
2. Check the PC: `df -h .`, `free -h`, `du -sh target`. Under 10 GB of disk free: stop the loop and tell me. Under 1 GB of memory available: build nothing now, wake again in 20 minutes. target over 1.5 GB: cargo clean.
3. If a subagent is still working, don't start another; wait for it.
4. Otherwise follow Appendix A from the first unfinished task, using its subagents and skills. Continue through as many tasks as you can.
5. A task counts as done only when its tests were seen passing, its review is clean, it is committed, and the ledger says so.

Wake again only if work remains; use a 20 to 30 minute fallback while a subagent runs.

End the loop (ScheduleWakeup with stop: true) when:
- all 8 tasks are done and IMPLEMENTATION_REPORT.md is committed; or
- something on Appendix A's STOP list comes up: ask me; or
- the same task fails review 3 times, or 2 wake-ups in a row make no progress: tell me what is blocking.

Before ending, confirm no process you started is still running. Finish with: what works, what was not checked, and the command to try it.
```
