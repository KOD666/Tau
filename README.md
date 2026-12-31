# tau

A fast, private, offline terminal app to travel back through your exported WhatsApp chats, year by year, month by month, and day by day. It lays out conversations like a real chat with a clock that follows the message you are reading, live desktop theming, optional per-year songs, and zero cloud dependencies.

Everything stays in memory. Your chat contents and media are never saved, uploaded, or written to disk.

![tau reading view showing the built-in Project Panic demo with clock, timeline slider, stats, and Momo pet companion](assets/reading.jpg)

## Highlights

- **100% Offline & Private:** Parses `.zip`, `.txt`, `.md`, and `.pdf` WhatsApp exports directly in memory with no network access, no temp files, and no disk extraction.
- **Built for Large Archives:** Indexes attachments straight from `.zip` files without unpacking or reading media bytes at load, so multi-GB exports open quickly.
- **Rich Reading Views:** Jump between days, heat walls, Versus comparisons, yearly Wrapped cards, printable friendship receipts, Chat DNA strands, a Mixtape cassette view, and a grouped media wall.
- **Inline Media & Audio:** Renders photos, video posters, and stickers inline in image-capable terminals, and plays voice notes/videos through `mpv` with live waveform bars.
- **Ambient Personality:** Includes a reactive pixel-art pet companion, a falling-word Dream Mode screensaver, live Caelestia dynamic theming, and six chat transitions.
- **Memory-Safe Rust:** Built in Rust (edition 2024) with `#![forbid(unsafe_code)]`.

## Walkthrough

### 1. Welcome & Import

![tau welcome and import screen with pixel-art tau logo, drag-and-drop zone, path field, and recent chats](assets/welcome.jpg)

Launch `tau` without arguments to open the import screen. From here you can:

- Drag and drop a `.zip`, `.txt`, `.md`, or `.pdf` export directly onto the terminal window.
- Click the drop box or press `Ctrl-o` to open your system file explorer.
- Type a file path into the `Path` field and press `Enter`.
- Press `Tab` to reopen a recently visited chat (`↑` / `↓` to select). If no recent chats exist, `Tab` opens the built-in demo (`Ctrl-d` otherwise).

On first launch without files or `--demo`, a short "One full turn" intro sweeps a braille dial into the `τ` logo, then circles it with a subtle highlight while waiting (pausing after 60 seconds idle). When opening a chat, the logo unfolds into a loading dial displaying the chat's years and message total while parsing in the background. Any key, paste, or click skips ahead immediately.

### 2. Set the Sides ("Who Is Who")

![tau who-is-who setup screen assigning receiver on the left and sender on the right with a live message preview](assets/sides.jpg)

Before entering the conversation, `tau` lets you decide how messages are laid out using a live preview of the chat:

- The **Receiver** column stays aligned on the left; the **Sender** column stays aligned on the right.
- Press `←` / `→` to switch between columns, `↑` / `↓` to swap sides (or pick the sender in a group chat), and type to rename either participant for display.
- The subtitle shows the total message count and overall date span (`Jul 2022 to Mar 2026`, for example) so you can verify the archive loaded as expected.
- Press `Enter` to widen directly into the reading view, or `Esc` to go back.

### 3. Reading View

![tau main reading view showing the Project Panic demo archive, header breadcrumb, digital clock, 0 to 24 timeline scrubber, stats, Momo pet, and message stream](assets/reading.jpg)

The reading view (shown above with the built-in **Project Panic** demo) brings three things together on one screen:

- **Top bar & breadcrumb:** Displays the `τ` mark, archive title, issue/year indicator (`NO. 114 · 2026`), and navigation path (`Project Panic › 2026 › Apr › Fri 24`) alongside message counts for the day and year.
- **Left sidebar:**
  - A large segmented digital clock (`09:31`) that rolls to the timestamp of the message you are currently reading, with the active date and message count beneath it.
  - A `0` to `24` hour timeline slider showing where you sit in the day.
  - **All Time** and current-year message and character totals.
  - Your chat's pixel-art **pet companion** (`Momo` in the demo), reacting to funny moments, slang, late-night texts, and long silences. Its three hearts reflect how much you laughed that year relative to your peak year.
- **Message stream:** Incoming messages sit on the left and outgoing messages sit on the right with vertical accent bars, sender names, timestamps, and placeholders (or inline previews) for omitted/included media.
- **Footer:** Context-sensitive mode badge (`READ`), core shortcuts (`↔ nav`, `↵ open`, `a media`, `i details`, `: cmd`, `q quit`), and scroll position (`FRI 24 · 100%`).

