//! Full-window screens over the chat.

use chrono::{Datelike, NaiveDate, TimeDelta};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::app::{display_text, wrap_text};
use crate::dna;
use crate::fun;
use crate::media::{self, MediaFilter, MediaItem};
use crate::model::Chat;
use crate::receipt;
use crate::stats::{Person, Totals, short_number};
use crate::tape;
use crate::theme::{Theme, blend};
use crate::ui::{
    SongView, month_short, person_color, render_line, scroll_window, truncate_ellipsis,
    weekday_short,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Heat {
        cursor: NaiveDate,
    },
    Versus {
        left: u16,
        right: u16,
        this_year: bool,
    },
    Wrapped {
        year: i32,
        card: usize,
    },
    Receipt {
        /// The whole chat when there is none.
        year: Option<i32>,
        /// First line shown, when it doesn't all fit.
        top: usize,
    },
    Dna {
        week: usize,
        sides: [u16; 2],
    },
    Tape,
    Media {
        filter: MediaFilter,
        selected: usize,
        cols: usize,
    },
}

/// What the screens are drawn from.
pub(crate) struct Scene<'a> {
    pub chat: &'a Chat,
    /// The year being read.
    pub year: i32,
    /// Seconds since the screen opened or changed.
    pub age: f32,
    pub theme: &'a Theme,
    /// None when tau was started without songs.
    pub song: Option<&'a SongView<'a>>,
}

/// What a key did in a view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Stay,
    /// The content changed, so its animation starts over.
    Replay,
    Close,
    Quit,
    Read(NaiveDate),
    /// Go this many years on or back.
    Year(isize),
    ToggleSong,
    /// Open media item at `chat.messages()[idx]`.
    OpenMedia(usize),
    /// Jump to exact message `chat.messages()[idx]` in the chat.
    JumpMsg(usize),
}

/// How long the opening animations take, in seconds.
pub(crate) const ANIMATION: f32 = 1.4;

/// Fast at first, then settling.
pub(crate) fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn year_span(chat: &Chat) -> Option<(i32, i32)> {
    let years = chat.years();
    Some((years.first()?.0, years.last()?.0))
}

impl View {
    /// The two who wrote most: the sender on the right, as in the chat.
    fn pair(chat: &Chat) -> Option<[u16; 2]> {
        let people = &chat.stats().all.people;
        let mut order: Vec<u16> = people.keys().copied().collect();
        order.sort_by_key(|i| std::cmp::Reverse(people[i].messages));
        let right = chat.me.filter(|me| order.contains(me));
        let right = right.or(order.get(1).copied())?;
        let left = order.into_iter().find(|&i| i != right)?;
        Some([left, right])
    }

    pub fn versus(chat: &Chat) -> Option<View> {
        Self::pair(chat).map(|[left, right]| View::Versus {
            left,
            right,
            this_year: false,
        })
    }

    /// Opens on the week of `date`.
    pub fn dna(chat: &Chat, date: NaiveDate) -> Option<View> {
        let week = dna::week_at(chat, date).min(dna::last_week(chat));
        Self::pair(chat).map(|sides| View::Dna { week, sides })
    }

    /// Whether it opens with an animation.
    pub fn animates(&self) -> bool {
        !matches!(
            self,
            View::Heat { .. } | View::Dna { .. } | View::Tape | View::Media { .. }
        )
    }

    /// Whether it keeps moving for as long as someone is there.
    pub fn turns(&self) -> bool {
        matches!(self, View::Dna { .. })
    }

    /// The key that opens this screen, and closes it again.
    pub fn letter(&self) -> char {
        match self {
            View::Heat { .. } => 'c',
            View::Versus { .. } => 'v',
            View::Wrapped { .. } => 'w',
            View::Receipt { .. } => 'r',
            View::Dna { .. } => 'x',
            View::Tape => 'm',
            View::Media { .. } => 'a',
        }
    }

