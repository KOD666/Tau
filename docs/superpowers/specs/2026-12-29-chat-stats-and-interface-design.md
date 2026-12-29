# Chat stats and a cleaner interface

Status: approved 2026-12-29, with the file window added

## Intent

Show the numbers behind a chat (how much was said, and the longest unbroken
stretches) and make the intro and reading screens look clean and professional.

## Goals

- Total messages and characters, for all years and for the selected year.
- Longest sitting and longest daily streak, with dates, per year and overall.
- `--stats` on the command line for messages, sittings and streaks.
- Clicking the drop area (or `Ctrl-o`) opens the system's file window. This uses the
  `rfd` crate, the one new dependency.
- A slimmer top bar, a stats panel under the clock, and a centered intro.

## Non-goals

- No files written and no network use.
- No change to parsing, songs, theme loading or existing keys.
- No character counts in `--stats`.

## Approaches

| Choice | Considered | Picked |
| --- | --- | --- |
| Top bar | single line with totals; year tabs; slim bar with side panel | Side panel: most detail, messages keep their height |
| Intro | centered; split with export steps | Centered: calmer |
| Longest chat | one sitting; daily streak | Both |

## Reading screen

```
╭──────────────────────────────────────────────────────────────────────────╮
│ tau   Jeet › 2024 › Mar › Sun 10                                         │
├──────────────────────────────────────────────────────────────────────────┤
│      ╺┓ ╻ ╻   ┏━┓ ┏━┓          Jeet  21:04                               │
│       ┃ ┗━┫ : ┏━┛ ┣━┫          are you up                                │
│       ╹   ╹   ┗━╸ ┗━┛                                                    │
│       Sun 10 Mar 2024                              You  21:05            │
│        412 messages                             always, what's up        │
│                                                                          │
│   ALL TIME                                                               │
│   Messages       48.2K                                                   │
│   Characters      1.9M                                                   │
│                                                                          │
│   2024                                                                   │
│   Messages       12.4K                                                   │
│   Characters      510K                                                   │
│                                                                          │
│   LONGEST CHAT IN 2024                                                   │
│   6h 12m                                                                 │
│   10 Mar, 21:04 to 03:16                                                 │
│                                                                          │
│   LONGEST STREAK IN 2024                                                 │
│   83 days                                                                │
│   12 Jan to 3 Apr                                                        │
├──────────────────────────────────────────────────────────────────────────┤
│ ←→ move   ↑↓ scroll   i details   o open   s sides   q quit              │
╰──────────────────────────────────────────────────────────────────────────╯
```

- The top bar is a breadcrumb. The focused part is highlighted and still opens
  its list. The "read-only, offline" label goes; a playing song keeps that spot.
- The panel follows the selected chat and year.
- Short windows drop whole sections from the bottom of the panel. Narrow windows
  keep today's compact clock and have no panel.
- `i` opens details in every window size: all the stats, with overall records
  beside the year's, plus today's "who talked" and "on this day".
- The footer shows the six main keys. The others still work and stay in `--help`.
- Section headings are muted and values are bright; accent color is kept for the
  clock and the focused item.

## Intro screen

```
                        ╺┳╸ ┏━┓ ╻ ╻
                         ┃  ┣━┫ ┃ ┃
                         ╹  ╹ ╹ ┗━┛
                 Your chats, year by year. Offline.

        ╭──────────────────────────────────────────────────╮
        │          Drop your exported chat here            │
        │               or click to browse                 │
        │               zip  txt  md  pdf                  │
        ╰──────────────────────────────────────────────────╯
          Path  ~/Downloads/chat.zip█

       enter open    ctrl-o browse    tab demo    esc leave
```

The "who is who" screen gets the same spacing and heading style; it works as before.

## Rules for the numbers

- **Short numbers:** below 1,000 as is; then `1.2K`, `48.2K`, `510K`, `3.4M`. One
  decimal below 100 of a unit, none above, and no trailing `.0`. Values that
  would round to `1000K` become `1M`.
- **Characters:** Unicode characters in text messages, including spaces.
  Attachments count as messages but add no characters.
- **Sitting:** messages from anyone with gaps of 30 minutes or less. Longest means
  most time from first to last message; ties go to more messages, then the earlier
  one. It belongs to the year it starts in. A lone message is not a sitting.
- **Streak:** consecutive calendar days with a message. A year's streak counts only
  days in that year; the overall streak may cross years. Ties go to the earlier one.
- With nothing to show, the panel and `--stats` print `none`.

## Command line

`tau chat.zip --stats` prints and exits. It needs no terminal, so it can be piped,
and it accepts several files, `--dates` and `--demo`. Without a file or `--demo`
it is an error.

```
Jeet
            Messages   Longest chat                         Longest streak
All years      48.2K   6h 12m  10 Mar 2024, 21:04 to 03:16  91 days  1 Dec 2023 to 29 Feb 2024
2024           12.4K   6h 12m  10 Mar 2024, 21:04 to 03:16  60 days  1 Jan to 29 Feb 2024
2023           18.9K   4h 40m  2 Aug 2023, 22:10 to 02:50   41 days  3 May to 12 Jun 2023
```

## Left to the builder

- Stats are computed once when a chat loads, so scrolling stays fast.
- Exact panel width and the window size at which it appears.
- Tests cover number formatting, year boundaries, the 30-minute edge, ties, empty
  chats, `--stats` output, and drawing at small and large window sizes.
- README and `--help` are updated to match.