Six motions animate navigation (any key ends a transition immediately, rapid held keys skip animations, and resizing cancels them):

- **Days slide past:** Moving to another day slides old rows out and new rows in, staggered by row (mirrored when stepping backward).
- **The long silence:** Moving forward across a gap of 3 or more days flattens a heartbeat line and counts the silent days while the clock blanks and the pet turns into a ghost.
- **Time jump:** Jumping more than 31 days spins a braille dial through passing months and years while the clock spins to the target time.
- **New year:** Opening a year's first message day sets off fireworks on blank cells with large year digits and `"here we go again"` (omitted on the chat's first year).
- **Deleted messages burn:** When a deleted-message notice reaches the clock, it drifts upward as embers once per day visit and stays `⊘ gone` until you leave the day (display only; stats and row counts are unchanged).
- **Voice notes speak:** While playing via `mpv` (Unix unnamed IPC), the label line swaps in place for a pause mark, up to 30 waveform bars (`ffmpeg` peaks, or even bars without `ffmpeg`) colored up to the playhead, and elapsed time. `Esc` or track end restores the label.

### 4. Dream Mode

![tau dream mode screensaver with vertical falling words from the chat and the centered tau is dreaming overlay](assets/dream.jpg)

After three minutes without a keypress (or anytime you press `z`), `tau` enters **Dream Mode**. Your most frequently used words drift down the screen in vertical streams behind a minimal `tau is dreaming / any key wakes it` notice. Press any key to return right where you left off. Dream Mode holds still after ten minutes to save battery and never activates while Mixtape playback is running.

## Install