    pub fn keys(&self) -> &'static [(&'static str, &'static str)] {
        match self {
            View::Media { .. } => &[
                ("←→↑↓", "choose"),
                ("enter", "open"),
                ("g", "go to message"),
                ("t", "type"),
                ("PgUp/PgDn", "month"),
                ("esc", "close"),
            ],
            View::Heat { .. } => &[
                ("←→", "week"),
                ("↑↓", "day"),
                ("PgUp/PgDn", "year"),
                ("enter", "read"),
                (":", "commands"),
                ("esc", "close"),
            ],
            View::Versus { .. } => &[
                ("y", "this year/all"),
                ("←→", "change person"),
                (":", "commands"),
                ("esc", "close"),
            ],
            View::Wrapped { .. } => &[
                ("←→", "cards"),
                ("↑↓", "year"),
                (":", "commands"),
                ("esc", "close"),
            ],
            View::Receipt { .. } => &[
                ("←→", "all/each year"),
                ("↑↓", "scroll"),
                (":", "commands"),
                ("esc", "close"),
            ],
            View::Tape => &[
                ("space", "play/pause"),
                ("←→", "year"),
                (":", "commands"),
                ("esc", "close"),
            ],
            View::Dna { .. } => &[
                ("←→", "week"),
                ("PgUp/PgDn", "half a year"),
                ("enter", "read"),
                (":", "commands"),
                ("esc", "close"),
            ],
        }
    }

    pub fn title(&self, year: i32) -> String {
        match self {
            View::Heat { .. } => "Heat wall".into(),
            View::Versus {
                this_year: true, ..
            } => format!("Versus {year}"),
            View::Versus { .. } => "Versus, all years".into(),
            View::Wrapped { year, .. } => format!("Wrapped {year}"),
            View::Receipt { year: None, .. } => "Receipt".into(),
            View::Dna { .. } => "Chat DNA".into(),
            View::Tape => format!("Mixtape {year}"),
            View::Media { .. } => "Media".into(),
            View::Receipt { year: Some(y), .. } => format!("Receipt {y}"),
        }
    }

    pub fn key(&mut self, code: KeyCode, chat: &Chat) -> Outcome {
        match code {
            KeyCode::Char('q') => return Outcome::Quit,
            KeyCode::Esc => return Outcome::Close,
            _ => {}
        }
        match self {
            View::Heat { cursor } => {
                let days = match code {
                    KeyCode::Enter => return Outcome::Read(*cursor),
                    KeyCode::Left | KeyCode::Char('f' | 'h') => -7,
                    KeyCode::Right | KeyCode::Char('j' | 'l') => 7,
                    KeyCode::Up | KeyCode::Char('k') => -1,
                    KeyCode::Down | KeyCode::Char('d') => 1,
                    KeyCode::PageUp => -364,
                    KeyCode::PageDown => 364,
                    _ => return Outcome::Stay,
                };
                let bounds = year_span(chat).and_then(|(first, last)| {
                    let start = NaiveDate::from_ymd_opt(first, 1, 1)?;
                    Some((start, NaiveDate::from_ymd_opt(last, 12, 31)?))
                });
                if let Some((start, end)) = bounds {
                    let moved = cursor.checked_add_signed(TimeDelta::days(days));
                    *cursor = moved.unwrap_or(*cursor).clamp(start, end);
                }
                Outcome::Stay
            }
            View::Versus {
                left,
                right,
                this_year,
            } => {
                let everyone: Vec<u16> = chat.stats().all.people.keys().copied().collect();
                let n = everyone.len();
                let step = match code {
                    KeyCode::Char('y') => {
                        *this_year = !*this_year;
                        return Outcome::Replay;
                    }
                    KeyCode::Left | KeyCode::Char('f' | 'h') => n - 1,
                    KeyCode::Right | KeyCode::Char('j' | 'l') => 1,
                    _ => return Outcome::Stay,
                };
                if n < 3 {
                    return Outcome::Stay;
                }
                // The right side stays put; the left goes round everyone else.
                let at = everyone.iter().position(|i| i == left).unwrap_or(0);
                *left = everyone[(at + step) % n];
                if left == right {
                    *left = everyone[(at + step * 2) % n];
                }
                Outcome::Replay
            }
            View::Wrapped { year, card } => {
                let last = cards(chat, *year).len().saturating_sub(1);
                let years: Vec<i32> = chat.years().into_iter().map(|(y, _)| y).collect();
                let at = years.iter().position(|y| y == year).unwrap_or(0);
                match code {
                    KeyCode::Right | KeyCode::Enter | KeyCode::Char(' ' | 'j' | 'l') => {
                        if *card >= last {
                            return Outcome::Stay;
                        }
                        *card += 1;
                    }
                    KeyCode::Left | KeyCode::Char('f' | 'h') if *card > 0 => *card -= 1,
                    KeyCode::Up | KeyCode::Char('k') if at > 0 => {
                        (*year, *card) = (years[at - 1], 0);
                    }
                    KeyCode::Down | KeyCode::Char('d') if at + 1 < years.len() => {
                        (*year, *card) = (years[at + 1], 0);
                    }
                    _ => return Outcome::Stay,
                }
                Outcome::Replay
            }
            View::Receipt { year, top } => {
                // The whole chat comes first, then every year.
                let years = chat.years().into_iter().map(|(y, _)| Some(y));
                let slips: Vec<Option<i32>> = std::iter::once(None).chain(years).collect();
                let at = slips.iter().position(|y| y == year).unwrap_or(0);
                match code {
                    KeyCode::Up | KeyCode::Char('k') => *top = top.saturating_sub(1),
                    // Kept in range when it is drawn.
                    KeyCode::Down | KeyCode::Char('d') => *top += 1,
                    KeyCode::Left | KeyCode::Char('f' | 'h') if at > 0 => {
                        (*year, *top) = (slips[at - 1], 0);
                        return Outcome::Replay;
                    }
                    KeyCode::Right | KeyCode::Char('j' | 'l') if at + 1 < slips.len() => {
                        (*year, *top) = (slips[at + 1], 0);
                        return Outcome::Replay;
                    }
                    _ => {}
                }
                Outcome::Stay
            }
            View::Tape => match code {
                KeyCode::Char(' ') | KeyCode::Enter => Outcome::ToggleSong,
                KeyCode::Left | KeyCode::Up | KeyCode::Char('f' | 'h' | 'k') => Outcome::Year(-1),
                KeyCode::Right | KeyCode::Down | KeyCode::Char('j' | 'l' | 'd') => Outcome::Year(1),
                _ => Outcome::Stay,
            },
            View::Dna { week, .. } => {
                let weeks = match code {
                    KeyCode::Enter => {
                        return dna::first_day(chat, *week).map_or(Outcome::Stay, Outcome::Read);
                    }
                    KeyCode::Left | KeyCode::Char('f' | 'h') => -1,
                    KeyCode::Right | KeyCode::Char('j' | 'l') => 1,
                    KeyCode::PageUp => -26,
                    KeyCode::PageDown => 26,
                    _ => return Outcome::Stay,
                };
                *week = week.saturating_add_signed(weeks).min(dna::last_week(chat));
                Outcome::Stay
            }
            View::Media {
                filter,
                selected,
                cols,
            } => {
                let items = filtered_media_items(chat.media_items(), *filter);
                let len = items.len();
                let step = (*cols).max(1);
                match code {
                    KeyCode::Char('t') => {
                        *filter = filter.next();
                        *selected = 0;
                    }
                    KeyCode::Enter => {
                        if let Some(item) = items.get(*selected) {
                            return Outcome::OpenMedia(item.msg_index);
                        }
                    }
                    KeyCode::Char('g') => {
                        if let Some(item) = items.get(*selected) {
                            return Outcome::JumpMsg(item.msg_index);
                        }
                    }
                    KeyCode::Left | KeyCode::Char('f' | 'h') => {
                        *selected = selected.saturating_sub(1);
                    }
                    KeyCode::Right | KeyCode::Char('j' | 'l') => {
                        if len > 0 {
                            *selected = (*selected + 1).min(len - 1);
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        *selected = selected.saturating_sub(step);
                    }
                    KeyCode::Down | KeyCode::Char('d') => {
                        if len > 0 {
                            *selected = (*selected + step).min(len - 1);
                        }
                    }
                    KeyCode::PageUp => {
                        if let Some(cur) = items.get(*selected) {
                            let ym = (cur.year, cur.month);
                            if let Some(pos) = items[..*selected]
                                .iter()
                                .rposition(|it| (it.year, it.month) != ym)
                            {
                                let prev_ym = (items[pos].year, items[pos].month);
                                *selected = items
                                    .iter()
                                    .position(|it| (it.year, it.month) == prev_ym)
                                    .unwrap_or(pos);
                            } else {
                                *selected = 0;
                            }
                        }
                    }
                    KeyCode::PageDown => {
                        if let Some(cur) = items.get(*selected) {
                            let ym = (cur.year, cur.month);
                            if let Some(pos) = items[*selected + 1..]
                                .iter()
                                .position(|it| (it.year, it.month) != ym)
                            {
                                *selected = *selected + 1 + pos;
                            } else if len > 0 {
                                *selected = len - 1;
                            }
                        }
                    }
                    _ => {}
                }
                Outcome::Stay
            }
        }
    }
}

