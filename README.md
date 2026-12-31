# tau

A fast, private, offline terminal app to travel back through your exported WhatsApp chats — year by year, month by month, day by day, laid out like a chat with a clock that follows the conversation — with live desktop theming and optional per-year songs.

Everything stays in memory. Nothing is saved, uploaded, or written to disk.

## Install

Requires a recent [Rust](https://rustup.rs/) toolchain (edition 2024).

### One command

```sh
cargo install --git https://github.com/KOD666/tau --locked
```

> Make sure `~/.cargo/bin` is in your `PATH`, then run `tau`.

### From a local clone

```sh
git clone https://github.com/KOD666/tau
cd tau
./build.sh install
```

Or build without installing:

```sh
./build.sh          # builds target/release/tau (~2.8 MB, stripped)
./build.sh local    # builds, then links `tau` to this folder's build
./build.sh check    # runs rustfmt check, clippy (-D warnings), and tests
./build.sh clean    # removes target/
```

### Optional dependencies

- **`pdftotext`** (part of [poppler](https://poppler.freedesktop.org/)) — needed only to open chats saved as PDF.
- **`mpv`** (Unix only) — needed for `--songs DIR` and to play videos or voice messages from the chat or media wall (`Enter`). Without it, `tau` still runs and notes that playback needs `mpv`.
- **`ffmpeg`** (optional) — used to pull a poster frame from stored video entries and folder videos, and to extract voice-note waveform peaks (mono 8 kHz s16le piped in memory, no temp files). Without it, videos show a `▶ Video` card and playing voice notes show even bars.
- **Image-capable terminal** (e.g. `foot` with sixel, kitty, iTerm2) — shows photos, video posters and stickers inline and in the media wall. Otherwise (or when piped), `tau` shows text placeholders.
- **Truecolor terminal** (`COLORTERM=truecolor` or `24bit`) — enables live Caelestia dynamic theming. Otherwise `tau` uses standard 16-color terminal colors.

### Uninstall

```sh
cargo uninstall tau
```

## Exporting from WhatsApp

Export **Include media** to see photos, video posters, stickers, voice messages and files — or **Without media** for text only. `tau` indexes attachments straight from the `.zip` without unpacking or reading media bytes at load, so multi-GB zips open fast.

- **Android:** Open the chat → menu (`⋮`) → **More** → **Export chat** → **Include media** (or **Without media**). Save the `.zip` file.
- **iPhone:** Open the chat → tap the contact or group name at the top → **Export Chat** → **Include Media** (or **Without Media**). Save the `.zip` file.

> Note: WhatsApp may include only the latest messages when you choose **Include media**. Stickers may also be omitted from exports.

## Usage

Run `tau` on its own and it walks you through:

1. **Drop your chat** onto the window, click the box (or press `Ctrl-o`) to pick it in your file explorer, type its path and press `Enter`, or press `Tab` to reopen a recently opened chat (`↑↓` chooses). With no recent chats, `Tab` opens the demo (`Ctrl-d` otherwise). On first launch without files or `--demo`, a short "One full turn" intro sweeps a braille dial into the `τ` logo, then a subtle highlight circles the logo while waiting (pausing after 60 s idle). Dropping or opening a chat unfolds the logo into a loading dial with the chat's real years and message total while reading in the background, then widens into the next screen. Any key, paste, or click skips ahead immediately.
2. **Set the sides.** The receiver's messages stay on the left, the sender's on the right. `↑↓` swaps them (or picks the sender in a group), `←→` moves between the two names, and typing renames. Finishing a new chat widens the circle into the conversation.
3. **Read.** The card shows the date and time of the message you're on, and rolls to the new time as you scroll. Six motions bring the chat to life (press any key to end a transition immediately; rapid held keys skip animations; resize cancels them):
   - **Days slide past** — moving to another day slides old rows out and new rows in, staggered by row (mirrored going back).
   - **The long silence** — moving forward across a gap of 3+ days flattens a heartbeat line and counts the silent days while the clock blanks and the pet turns into a ghost.
   - **Time jump** — jumping more than 31 days spins a braille dial through the passing months and years while the clock spins to the target time.
   - **New year** — opening a year's first message day sets off fireworks on blank cells with big year digits and `"here we go again"` (omitted on the chat's first year).
   - **Deleted messages burn** — when a deleted notice reaches the clock, it drifts up as embers once per day visit and stays `⊘ gone` until you leave the day (display only; stats and row counts are unchanged).
   - **Voice notes speak** — while playing via `mpv` (Unix unnamed IPC), the label line swaps in place for a pause mark, up to 30 waveform bars (`ffmpeg` peaks, or even bars without `ffmpeg`) colored up to the playhead, and elapsed time. `Esc` or end restores the label.

Chats can be `.zip`, `.txt`, `.md` or `.pdf`, as long as each message starts with a date and time in WhatsApp's style, such as `18/07/2022, 17:16 - Name: message`.

```sh
# Start on the drop screen
tau

# Explore built-in sample chats
tau --demo

# Open one or more exports directly
tau path/to/chat1.zip path/to/chat2.txt

# Override ambiguous date order (dmy, mdy, or ymd; case-insensitive)
tau chat.zip --dates mdy

# Print message totals, the longest chat and the longest streak, then exit
tau chat.zip --stats

# Follow a Caelestia scheme.json theme file (truecolor terminals)
tau chat.zip --theme /path/to/scheme.json

# Play a song for each year (files named 2022.mp3, 2026.wav, etc.)
tau chat.zip --songs ~/Music
```

### Flags

- `--demo` — open built-in sample chats (cannot be combined with file arguments)
- `--stats` — print message totals, the longest chat and the longest daily streak, overall and per year, plus laughs and slang, then exit; needs a file or `--demo`, and can be piped
- `--receipt` — print the friendship as a shop receipt in plain text, then exit, for example `tau chat.zip --receipt | wl-copy` to paste it into the chat
- `--bg clear|stars|doodles|sky` — background to start with. All but `sky` keep the terminal see-through; `sky` follows the time of the message you're on and needs truecolor
- `--songs DIR` — directory of per-year songs named `<year>.<mp3|m4a|ogg|opus|flac|wav>`; toggle playback with `Space` (uses an unnamed IPC pair with `mpv`, no socket file on disk)
- `--dates dmy|mdy|ymd` — override date order when dates are ambiguous; if guessed, the footer notes `dates read as <order>, change with --dates` until you press a key
- `--theme FILE` — path to a Caelestia `scheme.json` file (defaults to `$XDG_STATE_HOME/caelestia/scheme.json` or `~/.local/state/caelestia/scheme.json`)
- `-h`, `--help` — print usage and exit
- `-V`, `--version` — print version and exit

Files given on the command line are loaded before the terminal enters the alternate screen. If one file fails to load, its path and reason are printed to stderr and the remaining files still open; exit code `1` is returned only when no files load (or on invalid arguments).

## Keys

| Key | Action |
| --- | --- |
| `←` / `→` or `f` / `j` | Move between chat, year, month, day and messages |
| `↑` / `↓` or `k` / `d` | Choose from the open list, or scroll the messages |
| `PgUp` / `PgDn` | Scroll by a page |
| `Enter` / `Esc` | Close the open list; while reading, `Enter` opens the nearest media on screen (picture full window, video/voice in `mpv`), and `Esc` closes the picture or stops media audio |
| `a` | Media wall: photos, videos, stickers, voice and files grouped by month (`←→↑↓` choose, `PgUp`/`PgDn` month, `t` filter, `Enter` open, `g` go to message, `Esc` close) |
| `o` | Open another chat (or just drop it on the window) |
| `s` | Set the receiver and the sender |
| `i` | Show all the numbers, who talked, and this day in earlier years in the side panel (`↑↓` scroll) |
| `Ctrl-o` | Browse for a file, on the first screen |
| `:` or `Ctrl-p` | Command list at the side: type to filter, `Enter` runs, `Tab` fills in (includes `media`) |
| `c` | Heat wall: every day of every year, `Enter` reads the day |
| `v` | Versus: two people compared in seven rounds, `y` for this year only |
| `w` | Wrapped: the year as cards, `←→` cards, `↑↓` years |
| `r` | Friendship receipt: `←→` for the whole chat or one year |
| `x` | Chat DNA: a strand for each person and a rung for each week, `Enter` reads the week |
| `m` | Mixtape: the year's song on a cassette, `Space` plays it, `←→` changes the year |
| `z` | Dream mode: your most used words fall down the screen until you press a key |
| `b` | Next background |
| `p` | Show or hide the pet |
| `n` / `N` | Jump to the next or previous funny moment |
| `e` | List funny moments: `Enter` goes there, `Tab` changes the sorting, `y` keeps to this year |
| `g` | Jump to the busiest day of the current year |
| `Space` | Toggle song playback |
| `q` / `Esc` / `Ctrl-c` | Quit |

### The pet

Every chat has its own pet, picked from the chat's name. It reads along with you: it laughs near funny moments, gasps at slang, yawns at messages sent after midnight, and turns into a ghost around silences of three days or more. Its hearts show how much you laughed that year, compared with the year you laughed most.

### Dream mode

After three minutes without a key, the words you two use most start falling down the screen. Any key brings you back to where you were. It holds still after ten minutes to spare the battery, and never starts while the mixtape is playing.

### The numbers

The panel under the clock shows messages and characters for the whole chat and for the year you're in. Short windows show fewer of them and narrow ones none.

The rest opens from the command list (`:`) in the side panel, with the year you're in above all time: `laughs`, `slang`, `longest chat` and `longest streak`. `i` shows all the numbers at once (scrollable). `:` swaps back to the command list; `Esc` closes.

- **Characters** are those typed in messages. Attachments count as messages but add no characters.
- **Longest chat** is the longest stretch without a silence of more than 30 minutes. It belongs to the year it started in.
- **Longest streak** is the most days in a row with messages. A year's streak stops at new year; the all-time one doesn't.
- **Laughs** are 😂 and 🤣. Laughing messages close together (at most one message and 5 minutes apart) make one moment: 2 to 6 emojis is *decent funny*, 7 or more is *funny*.
- **Reply speed** is the average wait before answering someone else, leaving out waits over 6 hours.
- **After midnight** means from 00:00 to 04:59.
- **Receipt phrases** (`PHRASES` in `src/fun.rs`) count messages that have them, not every time they are said.
- **Slang** counts a fixed list of words (`WORDS` in `src/fun.rs`), whole words only, in any case. Stretched ones like `bccc` count too.

Scrolling past the end of a day carries on into the next day with messages. The window needs to be at least `80 × 20`; the clock card shrinks to one line in short, narrow windows.

## What tau never does

- Never writes to your export files or uploads anything
- Stores only the paths and names of recently opened exports in `$XDG_STATE_HOME/tau/recent.json` (max 10) so `Tab` can reopen them; never stores chat contents or media
- Never makes network requests or contacts any server
- Never creates temporary files or sockets on disk
- Never logs chat contents anywhere
- Never unpacks media entries to disk — media is read from the export only to show it, never written out
- Media limits: 64 MiB per image entry (counted on bytes actually read), decoder dimension/allocation limits, and a 128 MiB in-memory LRU cache

## Known limits

- **WhatsApp trims long exports:** WhatsApp limits how many messages are included in an export, so very old history may be omitted. When exporting with media, WhatsApp may include only the latest messages.
- **Media playback & posters:** Videos and voice messages need `mpv` (Unix only); video poster frames need `ffmpeg` and stored (uncompressed) zip entries or folder files.
- **Folder attachments:** For `.txt`/`.md` exports, `tau` only looks up attachments by base name in the same folder and never follows paths from chat text.
- **System notices containing `: `:** WhatsApp system notices containing `: ` can look like a regular `Sender: message` line and may be parsed as a message.
- **Song playback (`mpv`):** `--songs` requires a working `mpv` binary on Unix (elsewhere the song line reports `songs aren't supported yet`).
- **Display-only terminal colors:** Live Caelestia theming requires a truecolor terminal (`COLORTERM=truecolor` or `24bit`); otherwise `tau` falls back to 16-color terminal colors.
