use chrono::Datelike;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Column};
use crate::model::Chat;
use crate::parse::Kind;
use crate::theme::Theme;

const CHATS_W: u16 = 17;
const YEARS_W: u16 = 14;
const MONTHS_W: u16 = 20;
const DAYS_W: u16 = 22;

const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

// 5x7 bitmaps packed into 4 terminal rows using upper/lower half blocks.
const DIGITS: [[u8; 7]; 10] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ],
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
    ],
    [
        0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
    ],
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ],
    [
        0b11111, 0b10000, 0b10000, 0b11110, 0b00001, 0b00001, 0b11110,
    ],
    [
        0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
    ],
];

pub struct SongView<'a> {
    pub label: &'a str,
    pub playing: bool,
    pub at: f64,
    pub length: f64,
}

fn month_short(month: u32) -> &'static str {
    MONTH_NAMES
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("Jan")
}

fn weekday_short(wd: chrono::Weekday) -> &'static str {
    match wd {
        chrono::Weekday::Mon => "Mon",
        chrono::Weekday::Tue => "Tue",
        chrono::Weekday::Wed => "Wed",
        chrono::Weekday::Thu => "Thu",
        chrono::Weekday::Fri => "Fri",
        chrono::Weekday::Sat => "Sat",
        chrono::Weekday::Sun => "Sun",
    }
}

fn weekday_full(wd: chrono::Weekday) -> &'static str {
    match wd {
        chrono::Weekday::Mon => "Monday",
        chrono::Weekday::Tue => "Tuesday",
        chrono::Weekday::Wed => "Wednesday",
        chrono::Weekday::Thu => "Thursday",
        chrono::Weekday::Fri => "Friday",
        chrono::Weekday::Sat => "Saturday",
        chrono::Weekday::Sun => "Sunday",
    }
}

fn truncate_to_width(s: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if cw > 0 && w.saturating_add(cw) > max_width {
            break;
        }
        out.push(ch);
        w = w.saturating_add(cw);
    }
    out
}

fn truncate_ellipsis(s: &str, max_width: usize) -> String {
    if max_width == 0 {
        return String::new();
    }
    if s.width() <= max_width {
        return s.to_string();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let mut out = truncate_to_width(s, max_width - 1);
    out.push('…');
    out
}

fn scroll_window(selected: usize, total: usize, visible: usize) -> usize {
    if visible == 0 || total <= visible {
        return 0;
    }
    selected
        .saturating_sub(visible.saturating_sub(1) / 2)
        .min(total.saturating_sub(visible))
}

fn col_width(col: Column) -> u16 {
    match col {
        Column::Chats => CHATS_W,
        Column::Years => YEARS_W,
        Column::Months => MONTHS_W,
        Column::Days => DAYS_W,
        Column::Preview => 0,
    }
}

fn visible_columns(width: u16, focus: Column) -> &'static [Column] {
    if width >= 120 {
        &[
            Column::Chats,
            Column::Years,
            Column::Months,
            Column::Days,
            Column::Preview,
        ]
    } else {
        match focus {
            Column::Chats | Column::Years => &[Column::Chats, Column::Years, Column::Preview],
            Column::Months => &[Column::Years, Column::Months, Column::Preview],
            Column::Days => &[Column::Months, Column::Days, Column::Preview],
            Column::Preview => &[Column::Days, Column::Preview],
        }
    }
}

fn fmt_mmss(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        secs.floor() as u64
    } else {
        0
    };
    let mins = total / 60;
    let rem = total % 60;
    format!("{mins:02}:{rem:02}")
}

fn person_color(theme: &Theme, who: u16) -> Color {
    theme.people[usize::from(who) % theme.people.len()]
}

fn render_line(buf: &mut Buffer, rect: Rect, line: Line<'_>) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    buf.set_line(rect.x, rect.y, &line, rect.width);
}

fn fill_bg(buf: &mut Buffer, rect: Rect, bg: Color) {
    let end_y = rect.y.saturating_add(rect.height).min(buf.area.bottom());
    let end_x = rect.x.saturating_add(rect.width).min(buf.area.right());
    for y in rect.y..end_y {
        for x in rect.x..end_x {
            buf[(x, y)].set_bg(bg);
        }
    }
}

pub fn draw(f: &mut Frame, app: &mut App, theme: &Theme, song: Option<&SongView>) {
    let area = f.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    if area.width < 80 || area.height < 20 {
        draw_too_small(f.buffer_mut(), area, theme);
        return;
    }

    let buf = f.buffer_mut();

    // Vertical slices: header (row 0), rule (row 1), body, footer (last row).
    let header_rect = Rect::new(area.x, area.y, area.width, 1);
    let rule_y = area.y.saturating_add(1);
    let footer_y = area.y.saturating_add(area.height.saturating_sub(1));
    let footer_rect = Rect::new(area.x, footer_y, area.width, 1);
    let body_y = area.y.saturating_add(2);
    let body_h = footer_y.saturating_sub(body_y);

    draw_header(buf, header_rect, app, theme);
    draw_footer(buf, footer_rect, app, theme);

    // Draw horizontal rule under header.
    let rule_style = Style::default().fg(theme.line);
    for x in area.x..area.x.saturating_add(area.width) {
        buf[(x, rule_y)].set_symbol("─").set_style(rule_style);
    }

    if body_h == 0 {
        return;
    }

    let cols = visible_columns(area.width, app.focus);
    let mut x = area.x;
    let right = area.x.saturating_add(area.width);

    for (i, &col) in cols.iter().enumerate() {
        let is_last = i + 1 == cols.len();
        let w = if is_last || col == Column::Preview {
            right.saturating_sub(x)
        } else {
            col_width(col).min(right.saturating_sub(x))
        };
        let col_rect = Rect::new(x, body_y, w, body_h);

        match col {
            Column::Chats => draw_chats(buf, col_rect, app, theme),
            Column::Years => draw_years(buf, col_rect, app, theme),
            Column::Months => draw_months(buf, col_rect, app, theme),
            Column::Days => draw_days(buf, col_rect, app, theme),
            Column::Preview => draw_preview(buf, col_rect, area.height, app, theme, song),
        }

        x = x.saturating_add(w);
        if !is_last && x < right {
            buf[(x, rule_y)].set_symbol("┬").set_style(rule_style);
            for y in body_y..body_y.saturating_add(body_h) {
                buf[(x, y)].set_symbol("│").set_style(rule_style);
            }
            x = x.saturating_add(1);
        }
    }
}

