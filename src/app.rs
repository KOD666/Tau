use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::backdrop::Backdrop;
use crate::command::{self, Palette};
use crate::dream::{self, Dream};
use crate::fun::Moment;
use crate::media::{self, MediaFilter, MediaKind, MediaSource, VoiceState};
use crate::model::Chat;
use crate::motion::{self, ClockOverride, Motion, Snapshot, Transition, TriggerKind};
use crate::parse::{Kind, Message};
use crate::pet::{self, Mood};
use crate::views::{self, Outcome, View};

const DEFAULT_PAGE_STEP: usize = 10;
/// Time between frames when something glides, and when it only has to look alive.
const SMOOTH: Duration = Duration::from_millis(25);
const LIVELY: Duration = Duration::from_millis(100);
/// Seconds without a key before things that keep moving stop, to spare the battery.
const STILL_AFTER: u32 = 60;
const CLOCK_EASE_SECS: f64 = 0.09;
/// A pause this long starts a new run, with its own name and time.
const RUN_GAP_MINUTES: i64 = 5;
const MAX_BUBBLE_W: usize = 72;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Chats,
    Years,
    Months,
    Days,
    Preview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    Quit,
    ToggleSong,
    /// Open another chat.
    Open,
    /// Change who is the receiver and who is the sender.
    Sides,
    /// Open a video (windowed) or voice/audio (no video) in mpv.
    PlayMedia {
        msg_index: usize,
        audio_only: bool,
    },
    /// Stop active media audio playback (Esc).
    StopMediaAudio,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// Space between two runs of messages.
    Gap,
    /// Name and time above a run of messages from one person.
    Name,
    /// One line of a message; `block_w` is the width of the whole message.
    Text { text: String, block_w: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FunnySort {
    Laughs,
    Newest,
    Oldest,
}

/// Numbers that open on their own, by command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Record {
    Laughs,
    Slang,
    LongestChat,
    LongestStreak,
}

/// The open list of funny moments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FunnyList {
    pub sort: FunnySort,
    /// Only the year being read, instead of the whole chat.
    pub this_year: bool,
    pub selected: usize,
    pub items: Vec<Moment>,
}

/// One line of the message area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub msg_index: usize,
    pub kind: RowKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WrapCacheKey {
    chat: usize,
    date: NaiveDate,
    width: usize,
    images_enabled: bool,
}

struct WrapCache {
    key: WrapCacheKey,
    rows: Vec<Row>,
}

pub struct App {
    pub chats: Vec<Chat>,
    pub focus: Column,
    pub chat: usize,
    pub date: NaiveDate,
    pub scroll: usize,
    pub notice: Option<String>,
    /// Whether the day's details panel is open.
    pub info: bool,
    pub(crate) record: Option<Record>,
    pub(crate) funny: Option<FunnyList>,
    pub(crate) panel_scroll: usize,
    panel_max_scroll: usize,
    /// A full screen over the chat, and how long it has been showing, in seconds.
    pub(crate) view: Option<View>,
    pub(crate) view_age: f32,
    /// The open command list.
    pub(crate) palette: Option<Palette>,
    pub backdrop: Backdrop,
    /// Whether the terminal can show the colors of the sky.
    pub truecolor: bool,
    /// Goes up every second while a chat is open.
    pub beat: u32,
    /// Covers everything until a key is pressed.
    pub(crate) dream: Option<Dream>,
    /// Whether a song is playing.
    pub playing: bool,
    /// Whether the terminal supports an image protocol (sixel/kitty/iterm2).
    pub images_enabled: bool,
    /// Full-window picture/sticker/gif currently open (`chat.messages()` index).
    pub fullscreen_media: Option<usize>,
    /// Synced from `MediaPlayer::is_playing_audio()` so Esc stops audio first.
    pub media_audio_playing: bool,
    /// Local message index currently shown by the clock (set during draw).
    pub(crate) current_msg: Option<usize>,
    /// Visible local message indices on screen `(min, max)` (set during draw).
    pub(crate) visible_msgs: Option<(usize, usize)>,
    /// Seconds since the last key.
    idle: u32,
    /// Whether the pet is out, what it makes of the message being read, and for how long.
    pub pet: bool,
    pub(crate) mood: Option<Mood>,
    pub(crate) mood_age: f32,
    /// Message to bring on screen at the next draw.
    jump: Option<usize>,
    /// The message last jumped to, with the date and scroll position it was shown at.
    jumped: Option<(usize, NaiveDate, usize)>,
    preview_rows: usize,
    /// Furthest scroll position of the day on screen; unknown until it has been drawn.
    max_scroll: Option<usize>,
    /// Time of the message being read, in minutes since midnight, and what the clock
    /// shows on its way there.
    clock_target: Option<f64>,
    clock_shown: Option<f64>,
    wrap_cache: Option<WrapCache>,
    pub(crate) motion: Motion,
    /// Snapshot of the message area from the last reading frame (for transitions).
    pub(crate) last_snapshot: Option<Snapshot>,
    /// Active playing voice note state synced from `MediaPlayer`.
    pub voice: Option<VoiceState>,
    /// Running animation phase for the voice bar head ripple.
    pub(crate) motion_phase: f32,
}

fn fallback_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(2020, 1, 1).unwrap_or(NaiveDate::MIN)
}

fn start_date_for(chat: &Chat) -> NaiveDate {
    chat.years()
        .last()
        .and_then(|&(year, _)| chat.loudest_day(year))
        .unwrap_or_else(fallback_date)
}

pub(crate) fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return Vec::new();
    }

    let mut out = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            out.push(String::new());
            continue;
        }
        wrap_paragraph(para, max_width, &mut out);
    }
    out
}

fn wrap_paragraph(para: &str, max_width: usize, out: &mut Vec<String>) {
    let mut line = String::new();
    let mut line_w = 0usize;
    let mut pending_ws = String::new();
    let mut pending_ws_w = 0usize;

    let mut chars = para.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_whitespace() {
            let w = ch.width().unwrap_or(0);
            pending_ws.push(ch);
            pending_ws_w = pending_ws_w.saturating_add(w);
            continue;
        }

        let mut word = String::new();
        let mut word_w = 0usize;
        word.push(ch);
        word_w = word_w.saturating_add(ch.width().unwrap_or(0));
        while let Some(&next) = chars.peek() {
            if next.is_whitespace() {
                break;
            }
            word.push(next);
            word_w = word_w.saturating_add(next.width().unwrap_or(0));
            chars.next();
        }

        if line.is_empty() {
            // Preserve leading whitespace only if it fits alongside the first word.
            if !pending_ws.is_empty() && pending_ws_w.saturating_add(word_w) <= max_width {
                line.push_str(&pending_ws);
                line_w = line_w.saturating_add(pending_ws_w);
            }
            pending_ws.clear();
            pending_ws_w = 0;
        } else if line_w.saturating_add(pending_ws_w).saturating_add(word_w) <= max_width {
            line.push_str(&pending_ws);
            line_w = line_w.saturating_add(pending_ws_w);
            pending_ws.clear();
            pending_ws_w = 0;
        } else {
            out.push(std::mem::take(&mut line));
            line_w = 0;
            pending_ws.clear();
            pending_ws_w = 0;
        }

        if line_w.saturating_add(word_w) <= max_width {
            line.push_str(&word);
            line_w = line_w.saturating_add(word_w);
        } else {
            for wc in word.chars() {
                let cw = wc.width().unwrap_or(0);
                if cw == 0 {
                    line.push(wc);
                } else if line_w == 0 || line_w.saturating_add(cw) <= max_width {
                    line.push(wc);
                    line_w = line_w.saturating_add(cw);
                } else {
                    out.push(std::mem::take(&mut line));
                    line.push(wc);
                    line_w = cw;
                }
            }
        }
    }

    if !line.is_empty() {
        out.push(line);
    } else if out.is_empty() {
        out.push(String::new());
    }
}

/// What a message reads as on screen: attachments become a marked file name.
pub(crate) fn display_text(msg: &Message) -> String {
    if msg.kind == Kind::Text {
        return msg.text.to_string();
    }
    let mut lines = msg.text.trim().splitn(2, '\n');
    let first = lines.next().unwrap_or("").trim();
    let name = first
        .trim_start_matches("<attached:")
        .trim_end_matches("(file attached)")
        .trim_matches(['<', '>', ' ']);
    let mut out = format!("▣ {name}");
    if let Some(caption) = lines.next() {
        out.push('\n');
        out.push_str(caption);
    }
    out
}

