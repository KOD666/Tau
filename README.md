# tau

A fast, private, offline terminal app to travel back through your exported WhatsApp chats — year by year, month by month, day by day — with live desktop theming and optional per-year songs.

Everything stays in memory. Nothing is saved, uploaded, or written to disk.

## Install

Requires a recent [Rust](https://rustup.rs/) toolchain (edition 2024).

### One command

```sh
cargo install --git https://github.com/KOD666/tau --locked
```

> Make sure `~/.cargo/bin` is in your `PATH`, then run `tau --demo`.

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
- **`mpv`** (Unix only) — needed if you pass `--songs DIR` to play a song for each year. Without it, `tau` still runs and displays `songs need a working mpv`.
- **Truecolor terminal** (`COLORTERM=truecolor` or `24bit`) — enables live Caelestia dynamic theming. Otherwise `tau` uses standard 16-color terminal colors.

### Uninstall

```sh
cargo uninstall tau
```

## Exporting from WhatsApp

Export **without media** (`tau` only reads the chat text, even inside `.zip` archives).

- **Android:** Open the chat → menu (`⋮`) → **More** → **Export chat** → **Without media**. Save the `.zip` or `.txt` file.
- **iPhone:** Open the chat → tap the contact or group name at the top → **Export Chat** → **Without Media**. Save the `.zip` file (or extract `_chat.txt`).

## Usage

```sh
# Explore built-in sample chats
tau --demo

# Open one or more exported .zip or .txt files
tau path/to/chat1.zip path/to/chat2.txt

# Override ambiguous date order (dmy, mdy, or ymd; case-insensitive)
tau chat.zip --dates mdy

# Follow a Caelestia scheme.json theme file (truecolor terminals)
tau chat.zip --theme /path/to/scheme.json

# Play a song for each year (files named 2022.mp3, 2026.wav, etc.)
tau chat.zip --songs ~/Music
```

### Flags

- `--demo` — open built-in sample chats (cannot be combined with file arguments)
- `--songs DIR` — directory of per-year songs named `<year>.<mp3|m4a|ogg|opus|flac|wav>`; toggle playback with `Space` (uses an unnamed IPC pair with `mpv`, no socket file on disk)
- `--dates dmy|mdy|ymd` — override date order when dates are ambiguous; if guessed, the footer notes `dates read as <order>, change with --dates` until you press a key
- `--theme FILE` — path to a Caelestia `scheme.json` file (defaults to `$XDG_STATE_HOME/caelestia/scheme.json` or `~/.local/state/caelestia/scheme.json`)
- `-h`, `--help` — print usage and exit (also shown when run with no arguments)
- `-V`, `--version` — print version and exit

Files are loaded before the terminal enters the alternate screen. If one file fails to load, its path and reason are printed to stderr and the remaining files still open; exit code `1` is returned only when no files load (or on invalid arguments).

## Keys

| Key | Action |
| --- | --- |
| `←` / `→` or `h` / `l` | Switch column (`chats`, `years`, `months`, `days`, `preview`) |
| `↑` / `↓` or `k` / `j` | Move selection or scroll the message preview |
| `PgUp` / `PgDn` | Scroll the message preview by a page |
| `g` | Jump to the busiest day of the current year |
| `Space` | Toggle song playback |
| `q` / `Esc` / `Ctrl-c` | Quit |

The window needs to be at least `80 × 20`. At widths `80–119`, `tau` shows a focused view; heights below `32` drop `on this day` and below `26` drop `who talked`.

## What tau never does

- Never writes to your export files, home directory, or disk
- Never makes network requests or contacts any server
- Never creates temporary files or sockets on disk
- Never logs chat contents anywhere
- Never unpacks media entries from `.zip` archives

## Known limits

- **WhatsApp trims long exports:** WhatsApp limits how many messages are included in an export, so very old history may be omitted.
- **System notices containing `: `:** WhatsApp system notices containing `: ` can look like a regular `Sender: message` line and may be parsed as a message.
- **Song playback (`mpv`):** `--songs` requires a working `mpv` binary on Unix (elsewhere the song line reports `songs aren't supported yet`).
- **Display-only terminal colors:** Live Caelestia theming requires a truecolor terminal (`COLORTERM=truecolor` or `24bit`); otherwise `tau` falls back to 16-color terminal colors.