pub(crate) fn filtered_media_items(items: &[MediaItem], filter: MediaFilter) -> Vec<&MediaItem> {
    items.iter().filter(|it| filter.matches(it.kind)).collect()
}

pub(crate) fn media_filter_counts(items: &[MediaItem]) -> [usize; 6] {
    let mut counts = [0usize; 6];
    for item in items {
        counts[0] += 1;
        let idx = match item.kind.filter() {
            MediaFilter::All => 0,
            MediaFilter::Photos => 1,
            MediaFilter::Videos => 2,
            MediaFilter::Stickers => 3,
            MediaFilter::Voice => 4,
            MediaFilter::Files => 5,
        };
        counts[idx] += 1;
    }
    counts
}

pub(crate) fn media_has_any_present(items: &[MediaItem]) -> bool {
    media::has_any_present(items)
}

pub(crate) fn draw(buf: &mut Buffer, rect: Rect, view: &mut View, scene: &Scene) {
    let &Scene {
        chat,
        year,
        age,
        theme,
        ..
    } = scene;
    match view {
        &mut View::Heat { cursor } => draw_heat(buf, rect, chat, cursor, theme),
        &mut View::Versus {
            left,
            right,
            this_year,
        } => {
            let stats = chat.stats();
            let empty = Totals::default();
            let totals = if this_year {
                stats.years.get(&year).unwrap_or(&empty)
            } else {
                &stats.all
            };
            draw_versus(buf, rect, chat, totals, [left, right], age, theme);
        }
        &mut View::Wrapped { year, card } => {
            draw_wrapped(buf, rect, &cards(chat, year), card, age, theme);
        }
        &mut View::Dna { week, sides } => dna::draw(buf, rect, week, sides, scene),
        View::Tape => tape::draw(buf, rect, scene),
        View::Media { .. } => {}
        View::Receipt { year, top } => receipt::draw(buf, rect, chat, *year, top, age, theme),
    }
}