#[cfg(test)]
fn build_rows(msgs: &[Message], width: usize) -> Vec<Row> {
    build_rows_with_media(msgs, &MediaSource::None, false, width)
}

fn build_rows_with_media(
    msgs: &[Message],
    media: &MediaSource,
    _images_enabled: bool,
    width: usize,
) -> Vec<Row> {
    let bubble_w = (width * 7 / 10).clamp(1, MAX_BUBBLE_W);
    let mut rows = Vec::new();
    for (msg_index, msg) in msgs.iter().enumerate() {
        let prev = msg_index.checked_sub(1).map(|i| &msgs[i]);
        let same_run = prev
            .is_some_and(|p| p.who == msg.who && (msg.at - p.at).num_minutes() < RUN_GAP_MINUTES);
        if !same_run {
            if prev.is_some() {
                rows.push(Row {
                    msg_index,
                    kind: RowKind::Gap,
                });
            }
            rows.push(Row {
                msg_index,
                kind: RowKind::Name,
            });
        }
        if msg.kind == Kind::Media
            && let Some(mref) = media::parse_ref(msg)
        {
            let resolved = mref.name.and_then(|n| media.resolve(n));
            if mref.kind.is_visual()
                && let Some(entry) = resolved
            {
                let size = entry.size();
                let mut head = match mref.kind {
                    MediaKind::Photo => match mref.caption {
                        Some(cap) => format!("▣ Photo, {cap}"),
                        None => "▣ Photo".to_string(),
                    },
                    MediaKind::Video => format!("▣ Video   {}", media::format_size(size)),
                    MediaKind::Sticker => "▣ Sticker".to_string(),
                    MediaKind::Gif => "▣ GIF".to_string(),
                    _ => media::present_label(&mref, Some(size)),
                };
                if !matches!(mref.kind, MediaKind::Photo)
                    && let Some(cap) = mref.caption
                {
                    head.push('\n');
                    head.push_str(cap);
                }
                let lines = wrap_text(&head, bubble_w);
                let block_w = lines.iter().map(|l| l.width()).max().unwrap_or(0);
                rows.extend(lines.into_iter().map(|text| Row {
                    msg_index,
                    kind: RowKind::Text { text, block_w },
                }));
                continue;
            }

            let head = match resolved {
                Some(entry) => media::present_label(&mref, Some(entry.size())),
                None if mref.name.is_some() && media.is_empty() => {
                    format!("▣ {}", mref.name.unwrap_or("Media"))
                }
                None => media::missing_label(&mref),
            };
            let mut full_text = head;
            if let Some(caption) = mref.caption {
                full_text.push('\n');
                full_text.push_str(caption);
            }
            let lines = wrap_text(&full_text, bubble_w);
            let block_w = lines.iter().map(|l| l.width()).max().unwrap_or(0);
            rows.extend(lines.into_iter().map(|text| Row {
                msg_index,
                kind: RowKind::Text { text, block_w },
            }));
            continue;
        }
        let lines = wrap_text(&display_text(msg), bubble_w);
        let block_w = lines.iter().map(|l| l.width()).max().unwrap_or(0);
        rows.extend(lines.into_iter().map(|text| Row {
            msg_index,
            kind: RowKind::Text { text, block_w },
        }));
    }
    rows
}

