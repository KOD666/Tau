# scrollback

A read-only, offline terminal browser for exported WhatsApp chats. Drill from chat to year, month, and day to read old conversations alongside daily activity bars, participant shares, and "on this day" snippets.

## Exporting from WhatsApp

Export **without media** (scrollback only reads the chat text, even inside `.zip` archives).

- **Android:** Open the chat → menu (`⋮`) → **More** → **Export chat** → **Without media**. Save or copy the resulting `.zip` or `.txt` file.
- **iPhone:** Open the chat → tap the contact or group name at the top → **Export Chat** → **Without Media**. Save the `.zip` file (or extract `_chat.txt`).

## Running

```sh
# Explore built-in sample chats
scrollback --demo

# Open one or more exported .txt or .zip files
scrollback path/to/chat1.zip path/to/chat2.txt

# Specify ambiguous date order (dmy, mdy, or ymd; case-insensitive)
scrollback chat.zip --dates mdy

# Follow a Caelestia scheme.json theme file (truecolor terminals)
scrollback chat.zip --theme /path/to/scheme.json

# Pass a directory of songs
scrollback chat.zip --songs ~/Music
```

Flags:

- `--demo` — open built-in sample chats (cannot be combined with file arguments)
- `--songs DIR` — directory of per-year songs named `<year>.<mp3|m4a|ogg|opus|flac|wav>`; toggle playback with `Space` (requires a working `mpv` on Unix; communicates over an unnamed IPC pair with no socket file on disk)
- `--dates dmy|mdy|ymd` — override date order when dates are ambiguous; if guessed, the footer notes `dates read as <order>, change with --dates` until you press a key
- `--theme FILE` — path to a Caelestia `scheme.json` file (defaults to `$XDG_STATE_HOME/caelestia/scheme.json` or `~/.local/state/caelestia/scheme.json` when `COLORTERM` is `truecolor` or `24bit`)
- `-h`, `--help` — print usage and exit (also shown when run with no arguments)
- `-V`, `--version` — print version and exit

Files are loaded before the terminal enters the alternate screen. If one file fails to load, its path and reason are printed to stderr and the remaining files still open; exit code `1` is returned only when no files load (or on invalid arguments).

## Keys

| Key | Action |
| --- | --- |
| `←` / `→` or `h` / `l` | Switch column (Chats, Years, Months, Days, Preview) |
| `↑` / `↓` or `k` / `j` | Move selection or scroll the message preview |
| `PgUp` / `PgDn` | Scroll the message preview by a page |
| `g` | Jump to the busiest day of the current year |
| `Space` | Toggle song playback |
| `q` / `Esc` / `Ctrl-c` | Quit |

The window needs to be at least `80 × 20`. At widths below `120`, scrollback shows a focused three-column view (or two columns when reading the preview).

## What scrollback never does

- Never writes to your export files, home directory, or disk
- Never makes network requests or contacts any server
- Never creates temporary files or sockets on disk
- Never logs chat contents anywhere
- Never unpacks media entries from `.zip` archives

## Known limits

- **WhatsApp trims long exports:** WhatsApp limits how many messages are included when exporting a chat (especially with media, though even without media very old history may be omitted).
- **System notices containing `: `:** WhatsApp system notices that contain `: ` can look identical to a regular `Sender: message` line and may be parsed as a message.
- **Song playback (`mpv`):** `--songs` depends on a working `mpv` binary on Unix (elsewhere the song line reports `songs aren't supported yet`). If `mpv` is missing or broken (for example missing `libsndio.so.9`), scrollback stays running and displays `songs need a working mpv`.
- **Display-only terminal colors:** Dynamic Caelestia theming requires a truecolor terminal (`COLORTERM=truecolor` or `24bit`); otherwise scrollback falls back to standard 16-color terminal colors.