Requires a recent [Rust](https://rustup.rs/) toolchain (edition 2024).

### One command

```sh
cargo install --git https://github.com/KOD666/Tau --locked
```

> Make sure `~/.cargo/bin` is in your `PATH`, then run `tau`.

### From a local clone

```sh
git clone https://github.com/KOD666/Tau
cd Tau
./build.sh install
```

Or use the build helper script without installing globally:

```sh
./build.sh          # builds target/release/tau (~5.4 MB, stripped)
./build.sh local    # builds, then symlinks ~/.local/bin/tau to this build
./build.sh check    # runs rustfmt --check, clippy (-D warnings), and unit tests
./build.sh clean    # removes target/
```

### Optional dependencies

- **`pdftotext`** (part of [poppler](https://poppler.freedesktop.org/)): required only to open chats exported as `.pdf`.
- **`mpv`** (Unix only): required for `--songs DIR` and to play videos or voice notes from the chat or media wall (`Enter`). Without it, `tau` still runs and notes that playback requires `mpv`.
- **`ffmpeg`**: extracts a poster frame from stored video entries and folder videos, plus voice-note waveform peaks (mono 8 kHz s16le piped in memory, with no temp files). Without it, videos render a `▶ Video` card and playing voice notes show even bars.
- **Image-capable terminal** (such as `foot` with sixel, `kitty`, or iTerm2): renders photos, video posters, and stickers inline and in the media wall. Otherwise (or when piped), `tau` shows text placeholders.
- **Truecolor terminal** (`COLORTERM=truecolor` or `24bit`): enables live Caelestia dynamic theming and the time-of-day `sky` background. Otherwise, `tau` falls back to standard 16-color terminal colors.

### Uninstall

The Cargo package name in `Cargo.toml` is `scrollback` (which installs the `tau` binary):

```sh
cargo uninstall scrollback
```

## Exporting from WhatsApp

Export with **Include media** to view photos, video posters, stickers, voice messages, and files, or choose **Without media** for text only. `tau` indexes attachments directly from the `.zip` without unpacking or reading media bytes at load.

- **Android:** Open the chat > menu (`⋮`) > **More** > **Export chat** > **Include media** (or **Without media**), then save the `.zip` file.
- **iPhone:** Open the chat > tap the contact or group name at the top > **Export Chat** > **Include Media** (or **Without Media**), then save the `.zip` file.

> Note: WhatsApp may include only the most recent messages when you export with **Include media**. Stickers may also be omitted from exports.

## Usage

Chats can be `.zip`, `.txt`, `.md`, or `.pdf`, as long as each message starts with a date and time in WhatsApp's style (for example, `18/07/2022, 17:16 - Name: message`).

```sh
# Start on the welcome and drop screen
tau

# Explore the built-in sample chats
tau --demo

# Open one or more exports directly
tau path/to/chat1.zip path/to/chat2.txt

# Override ambiguous date order (dmy, mdy, or ymd; case-insensitive)
tau chat.zip --dates mdy

# Print message totals, longest chat, longest streak, laughs, and slang, then exit
tau chat.zip --stats

# Print a plain-text friendship receipt (great for piping to clipboard)
tau chat.zip --receipt | wl-copy

# Follow a Caelestia scheme.json theme file (truecolor terminals)
tau chat.zip --theme /path/to/scheme.json

# Play a song for each year (files named 2022.mp3, 2026.wav, etc.)
tau chat.zip --songs ~/Music
```

### CLI Flags

| Flag | Description |
| --- | --- |
| `--demo` | Open built-in sample chats (cannot be combined with file arguments) |
| `--stats` | Print message totals, longest chat, and longest daily streak (overall and per year), plus laughs and slang, then exit; requires a file or `--demo`, and can be piped |
| `--receipt` | Print the friendship as a plain-text shop receipt, then exit |
| `--bg clear\|stars\|doodles\|sky` | Starting background. All except `sky` keep the terminal transparent; `sky` follows the active message's time of day and requires truecolor |
| `--songs DIR` | Directory of per-year songs named `<year>.<mp3\|m4a\|ogg\|opus\|flac\|wav>`; toggle playback with `Space` (uses an unnamed IPC pair with `mpv`, no socket file on disk) |
| `--dates dmy\|mdy\|ymd` | Override date order when dates are ambiguous; if guessed, the footer notes `dates read as <order>, change with --dates` until you press a key |
| `--theme FILE` | Path to a Caelestia `scheme.json` file (defaults to `$XDG_STATE_HOME/caelestia/scheme.json` or `~/.local/state/caelestia/scheme.json`) |
| `-h`, `--help` | Print usage and exit |
| `-V`, `--version` | Print version and exit |

Files passed on the command line are loaded before entering the alternate screen. If one file fails to load, its path and reason are printed to `stderr` and the remaining files still open. `tau` exits with code `1` only when no files load or arguments are invalid.

## Keyboard Shortcuts

| Key | Action |
| --- | --- |
| `←` / `→` or `f` / `j` | Move between chat, year, month, day, and messages |
| `↑` / `↓` or `k` / `d` | Choose from the open list, or scroll messages |
| `PgUp` / `PgDn` | Scroll by a page |
| `Enter` / `Esc` | Close the open list; while reading, `Enter` opens the nearest media on screen (image full window, video/voice in `mpv`), and `Esc` closes the image or stops media audio |
| `a` | Media wall: photos, videos, stickers, voice notes, and files grouped by month (`←→↑↓` choose, `PgUp`/`PgDn` month, `t` filter, `Enter` open, `g` go to message, `Esc` close) |
| `o` | Open another chat (or drop it directly on the window) |
| `s` | Set the receiver and the sender |
| `i` | Toggle full stats, participant breakdown, and "this day in earlier years" in the side panel (`↑↓` scroll) |
| `Ctrl-o` | Browse for a file on the welcome screen |
| `:` or `Ctrl-p` | Command list in the side panel: type to filter, `Enter` runs, `Tab` completes (includes `media`) |
| `c` | Heat wall: every day of every year, `Enter` opens the day |
| `v` | Versus: two people compared across seven rounds (`y` filters to the current year) |
| `w` | Wrapped: the year as cards (`←→` cards, `↑↓` years) |
| `r` | Friendship receipt (`←→` toggles whole chat or one year) |
| `x` | Chat DNA: a strand per person and a rung per week (`Enter` opens the week) |
| `m` | Mixtape: the year's song on a cassette (`Space` plays, `←→` changes the year) |
| `z` | Dream mode: most used words drift down the screen until you press a key |
| `b` | Cycle background |
| `p` | Show or hide the pet companion |
| `n` / `N` | Jump to the next or previous funny moment |
| `e` | List funny moments (`Enter` jumps there, `Tab` changes sort order, `y` filters to the current year) |
| `g` | Jump to the busiest day of the current year |
| `Space` | Toggle song playback |
| `q` / `Esc` / `Ctrl-c` | Quit |

## Stats & Definitions

The panel below the clock displays messages and characters for both the full archive and the active year. Short windows display fewer stats and narrow windows hide them. Press `i` for the scrollable full breakdown, or use the command list (`:`) to inspect `laughs`, `slang`, `longest chat`, and `longest streak`.

- **Characters:** Characters typed in message text. Attachments count as messages but add zero characters.
- **Longest chat:** The longest stretch without a silence longer than 30 minutes. Attributed to the year it started in.
- **Longest streak:** The most consecutive days with messages. Yearly streaks stop at new year; the all-time streak spans across years.
- **Laughs:** Counts `😂` and `🤣`. Laughing messages close together (at most one message and 5 minutes apart) form a single moment: 2 to 6 emojis is *decent funny*, 7 or more is *funny*.
- **Reply speed:** Average wait before replying to someone else, excluding waits over 6 hours.
- **After midnight:** Messages sent between `00:00` and `04:59`.
- **Receipt phrases:** `PHRASES` in `src/fun.rs` counts how many messages contain each phrase, rather than total occurrences.
- **Slang:** Counts a fixed word list (`WORDS` in `src/fun.rs`), whole words only, case-insensitive, including stretched spellings like `bccc`.

Scrolling past the end of a day continues seamlessly into the next day with messages. Minimum terminal size is `80 x 20`; the clock card collapses to a single line in short, narrow windows.

## Architecture

`tau` is organized into focused Rust modules under `src/` with `#![forbid(unsafe_code)]`:

| Area | Modules | Responsibility |
| --- | --- | --- |
| Entry & state | `main.rs`, `lib.rs`, `app.rs`, `command.rs`, `model.rs` | CLI parsing, event loop, navigation state, command palette, core types |
| Import & parsing | `import.rs`, `parse.rs`, `picker.rs`, `sample.rs` | `.zip`/`.txt`/`.md`/`.pdf` loading, date-order detection, file picker, built-in demos |
| UI & rendering | `ui.rs`, `views.rs`, `onboard.rs`, `backdrop.rs`, `theme.rs` | Reading layout, Wrapped/Heat/Versus screens, drop screen, backgrounds, Caelestia theming |
| Motion & ambience | `dial.rs`, `motion.rs`, `dream.rs`, `pet.rs`, `tape.rs` | Intro/loading dial, six chat transitions, Dream Mode, pet companion, Mixtape cassette |
| Media & audio | `media.rs`, `song.rs` | Zero-extraction media index, inline images, bounded LRU cache, `mpv` IPC & `ffmpeg` waveforms |
| Analytics & fun | `stats.rs`, `fun.rs`, `dna.rs`, `receipt.rs` | Streaks, longest chat, laughs, slang, Chat DNA, friendship receipts |

## Privacy Guarantees

What `tau` never does:

- Never modifies your export files or uploads data anywhere.
- Never stores chat contents or media on disk (only the paths and display names of up to 10 recently opened exports are saved in `$XDG_STATE_HOME/tau/recent.json` or `~/.local/state/tau/recent.json` so `Tab` can reopen them).
- Never makes network requests or contacts any server.
- Never creates temporary files or Unix sockets on disk.
- Never logs chat contents.
- Never unpacks media entries to disk. Media bytes are read from the archive only for in-memory display.

Hard media safeguards enforced in `src/media.rs`:

- **64 MiB** max read per image entry (counted on actual bytes read)
- **8192 px** max image dimension and **64 MiB** decoder allocation limit
- **128 MiB** in-memory LRU image cache

## Known Limits

- **WhatsApp export caps:** WhatsApp limits how many messages are included in an export, so older history may be missing. Exports made with **Include media** may contain only the latest messages.
- **Media playback & posters:** Video and voice-note playback require `mpv` on Unix. Video poster frames require `ffmpeg` and either uncompressed (stored) `.zip` entries or sibling folder files.
- **Folder attachments:** For `.txt` and `.md` exports, `tau` only resolves attachments by base filename in the same folder and never follows paths written inside chat text.
- **System notices containing `: `:** WhatsApp system notices that contain `: ` can match the `Sender: message` pattern and be parsed as regular messages.
- **Per-year song playback:** `--songs` requires `mpv` on Unix; on other platforms the song line reports `songs aren't supported yet`.
- **Terminal color support:** Live Caelestia theming and the `sky` background require a truecolor terminal (`COLORTERM=truecolor` or `24bit`); otherwise `tau` falls back to 16 terminal colors.

## Contributing

Contributions are welcome. Before opening a pull request, run the full check suite:

```sh
./build.sh check
```

This runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`.