impl App {
    pub fn new(chats: Vec<Chat>) -> App {
        let date = chats
            .first()
            .map(start_date_for)
            .unwrap_or_else(fallback_date);
        App {
            chats,
            focus: Column::Preview,
            chat: 0,
            date,
            scroll: 0,
            notice: None,
            info: false,
            record: None,
            funny: None,
            panel_scroll: 0,
            panel_max_scroll: 0,
            view: None,
            view_age: 0.0,
            palette: None,
            backdrop: Backdrop::default(),
            truecolor: true,
            beat: 0,
            dream: None,
            playing: false,
            images_enabled: false,
            fullscreen_media: None,
            media_audio_playing: false,
            current_msg: None,
            visible_msgs: None,
            idle: 0,
            pet: true,
            mood: None,
            mood_age: 0.0,
            jump: None,
            jumped: None,
            preview_rows: 0,
            max_scroll: None,
            clock_target: None,
            clock_shown: None,
            wrap_cache: None,
            motion: Motion::default(),
            last_snapshot: None,
            voice: None,
            motion_phase: 0.0,
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> Action {
        if k.kind == KeyEventKind::Release {
            return Action::None;
        }
        // Input always wins: finish any running transition before handling the key.
        if self.motion.is_transitioning() {
            self.motion.transition = None;
            self.motion.new_year = None;
        }
        let before = (self.chat, self.date);
        let from_min = self.clock_minutes().unwrap_or(720.0) as f32;
        let action = self.key_inner(k);
        self.after_key_transition(before, from_min, Instant::now());
        action
    }

    fn after_key_transition(&mut self, before: (usize, NaiveDate), from_min: f32, now: Instant) {
        if self.chat != before.0 {
            self.motion.cancel_all();
            self.last_snapshot = None;
            return;
        }
        if self.date == before.1 {
            return;
        }
        self.motion.leave_day();
        let rapid = self.motion.last_day_change.is_some_and(|prev| {
            now.duration_since(prev) < Duration::from_millis(motion::RAPID_KEY_MS)
        });
        self.motion.last_day_change = Some(now);
        let plain_reading =
            self.view.is_none() && self.dream.is_none() && self.fullscreen_media.is_none();
        if rapid || !plain_reading {
            self.motion.new_year = None;
            return;
        }
        let Some(chat) = self.chats.get(self.chat) else {
            return;
        };
        let Some(from) = self.last_snapshot.clone() else {
            return;
        };
        let new_day = chat.day(self.date);
        let new_has_msgs = !new_day.is_empty();
        let prev_msg_day = chat.prev_day(self.date);
        let dir = if self.date >= before.1 { 1 } else { -1 };
        let to_min = new_day.first().map_or(from_min, |m| {
            m.at.time().num_seconds_from_midnight() as f32 / 60.0
        });
        let transition =
            match motion::classify_day_change(before.1, self.date, new_has_msgs, prev_msg_day) {
                TriggerKind::Silence(days) => Transition::Silence {
                    from,
                    days,
                    age: 0.0,
                },
                TriggerKind::TimeJump => Transition::TimeJump {
                    from,
                    from_ym: (before.1.year(), before.1.month()),
                    to_ym: (self.date.year(), self.date.month()),
                    from_min,
                    to_min,
                    dir,
                    age: 0.0,
                },
                TriggerKind::DaySlide => Transition::DaySlide {
                    from,
                    dir,
                    age: 0.0,
                },
            };
        self.motion.transition = Some(transition);
        if new_has_msgs && prev_msg_day.is_none_or(|p| p.year() < self.date.year()) {
            let first_year = chat
                .years()
                .first()
                .is_some_and(|&(y, _)| y == self.date.year());
            self.motion.queue_new_year(self.date.year(), first_year);
        }
    }

    pub fn on_resize(&mut self) {
        self.motion.cancel_all();
        self.last_snapshot = None;
    }

    pub fn is_transitioning(&self) -> bool {
        self.motion.is_transitioning()
    }

    fn key_inner(&mut self, k: KeyEvent) -> Action {
        self.notice = None;
        self.idle = 0;

        if k.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(k.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            return Action::Quit;
        }

        if self.dream.take().is_some() {
            // The key that wakes it does nothing else.
            return Action::None;
        }
        if self.fullscreen_media.is_some() {
            return match k.code {
                KeyCode::Esc => {
                    self.fullscreen_media = None;
                    Action::None
                }
                KeyCode::Char('q') => Action::Quit,
                _ => Action::None,
            };
        }
        if self.palette.is_some() {
            return self.palette_key(k);
        }
        let ctrl_p = k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('p');
        if ctrl_p || k.code == KeyCode::Char(':') {
            self.info = false;
            self.record = None;
            self.funny = None;
            self.palette = Some(Palette::default());
            return Action::None;
        }
        if self.funny.is_some() {
            return self.funny_key(k.code);
        }
        if self.view.is_some() {
            return self.view_key(k.code);
        }

        match k.code {
            KeyCode::Esc if self.focus != Column::Preview => {
                self.focus = Column::Preview;
                Action::None
            }
            KeyCode::Esc if self.info => {
                self.info = false;
                Action::None
            }
            KeyCode::Esc if self.record.is_some() => {
                self.record = None;
                Action::None
            }
            KeyCode::Esc if self.media_audio_playing => Action::StopMediaAudio,
            KeyCode::Char('q') | KeyCode::Esc => Action::Quit,
            KeyCode::Enter => {
                if self.focus == Column::Preview
                    && let Some(action) = self.open_nearest_media()
                {
                    return action;
                }
                self.focus = Column::Preview;
                Action::None
            }
            KeyCode::Char('a') => self.run("media"),
            KeyCode::Char('o') => Action::Open,
            KeyCode::Char('s') => Action::Sides,
            KeyCode::Char('i') => {
                self.info = !self.info;
                self.record = None;
                self.funny = None;
                self.panel_scroll = 0;
                Action::None
            }
            KeyCode::Char('n') => {
                self.jump_funny(true);
                Action::None
            }
            KeyCode::Char('N') => {
                self.jump_funny(false);
                Action::None
            }
            KeyCode::Char('e') => {
                self.open_funny();
                Action::None
            }
            KeyCode::Char('c') => self.run("heat"),
            KeyCode::Char('v') => self.run("versus"),
            KeyCode::Char('w') => self.run("wrapped"),
            KeyCode::Char('r') => self.run("receipt"),
            KeyCode::Char('x') => self.run("dna"),
            KeyCode::Char('m') => self.run("tape"),
            KeyCode::Char('z') => self.run("dream"),
            KeyCode::Char('b') => {
                self.set_backdrop(self.backdrop.next());
                self.notice = Some(format!("background: {}", self.backdrop.name()));
                Action::None
            }
            KeyCode::Char('p') => self.run("pet"),
            KeyCode::Char(' ') => Action::ToggleSong,
            KeyCode::Left | KeyCode::Char('f' | 'h') => {
                self.focus = match self.focus {
                    Column::Chats => Column::Chats,
                    Column::Years => Column::Chats,
                    Column::Months => Column::Years,
                    Column::Days => Column::Months,
                    Column::Preview => Column::Days,
                };
                Action::None
            }
            KeyCode::Right | KeyCode::Char('j' | 'l') => {
                self.focus = match self.focus {
                    Column::Chats => Column::Years,
                    Column::Years => Column::Months,
                    Column::Months => Column::Days,
                    Column::Days => Column::Preview,
                    Column::Preview => Column::Preview,
                };
                Action::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if self.scrolling_side_panel() {
                    self.panel_scroll = self.panel_scroll.saturating_sub(1);
                } else {
                    self.move_vertical(-1);
                }
                Action::None
            }
            KeyCode::Down | KeyCode::Char('d') => {
                if self.scrolling_side_panel() {
                    self.panel_scroll = self
                        .panel_scroll
                        .saturating_add(1)
                        .min(self.panel_max_scroll);
                } else {
                    self.move_vertical(1);
                }
                Action::None
            }
            KeyCode::PageUp => {
                if self.scrolling_side_panel() {
                    self.panel_scroll = self.panel_scroll.saturating_sub(DEFAULT_PAGE_STEP);
                } else {
                    self.scroll_by(-(self.page_step() as isize));
                }
                Action::None
            }
            KeyCode::PageDown => {
                if self.scrolling_side_panel() {
                    self.panel_scroll = self
                        .panel_scroll
                        .saturating_add(DEFAULT_PAGE_STEP)
                        .min(self.panel_max_scroll);
                } else {
                    self.scroll_by(self.page_step() as isize);
                }
                Action::None
            }
            KeyCode::Char('g') => self.run("busiest"),
            _ => Action::None,
        }
    }

    fn palette_key(&mut self, k: KeyEvent) -> Action {
        let Some(palette) = &mut self.palette else {
            return Action::None;
        };
        palette.error = None;
        let last = palette.matches().len().saturating_sub(1);
        match k.code {
            KeyCode::Esc => self.palette = None,
            KeyCode::Up => palette.selected = palette.selected.saturating_sub(1),
            KeyCode::Down => palette.selected = (palette.selected + 1).min(last),
            KeyCode::Tab => palette.complete(),
            KeyCode::Backspace => {
                // Deleting past the start closes the list, as in vim.
                if palette.input.pop().is_none() {
                    self.palette = None;
                } else {
                    palette.selected = 0;
                }
            }
            KeyCode::Enter => {
                if let Some(command) = palette.submit() {
                    return self.run_from_palette(&command);
                }
            }
            KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                *palette = Palette::default();
            }
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => {
                palette.input.push(c);
                palette.selected = 0;
            }
            _ => {}
        }
        Action::None
    }

    fn run_from_palette(&mut self, command: &str) -> Action {
        let action = self.run(command);
        if command.starts_with("bg ") && self.notice.is_none() {
            // Stays open, to try one background after another.
            return action;
        }
        match self.notice.take() {
            // The list covers part of the footer's job, so it shows what went wrong.
            Some(error) => {
                if let Some(palette) = &mut self.palette {
                    palette.error = Some(error);
                }
            }
            None => self.palette = None,
        }
        action
    }

    /// Runs one command. What went wrong, if anything, is left in `notice`.
    fn run(&mut self, command: &str) -> Action {
        let (name, rest) = command.split_once(' ').unwrap_or((command, ""));
        let Some(chat) = self.chats.get(self.chat) else {
            return Action::None;
        };
        match name {
            "media" => self.show(View::Media {
                filter: MediaFilter::All,
                selected: 0,
                cols: 4,
            }),
            "heat" => self.show(View::Heat { cursor: self.date }),
            "versus" => match View::versus(chat) {
                Some(view) => self.show(view),
                None => self.notice = Some("versus needs two people".into()),
            },
            "wrapped" => {
                let year = if rest.is_empty() {
                    Some(self.date.year())
                } else {
                    rest.parse().ok()
                };
                match year.filter(|y| chat.stats().years.contains_key(y)) {
                    Some(year) => self.show(View::Wrapped { year, card: 0 }),
                    None => self.notice = Some("no messages in that year".into()),
                }
            }
            "dream" => self.sleep(),
            "tape" => self.show(View::Tape),
            "dna" => match View::dna(chat, self.date) {
                Some(view) => self.show(view),
                None => self.notice = Some("dna needs two people".into()),
            },
            "receipt" => {
                let year = (!rest.is_empty()).then(|| rest.parse().ok());
                match year {
                    None => self.show(View::Receipt { year: None, top: 0 }),
                    Some(Some(year)) if chat.stats().years.contains_key(&year) => {
                        let year = Some(year);
                        self.show(View::Receipt { year, top: 0 });
                    }
                    Some(_) => self.notice = Some("no messages in that year".into()),
                }
            }
            "bg" => {
                if let Some(backdrop) = Backdrop::from_name(rest) {
                    self.set_backdrop(backdrop);
                    if self.backdrop != backdrop {
                        self.notice = Some("sky needs a truecolor terminal".into());
                    }
                }
            }
            "go" => match command::parse_days(rest) {
                None => self.notice = Some("try 2024, 2024-03 or 2024-03-10".into()),
                Some((first, last)) => {
                    let mut days = chat.day_counts().map(|(day, _)| day);
                    let found = days.find(|day| (first..=last).contains(day));
                    drop(days);
                    match found {
                        Some(day) => self.read(day),
                        None => self.notice = Some("no messages then".into()),
                    }
                }
            },
            "busiest" => {
                if let Some(day) = chat.loudest_day(self.date.year()) {
                    self.read(day);
                }
            }
            "funny" => self.open_funny(),
            "next" | "prev" => {
                self.close_all();
                self.jump_funny(name == "next");
            }
            "details" => {
                self.close_all();
                self.info = true;
                self.panel_scroll = 0;
            }
            "laughs" => self.show_record(Record::Laughs),
            "slang" => self.show_record(Record::Slang),
            "longest" => self.show_record(if rest == "chat" {
                Record::LongestChat
            } else {
                Record::LongestStreak
            }),
            "pet" => self.pet = !self.pet,
            "close" => self.close_all(),
            "open" => return Action::Open,
            "sides" => return Action::Sides,
            "song" => return Action::ToggleSong,
            "quit" => return Action::Quit,
            _ => {}
        }
        Action::None
    }

    pub fn set_backdrop(&mut self, backdrop: Backdrop) {
        self.backdrop = if backdrop == Backdrop::Sky && !self.truecolor {
            Backdrop::Clear
        } else {
            backdrop
        };
    }

    pub fn has_side_panel(&self) -> bool {
        self.palette.is_some() || self.info || self.record.is_some() || self.funny.is_some()
    }

    pub fn visual_state_key(&self) -> (bool, bool, bool, usize, NaiveDate) {
        (
            self.dream.is_some(),
            self.fullscreen_media.is_some(),
            self.view.is_some(),
            self.chat,
            self.date,
        )
    }

    fn scrolling_side_panel(&self) -> bool {
        self.focus == Column::Preview && (self.info || self.record.is_some())
    }

    pub(crate) fn fit_panel_scroll(&mut self, total: usize, visible: usize) {
        let max = total.saturating_sub(visible);
        self.panel_max_scroll = max;
        self.panel_scroll = self.panel_scroll.min(max);
    }

    fn close_all(&mut self) {
        self.dream = None;
        self.fullscreen_media = None;
        self.info = false;
        self.record = None;
        self.funny = None;
        self.panel_scroll = 0;
        self.panel_max_scroll = 0;
        self.view = None;
        self.focus = Column::Preview;
    }

    fn show_record(&mut self, record: Record) {
        self.close_all();
        self.record = Some(record);
        self.panel_scroll = 0;
    }

    fn show(&mut self, view: View) {
        self.close_all();
        self.view = Some(view);
        self.view_age = 0.0;
    }

    fn read(&mut self, day: NaiveDate) {
        self.close_all();
        self.date = day;
        self.scroll = 0;
    }

    fn view_key(&mut self, code: KeyCode) -> Action {
        let (Some(view), Some(chat)) = (&mut self.view, self.chats.get(self.chat)) else {
            return Action::None;
        };
        match code {
            KeyCode::Char(c) if c == view.letter() => self.view = None,
            KeyCode::Char('a') => return self.run("media"),
            KeyCode::Char('c') => return self.run("heat"),
            KeyCode::Char('v') => return self.run("versus"),
            KeyCode::Char('w') => return self.run("wrapped"),
            KeyCode::Char('r') => return self.run("receipt"),
            KeyCode::Char('x') => return self.run("dna"),
            KeyCode::Char('m') => return self.run("tape"),
            KeyCode::Char('z') => return self.run("dream"),
            KeyCode::Char('b') => self.set_backdrop(self.backdrop.next()),
            _ => match view.key(code, chat) {
                Outcome::Stay => {}
                Outcome::Replay => self.view_age = 0.0,
                Outcome::Close => self.view = None,
                Outcome::Quit => return Action::Quit,
                Outcome::Read(day) => self.read(day),
                Outcome::Year(delta) => self.move_year(delta),
                Outcome::ToggleSong => return Action::ToggleSong,
                Outcome::OpenMedia(msg_index) => return self.open_media_at(msg_index),
                Outcome::JumpMsg(msg_index) => {
                    self.close_all();
                    self.jump_to(msg_index);
                }
            },
        }
        Action::None
    }

    fn open_media_at(&mut self, msg_index: usize) -> Action {
        let Some(chat) = self.chats.get(self.chat) else {
            return Action::None;
        };
        let Some(msg) = chat.messages().get(msg_index) else {
            return Action::None;
        };
        let Some(mref) = media::parse_ref(msg) else {
            return Action::None;
        };
        let Some(name) = mref.name else {
            self.notice = Some("not in this export".into());
            return Action::None;
        };
        if chat.media.resolve(name).is_none() {
            self.notice = Some("not in this export".into());
            return Action::None;
        }
        match mref.kind {
            MediaKind::Photo | MediaKind::Sticker | MediaKind::Gif => {
                if self.images_enabled {
                    self.fullscreen_media = Some(msg_index);
                } else {
                    self.notice = Some("terminal cannot display images".into());
                }
                Action::None
            }
            MediaKind::Video => Action::PlayMedia {
                msg_index,
                audio_only: false,
            },
            MediaKind::Voice => Action::PlayMedia {
                msg_index,
                audio_only: true,
            },
            MediaKind::File | MediaKind::Omitted => {
                self.notice = Some("cannot open this file type".into());
                Action::None
            }
        }
    }

    pub(crate) fn scroll_percent(&self) -> u16 {
        let Some(max) = self.max_scroll else {
            return 100;
        };
        if max == 0 {
            return 100;
        }
        ((self.scroll.min(max) * 100) / max) as u16
    }

    pub(crate) fn nearest_visible_media(&self, visual_only: bool) -> Option<usize> {
        let chat = self.chats.get(self.chat)?;
        let (min_vis, max_vis) = self.visible_msgs?;
        let target = self.current_msg.unwrap_or(min_vis);
        let msgs = chat.day(self.date);
        let day_start = chat.day_start(self.date);
        let mut best: Option<(usize, usize)> = None;
        let end = max_vis.min(msgs.len().saturating_sub(1));
        for (local, msg) in msgs.iter().enumerate().take(end + 1).skip(min_vis) {
            let Some(mref) = media::parse_ref(msg) else {
                continue;
            };
            let Some(name) = mref.name else {
                continue;
            };
            let ok = if visual_only {
                mref.kind.is_visual()
            } else {
                matches!(
                    mref.kind,
                    MediaKind::Photo
                        | MediaKind::Sticker
                        | MediaKind::Gif
                        | MediaKind::Video
                        | MediaKind::Voice
                )
            };
            if !ok {
                continue;
            }
            if chat.media.resolve(name).is_none() {
                continue;
            }
            let dist = local.abs_diff(target);
            if best.is_none_or(|(best_d, _)| dist < best_d) {
                best = Some((dist, day_start + local));
            }
        }
        best.map(|(_, abs_idx)| abs_idx)
    }

    fn open_nearest_media(&mut self) -> Option<Action> {
        let abs_idx = self.nearest_visible_media(false)?;
        Some(self.open_media_at(abs_idx))
    }

    fn open_funny(&mut self) {
        self.close_all();
        self.funny = Some(FunnyList {
            sort: FunnySort::Laughs,
            this_year: false,
            selected: 0,
            items: Vec::new(),
        });
        self.fill_funny();
        if self.funny.as_ref().is_some_and(|l| l.items.is_empty()) {
            self.funny = None;
            self.notice = Some("no 😂 or 🤣 moments in this chat".into());
        }
    }

    fn fill_funny(&mut self) {
        let (Some(list), Some(chat)) = (&mut self.funny, self.chats.get(self.chat)) else {
            return;
        };
        let year = self.date.year();
        let messages = chat.messages();
        let all = chat.stats().moments.iter().copied();
        list.items = all
            .filter(|m| !list.this_year || messages[m.start].at.year() == year)
            .collect();
        // Oldest first already, so equal laughs stay in that order.
        match list.sort {
            FunnySort::Laughs => list.items.sort_by_key(|m| std::cmp::Reverse(m.laughs)),
            FunnySort::Newest => list.items.reverse(),
            FunnySort::Oldest => {}
        }
        list.selected = 0;
    }

    fn funny_key(&mut self, code: KeyCode) -> Action {
        let Some(list) = &mut self.funny else {
            return Action::None;
        };
        let step = match code {
            KeyCode::Char('q') => return Action::Quit,
            KeyCode::Esc | KeyCode::Char('e') => {
                self.funny = None;
                return Action::None;
            }
            KeyCode::Enter => {
                let chosen = list.items.get(list.selected).map(|m| m.start);
                self.funny = None;
                if let Some(message) = chosen {
                    self.jump_to(message);
                }
                return Action::None;
            }
            KeyCode::Tab | KeyCode::Char('s') => {
                list.sort = match list.sort {
                    FunnySort::Laughs => FunnySort::Newest,
                    FunnySort::Newest => FunnySort::Oldest,
                    FunnySort::Oldest => FunnySort::Laughs,
                };
                self.fill_funny();
                return Action::None;
            }
            KeyCode::Char('y') => {
                list.this_year = !list.this_year;
                self.fill_funny();
                return Action::None;
            }
            KeyCode::Up | KeyCode::Char('k') => -1,
            KeyCode::Down | KeyCode::Char('d') => 1,
            KeyCode::PageUp => -(DEFAULT_PAGE_STEP as isize),
            KeyCode::PageDown => DEFAULT_PAGE_STEP as isize,
            _ => return Action::None,
        };
        let last = list.items.len().saturating_sub(1);
        list.selected = list.selected.saturating_add_signed(step).min(last);
        Action::None
    }

    fn jump_to(&mut self, message: usize) {
        let chat = self.chats.get(self.chat);
        if let Some(msg) = chat.and_then(|c| c.messages().get(message)) {
            self.date = msg.at.date();
            self.scroll = 0;
            self.max_scroll = None;
            self.focus = Column::Preview;
            self.jump = Some(message);
        }
    }

    /// Goes to the next or previous funny moment from the one jumped to, or from the
    /// message at the top of the screen.
    fn jump_funny(&mut self, forward: bool) {
        let Some(chat) = self.chats.get(self.chat) else {
            return;
        };
        let here = self
            .jumped
            .filter(|&(message, date, scroll)| {
                let same_chat = chat.messages().get(message).map(|m| m.at.date()) == Some(date);
                same_chat && (date, scroll) == (self.date, self.scroll)
            })
            .map(|(message, ..)| message);
        let top = self.cached_rows().get(self.scroll);
        let top = chat.day_start(self.date) + top.map_or(0, |r| r.msg_index);
        let mut funny = chat.stats().moments.iter().filter(|m| m.is_funny());
        let found = match (forward, here) {
            (true, Some(here)) => funny.find(|m| m.start > here),
            (true, None) => funny.find(|m| m.start >= top),
            (false, here) => funny.rfind(|m| m.start < here.unwrap_or(top)),
        };
        match found.map(|m| m.start) {
            Some(message) => self.jump_to(message),
            None => {
                let way = if forward { "after" } else { "before" };
                self.notice = Some(format!("no funny moments {way} this one"));
            }
        }
    }

    fn page_step(&self) -> usize {
        if self.preview_rows > 0 {
            self.preview_rows
                .saturating_sub(1)
                .clamp(1, DEFAULT_PAGE_STEP)
        } else {
            DEFAULT_PAGE_STEP
        }
    }

    fn move_vertical(&mut self, delta: isize) {
        match self.focus {
            Column::Preview => self.scroll_by(delta),
            Column::Chats => self.move_chat(delta),
            Column::Years => self.move_year(delta),
            Column::Months => self.move_month(delta),
            Column::Days => self.move_day(delta),
        }
    }

    /// Scrolls the messages, running on into the next or previous day at either end.
    fn scroll_by(&mut self, delta: isize) {
        let chat = self.chats.get(self.chat);
        if delta > 0 && self.max_scroll.is_some_and(|max| self.scroll >= max) {
            if let Some(next) = chat.and_then(|c| c.next_day(self.date)) {
                self.date = next;
                self.scroll = 0;
                self.max_scroll = None;
            }
        } else if delta < 0 && self.scroll == 0 && self.max_scroll.is_some() {
            if let Some(prev) = chat.and_then(|c| c.prev_day(self.date)) {
                self.date = prev;
                // Clamped to the end of that day when it is drawn.
                self.scroll = usize::MAX;
                self.max_scroll = None;
            }
        } else {
            self.scroll = self.scroll.saturating_add_signed(delta);
        }
    }

    /// Shows the chat at `index`, starting from its busiest recent day.
    pub fn select_chat(&mut self, index: usize) {
        if let Some(chat) = self.chats.get(index) {
            self.chat = index;
            self.date = start_date_for(chat);
            self.scroll = 0;
            self.close_all();
        }
    }

    pub(crate) fn set_clock(&mut self, time: Option<NaiveTime>) {
        self.clock_target = time.map(|t| f64::from(t.num_seconds_from_midnight()) / 60.0);
        if self.clock_shown.is_none() {
            self.clock_shown = self.clock_target;
        }
    }

    pub(crate) fn set_mood(&mut self, mood: Option<Mood>) {
        if self.mood != mood {
            self.mood = mood;
            self.mood_age = 0.0;
        }
    }

    /// Minutes since midnight on the clock, or `None` on a day without messages.
    pub(crate) fn clock_minutes(&self) -> Option<f64> {
        self.clock_target.and(self.clock_shown)
    }

    /// Called every second while a chat is open; says whether that changed the screen.
    pub fn second(&mut self) -> bool {
        self.beat = self.beat.wrapping_add(1);
        self.idle = self.idle.saturating_add(1);
        if self.dream.is_some() {
            return false;
        }
        // Nobody sleeps through their own mixtape.
        let listening = self.playing && self.view == Some(View::Tape);
        if self.idle >= dream::ASLEEP_AFTER && !listening {
            self.sleep();
            return true;
        }
        self.backdrop.twinkles() || (self.pet && self.view.is_none())
    }

    pub fn wake(&mut self) {
        self.dream = None;
        self.idle = 0;
    }

    fn sleep(&mut self) {
        self.palette = None;
        self.fullscreen_media = None;
        self.dream = self.chats.get(self.chat).map(Dream::new);
    }

    /// Time until the next frame, or `None` when nothing moves.
    pub fn pace(&self) -> Option<Duration> {
        let awake = self.pet && self.view.is_none() && self.mood.is_some();
        if let Some(dream) = &self.dream {
            return dream.moving().then_some(LIVELY);
        }
        let turning = self.view.is_some_and(|v| v.turns());
        let plain_reading = self.view.is_none() && self.fullscreen_media.is_none();
        if self.animating() || (plain_reading && (self.motion.active() || self.voice.is_some())) {
            Some(SMOOTH)
        } else if (awake && self.mood_age < pet::LIVELY)
            || (turning && self.idle < STILL_AFTER)
            || (self.playing && self.view == Some(View::Tape))
        {
            Some(LIVELY)
        } else {
            None
        }
    }

    pub(crate) fn animating(&self) -> bool {
        let clock = self.clock_target.is_some() && self.clock_shown != self.clock_target;
        let view = self.view.is_some_and(|v| v.animates());
        clock || (view && self.view_age < views::ANIMATION)
    }

    /// Rolls the clock toward the current message's time, through midnight if that's nearer.
    pub fn tick(&mut self, elapsed: Duration) {
        if let Some(dream) = &mut self.dream {
            dream.age += elapsed.as_secs_f32();
        }
        let dt = elapsed.as_secs_f32();
        self.view_age += dt;
        self.mood_age += dt;
        if self.view.is_none() && self.dream.is_none() && self.fullscreen_media.is_none() {
            self.motion.tick(dt);
            if self.voice.is_some() {
                self.motion_phase += dt;
            }
        }
        let (Some(target), Some(shown)) = (self.clock_target, self.clock_shown) else {
            return;
        };
        if matches!(
            self.motion.clock_override(),
            Some(ClockOverride::Minutes(_))
        ) {
            self.clock_shown = Some(target);
            return;
        }
        let gap = (target - shown + 720.0).rem_euclid(1440.0) - 720.0;
        let step = gap * (1.0 - (-elapsed.as_secs_f64() / CLOCK_EASE_SECS).exp());
        self.clock_shown = Some(if (gap - step).abs() < 1.0 {
            target
        } else {
            (shown + step).rem_euclid(1440.0)
        });
    }

    fn move_chat(&mut self, delta: isize) {
        if self.chats.is_empty() {
            return;
        }
        let max_idx = self.chats.len() - 1;
        let next = self.chat.saturating_add_signed(delta).min(max_idx);
        if next != self.chat {
            self.chat = next;
            self.date = start_date_for(&self.chats[next]);
            self.scroll = 0;
        }
    }

    fn move_year(&mut self, delta: isize) {
        let Some(chat) = self.chats.get(self.chat) else {
            return;
        };
        let years = chat.years();
        if years.is_empty() {
            return;
        }
        let cur_idx = years
            .iter()
            .position(|&(y, _)| y == self.date.year())
            .unwrap_or_else(|| {
                years
                    .iter()
                    .position(|&(y, _)| y > self.date.year())
                    .unwrap_or(years.len() - 1)
            });
        let next_idx = cur_idx.saturating_add_signed(delta).min(years.len() - 1);
        if next_idx == cur_idx {
            return;
        }
        let new_year = years[next_idx].0;
        let candidate = NaiveDate::from_ymd_opt(new_year, self.date.month(), self.date.day())
            .filter(|&d| !chat.day(d).is_empty());
        self.date = candidate
            .or_else(|| chat.loudest_day(new_year))
            .or_else(|| NaiveDate::from_ymd_opt(new_year, 1, 1))
            .unwrap_or(self.date);
        self.scroll = 0;
    }

    fn move_month(&mut self, delta: isize) {
        let Some(chat) = self.chats.get(self.chat) else {
            return;
        };
        let cur = self.date.month() as i32;
        let next = (cur + delta as i32).clamp(1, 12) as u32;
        if next == self.date.month() {
            return;
        }
        let year = self.date.year();
        let first_with_msgs = chat
            .days(year, next)
            .into_iter()
            .find(|&(_, count)| count > 0)
            .map(|(date, _)| date);
        self.date = first_with_msgs
            .or_else(|| NaiveDate::from_ymd_opt(year, next, 1))
            .unwrap_or(self.date);
        self.scroll = 0;
    }

    fn move_day(&mut self, delta: isize) {
        let Some(chat) = self.chats.get(self.chat) else {
            return;
        };
        let days = chat.days(self.date.year(), self.date.month());
        if days.is_empty() {
            return;
        }
        let cur_idx = self.date.day().saturating_sub(1) as usize;
        let cur_idx = cur_idx.min(days.len() - 1);
        let next_idx = cur_idx.saturating_add_signed(delta).min(days.len() - 1);
        if next_idx == cur_idx {
            return;
        }
        self.date = days[next_idx].0;
        self.scroll = 0;
    }

    /// Records the size of the message area and keeps the scroll position inside the day.
    pub(crate) fn fit_scroll(&mut self, total: usize, visible: usize) {
        let max = total.saturating_sub(visible);
        self.preview_rows = visible;
        self.max_scroll = Some(max);
        let mut landed = None;
        if let (Some(message), Some(chat)) = (self.jump.take(), self.chats.get(self.chat)) {
            let local = message.saturating_sub(chat.day_start(self.date));
            let row = self
                .cached_rows()
                .iter()
                .position(|r| r.msg_index == local && matches!(r.kind, RowKind::Text { .. }));
            // Leaves room above for what was so funny.
            self.scroll = row.unwrap_or(0).saturating_sub(visible / 2);
            landed = Some(message);
        }
        self.scroll = self.scroll.min(max);
        if let Some(message) = landed {
            self.jumped = Some((message, self.date, self.scroll));
        }
    }

    pub(crate) fn cached_rows(&self) -> &[Row] {
        self.wrap_cache.as_ref().map_or(&[], |c| &c.rows)
    }

    pub(crate) fn rows(&mut self, width: usize) -> &[Row] {
        let key = WrapCacheKey {
            chat: self.chat,
            date: self.date,
            width,
            images_enabled: self.images_enabled,
        };
        if self.wrap_cache.as_ref().is_none_or(|c| c.key != key) {
            let rows = self
                .chats
                .get(self.chat)
                .map(|chat| {
                    build_rows_with_media(
                        chat.day(self.date),
                        &chat.media,
                        self.images_enabled,
                        width,
                    )
                })
                .unwrap_or_default();
            self.wrap_cache = Some(WrapCache { key, rows });
        }
        self.cached_rows()
    }
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, NaiveDateTime};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    use unicode_width::UnicodeWidthStr;