fn draw_too_small(buf: &mut Buffer, area: Rect, theme: &Theme) {
    let msg = "Make the window at least 80 × 20";
    let msg_w = msg.width();
    let y = area.y.saturating_add(area.height / 2);
    let x = if usize::from(area.width) > msg_w {
        area.x
            .saturating_add(((usize::from(area.width) - msg_w) / 2) as u16)
    } else {
        area.x
    };
    let max_w = usize::from(area.width);
    let shown = truncate_to_width(msg, max_w);
    let row_rect = Rect::new(x, y, area.right().saturating_sub(x), 1);
    render_line(
        buf,
        row_rect,
        Line::from(Span::styled(shown, Style::default().fg(theme.muted))),
    );
}

fn draw_header(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let badge = "read-only, offline";
    let badge_w = badge.width();
    let title = "scrollback";
    let chat_name = app.chats.get(app.chat).map_or("—", |c| c.name.as_str());
    let path = format!(
        "{chat_name} / {} / {} / {:02}",
        app.date.year(),
        month_short(app.date.month()),
        app.date.day()
    );

    let left_prefix_w = title.width() + 2;
    let max_path_w = usize::from(rect.width).saturating_sub(left_prefix_w + badge_w + 2);
    let path_shown = truncate_ellipsis(&path, max_path_w);

    let left_line = Line::from(vec![
        Span::styled(
            title,
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(path_shown, Style::default().fg(theme.ink)),
    ]);
    render_line(buf, rect, left_line);

    if usize::from(rect.width) >= badge_w {
        let bx = rect.right().saturating_sub(badge_w as u16);
        let badge_rect = Rect::new(bx, rect.y, badge_w as u16, 1);
        render_line(
            buf,
            badge_rect,
            Line::from(Span::styled(badge, Style::default().fg(theme.muted))),
        );
    }
}

fn draw_footer(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    if let Some(notice) = app.notice.as_deref() {
        let shown = truncate_ellipsis(notice, usize::from(rect.width));
        render_line(
            buf,
            rect,
            Line::from(Span::styled(shown, Style::default().fg(theme.accent))),
        );
        return;
    }

    let items = [
        ("←→", " column  "),
        ("↑↓", " move/scroll  "),
        ("PgUp/PgDn", " scroll  "),
        ("g", " loudest  "),
        ("space", " song  "),
        ("q", " quit"),
    ];
    let key_style = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let desc_style = Style::default().fg(theme.muted);

    let mut remaining = usize::from(rect.width);
    let mut spans = Vec::new();
    for (k, desc) in items {
        let kw = k.width();
        if kw > remaining {
            break;
        }
        spans.push(Span::styled(k, key_style));
        remaining -= kw;

        let shown_desc = truncate_to_width(desc, remaining);
        let dw = shown_desc.width();
        if dw > 0 {
            spans.push(Span::styled(shown_desc, desc_style));
            remaining -= dw;
        }
        if remaining == 0 {
            break;
        }
    }
    render_line(buf, rect, Line::from(spans));
}

fn draw_col_header(buf: &mut Buffer, rect: Rect, label: &str, focused: bool, theme: &Theme) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let style = if focused {
        Style::default()
            .fg(theme.accent)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.muted)
    };
    let text = truncate_to_width(label, usize::from(rect.width.saturating_sub(1)));
    let line = Line::from(vec![Span::raw(" "), Span::styled(text, style)]);
    render_line(buf, Rect::new(rect.x, rect.y, rect.width, 1), line);
}

