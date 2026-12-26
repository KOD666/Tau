use chrono::{Datelike, NaiveDate};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use unicode_width::UnicodeWidthChar;

use crate::model::Chat;

const DEFAULT_PAGE_STEP: usize = 10;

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WrappedLine {
    pub msg_index: usize,
    pub is_first: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WrapCacheKey {
    chat: usize,
    date: NaiveDate,
    wrap_width: usize,
}

struct WrapCache {
    key: WrapCacheKey,
    lines: Vec<WrappedLine>,
}

pub struct App {
    pub chats: Vec<Chat>,
    pub focus: Column,
    pub chat: usize,
    pub date: NaiveDate,
    pub scroll: usize,
    pub notice: Option<String>,
    preview_rows: usize,
    wrap_cache: Option<WrapCache>,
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

impl App {
    pub fn new(chats: Vec<Chat>) -> App {
        let date = chats
            .first()
            .map(start_date_for)
            .unwrap_or_else(fallback_date);
        App {
            chats,
            focus: Column::Days,
            chat: 0,
            date,
            scroll: 0,
            notice: None,
            preview_rows: 0,
            wrap_cache: None,
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> Action {
        if k.kind == KeyEventKind::Release {
            return Action::None;
        }

        self.notice = None;

        if k.modifiers.contains(KeyModifiers::CONTROL)
            && matches!(k.code, KeyCode::Char('c') | KeyCode::Char('C'))
        {
            return Action::Quit;
        }

        match k.code {
            KeyCode::Char('q') | KeyCode::Esc => Action::Quit,
            KeyCode::Char(' ') => Action::ToggleSong,
            KeyCode::Left | KeyCode::Char('h') => {
                self.focus = match self.focus {
                    Column::Chats => Column::Chats,
                    Column::Years => Column::Chats,
                    Column::Months => Column::Years,
                    Column::Days => Column::Months,
                    Column::Preview => Column::Days,
                };
                Action::None
            }
            KeyCode::Right | KeyCode::Char('l') => {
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
                self.move_vertical(-1);
                Action::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.move_vertical(1);
                Action::None
            }
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(self.page_step());
                Action::None
            }
            KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(self.page_step());
                Action::None
            }
            KeyCode::Char('g') => {
                if let Some(loud) = self
                    .chats
                    .get(self.chat)
                    .and_then(|c| c.loudest_day(self.date.year()))
                {
                    self.date = loud;
                    self.scroll = 0;
                }
                Action::None
            }
            _ => Action::None,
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
            Column::Preview => {
                if delta < 0 {
                    self.scroll = self.scroll.saturating_sub(1);
                } else {
                    self.scroll = self.scroll.saturating_add(1);
                }
            }
            Column::Chats => self.move_chat(delta),
            Column::Years => self.move_year(delta),
            Column::Months => self.move_month(delta),
            Column::Days => self.move_day(delta),
        }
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

    pub(crate) fn set_preview_rows(&mut self, rows: usize) {
        self.preview_rows = rows;
    }

    pub(crate) fn cached_lines(&self) -> &[WrappedLine] {
        match self.wrap_cache.as_ref() {
            Some(c) => &c.lines,
            None => &[],
        }
    }

    pub(crate) fn wrapped_lines(&mut self, wrap_width: usize) -> &[WrappedLine] {
        let key = WrapCacheKey {
            chat: self.chat,
            date: self.date,
            wrap_width,
        };
        let cache_hit = self.wrap_cache.as_ref().is_some_and(|c| c.key == key);
        if !cache_hit {
            let mut lines = Vec::new();
            if let Some(chat) = self.chats.get(self.chat) {
                for (msg_index, msg) in chat.day(self.date).iter().enumerate() {
                    let wrapped = wrap_text(&msg.text, wrap_width);
                    for (i, text) in wrapped.into_iter().enumerate() {
                        lines.push(WrappedLine {
                            msg_index,
                            is_first: i == 0,
                            text,
                        });
                    }
                }
            }
            self.wrap_cache = Some(WrapCache { key, lines });
        }
        self.cached_lines()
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
    fn starts_on_loudest_day_of_latest_year_with_focus_on_days() {
        let app = App::new(fixture_chats());
        assert_eq!(app.chat, 0);
        assert_eq!(app.focus, Column::Days);
        assert_eq!(app.date, d(2022, 8, 12));
        assert_eq!(app.scroll, 0);
        assert!(app.notice.is_none());
    }

    #[test]
    fn handles_empty_chats_without_panicking() {
        let mut app = App::new(vec![]);
        assert_eq!(app.focus, Column::Days);
        assert_eq!(app.key(key(KeyCode::Down)), Action::None);
        assert_eq!(app.key(key(KeyCode::Up)), Action::None);
        assert_eq!(app.key(key(KeyCode::Char('g'))), Action::None);

        let empty_chat = make_chat("Empty", &[], vec![]);
        let mut app2 = App::new(vec![empty_chat]);
        assert_eq!(app2.focus, Column::Days);
        assert_eq!(app2.key(key(KeyCode::Down)), Action::None);
    }

    #[test]
    fn left_right_and_hl_move_focus_and_stop_at_ends() {
        let mut app = App::new(fixture_chats());
        assert_eq!(app.focus, Column::Days);

        app.key(key(KeyCode::Right));
        assert_eq!(app.focus, Column::Preview);
        app.key(key(KeyCode::Char('l')));
        assert_eq!(app.focus, Column::Preview);

        app.key(key(KeyCode::Left));
        assert_eq!(app.focus, Column::Days);
        app.key(key(KeyCode::Char('h')));
        assert_eq!(app.focus, Column::Months);
        app.key(key(KeyCode::Left));
        assert_eq!(app.focus, Column::Years);
        app.key(key(KeyCode::Char('h')));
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
        app.key(key(KeyCode::Char('j')));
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
        app.key(key(KeyCode::Char('j')));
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
        app.key(key(KeyCode::Char('j')));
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
        assert_eq!(app.key(key(KeyCode::Char(' '))), Action::ToggleSong);
        assert_eq!(app.key(key(KeyCode::Char('q'))), Action::Quit);
        assert_eq!(app.key(key(KeyCode::Esc)), Action::Quit);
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
        let first_len = app.wrapped_lines(20).len();
        let first_ptr = app.wrapped_lines(20).as_ptr();
        assert_eq!(app.wrapped_lines(20).len(), first_len);
        assert_eq!(
            app.wrapped_lines(20).as_ptr(),
            first_ptr,
            "same chat/date/width must hit cache"
        );

        let _ = app.wrapped_lines(5);
        assert_ne!(
            app.wrapped_lines(5).len(),
            first_len,
            "different width must recompute"
        );
    }
}
