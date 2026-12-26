use chrono::Datelike;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Widget};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Column, RowKind};
use crate::model::Chat;
use crate::parse::Kind;
use crate::theme::Theme;

const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Card beside the messages, and the flatter one above them in narrow windows.
const CARD_W: u16 = 23;
const CARD_H: u16 = 10;
const FLAT_CARD_W: u16 = 42;
const FLAT_CARD_H: u16 = 4;
const TIME_W: u16 = 17;
const DAY_BAR_W: u16 = 21;
/// Digits drawn with box lines, which terminals join up without gaps.
const DIGITS: [[&str; 3]; 10] = [
    ["┏━┓", "┃ ┃", "┗━┛"],
    [" ╻ ", " ┃ ", " ╹ "],
    ["╺━┓", "┏━┛", "┗━╸"],
    ["╺━┓", "╺━┫", "╺━┛"],
    ["╻ ╻", "┗━┫", "  ╹"],
    ["┏━╸", "┗━┓", "╺━┛"],
    ["┏━╸", "┣━┓", "┗━┛"],
    ["╺━┓", "  ┃", "  ╹"],
    ["┏━┓", "┣━┫", "┗━┛"],
    ["┏━┓", "┗━┫", "╺━┛"],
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

pub(crate) fn truncate_ellipsis(s: &str, max_width: usize) -> String {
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

/// Keeps the end of the text, which is the part being typed.
pub(crate) fn truncate_start(s: &str, max_width: usize) -> String {
    if s.width() <= max_width {
        return s.to_string();
    }
    let mut tail = s.chars();
    while tail.as_str().width() >= max_width.max(1) && tail.next().is_some() {}
    format!("…{}", tail.as_str())
}

fn scroll_window(selected: usize, total: usize, visible: usize) -> usize {
    if visible == 0 || total <= visible {
        return 0;
    }
    selected
        .saturating_sub(visible.saturating_sub(1) / 2)
        .min(total.saturating_sub(visible))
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

pub(crate) fn person_color(theme: &Theme, who: u16) -> Color {
    theme.people[usize::from(who) % theme.people.len()]
}

pub(crate) fn render_line(buf: &mut Buffer, rect: Rect, line: Line<'_>) {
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

/// Outer frame with a top bar and a bottom bar, as `(top, body, bottom)`.
/// Draws a hint and returns `None` when the window is too small to use.
pub(crate) fn draw_frame(
    buf: &mut Buffer,
    area: Rect,
    theme: &Theme,
) -> Option<(Rect, Rect, Rect)> {
    if area.width == 0 || area.height == 0 {
        return None;
    }
    if area.width < 80 || area.height < 20 {
        draw_too_small(buf, area, theme);
        return None;
    }
    let style = Style::default().fg(theme.line);
    draw_box(buf, area, style);
    for y in [area.y + 2, area.bottom() - 3] {
        for x in area.x + 1..area.right() - 1 {
            buf[(x, y)].set_symbol("─").set_style(style);
        }
        buf[(area.x, y)].set_symbol("├").set_style(style);
        buf[(area.right() - 1, y)].set_symbol("┤").set_style(style);
    }
    Some((
        Rect::new(area.x + 2, area.y + 1, area.width - 4, 1),
        Rect::new(area.x + 2, area.y + 3, area.width - 4, area.height - 6),
        Rect::new(area.x + 2, area.bottom() - 2, area.width - 4, 1),
    ))
}

/// Rounded box that also clears whatever was drawn under it.
pub(crate) fn draw_box(buf: &mut Buffer, rect: Rect, border: Style) {
    Clear.render(rect, buf);
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border)
        .render(rect, buf);
}

pub fn draw(f: &mut Frame, app: &mut App, theme: &Theme, song: Option<&SongView>) {
    let area = f.area();
    let buf = f.buffer_mut();
    let Some((top, body, bottom)) = draw_frame(buf, area, theme) else {
        return;
    };

    // The card sits beside the messages when there's room, above them when there isn't,
    // and shrinks to one line in short windows.
    let wide = body.width >= CARD_W + 66;
    let (card_w, card_h) = if wide {
        (CARD_W, CARD_H)
    } else if body.height >= 16 {
        (FLAT_CARD_W, FLAT_CARD_H)
    } else {
        (body.width, 1)
    };
    let card = Rect::new(body.x, body.y, card_w, card_h);
    let messages = if wide {
        Rect::new(
            card.right() + 3,
            body.y,
            body.width - card.width - 3,
            body.height,
        )
    } else {
        Rect::new(body.x, card.bottom(), body.width, body.height - card_h)
    };
    draw_messages(buf, messages, area, app, theme);
    draw_card(buf, card, app, theme);

    if app.info {
        draw_info(buf, card, body, app, theme);
    }
    draw_topbar(buf, top, body, app, theme, song);
    draw_footer(buf, bottom, app, theme);
}

fn draw_messages(buf: &mut Buffer, rect: Rect, area: Rect, app: &mut App, theme: &Theme) {
    let visible = usize::from(rect.height);
    let total = app.rows(usize::from(rect.width)).len();
    app.fit_scroll(total, visible);
    let max_scroll = total.saturating_sub(visible);

    // The clock follows a point that slides from the first line on screen to the last as
    // you scroll, so it covers the whole day.
    let point = app.scroll
        + (visible.saturating_sub(1) * app.scroll)
            .checked_div(max_scroll)
            .unwrap_or(0);
    let current = app.cached_rows().get(point).map(|r| r.msg_index);
    let time = app.chats.get(app.chat).and_then(|c| {
        let msg = c.day(app.date).get(current?)?;
        Some(msg.at.time())
    });
    app.set_clock(time);

    let muted = Style::default().fg(theme.muted);
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let msgs = chat.day(app.date);
    if msgs.is_empty() {
        let y = rect.y + rect.height / 2;
        let text = "no messages on this day";
        let x = rect.x + rect.width.saturating_sub(text.width() as u16) / 2;
        render_line(
            buf,
            Rect::new(x, y, rect.right() - x, 1),
            Line::from(Span::styled(text, muted)),
        );
        return;
    }

    for (y, row) in (rect.y..rect.bottom()).zip(app.cached_rows().iter().skip(app.scroll)) {
        let Some(msg) = msgs.get(row.msg_index) else {
            continue;
        };
        let mine = chat.me == Some(msg.who);
        let color = Style::default().fg(person_color(theme, msg.who));
        match &row.kind {
            RowKind::Gap => {}
            RowKind::Name => {
                let name = chat.people.get(usize::from(msg.who));
                let name = truncate_ellipsis(name.map_or("?", String::as_str), 30);
                let time = msg.at.format("%H:%M").to_string();
                let name_w = name.width() as u16;
                let name = Span::styled(name, color.add_modifier(Modifier::BOLD));
                if mine {
                    let w = (name_w + 7).min(rect.width);
                    let at = Rect::new(rect.right() - w, y, w, 1);
                    let time = Span::styled(format!("{time}  "), muted);
                    render_line(buf, at, Line::from(vec![time, name]));
                } else {
                    let time = Span::styled(format!("  {time}"), muted);
                    let at = Rect::new(rect.x, y, rect.width, 1);
                    render_line(buf, at, Line::from(vec![name, time]));
                }
            }
            RowKind::Text { text, block_w } => {
                let style = match msg.kind {
                    Kind::Text => Style::default().fg(theme.ink),
                    Kind::Media => muted.add_modifier(Modifier::ITALIC),
                };
                // A heavier bar marks the message the clock is showing.
                let bar = if current == Some(row.msg_index) {
                    "┃"
                } else {
                    "│"
                };
                let room = rect.width.saturating_sub(2);
                let w = (*block_w as u16).min(room);
                let (bar_x, text_x) = if mine {
                    (rect.right() - 1, rect.right() - 2 - w)
                } else {
                    (rect.x, rect.x + 2)
                };
                buf[(bar_x, y)].set_symbol(bar).set_style(color);
                render_line(
                    buf,
                    Rect::new(text_x, y, w, 1),
                    Line::from(Span::styled(text.as_str(), style)),
                );
            }
        }
    }

    // Position in the day, drawn on the frame's right edge.
    let track = usize::from(area.height - 6);
    let thumb = (visible * track / total.max(1)).clamp(1, track);
    if let Some(offset) = ((track - thumb) * app.scroll).checked_div(max_scroll) {
        for y in offset..offset + thumb {
            buf[(area.right() - 1, area.y + 3 + y as u16)]
                .set_symbol("┃")
                .set_style(Style::default().fg(theme.accent));
        }
    }
}

/// Time and date of the message being read.
fn draw_card(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let accent = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let bold = Style::default().fg(theme.ink).add_modifier(Modifier::BOLD);
    let minutes = app.clock_minutes();
    let time = minutes.map_or("--:--".into(), |m| {
        let m = m as u32;
        format!("{:02}:{:02}", m / 60, m % 60)
    });
    let day = app.date;
    let date = Span::styled(
        format!(
            "{} {:02} {} {}",
            weekday_short(day.weekday()),
            day.day(),
            month_short(day.month()),
            day.year()
        ),
        bold,
    );
    if rect.height < FLAT_CARD_H {
        let time = Span::styled(time, accent);
        render_line(buf, rect, Line::from(vec![time, Span::raw("  "), date]));
        return;
    }

    let count = app.chats.get(app.chat).map_or(0, |c| c.day(day).len());
    let plural = if count == 1 { "" } else { "s" };
    let count = Span::styled(
        format!("{count} message{plural}"),
        Style::default().fg(theme.muted),
    );
    let row = |x: u16, y: u16| Rect::new(x, y, DAY_BAR_W, 1);
    if rect.height == CARD_H {
        let (x, y) = (rect.x + 1, rect.y + 1);
        draw_big_time(buf, x + (DAY_BAR_W - TIME_W) / 2, y, &time, accent);
        for (y, span) in [(y + 4, date), (y + 5, count)] {
            let pad = DAY_BAR_W.saturating_sub(span.width() as u16) / 2;
            render_line(buf, row(x + pad, y), Line::from(span));
        }
        draw_day_bar(buf, row(x, y + 7), minutes, theme);
    } else {
        let (x, y) = (rect.x, rect.y);
        draw_big_time(buf, x, y, &time, accent);
        let x = x + TIME_W + 4;
        render_line(buf, row(x, y), Line::from(date));
        render_line(buf, row(x, y + 1), Line::from(count));
        draw_day_bar(buf, row(x, y + 2), minutes, theme);
    }
}

fn draw_big_time(buf: &mut Buffer, x: u16, y: u16, time: &str, style: Style) {
    for row in [0, 1, 2] {
        let glyphs: Vec<&str> = time
            .chars()
            .map(|ch| match ch.to_digit(10) {
                Some(d) => DIGITS[d as usize][row],
                None if row != 1 => [" ", "   "][usize::from(ch == '-')],
                None if ch == ':' => ":",
                None => "╺━╸",
            })
            .collect();
        render_line(
            buf,
            Rect::new(x, y + row as u16, TIME_W, 1),
            Line::from(Span::styled(glyphs.join(" "), style)),
        );
    }
}

/// Where the time falls between midnight and midnight.
fn draw_day_bar(buf: &mut Buffer, rect: Rect, minutes: Option<f64>, theme: &Theme) {
    let muted = Style::default().fg(theme.muted);
    let line = Style::default().fg(theme.line);
    let track = usize::from(rect.width) - 5;
    let mut spans = vec![Span::styled("0 ", muted)];
    if let Some(minutes) = minutes {
        let at = ((minutes / 1440.0 * track as f64) as usize).min(track - 1);
        let accent = Style::default().fg(theme.accent);
        spans.push(Span::styled("━".repeat(at), accent));
        spans.push(Span::styled("●", accent));
        spans.push(Span::styled("─".repeat(track - at - 1), line));
    } else {
        spans.push(Span::styled("─".repeat(track), line));
    }
    spans.push(Span::styled(" 24", muted));
    render_line(buf, rect, Line::from(spans));
}

/// Who talked and what happened on this date in earlier years, on request.
fn draw_info(buf: &mut Buffer, card: Rect, body: Rect, app: &App, theme: &Theme) {
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let shares = chat.shares(app.date).len().clamp(1, 4) as u16;
    let past = chat.on_this_day(app.date).len().clamp(1, 2) as u16;
    let height = (shares + past + 6).min(body.bottom() - card.bottom());
    let rect = Rect::new(card.x, card.bottom(), 46.min(body.width), height);
    draw_box(buf, rect, Style::default().fg(theme.line));
    let inner = Rect::new(rect.x + 2, rect.y, rect.width - 4, rect.height - 1);
    let who = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        (shares + 2).min(inner.height),
    );
    draw_who_talked(buf, who, chat, app.date, theme);
    let rest = Rect::new(
        inner.x,
        who.bottom(),
        inner.width,
        inner.bottom() - who.bottom(),
    );
    draw_on_this_day(buf, rest, chat, app.date, theme);
}

/// Chat, year, month and day. The focused one drops its list over the messages.
fn draw_topbar(
    buf: &mut Buffer,
    rect: Rect,
    body: Rect,
    app: &App,
    theme: &Theme,
    song: Option<&SongView>,
) {
    let accent = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    render_line(buf, rect, Line::from(Span::styled("tau", accent)));

    let chat_name = app.chats.get(app.chat).map_or("no chat", |c| &c.name);
    let date = app.date;
    let segments = [
        (Column::Chats, truncate_ellipsis(chat_name, 22)),
        (Column::Years, date.year().to_string()),
        (Column::Months, month_short(date.month()).to_string()),
        (
            Column::Days,
            format!("{:02} {}", date.day(), weekday_short(date.weekday())),
        ),
    ];
    let mut x = rect.x + 5;
    for (column, label) in segments {
        let focused = app.focus == column;
        let text = format!(" {label} ▾ ");
        let w = text.width() as u16;
        let (bg, style) = selection_style(focused, focused, theme);
        let at = Rect::new(x, rect.y, w, 1);
        if let Some(bg) = bg {
            fill_bg(buf, at, bg);
        }
        render_line(buf, at, Line::from(Span::styled(text, style)));
        if focused {
            draw_dropdown(buf, x, body, column, app, theme);
        }
        x += w + 1;
    }

    let room = rect.right().saturating_sub(x + 1);
    let right = Rect::new(rect.right() - room, rect.y, room, 1);
    if let Some(song) = song {
        draw_song_line(buf, right, song, theme);
    } else {
        let badge = "read-only, offline";
        let w = badge.width() as u16;
        if room >= w {
            render_line(
                buf,
                Rect::new(rect.right() - w, rect.y, w, 1),
                Line::from(Span::styled(badge, Style::default().fg(theme.muted))),
            );
        }
    }
}

fn draw_dropdown(buf: &mut Buffer, x: u16, body: Rect, column: Column, app: &App, theme: &Theme) {
    let chat = app.chats.get(app.chat);
    let (width, items) = match column {
        Column::Chats => (30, app.chats.len()),
        Column::Years => (18, chat.map_or(0, |c| c.years().len())),
        Column::Months => (24, 12),
        Column::Days => (22, 31),
        Column::Preview => return,
    };
    // Borders and the list's own heading take three rows.
    let height = (items as u16).saturating_add(3).min(body.height);
    let x = x.min(body.right().saturating_sub(width));
    let rect = Rect::new(x, body.y, width, height);
    draw_box(buf, rect, Style::default().fg(theme.accent));
    let inner = Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2);
    match column {
        Column::Chats => draw_chats(buf, inner, app, theme),
        Column::Years => draw_years(buf, inner, app, theme),
        Column::Months => draw_months(buf, inner, app, theme),
        Column::Days => draw_days(buf, inner, app, theme),
        Column::Preview => {}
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

/// Key hints, dropping whole hints from the end when the bar is narrow.
pub(crate) fn draw_keys(buf: &mut Buffer, rect: Rect, items: &[(&str, &str)], theme: &Theme) {
    let key_style = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let mut spans = Vec::new();
    let mut used = 0;
    for (key, what) in items {
        let w = key.width() + what.width() + 1;
        if used + w > usize::from(rect.width) {
            break;
        }
        spans.push(Span::styled(key.to_string(), key_style));
        spans.push(Span::styled(
            format!(" {what}   "),
            Style::default().fg(theme.muted),
        ));
        used += w + 3;
    }
    render_line(buf, rect, Line::from(spans));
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
    // Most useful first: narrow windows cut from the end.
    let (vertical, leave) = if app.focus == Column::Preview {
        ("scroll", ("q", "quit"))
    } else {
        ("choose", ("esc", "close"))
    };
    draw_keys(
        buf,
        rect,
        &[
            ("←→ f/j", "left/right"),
            ("↑↓ k/d", vertical),
            leave,
            ("o", "open"),
            ("s", "sides"),
            ("i", "info"),
            ("g", "busiest day"),
            ("space", "song"),
            ("PgUp/PgDn", "page"),
        ],
        theme,
    );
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
    fn draws_topbar_and_messages_at_132x38() {
        let mut app = sample_app();
        let theme = Theme::fallback();
        let buf = render(132, 38, &mut app, &theme, None);
        let text = buffer_text(&buf);

        assert!(text.contains("tau"), "missing title:\n{text}");
        assert!(
            text.contains("Hostel Gang ▾   2022 ▾   Sep ▾   12 Mon ▾"),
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
        assert!(text.contains("▣ Media omitted"), "missing media:\n{text}");
        // Verify background stays transparent (Color::Reset) outside selected rows.
        assert_eq!(buf[(0, 0)].bg, ratatui::style::Color::Reset);
    }

    #[test]
    fn receiver_is_left_and_sender_is_right() {
        let mut app = sample_app();
        app.chats[0].me = Some(0);
        let theme = Theme::fallback();
        for (w, h) in [(132, 38), (90, 30), (80, 20)] {
            let buf = render(w, h, &mut app, &theme, None);
            let text = buffer_text(&buf);
            let find = |needle: &str| {
                let row = text.lines().find(|l| l.contains(needle));
                let row = row.unwrap_or_else(|| panic!("no {needle:?} at {w}x{h}:\n{text}"));
                (row.find(needle).unwrap(), row.to_string())
            };
            let (_, receiver) = find("who ate my maggi");
            assert!(receiver.contains("┃ who ate my maggi"), "{receiver}");
            let (_, sender) = find("define your");
            assert!(
                sender
                    .trim_end_matches(['│', '┃'])
                    .ends_with("define your │ ")
            );
        }
    }

    #[test]
    fn focused_segment_drops_its_list_over_the_messages() {
        let mut app = sample_app();
        let theme = Theme::fallback();
        for (focus, heading, item) in [
            (Column::Chats, "chats", "Family"),
            (Column::Years, "years", "2020"),
            (Column::Months, "months", "Dec"),
            (Column::Days, "days", "13 Tue"),
        ] {
            app.focus = Column::Preview;
            let closed = buffer_text(&render(100, 40, &mut app, &theme, None));
            assert!(!closed.contains(heading));
            app.focus = focus;
            let buf = render(100, 40, &mut app, &theme, None);
            let open = buffer_text(&buf);
            assert!(open.contains(heading) && open.contains(item), "{open}");
            assert!(buf.content().iter().any(|c| c.bg == theme.accent));
        }
    }

    #[test]
    fn card_shows_date_and_a_time_that_follows_scrolling() {
        let msgs = (0..60)
            .map(|i| {
                msg(
                    (2022, 9, 12),
                    (9 + i / 6, 0),
                    (i % 2) as u16,
                    "x",
                    Kind::Text,
                )
            })
            .collect();
        let mut app = App::new(vec![make_chat("Two", &["A", "B"], msgs)]);
        let theme = Theme::fallback();
        let top = buffer_text(&render(120, 30, &mut app, &theme, None));
        assert!(top.contains("Mon 12 Sep 2022"), "{top}");
        assert!(top.contains("┏━┓ ┏━┓   ┏━┓ ┏━┓"), "{top}");
        assert!(top.contains("0 ━━━━━━●───"), "{top}");
        assert_eq!(app.clock_minutes(), Some(540.0));

        app.scroll = usize::MAX;
        render(120, 30, &mut app, &theme, None);
        assert!(app.animating());
        app.tick(std::time::Duration::from_secs(5));
        assert_eq!(app.clock_minutes(), Some(1080.0));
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
    fn details_open_on_request() {
        let mut app = sample_app();
        let theme = Theme::fallback();
        let closed = buffer_text(&render(120, 38, &mut app, &theme, None));
        assert!(!closed.contains("who talked"));
        app.info = true;
        let open = buffer_text(&render(120, 38, &mut app, &theme, None));
        for want in ["who talked", "on this day", "last year memory"] {
            assert!(open.contains(want), "missing {want}:\n{open}");
        }
        for (w, h) in [(80, 20), (80, 24), (200, 60)] {
            render(w, h, &mut app, &theme, None);
        }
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

        // Wide characters must not push the frame around.
        for y in 3..35 {
            assert_eq!(buf[(0, y)].symbol(), "│");
            assert_eq!(buf[(131, y)].symbol(), "│");
        }
        let topbar = buffer_row(&buf, 1);
        assert!(topbar.contains("日本語🎉"), "missing chat name: {topbar:?}");
        assert!(
            topbar.ends_with("read-only, offline │"),
            "badge shifted: {topbar:?}"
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
            let y = b.area.height - 2;
            (0..b.area.width).map(|x| b[(x, y)].symbol()).collect()
        };
        assert!(footer_row(&buf_notice).contains("dates read as day/month"));

        app.notice = None;
        let buf_keys = render(132, 38, &mut app, &theme, None);
        let footer = footer_row(&buf_keys);
        assert!(footer.contains("quit"));
        assert!(footer.contains("busiest"));
        assert!(footer.contains("song"));
    }
}