pub(crate) fn center(buf: &mut Buffer, rect: Rect, y: u16, text: &str, style: Style) {
    if y >= rect.bottom() {
        return;
    }
    let text = truncate_ellipsis(text, usize::from(rect.width));
    let w = text.width() as u16;
    let at = Rect::new(rect.x + (rect.width - w) / 2, y, w, 1);
    render_line(buf, at, Line::from(Span::styled(text, style)));
}

pub(crate) fn put(buf: &mut Buffer, x: u16, y: u16, text: &str, style: Style) {
    let at = Rect::new(x, y, text.width() as u16, 1).intersection(buf.area);
    render_line(buf, at, Line::from(Span::styled(text, style)));
}

// ---- heat wall

const LABEL_W: u16 = 5;
/// A year can touch 54 weeks.
const WEEKS: u16 = 54;
/// Year and months, seven days, and a gap.
const YEAR_H: u16 = 9;

fn week_of(date: NaiveDate) -> u16 {
    let first = NaiveDate::from_ymd_opt(date.year(), 1, 1).unwrap_or(date);
    ((date.ordinal0() + first.weekday().num_days_from_monday()) / 7) as u16
}

/// Busy days are rare, so the scale is stretched at the quiet end.
fn warmth(count: usize, max: usize) -> f32 {
    (count as f32 / max.max(1) as f32).sqrt().max(0.12)
}

fn draw_heat(buf: &mut Buffer, rect: Rect, chat: &Chat, cursor: NaiveDate, theme: &Theme) {
    let Some((first, last)) = year_span(chat) else {
        return;
    };
    let muted = Style::default().fg(theme.muted);
    let line = Style::default().fg(theme.line);
    let accent = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let day_w = if rect.width >= LABEL_W + WEEKS * 2 {
        2
    } else {
        1
    };
    let width = LABEL_W + WEEKS * day_w;
    let left = rect.x + (rect.width - width) / 2;
    let square = "▄".repeat(usize::from(day_w));
    let max = chat.day_counts().map(|(_, n)| n).max().unwrap_or(1);

    let years = (last - first + 1) as usize;
    let fits = usize::from((rect.height - 1) / YEAR_H).clamp(1, years);
    let start = scroll_window((cursor.year() - first) as usize, years, fits);
    let used = fits as u16 * YEAR_H + 1;
    let top = rect.y + rect.height.saturating_sub(used) / 2;
    for i in 0..fits {
        let year = first + (start + i) as i32;
        let y = top + i as u16 * YEAR_H;
        let style = if year == cursor.year() { accent } else { muted };
        put(buf, left, y, &year.to_string(), style);
        for (row, name) in [(0, "Mon"), (2, "Wed"), (4, "Fri"), (6, "Sun")] {
            put(buf, left, y + 1 + row, name, line);
        }
        let mut day = NaiveDate::from_ymd_opt(year, 1, 1);
        while let Some(date) = day.filter(|d| d.year() == year) {
            let x = left + LABEL_W + week_of(date) * day_w;
            if date.day() == 1 {
                put(buf, x, y, month_short(date.month()), muted);
            }
            let row = y + 1 + date.weekday().num_days_from_monday() as u16;
            let count = chat.day(date).len();
            if date == cursor {
                let style = Style::default().fg(theme.on_accent).bg(theme.accent);
                put(buf, x, row, &"•".repeat(usize::from(day_w)), style);
            } else if count == 0 {
                put(buf, x, row, "·", line);
            } else {
                let style = Style::default().fg(theme.heat(warmth(count, max)));
                put(buf, x, row, &square, style);
            }
            day = date.succ_opt();
        }
    }

    let y = (top + used - 1).min(rect.bottom() - 1);
    let count = chat.day(cursor).len();
    let plural = if count == 1 { "" } else { "s" };
    let day = format!(
        "{} {} {} {}",
        weekday_short(cursor.weekday()),
        cursor.day(),
        month_short(cursor.month()),
        cursor.year()
    );
    put(buf, left, y, &day, accent);
    let text = format!("{count} message{plural}");
    let ink = Style::default().fg(theme.ink);
    put(buf, left + day.width() as u16 + 3, y, &text, ink);
    let mut x = left + width - 21;
    put(buf, x, y, "quiet", muted);
    x += 6;
    for step in 0..5 {
        let color = theme.heat(0.12 + step as f32 * 0.22);
        put(buf, x, y, "▄▄", Style::default().fg(color));
        x += 2;
    }
    put(buf, x + 1, y, "loud", muted);
}

// ---- versus

struct Round {
    label: &'static str,
    /// Higher is better; `None` when there is nothing to compare.
    score: [Option<f32>; 2],
    shown: [String; 2],
}

fn percent(part: usize, whole: usize) -> usize {
    (part * 100 + whole / 2).checked_div(whole).unwrap_or(0)
}