fn selection_style(selected: bool, focused: bool, theme: &Theme) -> (Option<Color>, Style) {
    if selected && focused {
        (
            Some(theme.accent),
            Style::default()
                .fg(theme.on_accent)
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
    } else if selected {
        (
            Some(theme.soft),
            Style::default()
                .fg(theme.accent)
                .bg(theme.soft)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        (None, Style::default().fg(theme.ink))
    }
}

fn draw_chats(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let focused = app.focus == Column::Chats;
    draw_col_header(buf, rect, "chats", focused, theme);
    let list_h = usize::from(rect.height.saturating_sub(1));
    let start = scroll_window(app.chat, app.chats.len(), list_h);
    let inner_w = usize::from(rect.width.saturating_sub(2));

    for (row, (idx, chat)) in app
        .chats
        .iter()
        .enumerate()
        .skip(start)
        .take(list_h)
        .enumerate()
    {
        let y = rect.y.saturating_add(1 + row as u16);
        let row_rect = Rect::new(rect.x, y, rect.width, 1);
        let (bg, style) = selection_style(idx == app.chat, focused, theme);
        if let Some(bg) = bg {
            fill_bg(buf, row_rect, bg);
        }
        let name = truncate_ellipsis(&chat.name, inner_w);
        render_line(
            buf,
            row_rect,
            Line::from(vec![Span::styled(" ", style), Span::styled(name, style)]),
        );
    }
}

fn draw_years(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let focused = app.focus == Column::Years;
    draw_col_header(buf, rect, "years", focused, theme);
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let years = chat.years();
    if years.is_empty() {
        return;
    }
    let max_count = years.iter().map(|&(_, c)| c).max().unwrap_or(1).max(1);
    let sel_idx = years
        .iter()
        .position(|&(y, _)| y == app.date.year())
        .unwrap_or(0);
    let list_h = usize::from(rect.height.saturating_sub(1));
    let start = scroll_window(sel_idx, years.len(), list_h);
    let bar_max = usize::from(rect.width.saturating_sub(7)).min(6);

    for (row, &(year, count)) in years.iter().skip(start).take(list_h).enumerate() {
        let y = rect.y.saturating_add(1 + row as u16);
        let row_rect = Rect::new(rect.x, y, rect.width, 1);
        let selected = year == app.date.year();
        let (bg, style) = selection_style(selected, focused, theme);
        if let Some(bg) = bg {
            fill_bg(buf, row_rect, bg);
        }

        let t = (count as f32 / max_count as f32).clamp(0.0, 1.0);
        let bar_len = if count == 0 || bar_max == 0 {
            0
        } else {
            ((count * bar_max) / max_count).max(1)
        };
        let bar = "▬".repeat(bar_len);
        let bar_style = if selected && focused {
            style
        } else if let Some(bg) = bg {
            Style::default().fg(theme.heat(t)).bg(bg)
        } else {
            Style::default().fg(theme.heat(t))
        };
        render_line(
            buf,
            row_rect,
            Line::from(vec![
                Span::styled(format!(" {year} "), style),
                Span::styled(bar, bar_style),
            ]),
        );
    }
}

fn draw_months(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let focused = app.focus == Column::Months;
    draw_col_header(buf, rect, "months", focused, theme);
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let counts = chat.months(app.date.year());
    let max_count = counts.iter().copied().max().unwrap_or(1).max(1);
    let sel_idx = app.date.month().saturating_sub(1) as usize;
    let list_h = usize::from(rect.height.saturating_sub(1));
    let start = scroll_window(sel_idx, 12, list_h);
    let bar_max = usize::from(rect.width.saturating_sub(6)).min(12);

    for (row, (idx, &count)) in counts
        .iter()
        .enumerate()
        .skip(start)
        .take(list_h)
        .enumerate()
    {
        let y = rect.y.saturating_add(1 + row as u16);
        let row_rect = Rect::new(rect.x, y, rect.width, 1);
        let selected = idx == sel_idx;
        let (bg, style) = selection_style(selected, focused, theme);
        if let Some(bg) = bg {
            fill_bg(buf, row_rect, bg);
        }

        let t = (count as f32 / max_count as f32).clamp(0.0, 1.0);
        let bar_len = if count == 0 || bar_max == 0 {
            0
        } else {
            ((count * bar_max) / max_count).max(1)
        };
        let bar = "█".repeat(bar_len);
        let bar_style = if selected && focused {
            style
        } else if let Some(bg) = bg {
            Style::default().fg(theme.heat(t)).bg(bg)
        } else {
            Style::default().fg(theme.heat(t))
        };
        let label_style = if count == 0 && !selected {
            Style::default().fg(theme.muted)
        } else {
            style
        };
        let name = month_short((idx + 1) as u32);
        render_line(
            buf,
            row_rect,
            Line::from(vec![
                Span::styled(format!(" {name} "), label_style),
                Span::styled(bar, bar_style),
            ]),
        );
    }
}

fn draw_days(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let focused = app.focus == Column::Days;
    draw_col_header(buf, rect, "days", focused, theme);
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let days = chat.days(app.date.year(), app.date.month());
    if days.is_empty() {
        return;
    }
    let max_count = days.iter().map(|&(_, c)| c).max().unwrap_or(1).max(1);
    let sel_idx = app
        .date
        .day()
        .saturating_sub(1)
        .min((days.len() - 1) as u32) as usize;
    let list_h = usize::from(rect.height.saturating_sub(1));
    let start = scroll_window(sel_idx, days.len(), list_h);

    for (row, &(date, count)) in days.iter().skip(start).take(list_h).enumerate() {
        let y = rect.y.saturating_add(1 + row as u16);
        let row_rect = Rect::new(rect.x, y, rect.width, 1);
        let selected = date == app.date;
        let (bg, style) = selection_style(selected, focused, theme);
        if let Some(bg) = bg {
            fill_bg(buf, row_rect, bg);
        }

        let left = format!(" {:02} {}", date.day(), weekday_short(date.weekday()));
        let right = if count > 0 {
            count.to_string()
        } else {
            String::new()
        };
        let t = (count as f32 / max_count as f32).clamp(0.0, 1.0);
        let left_style = if count == 0 && !selected {
            Style::default().fg(theme.muted)
        } else {
            style
        };
        let right_style = if selected && focused {
            style
        } else if let Some(bg) = bg {
            Style::default().fg(theme.heat(t)).bg(bg)
        } else {
            Style::default().fg(theme.heat(t))
        };

        let gap = usize::from(rect.width).saturating_sub(left.width() + right.width() + 1);
        render_line(
            buf,
            row_rect,
            Line::from(vec![
                Span::styled(left, left_style),
                Span::styled(" ".repeat(gap), style),
                Span::styled(right, right_style),
            ]),
        );
    }
}

fn draw_big_day(buf: &mut Buffer, rect: Rect, day: u32, theme: &Theme) -> u16 {
    let text = day.to_string();
    let style = Style::default().fg(theme.accent);
    let mut x = rect.x;
    for (idx, ch) in text.chars().enumerate() {
        let Some(d) = ch.to_digit(10) else {
            continue;
        };
        let glyph = DIGITS[d as usize];
        if idx > 0 {
            x = x.saturating_add(1);
        }
        for row in 0..4usize {
            let y = rect.y.saturating_add(row as u16);
            if y >= rect.bottom() {
                break;
            }
            let top = glyph[row * 2];
            let bot = if row * 2 + 1 < 7 {
                glyph[row * 2 + 1]
            } else {
                0
            };
            for col in 0..5u16 {
                let cx = x.saturating_add(col);
                if cx >= rect.right() {
                    break;
                }
                let mask = 1u8 << (4 - col);
                let sym = match (top & mask != 0, bot & mask != 0) {
                    (true, true) => "█",
                    (true, false) => "▀",
                    (false, true) => "▄",
                    (false, false) => " ",
                };
                buf[(cx, y)].set_symbol(sym).set_style(style);
            }
        }
        x = x.saturating_add(5);
    }
    x.saturating_sub(rect.x)
}

fn draw_preview(
    buf: &mut Buffer,
    rect: Rect,
    term_height: u16,
    app: &mut App,
    theme: &Theme,
    song: Option<&SongView>,
) {
    if rect.width < 4 || rect.height == 0 {
        app.set_preview_rows(0);
        return;
    }

    let inner = Rect::new(
        rect.x.saturating_add(1),
        rect.y,
        rect.width.saturating_sub(2),
        rect.height,
    );
    let inner_w = usize::from(inner.width);

    let chat_snapshot_idx = app.chat;
    let date = app.date;
    let msg_count = app
        .chats
        .get(chat_snapshot_idx)
        .map_or(0, |c| c.day(date).len());

    // 1. Block day number + metadata (4 rows).
    let digits_h = rect.height.min(4);
    let digits_w = draw_big_day(
        buf,
        Rect::new(inner.x, inner.y, inner.width, digits_h),
        date.day(),
        theme,
    );
    let meta_x = inner.x.saturating_add(digits_w.saturating_add(2));
    if meta_x < inner.right() {
        let meta_w = inner.right().saturating_sub(meta_x);
        let meta_rect = |row: u16| Rect::new(meta_x, inner.y.saturating_add(row), meta_w, 1);
        render_line(
            buf,
            meta_rect(0),
            Line::from(Span::styled(
                weekday_full(date.weekday()),
                Style::default().fg(theme.ink).add_modifier(Modifier::BOLD),
            )),
        );
        if digits_h > 1 {
            render_line(
                buf,
                meta_rect(1),
                Line::from(Span::styled(
                    format!("{} {}", month_short(date.month()), date.year()),
                    Style::default().fg(theme.muted),
                )),
            );
        }
        if digits_h > 2 {
            let count_label = if msg_count == 1 {
                "1 message".to_string()
            } else {
                format!("{msg_count} messages")
            };
            let count_color = if msg_count > 0 {
                theme.heat(1.0)
            } else {
                theme.muted
            };
            render_line(
                buf,
                meta_rect(2),
                Line::from(Span::styled(count_label, Style::default().fg(count_color))),
            );
        }
    }

    // Reserve bottom sections.
    let show_who = term_height >= 26;
    let show_otd = term_height >= 32;

    let song_rows = if song.is_some() { 2u16 } else { 0 };
    let shares_len = if show_who {
        app.chats
            .get(chat_snapshot_idx)
            .map_or(0, |c| c.shares(date).len().min(4))
            .max(1) as u16
    } else {
        0
    };
    let who_rows = if show_who { 2 + shares_len } else { 0 };
    let otd_len = if show_otd {
        app.chats
            .get(chat_snapshot_idx)
            .map_or(0, |c| c.on_this_day(date).len().min(2))
            .max(1) as u16
    } else {
        0
    };
    let otd_rows = if show_otd { 2 + otd_len } else { 0 };

    let header_used = digits_h.saturating_add(1).min(inner.height);
    let avail_after_header = inner.height.saturating_sub(header_used);
    let mut bottom_used = 0u16;
    let actual_song_rows = if bottom_used.saturating_add(song_rows) <= avail_after_header {
        bottom_used = bottom_used.saturating_add(song_rows);
        song_rows
    } else {
        0
    };
    let actual_otd_rows = if bottom_used.saturating_add(otd_rows) <= avail_after_header {
        bottom_used = bottom_used.saturating_add(otd_rows);
        otd_rows
    } else {
        0
    };
    let actual_who_rows = if bottom_used.saturating_add(who_rows) <= avail_after_header {
        bottom_used = bottom_used.saturating_add(who_rows);
        who_rows
    } else {
        0
    };

    let transcript_y = inner.y.saturating_add(header_used);
    let transcript_h = inner
        .height
        .saturating_sub(header_used.saturating_add(bottom_used));
    app.set_preview_rows(usize::from(transcript_h));

    // Compute sender column width and text wrap width.
    let sender_w = {
        let max_name = app.chats.get(chat_snapshot_idx).map_or(0, |c| {
            c.day(date)
                .iter()
                .filter_map(|m| c.people.get(usize::from(m.who)))
                .map(|n| n.width())
                .max()
                .unwrap_or(0)
        });
        let desired = max_name.clamp(4, 12);
        let max_allowed = inner_w.saturating_sub(15);
        desired.min(max_allowed)
    };
    let prefix_w = 6 + if sender_w > 0 { sender_w + 1 } else { 0 };
    let text_w = inner_w.saturating_sub(prefix_w).max(1);

    // Build/reuse cached wrapped lines.
    let total_lines = app.wrapped_lines(text_w).len();
    let visible_lines = usize::from(transcript_h);
    let max_scroll = total_lines.saturating_sub(visible_lines);
    if app.scroll > max_scroll {
        app.scroll = max_scroll;
    }

    // Subtle scroll indicator on metadata row 3 when transcript overflows.
    if digits_h > 3 && total_lines > visible_lines && visible_lines > 0 && meta_x < inner.right() {
        let meta_w = inner.right().saturating_sub(meta_x);
        let end = (app.scroll + visible_lines).min(total_lines);
        let label = format!("{}-{end} of {total_lines} lines", app.scroll + 1);
        let focus_hint = if app.focus == Column::Preview {
            " (scroll)"
        } else {
            ""
        };
        render_line(
            buf,
            Rect::new(meta_x, inner.y.saturating_add(3), meta_w, 1),
            Line::from(Span::styled(
                format!("{label}{focus_hint}"),
                Style::default().fg(theme.muted),
            )),
        );
    }

    // 2. Transcript rows.
    if let Some(chat) = app.chats.get(app.chat) {
        let day_msgs = chat.day(app.date);
        if day_msgs.is_empty() {
            if transcript_h > 0 {
                render_line(
                    buf,
                    Rect::new(inner.x, transcript_y, inner.width, 1),
                    Line::from(Span::styled(
                        "no messages on this day",
                        Style::default().fg(theme.muted),
                    )),
                );
            }
        } else {
            let lines = app.cached_lines();
            for (row, wl) in lines
                .iter()
                .skip(app.scroll)
                .take(visible_lines)
                .enumerate()
            {
                let y = transcript_y.saturating_add(row as u16);
                let row_rect = Rect::new(inner.x, y, inner.width, 1);
                let Some(msg) = day_msgs.get(wl.msg_index) else {
                    continue;
                };
                let text_style = match msg.kind {
                    Kind::Text => Style::default().fg(theme.ink),
                    Kind::Media => Style::default()
                        .fg(theme.muted)
                        .add_modifier(Modifier::ITALIC),
                };

                if wl.is_first {
                    let time_str = msg.at.format("%H:%M").to_string();
                    let raw_name = chat
                        .people
                        .get(usize::from(msg.who))
                        .map_or("?", String::as_str);
                    let mut spans = vec![Span::styled(
                        format!("{time_str} "),
                        Style::default().fg(theme.muted),
                    )];
                    if sender_w > 0 {
                        let name = truncate_ellipsis(raw_name, sender_w);
                        let pad = sender_w.saturating_sub(name.width());
                        spans.push(Span::styled(
                            name,
                            Style::default()
                                .fg(person_color(theme, msg.who))
                                .add_modifier(Modifier::BOLD),
                        ));
                        spans.push(Span::raw(" ".repeat(pad + 1)));
                    }
                    spans.push(Span::styled(wl.text.as_str(), text_style));
                    render_line(buf, row_rect, Line::from(spans));
                } else {
                    render_line(
                        buf,
                        row_rect,
                        Line::from(vec![
                            Span::raw(" ".repeat(prefix_w)),
                            Span::styled(wl.text.as_str(), text_style),
                        ]),
                    );
                }
            }
        }
    }

    // 3. Bottom sections laid out top-to-bottom from transcript end.
    let mut cur_y = transcript_y.saturating_add(transcript_h);
    if let Some(chat) = app.chats.get(chat_snapshot_idx) {
        if actual_who_rows > 0 {
            draw_who_talked(
                buf,
                Rect::new(inner.x, cur_y, inner.width, actual_who_rows),
                chat,
                date,
                theme,
            );
            cur_y = cur_y.saturating_add(actual_who_rows);
        }
        if actual_otd_rows > 0 {
            draw_on_this_day(
                buf,
                Rect::new(inner.x, cur_y, inner.width, actual_otd_rows),
                chat,
                date,
                theme,
            );
            cur_y = cur_y.saturating_add(actual_otd_rows);
        }
    }
    if actual_song_rows > 0
        && let Some(song) = song
    {
        draw_song_line(
            buf,
            Rect::new(inner.x, cur_y.saturating_add(1), inner.width, 1),
            song,
            theme,
        );
    }
}

fn draw_who_talked(
    buf: &mut Buffer,
    rect: Rect,
    chat: &Chat,
    date: chrono::NaiveDate,
    theme: &Theme,
) {
    if rect.height < 2 {
        return;
    }
    let header_y = rect.y.saturating_add(1);
    render_line(
        buf,
        Rect::new(rect.x, header_y, rect.width, 1),
        Line::from(Span::styled(
            "who talked",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )),
    );

    let shares = chat.shares(date);
    if shares.is_empty() {
        if rect.height > 2 {
            render_line(
                buf,
                Rect::new(rect.x, header_y.saturating_add(1), rect.width, 1),
                Line::from(Span::styled("—", Style::default().fg(theme.muted))),
            );
        }
        return;
    }

    let max_count = shares.first().map_or(1, |&(_, c)| c).max(1);
    let inner_w = usize::from(rect.width);
    let name_w = shares
        .iter()
        .take(4)
        .filter_map(|&(who, _)| chat.people.get(usize::from(who)))
        .map(|n| n.width())
        .max()
        .unwrap_or(4)
        .clamp(4, 12);
    let count_w = max_count.to_string().len();
    let bar_max = inner_w.saturating_sub(name_w + 1 + 1 + count_w).min(30);

    for (idx, &(who, count)) in shares.iter().take(4).enumerate() {
        let y = header_y.saturating_add(1 + idx as u16);
        if y >= rect.bottom() {
            break;
        }
        let raw_name = chat
            .people
            .get(usize::from(who))
            .map_or("?", String::as_str);
        let name = truncate_ellipsis(raw_name, name_w);
        let pad = name_w.saturating_sub(name.width());
        let bar_len = if bar_max == 0 {
            0
        } else {
            ((count * bar_max) / max_count).max(1)
        };
        let color = person_color(theme, who);
        render_line(
            buf,
            Rect::new(rect.x, y, rect.width, 1),
            Line::from(vec![
                Span::styled(name, Style::default().fg(color)),
                Span::raw(" ".repeat(pad + 1)),
                Span::styled("█".repeat(bar_len), Style::default().fg(color)),
                Span::styled(format!(" {count}"), Style::default().fg(theme.muted)),
            ]),
        );
    }
}

fn draw_on_this_day(
    buf: &mut Buffer,
    rect: Rect,
    chat: &Chat,
    date: chrono::NaiveDate,
    theme: &Theme,
) {
    if rect.height < 2 {
        return;
    }
    let header_y = rect.y.saturating_add(1);
    render_line(
        buf,
        Rect::new(rect.x, header_y, rect.width, 1),
        Line::from(Span::styled(
            "on this day",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )),
    );

    let hits = chat.on_this_day(date);
    if hits.is_empty() {
        if rect.height > 2 {
            render_line(
                buf,
                Rect::new(rect.x, header_y.saturating_add(1), rect.width, 1),
                Line::from(Span::styled(
                    "nothing in earlier years",
                    Style::default().fg(theme.muted),
                )),
            );
        }
        return;
    }

    let inner_w = usize::from(rect.width);
    for (idx, msg) in hits.iter().take(2).enumerate() {
        let y = header_y.saturating_add(1 + idx as u16);
        if y >= rect.bottom() {
            break;
        }
        let year_str = format!("{} ", msg.at.year());
        let raw_name = chat
            .people
            .get(usize::from(msg.who))
            .map_or("?", String::as_str);
        let name = truncate_ellipsis(raw_name, 10);
        let prefix_w = year_str.width() + name.width() + 2;
        let snippet_raw = msg.text.replace('\n', " ");
        let snippet = truncate_ellipsis(&snippet_raw, inner_w.saturating_sub(prefix_w));
        render_line(
            buf,
            Rect::new(rect.x, y, rect.width, 1),
            Line::from(vec![
                Span::styled(year_str, Style::default().fg(theme.muted)),
                Span::styled(name, Style::default().fg(person_color(theme, msg.who))),
                Span::styled(": ", Style::default().fg(theme.muted)),
                Span::styled(snippet, Style::default().fg(theme.ink)),
            ]),
        );
    }
}

fn draw_song_line(buf: &mut Buffer, rect: Rect, song: &SongView<'_>, theme: &Theme) {
    let inner_w = usize::from(rect.width);
    if inner_w == 0 || rect.height == 0 {
        return;
    }

    let icon = if song.playing { "▶" } else { "❚❚" };
    if song.length <= 0.0 || !song.length.is_finite() {
        let label = truncate_ellipsis(song.label, inner_w.saturating_sub(icon.width() + 1));
        render_line(
            buf,
            rect,
            Line::from(vec![
                Span::styled(format!("{icon} "), Style::default().fg(theme.muted)),
                Span::styled(label, Style::default().fg(theme.muted)),
            ]),
        );
        return;
    }

    let at = if song.at.is_finite() {
        song.at.clamp(0.0, song.length)
    } else {
        0.0
    };
    let clock = format!("{}/{}", fmt_mmss(at), fmt_mmss(song.length));
    let bar_w = if inner_w >= clock.width() + 24 {
        12usize
    } else if inner_w >= clock.width() + 14 {
        6usize
    } else {
        0usize
    };
    let ratio = (at / song.length).clamp(0.0, 1.0);
    let filled = (ratio * bar_w as f64).round() as usize;
    let filled = filled.min(bar_w);
    let rest = bar_w.saturating_sub(filled);

    let reserved = icon.width() + 1 + clock.width() + if bar_w > 0 { bar_w + 3 } else { 1 };
    let label = truncate_ellipsis(song.label, inner_w.saturating_sub(reserved));

    let mut spans = vec![
        Span::styled(
            format!("{icon} "),
            Style::default().fg(if song.playing {
                theme.accent
            } else {
                theme.muted
            }),
        ),
        Span::styled(label, Style::default().fg(theme.ink)),
    ];
    if bar_w > 0 {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            "━".repeat(filled),
            Style::default().fg(theme.accent),
        ));
        spans.push(Span::styled(
            "─".repeat(rest),
            Style::default().fg(theme.line),
        ));
        spans.push(Span::raw(" "));
    } else {
        spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(clock, Style::default().fg(theme.muted)));
    render_line(buf, rect, Line::from(spans));
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use unicode_width::UnicodeWidthStr;

    use super::*;
    use crate::app::Column;
    use crate::model::Chat;
    use crate::parse::{DateOrder, Kind, Message, Parsed};
    use crate::theme::Theme;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    fn msg(date: (i32, u32, u32), time: (u32, u32), who: u16, text: &str, kind: Kind) -> Message {
        Message {
            at: d(date.0, date.1, date.2)
                .and_hms_opt(time.0, time.1, 0)
                .expect("valid time"),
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

    fn buffer_row(buf: &Buffer, y: u16) -> String {
        let mut out = String::new();
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            out.push_str(sym);
            let step = sym.width().max(1) as u16;
            x = x.saturating_add(step);
        }
        out
    }

    fn buffer_text(buf: &Buffer) -> String {
        let mut out = String::new();
        for y in 0..buf.area.height {
            out.push_str(&buffer_row(buf, y));
            out.push('\n');
        }
        out
    }

    fn render(
        width: u16,
        height: u16,
        app: &mut App,
        theme: &Theme,
        song: Option<&SongView>,
    ) -> Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal
            .draw(|f| draw(f, app, theme, song))
            .expect("draw succeeds");
        terminal.backend().buffer().clone()
    }

    fn sample_app() -> App {
        let chat = make_chat(
            "Hostel Gang",
            &["Aman", "Dev", "Riya", "Zoya"],
            vec![
                msg((2020, 9, 12), (9, 0), 0, "older memory here", Kind::Text),
                msg((2021, 9, 12), (10, 0), 1, "last year memory", Kind::Text),
                msg((2022, 9, 12), (21, 14), 2, "who ate my maggi", Kind::Text),
                msg((2022, 9, 12), (21, 15), 0, "define your", Kind::Text),
                msg((2022, 9, 12), (21, 16), 1, "<Media omitted>", Kind::Media),
                msg((2022, 9, 12), (21, 17), 3, "HAHAHAHA send it", Kind::Text),
            ],
        );
        let other = make_chat(
            "Family",
            &["Maa", "Papa"],
            vec![msg((2022, 5, 1), (8, 0), 0, "good morning", Kind::Text)],
        );
        App::new(vec![chat, other])
    }

    #[test]
    fn draws_header_path_messages_and_accent_selection_at_132x38() {
        let mut app = sample_app();
        let theme = Theme::fallback();
        let buf = render(132, 38, &mut app, &theme, None);
        let text = buffer_text(&buf);

        assert!(text.contains("scrollback"), "missing title:\n{text}");
        assert!(
            text.contains("Hostel Gang / 2022 / Sep / 12"),
            "missing header path:\n{text}"
        );
        assert!(
            text.contains("read-only, offline"),
            "missing badge:\n{text}"
        );
        assert!(
            text.contains("who ate my maggi"),
            "missing message:\n{text}"
        );
        assert!(text.contains("<Media omitted>"), "missing media:\n{text}");
        assert!(text.contains("who talked"), "missing who talked:\n{text}");
        assert!(text.contains("on this day"), "missing on this day:\n{text}");
        assert!(
            text.contains("last year memory"),
            "missing OTD entry:\n{text}"
        );
        assert!(text.contains("chats"), "missing chats column:\n{text}");
        assert!(text.contains("years"), "missing years column:\n{text}");
        assert!(text.contains("months"), "missing months column:\n{text}");
        assert!(text.contains("days"), "missing days column:\n{text}");

        // Verify accent-filled selection exists for active column (Days) and soft for inactive columns.
        let mut has_accent_bg = false;
        let mut has_soft_bg = false;
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                let bg = buf[(x, y)].bg;
                if bg == theme.accent {
                    has_accent_bg = true;
                }
                if bg == theme.soft {
                    has_soft_bg = true;
                }
            }
        }
        assert!(has_accent_bg, "expected accent-filled active selection");
        assert!(has_soft_bg, "expected soft-filled inactive selection");

        // Verify background stays transparent (Color::Reset) outside selected rows.
        assert_eq!(buf[(0, 0)].bg, ratatui::style::Color::Reset);
    }

    #[test]
    fn draws_three_part_layout_at_100x30() {
        let mut app = sample_app();
        app.focus = Column::Days;
        let theme = Theme::fallback();
        let buf = render(100, 30, &mut app, &theme, None);
        let text = buffer_text(&buf);

        assert!(
            !text.contains("chats"),
            "chats should be hidden at 100 wide"
        );
        assert!(
            !text.contains("years"),
            "years should be hidden at 100 wide"
        );
        assert!(
            text.contains("months"),
            "months should be visible when focus=Days"
        );
        assert!(
            text.contains("days"),
            "days should be visible when focus=Days"
        );
        assert!(
            text.contains("who ate my maggi"),
            "preview should be visible"
        );
    }

    #[test]
    fn shows_min_size_message_below_80x20() {
        let mut app = sample_app();
        let theme = Theme::fallback();
        let buf_w = render(79, 20, &mut app, &theme, None);
        assert!(buffer_text(&buf_w).contains("Make the window at least 80 × 20"));

        let buf_h = render(80, 19, &mut app, &theme, None);
        assert!(buffer_text(&buf_h).contains("Make the window at least 80 × 20"));
    }

    #[test]
    fn drops_on_this_day_below_32_and_who_talked_below_26() {
        let mut app = sample_app();
        let theme = Theme::fallback();

        let buf_31 = render(120, 31, &mut app, &theme, None);
        let text_31 = buffer_text(&buf_31);
        assert!(
            !text_31.contains("on this day"),
            "on this day must drop below 32 tall"
        );
        assert!(
            text_31.contains("who talked"),
            "who talked should stay at 31 tall"
        );

        let buf_25 = render(120, 25, &mut app, &theme, None);
        let text_25 = buffer_text(&buf_25);
        assert!(
            !text_25.contains("on this day"),
            "on this day must drop below 26 tall"
        );
        assert!(
            !text_25.contains("who talked"),
            "who talked must drop below 26 tall"
        );
    }

    #[test]
    fn never_panics_on_tiny_terminals_empty_day_or_5000_char_message() {
        let theme = Theme::fallback();
        let mut app = sample_app();
        let _ = render(1, 1, &mut app, &theme, None);
        let _ = render(0, 0, &mut app, &theme, None);

        // Empty day
        app.date = d(2022, 9, 13);
        let buf_empty = render(120, 36, &mut app, &theme, None);
        assert!(buffer_text(&buf_empty).contains("no messages"));

        // 5,000-character unbroken message
        let long_msg = "A".repeat(5_000);
        let long_chat = make_chat(
            "Long",
            &["Alice"],
            vec![msg((2022, 1, 1), (12, 0), 0, &long_msg, Kind::Text)],
        );
        let mut long_app = App::new(vec![long_chat]);
        let buf_long = render(120, 36, &mut long_app, &theme, None);
        assert!(buffer_text(&buf_long).contains("AAAA"));
    }

    #[test]
    fn wide_cjk_and_emoji_do_not_shift_columns_or_panic() {
        let theme = Theme::fallback();
        let chat = make_chat(
            "日本語🎉",
            &["太郎🚀", "花子"],
            vec![
                msg(
                    (2022, 8, 10),
                    (9, 30),
                    0,
                    "こんにちは世界 🎉🎉🔥 テスト",
                    Kind::Text,
                ),
                msg(
                    (2022, 8, 10),
                    (9, 31),
                    1,
                    "emoji 😀😃😄😁😆😅😂🤣",
                    Kind::Text,
                ),
            ],
        );
        let mut app = App::new(vec![chat]);
        let buf = render(132, 38, &mut app, &theme, None);

        // Every separator column in the body should stay strictly aligned vertically.
        // At width >= 120: chats(17), sep(17), years(14 -> 18..32), sep(32), months(20 -> 33..53), sep(53), days(22 -> 54..76), sep(76).
        for sep_x in [17u16, 32, 53, 76] {
            let mut found = 0;
            for y in 2..36 {
                if buf[(sep_x, y)].symbol() == "│" {
                    found += 1;
                }
            }
            assert!(
                found >= 30,
                "separator at x={sep_x} shifted or broke (found {found})"
            );
        }

        // Verify the header path is present and wide characters didn't overflow line widths.
        let header_line = buffer_row(&buf, 0);
        assert!(
            header_line.contains("日本語🎉"),
            "missing wide chat name in header: {header_line:?}"
        );
        assert!(
            header_line.width() <= buf.area.width as usize,
            "header overflowed terminal width"
        );
        assert!(
            header_line.ends_with("read-only, offline"),
            "right-aligned badge shifted by wide chars: {header_line:?}"
        );
    }

    #[test]
    fn renders_song_view_playing_bar_and_status_only() {
        let mut app = sample_app();
        let theme = Theme::fallback();

        let playing = SongView {
            label: "Kesariya",
            playing: true,
            at: 75.0,
            length: 268.0,
        };
        let buf_play = render(132, 38, &mut app, &theme, Some(&playing));
        let text_play = buffer_text(&buf_play);
        assert!(text_play.contains("▶"), "missing play icon:\n{text_play}");
        assert!(
            text_play.contains("Kesariya"),
            "missing song label:\n{text_play}"
        );
        assert!(
            text_play.contains("01:15/04:28"),
            "missing elapsed/total:\n{text_play}"
        );
        assert!(
            text_play.contains('━'),
            "missing progress bar:\n{text_play}"
        );

        let no_song = SongView {
            label: "songs need a working mpv",
            playing: false,
            at: 0.0,
            length: 0.0,
        };
        let buf_none = render(132, 38, &mut app, &theme, Some(&no_song));
        let text_none = buffer_text(&buf_none);
        assert!(
            text_none.contains("songs need a working mpv"),
            "missing status message:\n{text_none}"
        );
        assert!(
            !text_none.contains("00:00/00:00"),
            "should not show clock when length <= 0"
        );
    }

    #[test]
    fn footer_shows_notice_until_cleared_then_keys() {
        let mut app = sample_app();
        let theme = Theme::fallback();
        app.notice = Some("dates read as day/month, change with --dates".into());

        let buf_notice = render(132, 38, &mut app, &theme, None);
        let footer_row = |b: &Buffer| -> String {
            let y = b.area.height - 1;
            (0..b.area.width).map(|x| b[(x, y)].symbol()).collect()
        };
        assert!(footer_row(&buf_notice).contains("dates read as day/month"));

        app.notice = None;
        let buf_keys = render(132, 38, &mut app, &theme, None);
        let footer = footer_row(&buf_keys);
        assert!(footer.contains("quit"));
        assert!(footer.contains("loudest"));
        assert!(footer.contains("song"));
    }
}