    use super::*;
    use crate::parse::{DateOrder, Kind, Message, Parsed};

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    fn dt(y: i32, m: u32, day: u32, h: u32, min: u32) -> NaiveDateTime {
        d(y, m, day).and_hms_opt(h, min, 0).expect("valid time")
    }

    fn msg(date: (i32, u32, u32), time: (u32, u32), who: u16, text: &str, kind: Kind) -> Message {
        Message {
            at: dt(date.0, date.1, date.2, time.0, time.1),
            who,
            text: text.into(),
            kind,
        }
    }

    fn make_chat(name: &str, people: &[&str], messages: Vec<Message>) -> Chat {
        Chat::new(
            name.to_string(),
            Parsed {
                people: people.iter().map(|s| (*s).to_string()).collect(),
                messages,
                order: DateOrder::Dmy,
                order_guessed: false,
            },
        )
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn key_mod(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        }
    }

    fn key_kind(code: KeyCode, kind: KeyEventKind) -> KeyEvent {
        KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind,
            state: KeyEventState::NONE,
        }
    }

    fn fixture_chats() -> Vec<Chat> {
        let chat0 = make_chat(
            "Hostel Gang",
            &["Aman", "Dev", "Riya"],
            vec![
                // 2021: loudest day is 2021-05-03 (3 msgs); 2021-08-12 has 1 msg; 2021-02-01 has 1 msg
                msg((2021, 2, 1), (9, 0), 0, "feb21", Kind::Text),
                msg((2021, 5, 3), (9, 0), 0, "loud21-1", Kind::Text),
                msg((2021, 5, 3), (9, 1), 0, "loud21-2", Kind::Text),
                msg((2021, 5, 3), (9, 2), 0, "loud21-3", Kind::Text),
                msg((2021, 8, 12), (9, 0), 1, "same-day-2021", Kind::Text),
                // 2022: loudest day is 2022-08-12 (3 msgs); 2022-01-10 (1 msg); 2022-09-01 (0); 2022-09-05 (1)
                msg((2022, 1, 10), (10, 0), 0, "jan22", Kind::Text),
                msg((2022, 8, 12), (10, 0), 0, "loud22-1", Kind::Text),
                msg((2022, 8, 12), (10, 1), 1, "loud22-2", Kind::Text),
                msg((2022, 8, 12), (10, 2), 2, "loud22-3", Kind::Text),
                msg((2022, 9, 5), (11, 0), 2, "sep22-first", Kind::Text),
            ],
        );

        let chat1 = make_chat(
            "Family",
            &["Maa", "Papa"],
            vec![
                msg((2020, 3, 1), (8, 0), 0, "old", Kind::Text),
                msg((2023, 6, 15), (8, 0), 0, "fam-1", Kind::Text),
                msg((2023, 6, 15), (8, 5), 1, "fam-2", Kind::Text),
            ],
        );

        vec![chat0, chat1]
    }

    #[test]
    fn starts_on_loudest_day_of_latest_year_reading_messages() {
        let app = App::new(fixture_chats());
        assert_eq!(app.chat, 0);
        assert_eq!(app.focus, Column::Preview);
        assert_eq!(app.date, d(2022, 8, 12));
        assert_eq!(app.scroll, 0);
        assert!(app.notice.is_none());
    }

    #[test]
    fn handles_empty_chats_without_panicking() {
        let mut app = App::new(vec![]);
        assert_eq!(app.focus, Column::Preview);
        assert_eq!(app.key(key(KeyCode::Down)), Action::None);
        assert_eq!(app.key(key(KeyCode::Up)), Action::None);
        assert_eq!(app.key(key(KeyCode::Char('g'))), Action::None);

        let empty_chat = make_chat("Empty", &[], vec![]);
        let mut app2 = App::new(vec![empty_chat]);
        assert_eq!(app2.focus, Column::Preview);
        assert_eq!(app2.key(key(KeyCode::Down)), Action::None);
    }

    #[test]
    fn left_right_and_letter_keys_move_focus_and_stop_at_ends() {
        let mut app = App::new(fixture_chats());
        app.key(key(KeyCode::Char('f')));
        assert_eq!(app.focus, Column::Days);

        app.key(key(KeyCode::Right));
        assert_eq!(app.focus, Column::Preview);
        app.key(key(KeyCode::Char('j')));
        assert_eq!(app.focus, Column::Preview);

        app.key(key(KeyCode::Left));
        assert_eq!(app.focus, Column::Days);
        app.key(key(KeyCode::Char('f')));
        assert_eq!(app.focus, Column::Months);
        app.key(key(KeyCode::Left));
        assert_eq!(app.focus, Column::Years);
        app.key(key(KeyCode::Char('f')));
        assert_eq!(app.focus, Column::Chats);
        app.key(key(KeyCode::Left));
        assert_eq!(app.focus, Column::Chats);
    }

    #[test]
    fn changing_year_keeps_month_day_if_populated_else_loudest_day() {
        let mut app = App::new(fixture_chats());
        // Starts on 2022-08-12. 2021-08-12 HAS a message, so keep 08-12.
        app.focus = Column::Years;
        app.scroll = 7;
        app.key(key(KeyCode::Up));
        assert_eq!(app.date, d(2021, 8, 12));
        assert_eq!(app.scroll, 0);

        // Moving up at first year stops at 2021.
        app.scroll = 3;
        app.key(key(KeyCode::Char('k')));
        assert_eq!(app.date, d(2021, 8, 12));
        assert_eq!(app.scroll, 3, "no-op move should not reset scroll");

        // Switch to 2022-09-05 (2021-09-05 has NO messages), then move up to 2021 -> loudest day 2021-05-03.
        app.key(key(KeyCode::Char('d')));
        assert_eq!(app.date, d(2022, 8, 12));
        app.date = d(2022, 9, 5);
        app.scroll = 5;
        app.key(key(KeyCode::Up));
        assert_eq!(app.date, d(2021, 5, 3));
        assert_eq!(app.scroll, 0);

        // Down stops at latest year.
        app.key(key(KeyCode::Down));
        assert_eq!(app.date, d(2022, 8, 12)); // 2022-05-03 has no msgs -> loudest day 2022-08-12
        app.key(key(KeyCode::Down));
        assert_eq!(app.date, d(2022, 8, 12));
    }

    #[test]
    fn changing_month_goes_to_first_day_with_messages_else_first_of_month() {
        let mut app = App::new(fixture_chats());
        // Starts on 2022-08-12. Move to Sep (has first msg on 2022-09-05).
        app.focus = Column::Months;
        app.scroll = 4;
        app.key(key(KeyCode::Down));
        assert_eq!(app.date, d(2022, 9, 5));
        assert_eq!(app.scroll, 0);

        // Move to Oct (empty month -> 2022-10-01).
        app.key(key(KeyCode::Char('d')));
        assert_eq!(app.date, d(2022, 10, 1));

        // Clamp at Dec and Jan.
        app.key(key(KeyCode::Down)); // Nov
        app.key(key(KeyCode::Down)); // Dec
        assert_eq!(app.date, d(2022, 12, 1));
        app.key(key(KeyCode::Down));
        assert_eq!(app.date, d(2022, 12, 1));

        app.date = d(2022, 1, 10);
        app.key(key(KeyCode::Up));
        assert_eq!(app.date, d(2022, 1, 10));
    }

    #[test]
    fn changing_day_moves_one_day_resets_scroll_and_clamps() {
        let mut app = App::new(fixture_chats());
        app.focus = Column::Days;
        app.scroll = 6;
        app.key(key(KeyCode::Down));
        assert_eq!(app.date, d(2022, 8, 13));
        assert_eq!(app.scroll, 0);

        app.key(key(KeyCode::Char('k')));
        assert_eq!(app.date, d(2022, 8, 12));

        app.date = d(2022, 8, 1);
        app.key(key(KeyCode::Up));
        assert_eq!(app.date, d(2022, 8, 1));

        app.date = d(2022, 8, 31);
        app.key(key(KeyCode::Down));
        assert_eq!(app.date, d(2022, 8, 31));
    }

    #[test]
    fn changing_chat_selects_loudest_day_of_latest_year_and_clamps() {
        let mut app = App::new(fixture_chats());
        app.focus = Column::Chats;
        app.scroll = 9;
        app.key(key(KeyCode::Down));
        assert_eq!(app.chat, 1);
        assert_eq!(app.date, d(2023, 6, 15));
        assert_eq!(app.scroll, 0);

        app.key(key(KeyCode::Down));
        assert_eq!(app.chat, 1);

        app.key(key(KeyCode::Up));
        assert_eq!(app.chat, 0);
        assert_eq!(app.date, d(2022, 8, 12));

        app.key(key(KeyCode::Up));
        assert_eq!(app.chat, 0);
    }

    #[test]
    fn preview_scroll_and_page_keys() {
        let mut app = App::new(fixture_chats());
        app.focus = Column::Preview;
        app.key(key(KeyCode::Down));
        assert_eq!(app.scroll, 1);
        app.key(key(KeyCode::Char('d')));
        assert_eq!(app.scroll, 2);
        app.key(key(KeyCode::Up));
        assert_eq!(app.scroll, 1);
        app.key(key(KeyCode::Char('k')));
        assert_eq!(app.scroll, 0);
        app.key(key(KeyCode::Up));
        assert_eq!(app.scroll, 0);

        app.key(key(KeyCode::PageDown));
        assert!(app.scroll > 0);
        let after_down = app.scroll;
        app.key(key(KeyCode::PageUp));
        assert_eq!(app.scroll, 0);
        app.key(key(KeyCode::PageDown));
        assert_eq!(app.scroll, after_down);
    }

    #[test]
    fn g_jumps_to_loudest_day_of_current_year() {
        let mut app = App::new(fixture_chats());
        app.date = d(2021, 2, 1);
        app.scroll = 5;
        assert_eq!(app.key(key(KeyCode::Char('g'))), Action::None);
        assert_eq!(app.date, d(2021, 5, 3));
        assert_eq!(app.scroll, 0);
    }

    #[test]
    fn quit_song_and_repeat_actions() {
        let mut app = App::new(fixture_chats());
        app.focus = Column::Days;
        assert_eq!(app.key(key(KeyCode::Char(' '))), Action::ToggleSong);
        assert_eq!(app.key(key(KeyCode::Char('q'))), Action::Quit);
        assert_eq!(app.key(key(KeyCode::Esc)), Action::None);
        assert_eq!(app.focus, Column::Preview, "Esc closes the list first");
        assert_eq!(app.key(key(KeyCode::Esc)), Action::Quit);
        app.focus = Column::Days;
        assert_eq!(
            app.key(key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Action::Quit
        );
        assert_eq!(
            app.key(key_kind(KeyCode::Down, KeyEventKind::Repeat)),
            Action::None
        );
        assert_eq!(app.date, d(2022, 8, 13));
    }

    #[test]
    fn ignores_key_release_and_clears_notice_on_press() {
        let mut app = App::new(fixture_chats());
        app.focus = Column::Days;
        app.notice = Some("dates read as day/month, change with --dates".into());

        // Release must be ignored completely and preserve notice.
        assert_eq!(
            app.key(key_kind(KeyCode::Char('q'), KeyEventKind::Release)),
            Action::None
        );
        assert_eq!(
            app.key(key_kind(KeyCode::Down, KeyEventKind::Release)),
            Action::None
        );
        assert_eq!(app.date, d(2022, 8, 12));
        assert!(app.notice.is_some());

        // First Press clears notice.
        assert_eq!(app.key(key(KeyCode::Down)), Action::None);
        assert_eq!(app.date, d(2022, 8, 13));
        assert!(app.notice.is_none());
    }

    #[test]
    fn wraps_by_display_width_and_caches_until_key_changes() {
        let wide = wrap_text("日本語テスト🎉", 5);
        for line in &wide {
            assert!(line.width() <= 5, "line exceeded width 5: {line:?}");
        }
        assert_eq!(wide.concat(), "日本語テスト🎉");

        let unbroken = wrap_text(&"A".repeat(5_000), 20);
        assert_eq!(unbroken.len(), 250);
        assert!(unbroken.iter().all(|l| l.width() == 20));

        let multi = wrap_text("hello world\nsecond line", 8);
        assert_eq!(multi, vec!["hello", "world", "second", "line"]);

        let mut app = App::new(fixture_chats());
        let first_len = app.rows(20).len();
        let first_ptr = app.rows(20).as_ptr();
        assert_eq!(app.rows(20).len(), first_len);
        assert_eq!(
            app.rows(20).as_ptr(),
            first_ptr,
            "same chat/date/width must hit cache"
        );

        let _ = app.rows(5);
        assert_ne!(
            app.rows(5).len(),
            first_len,
            "different width must recompute"
        );
    }

    #[test]
    fn scrolling_past_either_end_moves_between_days_with_messages() {
        let mut app = App::new(fixture_chats());
        app.fit_scroll(10, 5);
        app.scroll = 5;
        app.key(key(KeyCode::Down));
        assert_eq!((app.date, app.scroll), (d(2022, 9, 5), 0));

        app.fit_scroll(3, 5);
        app.key(key(KeyCode::Down));
        assert_eq!(app.date, d(2022, 9, 5), "stops at the last day");
        app.key(key(KeyCode::Up));
        assert_eq!(app.date, d(2022, 8, 12));
        app.fit_scroll(10, 5);
        assert_eq!(app.scroll, 5, "enters the previous day at its end");
    }

    #[test]
    fn clock_rolls_the_short_way_and_settles() {
        let mut app = App::new(fixture_chats());
        app.set_clock(NaiveTime::from_hms_opt(23, 50, 0));
        assert!(!app.animating(), "the first time is shown at once");
        app.set_clock(NaiveTime::from_hms_opt(0, 30, 0));
        assert!(app.animating());
        app.tick(Duration::from_millis(30));
        let shown = app.clock_minutes().unwrap();
        assert!(shown > 1430.0 || shown < 30.0, "went the long way: {shown}");
        for _ in 0..60 {
            app.tick(Duration::from_millis(30));
        }
        assert_eq!(app.clock_minutes(), Some(30.0));
        assert!(!app.animating());
    }

    #[test]
    fn groups_runs_and_marks_attachments() {
        let msgs = [
            msg((2022, 1, 1), (9, 0), 0, "a", Kind::Text),
            msg((2022, 1, 1), (9, 1), 0, "b", Kind::Text),
            msg(
                (2022, 1, 1),
                (9, 30),
                0,
                "IMG-1.jpg (file attached)",
                Kind::Media,
            ),
            msg((2022, 1, 1), (9, 30), 1, "<Media omitted>", Kind::Media),
        ];
        let rows = build_rows(&msgs, 80);
        let names = rows.iter().filter(|r| r.kind == RowKind::Name).count();
        assert_eq!(names, 3);
        let texts: Vec<&str> = rows
            .iter()
            .filter_map(|r| match &r.kind {
                RowKind::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["a", "b", "▣ IMG-1.jpg", "▣ Media omitted"]);
    }

    #[test]
    fn the_tape_plays_changes_years_and_turns_only_with_a_song() {
        let mut app = App::new(fixture_chats());
        app.key(key(KeyCode::Char('m')));
        assert_eq!(app.key(key(KeyCode::Char(' '))), Action::ToggleSong);
        app.key(key(KeyCode::Left));
        assert_eq!(app.date.year(), 2021);
        assert_eq!((app.view, app.pace()), (Some(View::Tape), None));
        app.playing = true;
        assert_eq!(app.pace(), Some(LIVELY));
        app.key(key(KeyCode::Char('m')));
        assert_eq!(app.view, None);
    }

    #[test]
    fn falls_asleep_when_left_alone_and_wakes_where_it_was() {
        let mut app = App::new(fixture_chats());
        app.key(key(KeyCode::Char('c')));
        for _ in 1..dream::ASLEEP_AFTER {
            app.second();
        }
        assert!(app.dream.is_none());
        assert!(app.second() && app.dream.is_some());
        assert_eq!(app.pace(), Some(LIVELY));
        app.tick(Duration::from_secs(3600));
        assert_eq!(app.pace(), None, "hangs still in the end");
        assert_eq!(app.key(key(KeyCode::Char('q'))), Action::None);
        assert!(app.dream.is_none() && matches!(app.view, Some(View::Heat { .. })));

        app.key(key(KeyCode::Char('m')));
        app.playing = true;
        for _ in 0..dream::ASLEEP_AFTER * 2 {
            app.second();
        }
        assert!(app.dream.is_none(), "stays up while the tape plays");
        app.key(key(KeyCode::Char('z')));
        assert!(app.dream.is_some());
        let ctrl_c = key_mod(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(app.key(ctrl_c), Action::Quit);
    }

    #[test]
    fn dna_turns_until_nobody_is_there() {
        let mut app = App::new(fixture_chats());
        app.key(key(KeyCode::Char('x')));
        assert_eq!(app.pace(), Some(LIVELY));
        for _ in 0..STILL_AFTER {
            app.second();
        }
        assert_eq!(app.pace(), None);
        app.key(key(KeyCode::Left));
        assert_eq!(app.pace(), Some(LIVELY));
    }

    #[test]
    fn the_pet_moves_only_for_a_while_and_can_be_hidden() {
        let mut app = App::new(fixture_chats());
        app.set_mood(Some(Mood::Reading));
        assert_eq!(app.pace(), Some(LIVELY));
        app.tick(Duration::from_secs(4));
        assert_eq!(app.pace(), None);
        app.set_mood(Some(Mood::Shocked));
        assert!(app.pace().is_some() && app.second());
        app.key(key(KeyCode::Char('p')));
        assert!(app.pace().is_none() && !app.second());
    }

    #[test]
    fn day_change_triggers_silence_slide_jump_and_new_year() {
        let chat = make_chat(
            "GapChat",
            &["A", "B"],
            vec![
                msg((2024, 3, 11), (10, 0), 0, "before gap", Kind::Text),
                msg((2024, 3, 20), (10, 0), 1, "after 9 day gap", Kind::Text),
                msg((2024, 3, 21), (10, 0), 0, "next day", Kind::Text),
                msg((2025, 1, 1), (0, 0), 0, "happy new year", Kind::Text),
            ],
        );
        let mut app = App::new(vec![chat]);
        app.date = d(2024, 3, 11);
        app.focus = Column::Days;
        app.last_snapshot = Some(motion::copy_rect(
            &ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 40, 10)),
            ratatui::layout::Rect::new(0, 0, 40, 10),
        ));

        // 9-day gap forward -> Silence(9)
        app.date = d(2024, 3, 11);
        app.after_key_transition((0, d(2024, 3, 11)), 600.0, Instant::now());
        let t0 = Instant::now();
        app.motion.last_day_change = None;
        app.date = d(2024, 3, 20);
        app.after_key_transition((0, d(2024, 3, 11)), 600.0, t0);
        assert!(matches!(
            app.motion.transition,
            Some(Transition::Silence { days: 9, .. })
        ));
        assert!(app.motion.new_year.is_none());

        // Going back over the 9-day gap -> DaySlide dir=-1
        app.motion.transition = None;
        app.motion.last_day_change = None;
        app.date = d(2024, 3, 11);
        app.after_key_transition((0, d(2024, 3, 20)), 600.0, t0);
        assert!(matches!(
            app.motion.transition,
            Some(Transition::DaySlide { dir: -1, .. })
        ));

        // Jump >31 days into 2025-01-01 (first message day of a non-first year) -> TimeJump + NewYear
        app.motion.transition = None;
        app.motion.last_day_change = None;
        app.date = d(2025, 1, 1);
        app.after_key_transition((0, d(2024, 3, 20)), 600.0, t0);
        assert!(matches!(
            app.motion.transition,
            Some(Transition::TimeJump { dir: 1, .. })
        ));
        assert!(matches!(
            app.motion.new_year,
            Some(motion::NewYear {
                year: 2025,
                first_year: false,
                queued: true,
                ..
            })
        ));
    }

    #[test]
    fn second_key_mid_transition_cancels_and_rapid_keys_skip() {
        let mut app = App::new(fixture_chats());
        app.focus = Column::Days;
        app.date = d(2022, 8, 12);
        app.last_snapshot = Some(motion::copy_rect(
            &ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 40, 10)),
            ratatui::layout::Rect::new(0, 0, 40, 10),
        ));

        app.key(key(KeyCode::Down)); // 2022-08-13 -> triggers DaySlide
        assert_eq!(app.date, d(2022, 8, 13));
        assert!(app.is_transitioning());

        // Second key immediately (<250ms): ends transition AND moves to 2022-08-14 without starting new backlog.
        app.key(key(KeyCode::Down));
        assert_eq!(app.date, d(2022, 8, 14));
        assert!(!app.is_transitioning());

        // Once settled, pace returns None.
        app.tick(Duration::from_secs(10));
        assert_eq!(app.pace(), None);
    }

    #[test]
    fn deleted_message_keeps_row_count_and_stats_unchanged() {
        let chat = make_chat(
            "Del",
            &["A", "B"],
            vec![
                msg(
                    (2024, 3, 10),
                    (10, 0),
                    0,
                    "This message was deleted",
                    Kind::Text,
                ),
                msg((2024, 3, 10), (10, 1), 1, "what was that", Kind::Text),
            ],
        );
        let stats_before = chat.stats().all.messages;
        let mut app = App::new(vec![chat]);
        app.date = d(2024, 3, 10);
        let rows_before = app.rows(60).len();
        assert!(app.motion.trigger_ash(0));
        assert!(!app.motion.trigger_ash(0)); // once per day visit
        assert!(app.pace().is_some());
        app.tick(Duration::from_secs(3));
        assert_eq!(app.pace(), None);
        assert_eq!(app.rows(60).len(), rows_before);
        assert_eq!(app.chats[0].stats().all.messages, stats_before);
        app.motion.leave_day();
        assert!(app.motion.trigger_ash(0));
    }
}