fn rounds(people: [&Person; 2]) -> Vec<Round> {
    let by = |label, value: fn(&Person) -> f32, show: fn(&Person) -> String| Round {
        label,
        score: people.map(|p| (p.messages > 0).then(|| value(p))),
        shown: people.map(show),
    };
    let speed = |p: &Person| {
        // Faster is better, so the score is how many replies fit in an hour.
        p.average_reply().map(|secs| 3600.0 / secs.max(1) as f32)
    };
    let mut reply = by(
        "Reply speed",
        |_| 0.0,
        |p| match p.average_reply() {
            None => "none".into(),
            Some(secs) if secs < 60 => format!("{secs}s"),
            Some(secs) => format!("{}m {:02}s", secs / 60, secs % 60),
        },
    );
    reply.score = people.map(speed);
    vec![
        by(
            "Messages",
            |p| p.messages as f32,
            |p| short_number(p.messages),
        ),
        by(
            "Letters each",
            |p| p.chars as f32 / p.messages.max(1) as f32,
            |p| format!("{:.1}", p.chars as f32 / p.messages.max(1) as f32),
        ),
        reply,
        by("Laughs", |p| p.laughs as f32, |p| short_number(p.laughs)),
        by("Slang", |p| p.slang as f32, |p| short_number(p.slang)),
        by(
            "After midnight",
            |p| p.night as f32 / p.messages.max(1) as f32,
            |p| format!("{}%", percent(p.night, p.messages)),
        ),
        by(
            "Says hi first",
            |p| p.starts as f32,
            |p| format!("{} days", short_number(p.starts)),
        ),
    ]
}

impl Round {
    /// 0 for the left, 1 for the right, `None` for a draw. Compares what is shown, so two
    /// equal numbers never have a winner.
    fn winner(&self) -> Option<usize> {
        if self.shown[0] == self.shown[1] {
            return None;
        }
        match self.score {
            [Some(a), Some(b)] if a != b => Some(usize::from(b > a)),
            [Some(_), None] => Some(0),
            [None, Some(_)] => Some(1),
            _ => None,
        }
    }
}

fn draw_versus(
    buf: &mut Buffer,
    rect: Rect,
    chat: &Chat,
    totals: &Totals,
    sides: [u16; 2],
    age: f32,
    theme: &Theme,
) {
    const MID: u16 = 18;
    const VALUE: u16 = 9;
    let nobody = Person::default();
    let people = sides.map(|i| totals.people.get(&i).unwrap_or(&nobody));
    let names = sides.map(|i| {
        let name = chat.people.get(usize::from(i));
        truncate_ellipsis(name.map_or("?", String::as_str), 26)
    });
    let rounds = rounds(people);
    let bar = ((rect.width - MID - VALUE * 2) / 2).min(38);
    let width = bar * 2 + MID + VALUE * 2;
    let area = Rect::new(
        rect.x + (rect.width - width) / 2,
        rect.y,
        width,
        rect.height,
    );
    let roomy = area.height >= rounds.len() as u16 * 2 + 5;
    let step = 1 + u16::from(roomy);
    let height = 3 + rounds.len() as u16 * step + 2;
    let mut y = area.y + area.height.saturating_sub(height) / 2;

    let ink = Style::default().fg(theme.ink);
    let muted = Style::default().fg(theme.muted);
    let bold = Modifier::BOLD;
    let colors = sides.map(|i| Style::default().fg(person_color(theme, i)));
    put(buf, area.x, y, &names[0], colors[0].add_modifier(bold));
    let name_x = area.right() - names[1].width() as u16;
    put(buf, name_x, y, &names[1], colors[1].add_modifier(bold));
    center(buf, area, y, "VS", ink.add_modifier(bold));
    y += 2;

    let mut wins = [0, 0];
    for (i, round) in rounds.iter().enumerate() {
        let winner = round.winner();
        if let Some(side) = winner {
            wins[side] += 1;
        }
        let best = round.score.iter().flatten().fold(0.0f32, |a, &b| a.max(b));
        // Each round starts a little after the one above it.
        let grown = ease((age - i as f32 * 0.09) / 0.7);
        for side in [0, 1] {
            let share = round.score[side].unwrap_or(0.0) / best.max(f32::MIN_POSITIVE);
            let mut w = (f32::from(bar) * share * grown).round() as u16;
            if share > 0.0 && grown > 0.0 {
                w = w.max(1);
            }
            let lost = winner == Some(1 - side);
            let style = if lost {
                // Without exact colors to mix, the terminal's own dimming has to do.
                match person_color(theme, sides[side]) {
                    c @ Color::Rgb(..) => Style::default().fg(blend(c, theme.line, 0.65)),
                    c => Style::default().fg(c).add_modifier(Modifier::DIM),
                }
            } else {
                colors[side]
            };
            let value = &round.shown[side];
            let text = if lost { muted } else { ink.add_modifier(bold) };
            let blocks = "█".repeat(usize::from(w));
            if side == 0 {
                put(buf, area.x, y, value, text);
                put(buf, area.x + VALUE + bar - w, y, &blocks, style);
            } else {
                put(buf, area.right() - value.width() as u16, y, value, text);
                put(buf, area.x + VALUE + bar + MID, y, &blocks, style);
            }
        }
        center(buf, area, y, round.label, muted);
        y += step;
    }

    y += u16::from(!roomy);
    if age >= 1.2 {
        let (text, style) = match wins[0].cmp(&wins[1]) {
            std::cmp::Ordering::Equal => (format!("A draw, {} each", wins[0]), ink),
            order => {
                let side = usize::from(order.is_lt());
                let text = format!("{} wins {} to {}", names[side], wins[side], wins[1 - side]);
                (text, colors[side])
            }
        };
        center(buf, area, y, &text, style.add_modifier(bold));
    }
}

// ---- wrapped

enum Big {
    /// Counts up from zero.
    Count(usize),
    Text(String),
    Quote(Vec<String>),
    Hours([usize; 24]),
    Words(Vec<(&'static str, usize)>),
    Title(&'static str),
}

struct Card {
    above: String,
    big: Big,
    below: Vec<String>,
}

fn long_date(date: NaiveDate) -> String {
    date.format("%-d %B").to_string()
}

fn cards(chat: &Chat, year: i32) -> Vec<Card> {
    let stats = chat.stats();
    let Some(t) = stats.years.get(&year) else {
        return Vec::new();
    };
    let active = chat.day_counts().filter(|(d, _)| d.year() == year).count();
    let everyone = if chat.people.len() == 2 {
        "you two"
    } else {
        "all of you"
    };
    let mut out = vec![Card {
        above: format!("In {year}, {everyone} sent"),
        big: Big::Count(t.messages),
        below: vec![
            "messages".into(),
            format!(
                "About {} on every day you talked",
                short_number(t.messages / active.max(1))
            ),
        ],
    }];
    if let Some(day) = chat.loudest_day(year) {
        out.push(Card {
            above: format!("Your loudest day was {}", long_date(day)),
            big: Big::Count(chat.day(day).len()),
            below: vec!["messages before midnight".into()],
        });
    }
    if let Some(s) = t.sitting {
        out.push(Card {
            above: "You once kept going for".into(),
            big: Big::Text(s.length()),
            below: vec![s.when(false), "without a 30 minute break".into()],
        });
    }
    if let Some(s) = t.streak.filter(|s| s.days() > 1) {
        out.push(Card {
            above: "You didn't miss a day for".into(),
            big: Big::Count(s.days() as usize),
            below: vec!["days in a row".into(), s.when(false)],
        });
    }
    let messages = chat.messages();
    let funniest = stats
        .moments
        .iter()
        .filter(|m| messages[m.start].at.year() == year)
        .reduce(|best, m| if m.laughs > best.laughs { m } else { best });
    if let Some(moment) = funniest {
        let joke = &messages[moment.start.saturating_sub(1)];
        let name = chat.people.get(usize::from(joke.who));
        let mut lines = wrap_text(&format!("“{}”", display_text(joke).trim()), 56);
        if lines.len() > 4 {
            lines.truncate(4);
            lines[3].push('…');
        }
        out.push(Card {
            above: format!("What got {} laughing emojis", moment.laughs),
            big: Big::Quote(lines),
            below: vec![format!(
                "{}, {}",
                name.map_or("?", String::as_str),
                long_date(joke.at.date())
            )],
        });
    }
    let mut words = fun::ranked(&t.slang);
    if !words.is_empty() {
        words.truncate(5);
        out.push(Card {
            above: "Your vocabulary".into(),
            big: Big::Words(words),
            below: vec![format!(
                "{} slang words in total",
                short_number(t.slang_total())
            )],
        });
    }
    let peak = (0..24).max_by_key(|&h| (t.hours[h], 23 - h)).unwrap_or(0);
    out.push(Card {
        above: format!("You talk the most around {peak:02}:00"),
        big: Big::Hours(t.hours),
        below: vec![format!(
            "{}% of it was between midnight and 5",
            percent(t.night(), t.messages)
        )],
    });
    let (title, why) = title_for(chat, year, t);
    out.push(Card {
        above: format!("{year} goes down as"),
        big: Big::Title(title),
        below: vec![
            why.into(),
            format!(
                "{} messages, {} laughs, {} slang words",
                short_number(t.messages),
                short_number(t.laughs),
                short_number(t.slang_total())
            ),
        ],
    });
    out
}

/// A name for the year, from what sets it apart from the others.
fn title_for(chat: &Chat, year: i32, t: &Totals) -> (&'static str, &'static str) {
    let years = &chat.stats().years;
    let rate = |t: &Totals, n: usize| n as f32 / t.messages.max(1) as f32;
    let tops = |value: &dyn Fn(&Totals) -> f32| {
        let mine = value(t);
        years.len() > 1 && mine > 0.0 && years.values().all(|o| value(o) <= mine)
    };
    if tops(&|t| t.messages as f32) {
        ("The Loudest Year", "No other year has more messages")
    } else if tops(&|t| rate(t, t.laughs)) {
        (
            "The Funniest Year",
            "More laughs per message than any other year",
        )
    } else if tops(&|t| rate(t, t.slang_total())) {
        (
            "The Unfiltered Year",
            "More slang per message than any other year",
        )
    } else if percent(t.night(), t.messages) >= 30 {
        (
            "The Night Shift",
            "Almost a third of it happened after midnight",
        )
    } else if years.keys().next() == Some(&year) {
        ("Where It Started", "The first year of this chat")
    } else if years.values().all(|o| o.messages >= t.messages) {
        ("The Quiet Year", "Fewer messages than any other year")
    } else {
        ("The Steady Year", "Nothing broke a record, and nobody left")
    }
}

/// Letters three pixels wide and five tall, one number per row.
fn pixels(c: char) -> ([u8; 5], usize) {
    let rows = match c {
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 7, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 1, 1, 1],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        'K' => [5, 5, 6, 5, 5],
        'M' => [5, 7, 7, 5, 5],
        'B' => [6, 5, 6, 5, 6],
        'h' => [4, 4, 7, 5, 5],
        'm' => [0, 0, 7, 7, 5],
        '.' => return ([0, 0, 0, 0, 1], 1),
        _ => return ([0; 5], 1),
    };
    (rows, 3)
}

/// Big text, two cells to a pixel so the pixels come out square.
fn pixel_text(text: &str) -> [String; 5] {
    std::array::from_fn(|row| {
        let letters = text.chars().map(|c| {
            let (rows, width) = pixels(c);
            let bit = |i| rows[row] >> i & 1 == 1;
            (0..width)
                .rev()
                .map(|i| if bit(i) { "██" } else { "  " })
                .collect::<String>()
        });
        letters.collect::<Vec<_>>().join("  ")
    })
}

impl Big {
    fn height(&self) -> u16 {
        match self {
            Big::Count(_) | Big::Text(_) => 5,
            Big::Quote(lines) => lines.len() as u16,
            Big::Words(words) => words.len() as u16,
            Big::Hours(_) => 5,
            Big::Title(_) => 3,
        }
    }

    fn draw(&self, buf: &mut Buffer, rect: Rect, age: f32, theme: &Theme) {
        let accent = Style::default().fg(theme.accent);
        let ink = Style::default().fg(theme.ink);
        let muted = Style::default().fg(theme.muted);
        let bold = Modifier::BOLD;
        let grown = ease(age / 0.9);
        let mut big = |text: &str| {
            for (i, row) in pixel_text(text).iter().enumerate() {
                let style = Style::default().fg(theme.accent_fade(i as f32 / 4.0));
                center(buf, rect, rect.y + i as u16, row, style);
            }
        };
        match self {
            Big::Count(n) => big(&short_number((*n as f32 * grown).round() as usize)),
            // The font only has what lengths of time are written with.
            Big::Text(text) => big(text.trim_start_matches("under ")),
            Big::Quote(lines) => {
                for (i, line) in lines.iter().enumerate() {
                    center(
                        buf,
                        rect,
                        rect.y + i as u16,
                        line,
                        accent.add_modifier(bold),
                    );
                }
            }
            Big::Words(words) => {
                let max = words.first().map_or(1, |w| w.1);
                let x = rect.x + rect.width.saturating_sub(54) / 2;
                for (i, (word, n)) in words.iter().enumerate() {
                    let y = rect.y + i as u16;
                    let grown = ease((age - i as f32 * 0.1) / 0.7);
                    let w = (*n as f32 / max as f32 * 32.0 * grown).ceil() as usize;
                    put(buf, x, y, word, ink.add_modifier(bold));
                    put(buf, x + 15, y, &"▆".repeat(w), accent);
                    put(buf, x + 16 + w as u16, y, &short_number(*n), muted);
                }
            }
            Big::Hours(hours) => {
                const STEPS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
                let max = hours.iter().copied().max().unwrap_or(1).max(1);
                let x = rect.x + rect.width.saturating_sub(24 * 3) / 2;
                for (h, &n) in hours.iter().enumerate() {
                    let x = x + h as u16 * 3;
                    let eighths = (n as f32 / max as f32 * 32.0 * grown).round() as usize;
                    let style = Style::default().fg(theme.heat(n as f32 / max as f32));
                    for row in 0..4 {
                        let step = STEPS[eighths.saturating_sub((3 - row) * 8).min(8)];
                        put(buf, x, rect.y + row as u16, &step.repeat(2), style);
                    }
                    if h % 6 == 0 {
                        put(buf, x, rect.y + 4, &format!("{h:02}"), muted);
                    }
                }
            }
            Big::Title(title) => {
                let text = title.to_uppercase();
                let shown = (text.chars().count() as f32 * grown).ceil() as usize;
                let text: String = text.chars().take(shown).collect();
                let line = "━".repeat((title.width() as f32 * grown) as usize + 8);
                center(buf, rect, rect.y, &line, accent);
                center(buf, rect, rect.y + 1, &text, accent.add_modifier(bold));
                center(buf, rect, rect.y + 2, &line, accent);
            }
        }
    }
}

fn draw_wrapped(
    buf: &mut Buffer,
    rect: Rect,
    cards: &[Card],
    current: usize,
    age: f32,
    theme: &Theme,
) {
    let Some(card) = cards.get(current) else {
        return;
    };
    // One mark for each card along the top.
    let n = cards.len() as u16;
    let mark = (rect.width / n).min(10);
    let x = rect.x + (rect.width - mark * n) / 2;
    for i in 0..n {
        let done = usize::from(i) <= current;
        let color = if done { theme.accent } else { theme.line };
        let at = Rect::new(x + i * mark, rect.y, mark - 1, 1);
        fill_line(buf, at, Style::default().fg(color));
    }

    let ink = Style::default().fg(theme.ink);
    let muted = Style::default().fg(theme.muted);
    let big_h = card.big.height();
    let height = 1 + 1 + big_h + 1 + card.below.len() as u16;
    let room = Rect::new(rect.x, rect.y + 1, rect.width, rect.height - 1);
    let mut y = room.y + room.height.saturating_sub(height) / 2;
    center(buf, room, y, &card.above, ink);
    y += 2;
    let big = Rect::new(room.x, y, room.width, big_h).intersection(room);
    card.big.draw(buf, big, age, theme);
    y += big_h + 1;
    for (i, line) in card.below.iter().enumerate() {
        let style = if i == 0 { ink } else { muted };
        center(buf, room, y + i as u16, line, style);
    }
}

fn fill_line(buf: &mut Buffer, rect: Rect, style: Style) {
    put(buf, rect.x, rect.y, &"━".repeat(rect.width.into()), style);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    fn chat() -> Chat {
        let text = "\
31/12/2023, 23:50 - Asha: hello\n\
01/01/2024, 00:10 - Me: hi there bc\n\
01/01/2024, 00:11 - Asha: 😂😂😂\n\
01/01/2024, 12:00 - Me: lunch\n\
02/01/2024, 12:02 - Asha: ok\n";
        let mut chat = Chat::new("Asha".into(), parse(text, None).unwrap());
        chat.me = Some(1);
        chat
    }

    #[test]
    fn heat_cursor_moves_and_stops_at_the_ends() {
        let chat = chat();
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let mut view = View::Heat {
            cursor: d(2024, 1, 1),
        };
        view.key(KeyCode::Left, &chat);
        assert_eq!(
            view,
            View::Heat {
                cursor: d(2023, 12, 25)
            }
        );
        view.key(KeyCode::PageDown, &chat);
        view.key(KeyCode::PageDown, &chat);
        assert_eq!(
            view,
            View::Heat {
                cursor: d(2024, 12, 31)
            }
        );
        let read = view.key(KeyCode::Enter, &chat);
        assert_eq!(read, Outcome::Read(d(2024, 12, 31)));
        assert_eq!(week_of(d(2024, 1, 1)), 0);
        assert_eq!(week_of(d(2023, 1, 2)), 1);
    }

    #[test]
    fn versus_puts_the_sender_right_and_picks_winners() {
        let chat = chat();
        let view = View::versus(&chat).unwrap();
        assert!(matches!(
            view,
            View::Versus {
                left: 0,
                right: 1,
                ..
            }
        ));
        let people = &chat.stats().all.people;
        let rounds = rounds([&people[&0], &people[&1]]);
        let winner = |label| rounds.iter().find(|r| r.label == label).unwrap().winner();
        assert_eq!(winner("Messages"), Some(0));
        assert_eq!(winner("Laughs"), Some(0));
        assert_eq!(winner("Slang"), Some(1));
        // One reply took 20 minutes, the other 1 minute.
        assert_eq!(winner("Reply speed"), Some(0));
    }

    #[test]
    fn wrapped_skips_empty_cards_and_moves_between_years() {
        let chat = chat();
        assert!(cards(&chat, 2024).len() > cards(&chat, 2023).len());
        assert!(cards(&chat, 1999).is_empty());
        let mut view = View::Wrapped {
            year: 2023,
            card: 0,
        };
        assert_eq!(view.key(KeyCode::Left, &chat), Outcome::Stay);
        assert_eq!(view.key(KeyCode::Right, &chat), Outcome::Replay);
        view.key(KeyCode::Down, &chat);
        assert_eq!(
            view,
            View::Wrapped {
                year: 2024,
                card: 0
            }
        );
        for _ in 0..20 {
            view.key(KeyCode::Enter, &chat);
        }
        let last = cards(&chat, 2024).len() - 1;
        assert_eq!(
            view,
            View::Wrapped {
                year: 2024,
                card: last
            }
        );
    }

    #[test]
    fn dna_opens_on_the_week_being_read_and_reads_it() {
        let chat = chat();
        let day = NaiveDate::from_ymd_opt(2024, 1, 2).unwrap();
        let mut view = View::dna(&chat, day).unwrap();
        assert!(matches!(
            view,
            View::Dna {
                week: 1,
                sides: [0, 1]
            }
        ));
        view.key(KeyCode::PageDown, &chat);
        assert!(matches!(view, View::Dna { week: 1, .. }));
        view.key(KeyCode::Left, &chat);
        let first = NaiveDate::from_ymd_opt(2023, 12, 31).unwrap();
        assert_eq!(view.key(KeyCode::Enter, &chat), Outcome::Read(first));
    }

    #[test]
    fn pixel_letters_line_up() {
        for text in ["61.6K", "4h 58m", "0"] {
            let rows = pixel_text(text);
            assert!(rows.iter().all(|r| r.width() == rows[0].width()));
        }
    }
}
