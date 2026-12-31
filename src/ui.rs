use chrono::Datelike;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Widget};
use ratatui_image::Image;
use ratatui_image::sliced::{SignedPosition, SlicedImage};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Column, FunnySort, Record, RowKind};
use crate::backdrop::{self, Backdrop};
use crate::command;
use crate::dream;
use crate::fun::{self, Slang};
use crate::media::{
    self, CacheKey, CachedImage, MediaEngine, MediaFilter, MediaKind, MediaRequest,
};
use crate::model::Chat;
use crate::motion::{self, ClockOverride, PetOverride, Transition};
use crate::parse::Kind;
use crate::pet::{self, Mood, Pet};
use crate::stats::{Totals, short_number};
use crate::theme::Theme;
use crate::views::{self, Scene, View};

const MONTH_NAMES: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Card beside the messages, and the flatter one above them in narrow windows.
const CARD_W: u16 = 26;
const CARD_H: u16 = 10;
const FLAT_CARD_W: u16 = 42;
const FLAT_CARD_H: u16 = 4;
const TIME_W: u16 = 17;
const DAY_BAR_W: u16 = 21;
/// The shortest panel of numbers that has room for the pet.
const PET_PANEL_H: u16 = 12;
/// Digits drawn with box lines, which terminals join up without gaps.
pub(crate) const DIGITS: [[&str; 3]; 10] = [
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

pub(crate) fn month_short(month: u32) -> &'static str {
    MONTH_NAMES
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("Jan")
}

pub(crate) fn weekday_short(wd: chrono::Weekday) -> &'static str {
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

pub(crate) fn scroll_window(selected: usize, total: usize, visible: usize) -> usize {
    if visible == 0 || total <= visible {
        return 0;
    }
    selected
        .saturating_sub(visible.saturating_sub(1) / 2)
        .min(total.saturating_sub(visible))
}

pub(crate) fn fmt_mmss(secs: f64) -> String {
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

pub(crate) fn fill_bg(buf: &mut Buffer, rect: Rect, bg: Color) {
    let end_y = rect.y.saturating_add(rect.height).min(buf.area.bottom());
    let end_x = rect.x.saturating_add(rect.width).min(buf.area.right());
    for y in rect.y..end_y {
        for x in rect.x..end_x {
            buf[(x, y)].set_bg(bg);
        }
    }
}

/// Whether the window can be used at all; draws a hint when it is too small.
pub(crate) fn big_enough(buf: &mut Buffer, area: Rect, theme: &Theme) -> bool {
    let enough = area.width >= 80 && area.height >= 20;
    if !enough && !area.is_empty() {
        draw_too_small(buf, area, theme);
    }
    enough
}

/// Outer frame with a top bar and a bottom bar, as `(top, body, bottom)`.
/// Draws a hint and returns `None` when the window is too small to use.
pub(crate) fn draw_frame(
    buf: &mut Buffer,
    area: Rect,
    theme: &Theme,
) -> Option<(Rect, Rect, Rect)> {
    if !big_enough(buf, area, theme) {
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

/// Image queued to be rendered AFTER `backdrop::paint` and overlay checks.
struct PendingImage {
    key: CacheKey,
    clip: Rect,
    /// Relative draw position inside `clip` (negative `y` slices top rows).
    pos: SignedPosition,
    /// If true, right-align within `clip` using the encoded image width.
    right_align: bool,
    /// If true, center within `clip` (fullscreen viewer & media wall tiles).
    center: bool,
    /// Row inside `clip` where a short fallback label should go if not ready/error.
    fallback_y: u16,
    fallback_label: String,
    fallback_w: u16,
}

fn rects_intersect(a: Rect, b: Rect) -> bool {
    a.width > 0
        && a.height > 0
        && b.width > 0
        && b.height > 0
        && a.x < b.right()
        && b.x < a.right()
        && a.y < b.bottom()
        && b.y < a.bottom()
}

pub fn draw(f: &mut Frame, app: &mut App, theme: &Theme, song: Option<&SongView>) {
    draw_with_media(f, app, theme, song, None);
}

/// 3-row miniature of tau's curved block logo from `onboard.rs` for the T4 masthead.
const MASTHEAD_LOGO: [&str; 3] = ["▗█████▌", "  ██   ", "  ▝██▛ "];
const MASTHEAD_LOGO_W: u16 = 9;

fn draw_masthead_logo(buf: &mut Buffer, rect: Rect, theme: &Theme) {
    if rect.height < 3 || rect.width <= MASTHEAD_LOGO_W {
        return;
    }
    for (i, line) in MASTHEAD_LOGO.iter().enumerate() {
        let color = theme.accent_fade(i as f32 / 2.0);
        render_line(
            buf,
            Rect::new(rect.x, rect.y + i as u16, 7, 1),
            Line::from(Span::styled(
                *line,
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )),
        );
    }
}

/// Two-tier editorial masthead frame (`T4`) on tall windows (`height >= 24`),
/// falling back to the compact 1-row frame on short windows like 80×20.
fn draw_frame_masthead(buf: &mut Buffer, area: Rect, theme: &Theme) -> Option<(Rect, Rect, Rect)> {
    if area.height < 24 {
        return draw_frame(buf, area, theme);
    }
    if !big_enough(buf, area, theme) {
        return None;
    }
    let style = Style::default().fg(theme.line);
    draw_box(buf, area, style);
    // Double hairline rule starts after the 3-row tau logo emblem.
    let rule_start = area.x + 2 + MASTHEAD_LOGO_W;
    for x in rule_start..area.right() - 1 {
        buf[(x, area.y + 2)].set_symbol("═").set_style(style);
    }
    for x in area.x + 1..area.right() - 1 {
        buf[(x, area.y + 4)].set_symbol("─").set_style(style);
        buf[(x, area.bottom() - 3)].set_symbol("─").set_style(style);
    }
    buf[(area.right() - 1, area.y + 2)]
        .set_symbol("╡")
        .set_style(style);
    for y in [area.y + 4, area.bottom() - 3] {
        buf[(area.x, y)].set_symbol("├").set_style(style);
        buf[(area.right() - 1, y)].set_symbol("┤").set_style(style);
    }
    Some((
        Rect::new(area.x + 2, area.y + 1, area.width - 4, 3),
        Rect::new(area.x + 2, area.y + 5, area.width - 4, area.height - 8),
        Rect::new(area.x + 2, area.bottom() - 2, area.width - 4, 1),
    ))
}

pub fn draw_with_media(
    f: &mut Frame,
    app: &mut App,
    theme: &Theme,
    song: Option<&SongView>,
    media: Option<&mut MediaEngine>,
) {
    let area = f.area();
    let buf = f.buffer_mut();
    if let Some(dream) = &app.dream {
        dream.draw(buf, area, theme);
        return;
    }
    let Some((top, full, bottom)) = draw_frame_masthead(buf, area, theme) else {
        return;
    };

    if let Some(msg_index) = app.fullscreen_media {
        let mut pending = Vec::new();
        let mut wanted = Vec::new();
        draw_fullscreen_media(
            buf,
            top,
            full,
            app,
            msg_index,
            theme,
            &mut pending,
            &mut wanted,
        );
        let hour = app.clock_minutes().map_or(12.0, |m| m as f32 / 60.0);
        backdrop::paint(buf, area, full, app.backdrop, hour, app.beat, theme);
        draw_footer(buf, bottom, app, theme);
        if app.backdrop == Backdrop::Sky {
            backdrop::fill_popups(buf, area, theme);
        }
        if let Some(engine) = media {
            engine.set_wanted(wanted);
            render_pending_images(buf, &pending, &[], engine, theme);
        }
        return;
    }

    // Reserve the right 44-col slot for C1 command/result panel, or for A3 side preview
    // ONLY when a real visual media message is actually visible on screen.
    let side_w = command::PANEL_W;
    let can_reflow = full.width > side_w + 76;
    let images_on = media.as_deref().is_some_and(MediaEngine::enabled);
    let reading_plain = app.view.is_none() && !app.has_side_panel();
    let preview_active = if reading_plain && images_on && can_reflow {
        let wide = full.width >= CARD_W + 63;
        let msg_w = if wide {
            full.width - CARD_W - 3
        } else {
            full.width
        };
        let msg_h = if wide {
            full.height
        } else if full.height >= 16 {
            full.height - FLAT_CARD_H
        } else {
            full.height - 1
        };
        let vis = usize::from(msg_h);
        let total = app.rows(usize::from(msg_w)).len();
        let max_scroll = total.saturating_sub(vis);
        let start = app.scroll.min(max_scroll);
        let mut lo = usize::MAX;
        let mut hi = 0usize;
        let mut any = false;
        for r in app.cached_rows().iter().skip(start).take(vis) {
            lo = lo.min(r.msg_index);
            hi = hi.max(r.msg_index);
            any = true;
        }
        any && app.chats.get(app.chat).is_some_and(|chat| {
            let msgs = chat.day(app.date);
            let end = hi.min(msgs.len().saturating_sub(1));
            msgs.iter()
                .enumerate()
                .take(end + 1)
                .skip(lo)
                .any(|(_, m)| {
                    media::parse_ref(m).is_some_and(|mr| {
                        mr.kind.is_visual()
                            && mr.name.is_some_and(|n| chat.media.resolve(n).is_some())
                    })
                })
        })
    } else {
        false
    };
    let mut body = full;
    if (app.has_side_panel() && can_reflow) || preview_active {
        body.width -= side_w + 1;
    }
    let side = Rect::new(full.right() - side_w, full.y, side_w, full.height);
    let mut overlays = Vec::new();
    if app.has_side_panel() && !can_reflow {
        overlays.push(side);
    }
    let mut pending = Vec::new();
    let mut wanted = Vec::new();

    let hour = |app: &App| app.clock_minutes().map_or(12.0, |m| m as f32 / 60.0);
    if let (Some(view), Some(chat)) = (&mut app.view, app.chats.get(app.chat)) {
        let year = app.date.year();
        let title = view.title(year);
        if let View::Media {
            filter,
            selected,
            cols,
        } = view
        {
            draw_media_wall(
                buf,
                body,
                chat,
                app.chat,
                filter,
                selected,
                cols,
                media.as_deref(),
                theme,
                &mut pending,
                &mut wanted,
            );
        } else {
            let scene = Scene {
                chat,
                year,
                age: app.view_age,
                theme,
                song,
            };
            views::draw(buf, body, view, &scene);
        }
        backdrop::paint(buf, area, full, app.backdrop, hour(app), app.beat, theme);
        draw_view_masthead(buf, top, &chat.name, &title, year, theme);
    } else {
        let preview_msg = draw_reading(buf, area, body, app, theme, preview_active);
        if preview_active && preview_msg.is_some() {
            draw_media_side_preview(
                buf,
                side,
                app,
                preview_msg,
                theme,
                &mut pending,
                &mut wanted,
            );
        }
        backdrop::paint(buf, area, full, app.backdrop, hour(app), app.beat, theme);
        if let Some(drop_rect) = draw_topbar(buf, top, body, app, theme, song) {
            overlays.push(drop_rect);
        }
    }
    if let Some(palette) = &app.palette {
        command::draw(buf, side, palette, theme);
    } else if app.info {
        draw_info(buf, side, app, theme);
    } else if let Some(record) = app.record {
        draw_record(buf, side, record, app, theme);
    } else if app.funny.is_some() {
        draw_funny(buf, side, app, theme);
    }
    draw_footer(buf, bottom, app, theme);
    if app.backdrop == Backdrop::Sky {
        backdrop::fill_popups(buf, area, theme);
    }
    if let Some(engine) = media {
        if app.motion.is_transitioning() {
            // Hide pending images while a day transition runs to avoid stale sixel pixels.
            engine.set_wanted(Vec::new());
        } else {
            engine.set_wanted(wanted);
            render_pending_images(buf, &pending, &overlays, engine, theme);
        }
    }
}

fn draw_view_masthead(
    buf: &mut Buffer,
    rect: Rect,
    chat_name: &str,
    title: &str,
    year: i32,
    theme: &Theme,
) {
    let accent = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let muted = Style::default().fg(theme.muted);
    let ink = Style::default().fg(theme.ink).add_modifier(Modifier::BOLD);
    if rect.height < 3 {
        let crumb = Line::from(vec![
            Span::styled("τ  ", accent),
            Span::styled(truncate_ellipsis(chat_name, 30), ink),
            Span::styled(" › ", muted),
            Span::styled(title, ink),
        ]);
        render_line(buf, Rect::new(rect.x, rect.y, rect.width, 1), crumb);
        return;
    }
    draw_masthead_logo(buf, rect, theme);
    let tx = rect.x + MASTHEAD_LOGO_W;
    let tw = rect.width.saturating_sub(MASTHEAD_LOGO_W);
    let upper = truncate_ellipsis(&chat_name.to_uppercase(), 34);
    render_line(
        buf,
        Rect::new(tx, rect.y, tw, 1),
        Line::from(Span::styled(upper, ink)),
    );
    let right = format!("{year}");
    let rw = right.width() as u16;
    if tw > rw + 2 {
        render_line(
            buf,
            Rect::new(rect.right() - rw, rect.y, rw, 1),
            Line::from(Span::styled(right, muted)),
        );
    }
    let row2 = Line::from(Span::styled(truncate_ellipsis(title, usize::from(tw)), ink));
    render_line(buf, Rect::new(tx, rect.y + 2, tw, 1), row2);
}

/// A3: Side preview card following the media message nearest the clock.
#[allow(clippy::too_many_arguments)]
fn draw_media_side_preview(
    buf: &mut Buffer,
    rect: Rect,
    app: &App,
    msg_index: Option<usize>,
    theme: &Theme,
    pending: &mut Vec<PendingImage>,
    wanted: &mut Vec<MediaRequest>,
) {
    let muted = Style::default().fg(theme.muted);
    let ink = Style::default().fg(theme.ink);
    let accent = Style::default().fg(theme.accent);
    let Some(msg_index) = msg_index else {
        return;
    };
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let Some(msg) = chat.messages().get(msg_index) else {
        return;
    };
    let Some(mref) = media::parse_ref(msg) else {
        return;
    };
    let content = draw_side_panel_shell(
        buf,
        rect,
        match mref.kind {
            MediaKind::Video => "Video preview",
            MediaKind::Sticker => "Sticker",
            MediaKind::Gif => "GIF",
            _ => "Preview",
        },
        theme,
    );
    if content.height < 4 || content.width == 0 {
        return;
    }
    let meta_lines: u16 = if mref.caption.is_some() { 3 } else { 2 };
    let img_h = content.height.saturating_sub(meta_lines + 1).max(1);
    let img_area = Rect::new(content.x, content.y, content.width, img_h);

    if let Some(entry) = mref.name.and_then(|n| chat.media.resolve(n)) {
        let key = CacheKey {
            chat: app.chat,
            msg_index,
            max_w: img_area.width.max(1),
            max_h: img_area.height.max(1),
            fullscreen: false,
        };
        wanted.push(MediaRequest {
            key: key.clone(),
            kind: mref.kind,
            entry,
        });
        let label = if mref.kind == MediaKind::Video {
            "▶ Video".into()
        } else {
            format!("▣ {}…", mref.kind.label())
        };
        pending.push(PendingImage {
            key,
            clip: img_area,
            pos: SignedPosition::from((0, 0)),
            right_align: false,
            center: true,
            fallback_y: img_area.y + img_area.height / 2,
            fallback_label: label,
            fallback_w: img_area.width,
        });
    }

    let mut y = img_area.bottom() + 1;
    let w = usize::from(content.width);
    if let Some(cap) = mref.caption
        && y < content.bottom()
    {
        render_line(
            buf,
            Rect::new(content.x, y, content.width, 1),
            Line::from(Span::styled(
                truncate_ellipsis(&cap.replace('\n', " "), w),
                ink,
            )),
        );
        y += 1;
    }
    if y < content.bottom() {
        let sender = chat
            .people
            .get(usize::from(msg.who))
            .map_or("?", String::as_str);
        let when = msg.at.format("%d %b %Y, %H:%M");
        render_line(
            buf,
            Rect::new(content.x, y, content.width, 1),
            Line::from(Span::styled(
                truncate_ellipsis(&format!("{sender}, {when}"), w),
                muted,
            )),
        );
        y += 1;
    }
    if y < content.bottom() {
        render_line(
            buf,
            Rect::new(content.x, y, content.width, 1),
            Line::from(Span::styled(
                truncate_ellipsis("follows the message · enter open", w),
                accent,
            )),
        );
    }
}

fn render_pending_images(
    buf: &mut Buffer,
    pending: &[PendingImage],
    overlays: &[Rect],
    engine: &MediaEngine,
    theme: &Theme,
) {
    let muted = Style::default()
        .fg(theme.muted)
        .add_modifier(Modifier::ITALIC);
    for item in pending {
        if overlays.iter().any(|ov| rects_intersect(item.clip, *ov)) {
            continue;
        }
        let mut drew = false;
        let mut fallback: Option<String> = None;
        engine.with_cached(&item.key, |cached| match cached {
            CachedImage::Sliced { proto, size, .. } => {
                let mut pos = item.pos;
                if item.center {
                    pos.x = (item.clip.width.saturating_sub(size.width) / 2) as i16;
                    pos.y = (item.clip.height.saturating_sub(size.height) / 2) as i16;
                } else if item.right_align {
                    pos.x = item.clip.width.saturating_sub(size.width) as i16;
                }
                SlicedImage::new(proto, pos).render(item.clip, buf);
                drew = true;
            }
            CachedImage::Full { proto, size, .. } => {
                let x = if item.center {
                    item.clip.x + item.clip.width.saturating_sub(size.width) / 2
                } else if item.right_align {
                    item.clip.right().saturating_sub(size.width)
                } else {
                    item.clip.x
                };
                let y = if item.center {
                    item.clip.y + item.clip.height.saturating_sub(size.height) / 2
                } else {
                    item.clip.y
                };
                let dst = Rect::new(x, y, size.width, size.height).intersection(item.clip);
                if proto.needs_placeholder(dst).is_none() {
                    Image::new(proto).render(dst, buf);
                    drew = true;
                } else {
                    fallback = Some("window too small".into());
                }
            }
            CachedImage::Error(reason) => {
                fallback = Some(reason.clone());
            }
        });
        if !drew {
            let text = fallback.as_deref().unwrap_or(item.fallback_label.as_str());
            let shown = truncate_ellipsis(text, usize::from(item.fallback_w));
            let y = item.fallback_y;
            if y >= item.clip.y && y < item.clip.bottom() {
                let x = if item.right_align {
                    item.clip.right().saturating_sub(shown.width() as u16)
                } else if item.center {
                    item.clip.x + item.clip.width.saturating_sub(shown.width() as u16) / 2
                } else {
                    item.clip.x
                };
                let w = item.clip.right().saturating_sub(x).min(item.fallback_w);
                render_line(
                    buf,
                    Rect::new(x, y, w, 1),
                    Line::from(Span::styled(shown, muted)),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_fullscreen_media(
    buf: &mut Buffer,
    top: Rect,
    body: Rect,
    app: &App,
    msg_index: usize,
    theme: &Theme,
    pending: &mut Vec<PendingImage>,
    wanted: &mut Vec<MediaRequest>,
) {
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let Some(msg) = chat.messages().get(msg_index) else {
        return;
    };
    let name = chat
        .people
        .get(usize::from(msg.who))
        .map_or("?", String::as_str);
    let when = msg.at.format("%d %b %Y, %H:%M").to_string();
    if top.height >= 3 {
        draw_masthead_logo(buf, top, theme);
        let tx = top.x + MASTHEAD_LOGO_W;
        let tw = top.width.saturating_sub(MASTHEAD_LOGO_W);
        let upper = truncate_ellipsis(&chat.name.to_uppercase(), 34);
        render_line(
            buf,
            Rect::new(tx, top.y, tw, 1),
            Line::from(Span::styled(
                upper,
                Style::default().fg(theme.ink).add_modifier(Modifier::BOLD),
            )),
        );
        render_line(
            buf,
            Rect::new(tx, top.y + 2, tw, 1),
            Line::from(Span::styled(
                truncate_ellipsis(&format!("{name}, {when}"), usize::from(tw)),
                Style::default().fg(theme.ink).add_modifier(Modifier::BOLD),
            )),
        );
    } else {
        let crumb = Line::from(vec![
            Span::styled("τ  ", Style::default().fg(theme.accent)),
            Span::styled(
                truncate_ellipsis(&chat.name, 26),
                Style::default().fg(theme.ink),
            ),
            Span::styled(" › ", Style::default().fg(theme.muted)),
            Span::styled(
                truncate_ellipsis(&format!("{name}, {when}"), 40),
                Style::default().fg(theme.ink),
            ),
        ]);
        render_line(buf, top, crumb.style(Modifier::BOLD));
    }

    let Some(mref) = media::parse_ref(msg) else {
        return;
    };
    let cap_h = u16::from(mref.caption.is_some());
    let img_area = Rect::new(
        body.x,
        body.y,
        body.width,
        body.height.saturating_sub(cap_h + u16::from(cap_h > 0)),
    );
    if let Some(caption) = mref.caption {
        let cap_y = body.bottom().saturating_sub(1);
        let text = truncate_ellipsis(&caption.replace('\n', " "), usize::from(body.width));
        let x = body.x + body.width.saturating_sub(text.width() as u16) / 2;
        render_line(
            buf,
            Rect::new(x, cap_y, body.right().saturating_sub(x), 1),
            Line::from(Span::styled(text, Style::default().fg(theme.ink))),
        );
    }
    if let Some(entry) = mref.name.and_then(|n| chat.media.resolve(n)) {
        let key = CacheKey {
            chat: app.chat,
            msg_index,
            max_w: img_area.width.max(1),
            max_h: img_area.height.max(1),
            fullscreen: true,
        };
        wanted.push(MediaRequest {
            key: key.clone(),
            kind: mref.kind,
            entry,
        });
        pending.push(PendingImage {
            key,
            clip: img_area,
            pos: SignedPosition::from((0, 0)),
            right_align: false,
            center: true,
            fallback_y: img_area.y + img_area.height / 2,
            fallback_label: "loading…".into(),
            fallback_w: img_area.width,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_media_wall(
    buf: &mut Buffer,
    rect: Rect,
    chat: &Chat,
    chat_idx: usize,
    filter: &mut MediaFilter,
    selected: &mut usize,
    cols_out: &mut usize,
    media: Option<&MediaEngine>,
    theme: &Theme,
    pending: &mut Vec<PendingImage>,
    wanted: &mut Vec<MediaRequest>,
) {
    let all_items = chat.media_items();
    let accent = Style::default().fg(theme.accent);
    let muted = Style::default().fg(theme.muted);
    let ink = Style::default().fg(theme.ink);
    if !views::media_has_any_present(all_items) {
        let msg = "this export has no media, export again with Include media";
        let shown = truncate_ellipsis(msg, usize::from(rect.width));
        let y = rect.y + rect.height / 2;
        let x = rect.x + rect.width.saturating_sub(shown.width() as u16) / 2;
        render_line(
            buf,
            Rect::new(x, y, rect.right().saturating_sub(x), 1),
            Line::from(Span::styled(shown, muted)),
        );
        return;
    }

    // Filter tabs with counts.
    let counts = views::media_filter_counts(all_items);
    let mut tab_spans = Vec::new();
    for (i, f) in MediaFilter::ALL.into_iter().enumerate() {
        if i > 0 {
            tab_spans.push(Span::raw("  "));
        }
        let label = format!(" {} {} ", f.label(), short_number(counts[i]));
        let style = if f == *filter {
            Style::default()
                .fg(theme.on_accent)
                .bg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            muted
        };
        tab_spans.push(Span::styled(label, style));
    }
    render_line(
        buf,
        Rect::new(rect.x, rect.y, rect.width, 1),
        Line::from(tab_spans),
    );

    let items = views::filtered_media_items(all_items, *filter);
    if items.is_empty() {
        let msg = format!("no {} in this export", filter.label().to_lowercase());
        let y = rect.y + rect.height / 2;
        let x = rect.x + rect.width.saturating_sub(msg.width() as u16) / 2;
        render_line(
            buf,
            Rect::new(x, y, rect.right().saturating_sub(x), 1),
            Line::from(Span::styled(msg, muted)),
        );
        return;
    }

    if *selected >= items.len() {
        *selected = items.len() - 1;
    }

    let grid_top = rect.y + 2;
    let grid_h = rect.bottom().saturating_sub(grid_top);
    if grid_h < 4 || rect.width < 16 {
        return;
    }
    let gap_x: u16 = 2;
    let cols = (usize::from(rect.width + gap_x) / 22).clamp(2, 6);
    *cols_out = cols;
    let tile_w = ((rect
        .width
        .saturating_sub(gap_x * (cols.saturating_sub(1) as u16)))
        / cols as u16)
        .max(12);
    let tile_h: u16 = if grid_h <= 12 { 5 } else { 7 };

    // Build month-grouped virtual rows: Heading(year, month, count) | Row(start_idx, len).
    enum GridRow {
        Heading(i32, u32, usize),
        Tiles(Vec<usize>),
    }
    let mut rows: Vec<GridRow> = Vec::new();
    let mut sel_row: usize = 0;
    let mut i = 0;
    while i < items.len() {
        let (y, m) = (items[i].year, items[i].month);
        let start = i;
        while i < items.len() && (items[i].year, items[i].month) == (y, m) {
            i += 1;
        }
        rows.push(GridRow::Heading(y, m, i - start));
        let mut idx = start;
        while idx < i {
            let end = (idx + cols).min(i);
            if (*selected) >= idx && (*selected) < end {
                sel_row = rows.len();
            }
            rows.push(GridRow::Tiles((idx..end).collect()));
            idx = end;
        }
    }

    // Compute pixel/row offset for scrolling so the selected row stays visible.
    let mut row_ys = Vec::with_capacity(rows.len());
    let mut cur_y: usize = 0;
    for r in &rows {
        row_ys.push(cur_y);
        cur_y += match r {
            GridRow::Heading(..) => 1,
            GridRow::Tiles(_) => usize::from(tile_h) + 1,
        };
    }
    let view_h = usize::from(grid_h);
    let sel_y = row_ys[sel_row];
    let sel_h = usize::from(tile_h);
    let scroll_y = if sel_y + sel_h <= view_h {
        0
    } else {
        (sel_y + sel_h).saturating_sub(view_h)
    };
    let preload_end = scroll_y + view_h * 2;
    let images_on = media.is_some_and(MediaEngine::enabled);

    let mut ahead_wanted = Vec::new();
    let msgs = chat.messages();
    for (r_idx, r) in rows.iter().enumerate() {
        let ry = row_ys[r_idx];
        let rh = match r {
            GridRow::Heading(..) => 1,
            GridRow::Tiles(_) => usize::from(tile_h),
        };
        if ry + rh <= scroll_y || ry >= preload_end {
            continue;
        }
        let on_screen = ry >= scroll_y && ry + rh <= scroll_y + view_h;
        match r {
            GridRow::Heading(y, m, count) => {
                if on_screen {
                    let sy = grid_top + (ry - scroll_y) as u16;
                    let month_name = format!("{} {y}", month_short(*m));
                    render_line(
                        buf,
                        Rect::new(rect.x, sy, rect.width, 1),
                        Line::from(vec![
                            Span::styled(month_name, ink.add_modifier(Modifier::BOLD)),
                            Span::styled(format!("  {count}"), muted),
                        ]),
                    );
                }
            }
            GridRow::Tiles(indices) => {
                for (col, &item_idx) in indices.iter().enumerate() {
                    let item = items[item_idx];
                    let is_sel = item_idx == *selected;
                    let tx = rect.x + (col as u16) * (tile_w + gap_x);
                    let inner_w = tile_w.saturating_sub(2);
                    let inner_h = tile_h.saturating_sub(2);

                    let resolved_visual = if images_on && item.kind.is_visual() && item.present {
                        item.name.as_deref().and_then(|n| chat.media.resolve(n))
                    } else {
                        None
                    };

                    if let Some(entry) = resolved_visual {
                        let key = CacheKey {
                            chat: chat_idx,
                            msg_index: item.msg_index,
                            max_w: inner_w.max(1),
                            max_h: inner_h.max(1),
                            fullscreen: false,
                        };
                        let req = MediaRequest {
                            key: key.clone(),
                            kind: item.kind,
                            entry,
                        };
                        if on_screen {
                            wanted.push(req);
                        } else {
                            ahead_wanted.push(req);
                        }
                        if on_screen {
                            let sy = grid_top + (ry - scroll_y) as u16;
                            let tile_rect = Rect::new(tx, sy, tile_w, tile_h);
                            let border = if is_sel {
                                accent.add_modifier(Modifier::BOLD)
                            } else {
                                Style::default().fg(theme.line)
                            };
                            draw_box(buf, tile_rect, border);
                            let inner = Rect::new(tx + 1, sy + 1, inner_w, inner_h);
                            let label = if item.kind == MediaKind::Video {
                                "▶ Video".into()
                            } else {
                                item.kind.label().to_string()
                            };
                            pending.push(PendingImage {
                                key,
                                clip: inner,
                                pos: SignedPosition::from((0, 0)),
                                right_align: false,
                                center: true,
                                fallback_y: inner.y + inner.height / 2,
                                fallback_label: label,
                                fallback_w: inner.width,
                            });
                        }
                    } else if on_screen {
                        let sy = grid_top + (ry - scroll_y) as u16;
                        let tile_rect = Rect::new(tx, sy, tile_w, tile_h);
                        let border = if is_sel {
                            accent.add_modifier(Modifier::BOLD)
                        } else {
                            Style::default().fg(theme.line)
                        };
                        draw_box(buf, tile_rect, border);
                        let inner = Rect::new(tx + 1, sy + 1, inner_w, inner_h);
                        let text_style = if is_sel {
                            accent.add_modifier(Modifier::BOLD)
                        } else {
                            ink
                        };
                        let top_label = if !item.present {
                            if item.kind == MediaKind::Omitted {
                                "Media omitted".into()
                            } else {
                                format!("{}, missing", item.kind.label())
                            }
                        } else {
                            match item.kind {
                                MediaKind::Voice => "▶ Voice message".into(),
                                MediaKind::Video => "▶ Video".into(),
                                MediaKind::Gif => "▶ GIF".into(),
                                MediaKind::File => {
                                    item.name.as_deref().unwrap_or("Document").to_string()
                                }
                                _ => item.kind.label().into(),
                            }
                        };
                        render_line(
                            buf,
                            Rect::new(inner.x, inner.y, inner.width, 1),
                            Line::from(Span::styled(
                                truncate_ellipsis(&top_label, usize::from(inner.width)),
                                text_style,
                            )),
                        );
                        if inner.height >= 2
                            && let Some(msg) = msgs.get(item.msg_index)
                        {
                            let date_str = msg.at.format("%d %b, %H:%M").to_string();
                            render_line(
                                buf,
                                Rect::new(inner.x, inner.y + 1, inner.width, 1),
                                Line::from(Span::styled(
                                    truncate_ellipsis(&date_str, usize::from(inner.width)),
                                    muted,
                                )),
                            );
                        }
                        if inner.height >= 3
                            && let Some(sz) = item.size
                        {
                            render_line(
                                buf,
                                Rect::new(inner.x, inner.y + 2, inner.width, 1),
                                Line::from(Span::styled(
                                    truncate_ellipsis(
                                        &media::format_size(sz),
                                        usize::from(inner.width),
                                    ),
                                    muted,
                                )),
                            );
                        }
                    }
                }
            }
        }
    }
    wanted.extend(ahead_wanted);
}

#[allow(clippy::too_many_arguments)]
fn draw_reading(
    buf: &mut Buffer,
    area: Rect,
    body: Rect,
    app: &mut App,
    theme: &Theme,
    show_side_marker: bool,
) -> Option<usize> {
    // The card sits beside the messages when there's room, above them when there isn't,
    // and shrinks to one line in short windows.
    let wide = body.width >= CARD_W + 63;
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
    let preview_msg = draw_messages(buf, messages, body, area, app, theme, show_side_marker);
    draw_card(buf, card, app, theme);
    if wide {
        // Very light vertical divider between the clock/stats/pet column and the chat.
        let div_x = card.right() + 1;
        let div_style = Style::default().fg(theme.line).add_modifier(Modifier::DIM);
        for y in body.y..body.bottom() {
            buf[(div_x, y)].set_symbol("│").set_style(div_style);
        }
        let mut panel = Rect::new(
            card.x,
            card.bottom(),
            card.width,
            body.bottom() - card.bottom(),
        );
        // The pet sits below at least two sections of numbers, or not at all.
        if app.pet && panel.height >= PET_PANEL_H {
            panel.height -= pet::H + 1;
            let at = Rect::new(panel.x + 2, panel.bottom() + 1, pet::W - 2, pet::H);
            draw_pet(buf, at, app, theme);
        }
        draw_stats_panel(buf, panel, app, theme);
    } else if app.pet && card_h == FLAT_CARD_H {
        let at = Rect::new(body.right() - pet::W, body.y, pet::W, pet::H);
        draw_pet(buf, at, app, theme);
    }
    preview_msg
}

fn draw_pet(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let (mood, words) = match app.motion.pet_override() {
        Some(PetOverride::Ghost(days)) => (Mood::Ghost(days), None),
        Some(PetOverride::NewYear) => (Mood::Laughing(9), Some(["another".into(), "year!".into()])),
        Some(PetOverride::ShockDeleted) => {
            (Mood::Shocked, Some(["oh.".into(), "what was it?".into()]))
        }
        None => {
            let Some(mood) = app.mood else {
                return;
            };
            (mood, None)
        }
    };
    let pet = Pet {
        chat,
        year: app.date.year(),
        mood,
        words,
        age: app.mood_age,
        beat: app.beat,
    };
    pet.draw(buf, rect, theme);
}

#[allow(clippy::too_many_arguments)]
fn draw_messages(
    buf: &mut Buffer,
    rect: Rect,
    body: Rect,
    area: Rect,
    app: &mut App,
    theme: &Theme,
    show_side_marker: bool,
) -> Option<usize> {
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
    app.current_msg = current;
    let vis_slice = app.cached_rows().iter().skip(app.scroll).take(visible);
    let mut min_vis = usize::MAX;
    let mut max_vis = 0usize;
    let mut any_vis = false;
    for r in vis_slice {
        min_vis = min_vis.min(r.msg_index);
        max_vis = max_vis.max(r.msg_index);
        any_vis = true;
    }
    app.visible_msgs = any_vis.then_some((min_vis, max_vis));

    let time = app.chats.get(app.chat).and_then(|c| {
        let msg = c.day(app.date).get(current?)?;
        Some(msg.at.time())
    });
    app.set_clock(time);
    let mood = app.chats.get(app.chat).zip(current);
    let mood = mood.map(|(chat, i)| pet::mood(chat, chat.day_start(app.date) + i));
    app.set_mood(mood);

    // Trigger deleted message burn once per day visit when it becomes the clock's current message.
    if !app.motion.is_transitioning()
        && let (Some(chat), Some(cur)) = (app.chats.get(app.chat), current)
        && let Some(msg) = chat.day(app.date).get(cur)
        && msg.kind == Kind::Text
        && dream::deleted(&msg.text)
    {
        app.motion.trigger_ash(cur);
    }

    if let Some(transition) = app.motion.transition.as_ref() {
        let local_rect = Rect::new(0, 0, rect.width, rect.height);
        let mut new_buf = Buffer::empty(local_rect);
        let preview_msg = draw_messages_body(
            &mut new_buf,
            local_rect,
            rect,
            body,
            area,
            app,
            theme,
            show_side_marker,
            current,
            false,
        );
        let new_snap = motion::copy_rect(&new_buf, local_rect);
        match transition {
            Transition::DaySlide { from, dir, age } => {
                motion::draw_day_slide(buf, rect, from, &new_snap, *dir, *age, theme);
            }
            Transition::Silence { from, days, age } => {
                motion::draw_silence(buf, rect, from, &new_snap, *days, *age, theme);
            }
            Transition::TimeJump {
                from,
                from_ym,
                to_ym,
                dir,
                age,
                ..
            } => {
                motion::draw_time_jump(
                    buf, rect, from, &new_snap, *from_ym, *to_ym, *dir, *age, theme,
                );
            }
        }
        app.last_snapshot = Some(new_snap);
        return preview_msg;
    }

    let preview_msg = draw_messages_body(
        buf,
        rect,
        rect,
        body,
        area,
        app,
        theme,
        show_side_marker,
        current,
        true,
    );
    app.last_snapshot = Some(motion::copy_rect(buf, rect));
    if let Some(ny) = &app.motion.new_year
        && !ny.queued
    {
        motion::draw_new_year(buf, rect, ny.year, ny.first_year, ny.age, theme);
    }
    preview_msg
}

#[allow(clippy::too_many_arguments)]
fn draw_messages_body(
    buf: &mut Buffer,
    rect: Rect,
    scrollbar_clip: Rect,
    body: Rect,
    area: Rect,
    app: &App,
    theme: &Theme,
    show_side_marker: bool,
    current: Option<usize>,
    draw_scrollbar: bool,
) -> Option<usize> {
    let visible = usize::from(rect.height);
    let total = app.cached_rows().len();
    let max_scroll = total.saturating_sub(visible);
    let _ = scrollbar_clip;
    let muted = Style::default().fg(theme.muted);
    let chat = app.chats.get(app.chat)?;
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
        return None;
    }

    let preview_msg = if show_side_marker {
        app.nearest_visible_media(true)
    } else {
        None
    };

    let moments = &chat.stats().moments;
    let day_start = chat.day_start(app.date);
    let mut labelled = None;
    let mut voice_swapped: Option<usize> = None;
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

                let index = day_start + row.msg_index;
                let is_voice_playing = voice_swapped != Some(index)
                    && app.voice.is_some_and(|v| v.msg_index == index)
                    && media::parse_ref(msg).is_some_and(|r| r.kind == MediaKind::Voice);
                let is_burned_deleted = msg.kind == Kind::Text
                    && dream::deleted(&msg.text)
                    && app.motion.is_burned(row.msg_index);

                if is_voice_playing && let Some(voice) = app.voice {
                    voice_swapped = Some(index);
                    let progress = if voice.duration > 0.0 {
                        (voice.pos / voice.duration) as f32
                    } else {
                        0.0
                    };
                    let bar_area_x = if mine { rect.x } else { rect.x + 2 };
                    motion::draw_voice_bar(
                        buf,
                        Rect::new(bar_area_x, y, room, 1),
                        &voice.peaks,
                        progress,
                        voice.pos,
                        person_color(theme, msg.who),
                        theme,
                        mine,
                        app.motion_phase,
                    );
                } else if is_burned_deleted {
                    if let Some(ash) = app
                        .motion
                        .ash
                        .as_ref()
                        .filter(|a| a.msg_index == row.msg_index && !a.done)
                    {
                        motion::draw_ash_line(
                            buf,
                            Rect::new(text_x, y, w, 1),
                            rect,
                            text.as_str(),
                            mine,
                            ash.age,
                            theme,
                        );
                    } else {
                        let gone = "⊘ gone";
                        let gw = (gone.width() as u16).min(room);
                        let gx = if mine {
                            rect.right().saturating_sub(2 + gw)
                        } else {
                            rect.x + 2
                        };
                        render_line(
                            buf,
                            Rect::new(gx, y, gw, 1),
                            Line::from(Span::styled(gone, muted)),
                        );
                    }
                } else {
                    render_line(
                        buf,
                        Rect::new(text_x, y, w, 1),
                        Line::from(Span::styled(text.as_str(), style)),
                    );
                }

                // A3: subtle arrow marks the media message currently shown in the side preview.
                if preview_msg == Some(index) && msg.kind == Kind::Media && w + 3 <= room {
                    let marker_x = if mine {
                        text_x.saturating_sub(2)
                    } else {
                        text_x + w + 2
                    };
                    if marker_x >= rect.x && marker_x < rect.right() {
                        let sym = if mine { "▸" } else { "◂" };
                        buf[(marker_x, y)]
                            .set_symbol(sym)
                            .set_style(Style::default().fg(theme.accent));
                    }
                }
                // The first line of a moment says how funny it was.
                let moment = moments.binary_search_by_key(&index, |m| m.start);
                if let Ok(i) = moment
                    && labelled != Some(index)
                {
                    labelled = Some(index);
                    let label = format!("{} {}", moments[i].label(), moments[i].laughs);
                    let label_w = label.width() as u16;
                    if w + label_w + 4 <= rect.width {
                        let x = if mine {
                            text_x - label_w - 2
                        } else {
                            text_x + w + 2
                        };
                        let style = if moments[i].is_funny() {
                            let accent = Style::default().fg(theme.accent);
                            accent.add_modifier(Modifier::BOLD)
                        } else {
                            muted
                        };
                        let at = Rect::new(x, y, label_w, 1);
                        render_line(buf, at, Line::from(Span::styled(label, style)));
                    }
                }
            }
        }
    }
    // Position in the day, drawn on the frame's right edge aligned to `body`.
    if draw_scrollbar {
        let track = usize::from(body.height.max(1));
        let thumb = (visible * track / total.max(1)).clamp(1, track);
        if let Some(offset) = ((track - thumb) * app.scroll).checked_div(max_scroll) {
            for y in offset..offset + thumb {
                buf[(area.right() - 1, body.y + y as u16)]
                    .set_symbol("┃")
                    .set_style(Style::default().fg(theme.accent));
            }
        }
    }
    preview_msg
}

/// Time and date of the message being read.
fn draw_card(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let accent = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let bold = Style::default().fg(theme.ink).add_modifier(Modifier::BOLD);
    let minutes = match app.motion.clock_override() {
        Some(ClockOverride::Blank) => None,
        Some(ClockOverride::Minutes(m)) => Some(m),
        None => app.clock_minutes(),
    };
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
        let (x, y) = (rect.x + (CARD_W - DAY_BAR_W) / 2, rect.y + 1);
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

pub(crate) fn draw_big_time(buf: &mut Buffer, x: u16, y: u16, time: &str, style: Style) {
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

/// The most used words on as many lines as asked, such as `bc 1.2K, mkc 340`.
fn top_slang<const LINES: usize>(slang: &Slang, width: usize) -> [String; LINES] {
    let mut words = fun::ranked(slang).into_iter().peekable();
    std::array::from_fn(|_| {
        let mut line = String::new();
        while let Some((word, n)) = words.peek() {
            let item = format!("{word} {}", short_number(*n));
            let sep = if line.is_empty() { "" } else { ", " };
            if line.width() + sep.len() + item.width() > width {
                break;
            }
            line.push_str(sep);
            line.push_str(&item);
            words.next();
        }
        line
    })
}

/// Shared frame for command result side panels.
fn draw_side_panel_shell(buf: &mut Buffer, rect: Rect, title: &str, theme: &Theme) -> Rect {
    let accent = Style::default().fg(theme.accent);
    let muted = Style::default().fg(theme.muted);
    draw_box(buf, rect, accent);
    let inner = Rect::new(
        rect.x + 2,
        rect.y + 1,
        rect.width.saturating_sub(4),
        rect.height.saturating_sub(2),
    );
    if inner.height == 0 || inner.width == 0 {
        return Rect::default();
    }
    render_line(
        buf,
        Rect::new(inner.x, inner.y, inner.width, 1),
        Line::from(Span::styled(
            truncate_ellipsis(title, usize::from(inner.width)),
            accent.add_modifier(Modifier::BOLD),
        )),
    );
    if inner.height >= 3 {
        let hint = truncate_ellipsis(": another command   esc close", usize::from(inner.width));
        render_line(
            buf,
            Rect::new(inner.x, inner.bottom() - 1, inner.width, 1),
            Line::from(Span::styled(hint, muted)),
        );
        Rect::new(inner.x, inner.y + 2, inner.width, inner.height - 3)
    } else {
        Rect::default()
    }
}

fn kv_line(label: &str, value: &str, width: usize, muted: Style, ink: Style) -> Line<'static> {
    let lw = label.width();
    let max_val = width.saturating_sub(lw + 1);
    let shown = truncate_ellipsis(value, max_val);
    let gap = width.saturating_sub(lw + shown.width()).max(1);
    Line::from(vec![
        Span::styled(label.to_string(), muted),
        Span::raw(" ".repeat(gap)),
        Span::styled(shown, ink),
    ])
}

/// Funny moments with what was said just before, in the side panel (two lines per moment).
fn draw_funny(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let (Some(list), Some(chat)) = (&app.funny, app.chats.get(app.chat)) else {
        return;
    };
    let content = draw_side_panel_shell(buf, rect, "Funny moments", theme);
    if content.height < 3 || content.width == 0 {
        return;
    }
    let muted = Style::default().fg(theme.muted);
    let scope = if list.this_year {
        app.date.year().to_string()
    } else {
        "all years".into()
    };
    let sort = match list.sort {
        FunnySort::Laughs => "most laughs first",
        FunnySort::Newest => "newest first",
        FunnySort::Oldest => "oldest first",
    };
    let count = short_number(list.items.len());
    let sub = truncate_ellipsis(
        &format!("{count} in {scope}, {sort}"),
        usize::from(content.width),
    );
    render_line(
        buf,
        Rect::new(content.x, content.y, content.width, 1),
        Line::from(Span::styled(sub, muted)),
    );

    let list_rect = Rect::new(
        content.x,
        content.y + 2,
        content.width,
        content.height.saturating_sub(2),
    );
    let visible_items = usize::from(list_rect.height / 2);
    if visible_items == 0 {
        return;
    }
    let start = scroll_window(list.selected, list.items.len(), visible_items);
    let messages = chat.messages();
    let w = usize::from(list_rect.width);
    for (slot, (i, moment)) in list
        .items
        .iter()
        .enumerate()
        .skip(start)
        .take(visible_items)
        .enumerate()
    {
        let y = list_rect.y + (slot as u16) * 2;
        let row1 = Rect::new(list_rect.x, y, list_rect.width, 1);
        let row2 = Rect::new(list_rect.x, y + 1, list_rect.width, 1);
        let (bg, style) = selection_style(i == list.selected, true, theme);
        if let Some(bg) = bg {
            fill_bg(buf, row1, bg);
            fill_bg(buf, row2, bg);
        }
        let quiet = if bg.is_some() { style } else { muted };
        let joke = &messages[moment.start.saturating_sub(1)];
        let name = chat.people.get(usize::from(joke.who));
        let name = truncate_ellipsis(name.map_or("?", String::as_str), 12);
        let text = crate::app::display_text(joke).replace('\n', " ");
        let when = messages[moment.start].at.format("%d %b %Y, %H:%M");
        let meta = truncate_ellipsis(
            &format!(" {:>3}  {:<12}  {when}", moment.laughs, moment.label()),
            w,
        );
        let quote = truncate_ellipsis(&format!(" {name}: {text}"), w);
        render_line(buf, row1, Line::from(Span::styled(meta, quiet)));
        render_line(buf, row2, Line::from(Span::styled(quote, style)));
    }
}

/// Totals for the whole chat and the year being read. Sections that don't fit are left
/// out whole, from the bottom.
fn draw_stats_panel(buf: &mut Buffer, rect: Rect, app: &App, theme: &Theme) {
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let year = app.date.year();
    let stats = chat.stats();
    let empty = Totals::default();
    let this_year = stats.years.get(&year).unwrap_or(&empty);
    let counts = |t: &Totals| {
        [("Messages", t.messages), ("Characters", t.chars)]
            .map(|(label, n)| format!("{label:<12}{:>8}", short_number(n)))
    };
    let sections = [
        ("ALL TIME".to_string(), counts(&stats.all)),
        (year.to_string(), counts(this_year)),
    ];

    let muted = Style::default().fg(theme.muted);
    let ink = Style::default().fg(theme.ink);
    let mut y = rect.y;
    for (heading, [first, second]) in sections {
        if y + 3 > rect.bottom() {
            break;
        }
        for (text, style) in [(heading, muted), (first, ink), (second, ink)] {
            let row = Rect::new(rect.x + 2, y, rect.width - 2, 1);
            render_line(buf, row, Line::from(Span::styled(text, style)));
            y += 1;
        }
        y += 1;
    }
}

/// One of the numbers on its own, year above All time, in the side panel.
fn draw_record(buf: &mut Buffer, rect: Rect, record: Record, app: &mut App, theme: &Theme) {
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let title = match record {
        Record::Laughs => "Laughs",
        Record::Slang => "Slang",
        Record::LongestChat => "Longest chat",
        Record::LongestStreak => "Longest streak",
    };
    let content = draw_side_panel_shell(buf, rect, title, theme);
    if content.height == 0 || content.width == 0 {
        return;
    }
    let w = usize::from(content.width);
    let year = app.date.year();
    let stats = chat.stats();
    let empty = Totals::default();
    let this_year = stats.years.get(&year).unwrap_or(&empty);
    let muted = Style::default().fg(theme.muted);
    let ink = Style::default().fg(theme.ink);
    let head = Style::default()
        .fg(theme.muted)
        .add_modifier(Modifier::BOLD);

    let mut lines: Vec<Line<'static>> = Vec::new();
    for (idx, (heading, t, with_year)) in [
        (year.to_string(), this_year, false),
        ("All time".to_string(), &stats.all, true),
    ]
    .into_iter()
    .enumerate()
    {
        if idx > 0 {
            lines.push(Line::default());
        }
        lines.push(Line::from(Span::styled(heading, head)));
        match record {
            Record::Laughs => {
                lines.push(kv_line("Laughs", &short_number(t.laughs), w, muted, ink));
                lines.push(kv_line("Funny", &short_number(t.funny), w, muted, ink));
                lines.push(kv_line(
                    "Decent funny",
                    &short_number(t.decent),
                    w,
                    muted,
                    ink,
                ));
            }
            Record::Slang => {
                lines.push(kv_line(
                    "Slang",
                    &short_number(t.slang_total()),
                    w,
                    muted,
                    ink,
                ));
                let slang_lines = top_slang::<4>(&t.slang, w.saturating_sub(11).max(1));
                let filled = slang_lines
                    .iter()
                    .rposition(|l| !l.is_empty())
                    .map_or(0, |i| i + 1);
                for (i, s) in slang_lines.iter().take(filled).enumerate() {
                    let label = if i == 0 { "Most used" } else { "" };
                    lines.push(kv_line(label, s, w, muted, ink));
                }
            }
            Record::LongestChat => {
                let (length, when) = t
                    .sitting
                    .map(|s| (s.length(), s.when(with_year)))
                    .unwrap_or_else(|| ("none".into(), String::new()));
                lines.push(kv_line("Longest chat", &length, w, muted, ink));
                if !when.is_empty() {
                    lines.push(Line::from(Span::styled(truncate_ellipsis(&when, w), muted)));
                }
            }
            Record::LongestStreak => {
                let (length, when) = t
                    .streak
                    .map(|s| (s.length(), s.when(with_year)))
                    .unwrap_or_else(|| ("none".into(), String::new()));
                lines.push(kv_line("Longest streak", &length, w, muted, ink));
                if !when.is_empty() {
                    lines.push(Line::from(Span::styled(truncate_ellipsis(&when, w), muted)));
                }
            }
        }
    }

    let visible = usize::from(content.height);
    app.fit_panel_scroll(lines.len(), visible);
    for (row, line) in content.rows().zip(lines.into_iter().skip(app.panel_scroll)) {
        render_line(buf, row, line);
    }
}

/// All the numbers, who talked, and this date in earlier years, scrollable in the side panel.
fn draw_info(buf: &mut Buffer, rect: Rect, app: &mut App, theme: &Theme) {
    let Some(chat) = app.chats.get(app.chat) else {
        return;
    };
    let content = draw_side_panel_shell(buf, rect, "Details", theme);
    if content.height == 0 || content.width == 0 {
        return;
    }
    let w = usize::from(content.width);
    let year = app.date.year();
    let stats = chat.stats();
    let empty = Totals::default();
    let this_year = stats.years.get(&year).unwrap_or(&empty);
    let muted = Style::default().fg(theme.muted);
    let ink = Style::default().fg(theme.ink);
    let accent = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let head = Style::default()
        .fg(theme.muted)
        .add_modifier(Modifier::BOLD);

    let mut lines: Vec<Line<'static>> = Vec::new();
    for (idx, (heading, t, with_year)) in [
        (year.to_string(), this_year, false),
        ("All time".to_string(), &stats.all, true),
    ]
    .into_iter()
    .enumerate()
    {
        if idx > 0 {
            lines.push(Line::default());
        }
        lines.push(Line::from(Span::styled(heading, head)));
        lines.push(kv_line(
            "Messages",
            &short_number(t.messages),
            w,
            muted,
            ink,
        ));
        lines.push(kv_line("Characters", &short_number(t.chars), w, muted, ink));
        lines.push(kv_line(
            "Laughs",
            &format!(
                "{}, {} funny",
                short_number(t.laughs),
                short_number(t.funny)
            ),
            w,
            muted,
            ink,
        ));
        let total = short_number(t.slang_total());
        let [top] = top_slang(&t.slang, w.saturating_sub(total.len() + 9).max(1));
        let slang = if top.is_empty() {
            total
        } else {
            format!("{total}  {top}")
        };
        lines.push(kv_line("Slang", &slang, w, muted, ink));
        let (sit_len, sit_when) = t
            .sitting
            .map(|s| (s.length(), s.when(with_year)))
            .unwrap_or_else(|| ("none".into(), String::new()));
        lines.push(kv_line("Longest chat", &sit_len, w, muted, ink));
        if !sit_when.is_empty() {
            lines.push(Line::from(Span::styled(
                truncate_ellipsis(&sit_when, w),
                muted,
            )));
        }
        let (str_len, str_when) = t
            .streak
            .map(|s| (s.length(), s.when(with_year)))
            .unwrap_or_else(|| ("none".into(), String::new()));
        lines.push(kv_line("Longest streak", &str_len, w, muted, ink));
        if !str_when.is_empty() {
            lines.push(Line::from(Span::styled(
                truncate_ellipsis(&str_when, w),
                muted,
            )));
        }
    }

    lines.push(Line::default());
    lines.push(Line::from(Span::styled("who talked", accent)));
    let shares = chat.shares(app.date);
    if shares.is_empty() {
        lines.push(Line::from(Span::styled("—", muted)));
    } else {
        let max_count = shares.first().map_or(1, |&(_, c)| c).max(1);
        let name_w = shares
            .iter()
            .take(4)
            .filter_map(|&(who, _)| chat.people.get(usize::from(who)))
            .map(|n| n.width())
            .max()
            .unwrap_or(4)
            .clamp(4, 12);
        let count_w = max_count.to_string().len();
        let bar_max = w.saturating_sub(name_w + 2 + count_w).min(20);
        for &(who, count) in shares.iter().take(4) {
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
            lines.push(Line::from(vec![
                Span::styled(name, Style::default().fg(color)),
                Span::raw(" ".repeat(pad + 1)),
                Span::styled("█".repeat(bar_len), Style::default().fg(color)),
                Span::styled(format!(" {count}"), muted),
            ]));
        }
    }

    lines.push(Line::default());
    lines.push(Line::from(Span::styled("on this day", accent)));
    let hits = chat.on_this_day(app.date);
    if hits.is_empty() {
        lines.push(Line::from(Span::styled("nothing in earlier years", muted)));
    } else {
        for msg in hits.iter().take(2) {
            let year_str = format!("{} ", msg.at.year());
            let raw_name = chat
                .people
                .get(usize::from(msg.who))
                .map_or("?", String::as_str);
            let name = truncate_ellipsis(raw_name, 10);
            let prefix_w = year_str.width() + name.width() + 2;
            let snippet_raw = msg.text.replace('\n', " ");
            let snippet = truncate_ellipsis(&snippet_raw, w.saturating_sub(prefix_w));
            lines.push(Line::from(vec![
                Span::styled(year_str, muted),
                Span::styled(name, Style::default().fg(person_color(theme, msg.who))),
                Span::styled(": ", muted),
                Span::styled(snippet, ink),
            ]));
        }
    }

    let visible = usize::from(content.height);
    app.fit_panel_scroll(lines.len(), visible);
    for (row, line) in content.rows().zip(lines.into_iter().skip(app.panel_scroll)) {
        render_line(buf, row, line);
    }
}

/// T4 two-tier editorial masthead (or compact 1-line bar when `rect.height < 3`).
/// The focused segment drops its list over the messages.
/// Returns the open dropdown's rect (if any) so sixels under it are hidden.
fn draw_topbar(
    buf: &mut Buffer,
    rect: Rect,
    body: Rect,
    app: &App,
    theme: &Theme,
    song: Option<&SongView>,
) -> Option<Rect> {
    let accent = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let muted = Style::default().fg(theme.muted);
    let ink = Style::default().fg(theme.ink).add_modifier(Modifier::BOLD);
    let chat_name = app.chats.get(app.chat).map_or("no chat", |c| &c.name);
    let date = app.date;
    let segments = [
        (Column::Chats, truncate_ellipsis(chat_name, 22)),
        (Column::Years, date.year().to_string()),
        (Column::Months, month_short(date.month()).to_string()),
        (
            Column::Days,
            format!("{} {}", weekday_short(date.weekday()), date.day()),
        ),
    ];

    let seg_y = if rect.height >= 3 {
        // Row 0..3 left: 3-row curved tau logo; right: masthead title + issue number.
        draw_masthead_logo(buf, rect, theme);
        let tx = rect.x + MASTHEAD_LOGO_W;
        let tw = rect.width.saturating_sub(MASTHEAD_LOGO_W);
        let upper = truncate_ellipsis(&format!("{} ARCHIVE", chat_name.to_uppercase()), 40);
        render_line(
            buf,
            Rect::new(tx, rect.y, tw, 1),
            Line::from(Span::styled(upper, ink)),
        );
        let issue = format!("NO. {:03}  ·  {}", date.ordinal(), date.year());
        let iw = issue.width() as u16;
        if tw > iw + 8 {
            render_line(
                buf,
                Rect::new(rect.right() - iw, rect.y, iw, 1),
                Line::from(Span::styled(issue, muted)),
            );
        }
        rect.y + 2
    } else {
        render_line(buf, rect, Line::from(Span::styled("τ", accent)));
        rect.y
    };

    let mut dropdown_rect = None;
    let mut x = if rect.height >= 3 {
        rect.x + MASTHEAD_LOGO_W
    } else {
        rect.x + 2
    };
    for (i, (column, label)) in segments.into_iter().enumerate() {
        if i > 0 {
            let at = Rect::new(x, seg_y, 1, 1);
            render_line(buf, at, Line::from(Span::styled("›", muted)));
            x += 1;
        }
        let focused = app.focus == column;
        let text = format!(" {label} ");
        let w = text.width() as u16;
        let (bg, mut style) = selection_style(focused, focused, theme);
        if i == 0 {
            style = style.add_modifier(Modifier::BOLD);
        }
        let at = Rect::new(x, seg_y, w, 1);
        if let Some(bg) = bg {
            fill_bg(buf, at, bg);
        }
        render_line(buf, at, Line::from(Span::styled(text, style)));
        if focused {
            dropdown_rect = draw_dropdown(buf, x, body, column, app, theme);
        }
        x += w;
    }

    // Masthead metadata (day count · year total) when there's room.
    if rect.height >= 3
        && let Some(chat) = app.chats.get(app.chat)
    {
        let day_n = chat.day(date).len();
        let year_n = chat
            .stats()
            .years
            .get(&date.year())
            .map_or(0, |t| t.messages);
        let plural = if day_n == 1 { "" } else { "s" };
        let meta = format!(
            "   ·   {day_n} message{plural}   ·   {} this year",
            short_number(year_n)
        );
        let mw = meta.width() as u16;
        let song_reserve = if song.is_some() { 34 } else { 0 };
        if x + mw + song_reserve < rect.right() {
            render_line(
                buf,
                Rect::new(x, seg_y, mw, 1),
                Line::from(Span::styled(meta, muted)),
            );
            x += mw;
        }
    }

    if let Some(song) = song {
        let room = rect.right().saturating_sub(x + 2);
        let right = Rect::new(rect.right() - room, seg_y, room, 1);
        draw_song_line(buf, right, song, theme);
    }
    dropdown_rect
}

fn draw_dropdown(
    buf: &mut Buffer,
    x: u16,
    body: Rect,
    column: Column,
    app: &App,
    theme: &Theme,
) -> Option<Rect> {
    let chat = app.chats.get(app.chat);
    let (width, items) = match column {
        Column::Chats => (30, app.chats.len()),
        Column::Years => (18, chat.map_or(0, |c| c.years().len())),
        Column::Months => (24, 12),
        Column::Days => (22, 31),
        Column::Preview => return None,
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
    Some(rect)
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
    // F1: color-coded mode badge + concise hints + live scroll % on the right.
    let (mode, badge_bg, keys): (&str, Color, &[(&str, &str)]) = if app.fullscreen_media.is_some() {
        (" PIC ", theme.accent, &[("esc", "close"), ("q", "quit")])
    } else if app.palette.is_some() {
        (
            " CMD ",
            theme.accent,
            &[
                ("type", "filter"),
                ("↑↓", "choose"),
                ("tab", "fill in"),
                ("enter", "run"),
                ("esc", "close"),
            ],
        )
    } else if let Some(view) = &app.view {
        let label = match view {
            View::Media { .. } => " MEDIA ",
            _ => " VIEW ",
        };
        let bg = match view {
            View::Media { .. } => theme.accent,
            _ => theme.people[5 % theme.people.len()],
        };
        (label, bg, view.keys())
    } else if app.funny.is_some() {
        (
            " FUNNY ",
            theme.accent,
            &[
                ("↑↓", "choose"),
                ("enter", "go there"),
                ("tab", "sort"),
                ("y", "this year/all"),
                ("esc", "close"),
            ],
        )
    } else if (app.record.is_some() || app.info) && app.focus == Column::Preview {
        (
            " INFO ",
            theme.accent,
            &[("↑↓", "scroll"), (":", "commands"), ("esc", "close")],
        )
    } else if app.focus == Column::Preview {
        (
            " READ ",
            theme.people[2 % theme.people.len()],
            &[
                ("←→", "nav"),
                ("↵", "open"),
                ("a", "media"),
                ("i", "details"),
                (":", "cmd"),
                ("q", "quit"),
            ],
        )
    } else {
        (
            " NAV ",
            theme.accent,
            &[("←→", "move"), ("↑↓", "choose"), ("esc", "close")],
        )
    };

    let badge_style = Style::default()
        .fg(theme.on_accent)
        .bg(badge_bg)
        .add_modifier(Modifier::BOLD);
    let badge_w = mode.width() as u16;
    if rect.width <= badge_w {
        return;
    }
    render_line(
        buf,
        Rect::new(rect.x, rect.y, badge_w, 1),
        Line::from(Span::styled(mode, badge_style)),
    );

    let mut right_w: u16 = 0;
    if app.view.is_none()
        && app.fullscreen_media.is_none()
        && !app.has_side_panel()
        && rect.width >= 76
    {
        let status = format!(
            "{} {:02}  ·  {}%",
            weekday_short(app.date.weekday()).to_uppercase(),
            app.date.day(),
            app.scroll_percent()
        );
        let sw = status.width() as u16;
        if rect.width > badge_w + sw + 24 {
            right_w = sw + 2;
            render_line(
                buf,
                Rect::new(rect.right() - sw, rect.y, sw, 1),
                Line::from(Span::styled(status, Style::default().fg(theme.muted))),
            );
        }
    }

    let keys_x = rect.x + badge_w + 2;
    let keys_w = rect.width.saturating_sub(badge_w + 2 + right_w);
    draw_keys(buf, Rect::new(keys_x, rect.y, keys_w, 1), keys, theme);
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

pub(crate) fn selection_style(
    selected: bool,
    focused: bool,
    theme: &Theme,
) -> (Option<Color>, Style) {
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

        assert!(
            text.contains("▗█████▌") && text.contains("HOSTEL GANG ARCHIVE"),
            "missing T4 masthead logo:\n{text}"
        );
        assert!(
            text.contains("Hostel Gang › 2022 › Sep › Mon 12"),
            "missing header path:\n{text}"
        );
        assert!(text.contains(" READ "), "missing F1 mode badge:\n{text}");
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
        app.pet = false;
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
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let mut app = sample_app();
        let theme = Theme::fallback();
        let closed = buffer_text(&render(120, 38, &mut app, &theme, None));
        assert!(!closed.contains("who talked"));
        app.info = true;
        let open = buffer_text(&render(160, 45, &mut app, &theme, None));
        for want in ["who talked", "on this day", "last year memory", "All time"] {
            assert!(open.contains(want), "missing {want}:\n{open}");
        }
        // At 80x20, details scroll inside the right side panel.
        let top_80 = buffer_text(&render(80, 20, &mut app, &theme, None));
        assert!(top_80.contains("Details"), "{top_80}");
        assert!(top_80.contains("Messages"), "{top_80}");
        for _ in 0..20 {
            app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        }
        let scrolled_80 = buffer_text(&render(80, 20, &mut app, &theme, None));
        assert!(
            scrolled_80.contains("on this day") && scrolled_80.contains("last year memory"),
            "details did not scroll at 80x20:\n{scrolled_80}"
        );
        // Reset scroll for wider check.
        app.panel_scroll = 0;
        let open_200 = buffer_text(&render(200, 60, &mut app, &theme, None));
        for want in ["All time", "Characters", "Longest chat", "Longest streak"] {
            assert!(open_200.contains(want), "missing {want}:\n{open_200}");
        }
        assert!(open_200.contains("12 Sep, 21:14 to 21:17"), "{open_200}");
        // `:` swaps the side panel back to the command list.
        app.key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE));
        assert!(app.palette.is_some() && !app.info);
    }

    #[test]
    fn funny_moments_are_labelled_listed_and_reachable() {
        let mut messages: Vec<Message> = (0..50)
            .map(|i| msg((2022, 9, 12), (9, i), 0, "filler", Kind::Text))
            .collect();
        messages.push(msg((2022, 9, 12), (10, 0), 1, "the joke", Kind::Text));
        messages.push(msg(
            (2022, 9, 12),
            (10, 1),
            0,
            "😂😂😂😂😂😂😂😂",
            Kind::Text,
        ));
        messages.push(msg((2023, 1, 1), (10, 0), 1, "bc mild one", Kind::Text));
        messages.push(msg((2023, 1, 1), (10, 1), 0, "🤣🤣", Kind::Text));
        messages.push(msg((2023, 1, 2), (10, 1), 0, "🤣🤣🤣🤣🤣🤣🤣", Kind::Text));
        let mut app = App::new(vec![make_chat("Two", &["A", "B"], messages)]);
        app.date = d(2022, 9, 12);
        let theme = Theme::fallback();
        let press = |app: &mut App, code| {
            use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
            buffer_text(&render(120, 40, app, &theme, None))
        };
        use ratatui::crossterm::event::KeyCode::{Char, Down, Enter, Tab};
        render(120, 40, &mut app, &theme, None);

        let text = press(&mut app, Char('n'));
        assert!(
            text.contains("funny 8") && text.contains("the joke"),
            "{text}"
        );
        press(&mut app, Char('n'));
        assert_eq!(app.date, d(2023, 1, 2));
        press(&mut app, Char('n'));
        assert!(app.notice.is_some());
        press(&mut app, Char('N'));
        assert_eq!(app.date, d(2022, 9, 12));

        let text = press(&mut app, Char('e'));
        assert!(text.contains("3 in all years, most laughs first"), "{text}");
        assert!(text.contains("B: the joke"), "{text}");
        assert!(press(&mut app, Tab).contains("newest first"));
        press(&mut app, Down);
        let text = press(&mut app, Enter);
        assert_eq!(app.date, d(2023, 1, 1));
        assert!(text.contains("decent funny 2"), "{text}");
        assert!(!text.contains("bc 1"), "{text}");
        app.record = Some(Record::Slang);
        let text = buffer_text(&render(120, 40, &mut app, &theme, None));
        assert!(
            text.contains("Most used") && text.contains("bc 1"),
            "{text}"
        );
        app.record = Some(Record::Laughs);
        let text = buffer_text(&render(120, 40, &mut app, &theme, None));
        assert!(
            text.contains("Laughs") && text.contains("17") && text.contains("All time"),
            "{text}"
        );

        press(&mut app, Char('e'));
        for (w, h) in [(80, 20), (200, 60)] {
            render(w, h, &mut app, &theme, None);
        }
    }

    #[test]
    fn commands_open_every_screen_at_every_size() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let theme = Theme::fallback();
        let mut app = sample_app();
        let mut typed = |text: &str| {
            let keys = std::iter::once(KeyCode::Char(':'));
            for code in keys.chain(text.chars().map(KeyCode::Char)) {
                app.key(KeyEvent::new(code, KeyModifiers::NONE));
            }
            let list = buffer_text(&render(132, 38, &mut app, &theme, None));
            app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            app.tick(std::time::Duration::from_secs(5));
            for (w, h) in [(80, 20), (100, 24), (220, 70)] {
                render(w, h, &mut app, &theme, None);
            }
            let after = buffer_text(&render(132, 38, &mut app, &theme, None));
            app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
            (list, after)
        };
        let (list, heat) = typed("heat");
        assert!(list.contains("every day of every year"), "{list}");
        assert!(heat.contains("2020") && heat.contains("2022"), "{heat}");
        assert!(heat.contains("Mon 12 Sep 2022   4 messages"), "{heat}");
        let (_, versus) = typed("versus");
        assert!(
            versus.contains("VS") && versus.contains("Reply speed"),
            "{versus}"
        );
        let (_, wrapped) = typed("wrapped 2021");
        assert!(wrapped.contains("In 2021, all of you sent"), "{wrapped}");
        let (_, receipt) = typed("receipt");
        assert!(receipt.contains("open since 12 Sep 2020"), "{receipt}");
        let (_, dna) = typed("dna");
        assert!(dna.contains("12 Sep to 18 Sep 2022"), "{dna}");
        let (_, tape) = typed("tape");
        assert!(
            tape.contains("SIDE A") && tape.contains("blank tape"),
            "{tape}"
        );
        let (_, dream) = typed("dream");
        assert!(dream.contains("tau is dreaming"), "{dream}");
        for (command, label, value) in [
            ("laughs", "Decent funny", "0"),
            ("slang", "Slang", "0"),
            ("longest chat", "Longest chat", "3m"),
            ("longest streak", "Longest streak", "1 day"),
        ] {
            let (list, shown) = typed(command);
            assert!(list.contains(&format!("{command} ")), "{list}");
            assert!(
                shown.contains(label) && shown.contains(value),
                "missing {label}/{value}:\n{shown}"
            );
            assert!(shown.contains("All time"), "{shown}");
        }
        // Command results always dock on the right edge, never centered.
        for (w, h) in [(80u16, 20u16), (160, 45)] {
            for cmd in [
                "laughs",
                "slang",
                "longest chat",
                "longest streak",
                "details",
            ] {
                let mut app2 = sample_app();
                for code in std::iter::once(KeyCode::Char(':'))
                    .chain(cmd.chars().map(KeyCode::Char))
                    .chain(std::iter::once(KeyCode::Enter))
                {
                    app2.key(KeyEvent::new(code, KeyModifiers::NONE));
                }
                let buf = render(w, h, &mut app2, &theme, None);
                let panel_x = w - 2 - command::PANEL_W;
                let top_y = if h >= 24 { 5 } else { 3 };
                assert_eq!(buf[(panel_x, top_y)].symbol(), "╭", "{cmd} at {w}x{h}");
                assert_eq!(buf[(w - 3, top_y)].symbol(), "╮", "{cmd} at {w}x{h}");
            }
        }
        let (_, wrong) = typed("go 1999");
        assert!(wrong.contains("no messages then"), "{wrong}");
        let (_, there) = typed("go 2020");
        assert!(there.contains("older memory here"), "{there}");
    }

    #[test]
    fn a_playing_tape_shows_the_song_at_every_point_and_size() {
        let theme = Theme::fallback();
        let mut app = sample_app();
        app.view = Some(views::View::Tape);
        for (at, length) in [(0.0, 0.0), (75.0, 268.0), (300.0, 268.0), (f64::NAN, 1.0)] {
            let song = SongView {
                label: "2022.mp3",
                playing: true,
                at,
                length,
            };
            for (w, h) in [(80, 20), (132, 38)] {
                let text = buffer_text(&render(w, h, &mut app, &theme, Some(&song)));
                assert!(
                    text.contains("2022  2022.mp3") && text.contains("▶ "),
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn backgrounds_never_change_the_text() {
        let theme = Theme::fallback();
        let mut app = sample_app();
        app.pet = false;
        app.chats[0].me = Some(0);
        app.info = true;
        let plain = render(120, 40, &mut app, &theme, None);
        // Only the F1 mode badge pill in the footer carries a background under Clear.
        for y in 0..plain.area.height {
            for x in 0..plain.area.width {
                let is_badge = y == plain.area.height - 2 && (2..8).contains(&x);
                if !is_badge {
                    assert_eq!(plain[(x, y)].bg, Color::Reset, "bg set at ({x},{y})");
                }
            }
        }
        for kind in [Backdrop::Stars, Backdrop::Doodles, Backdrop::Sky] {
            app.set_backdrop(kind);
            let buf = render(120, 40, &mut app, &theme, None);
            let mut added = 0;
            for (a, b) in plain.content().iter().zip(buf.content()) {
                if a.symbol() == " " {
                    added += usize::from(b.symbol() != " ");
                } else {
                    assert_eq!(a.symbol(), b.symbol());
                }
            }
            assert!(added > 10, "{kind:?} added {added}");
            let filled = buf.content().iter().all(|c| c.bg != Color::Reset);
            assert_eq!(filled, kind == Backdrop::Sky);
        }
        app.truecolor = false;
        app.set_backdrop(Backdrop::Sky);
        assert_eq!(app.backdrop, Backdrop::Clear);
    }

    #[test]
    fn the_pet_shows_where_there_is_room() {
        let theme = Theme::fallback();
        let mut app = sample_app();
        let name = pet::name(&app.chats[0]);
        for (w, h, shown) in [(132, 38, true), (80, 24, true), (80, 20, false)] {
            let text = buffer_text(&render(w, h, &mut app, &theme, None));
            assert_eq!(text.contains(name), shown, "{w}x{h}\n{text}");
            assert!(text.contains("ghosted for") == shown);
        }
        app.pet = false;
        assert!(!buffer_text(&render(132, 38, &mut app, &theme, None)).contains(name));
    }

    #[test]
    fn stats_panel_drops_whole_sections_and_hides_when_narrow() {
        let mut app = sample_app();
        app.pet = false;
        let theme = Theme::fallback();
        let mut text = |w, h| buffer_text(&render(w, h, &mut app, &theme, None));

        let tall = text(120, 40);
        for want in ["ALL TIME", "Messages           6"] {
            assert!(tall.contains(want), "missing {want}:\n{tall}");
        }
        for moved in ["LAUGHS", "SLANG", "LONGEST"] {
            assert!(!tall.contains(moved), "{moved} is a command now:\n{tall}");
        }
        let short = text(120, 20);
        assert!(
            short.contains("ALL TIME") && short.matches("Characters").count() == 1,
            "{short}"
        );
        assert!(!text(90, 38).contains("ALL TIME"));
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
        for y in 5..35 {
            assert_eq!(buf[(0, y)].symbol(), "│");
            assert_eq!(buf[(131, y)].symbol(), "│");
        }
        let topbar = buffer_row(&buf, 3);
        assert!(topbar.contains("日本語🎉"), "missing chat name: {topbar:?}");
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
        assert!(footer.contains("details"));
    }

    #[test]
    fn media_wall_opens_filters_jumps_and_handles_empty_export() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let theme = Theme::fallback();

        // Chat without media shows the exact Include media guidance.
        let mut empty_app = sample_app();
        empty_app.key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        let empty_text = buffer_text(&render(120, 30, &mut empty_app, &theme, None));
        assert!(
            empty_text.contains("this export has no media, export again with Include media"),
            "{empty_text}"
        );
        empty_app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(empty_app.view.is_none());

        // Chat with indexed attachments across two months.
        let src = media::MediaSource::zip_index_from_entries(
            std::path::PathBuf::from("/tmp/synth-media.zip"),
            vec![
                media::ZipEntryMeta {
                    entry_name: "IMG-1.jpg".into(),
                    index: 0,
                    size: 4096,
                    stored: true,
                },
                media::ZipEntryMeta {
                    entry_name: "VID-1.mp4".into(),
                    index: 1,
                    size: 16384,
                    stored: true,
                },
                media::ZipEntryMeta {
                    entry_name: "STK-1.webp".into(),
                    index: 2,
                    size: 2048,
                    stored: true,
                },
                media::ZipEntryMeta {
                    entry_name: "PTT-1.opus".into(),
                    index: 3,
                    size: 8192,
                    stored: true,
                },
                media::ZipEntryMeta {
                    entry_name: "Trip.pdf".into(),
                    index: 4,
                    size: 32768,
                    stored: true,
                },
            ],
        );
        let messages = vec![
            msg(
                (2024, 2, 5),
                (10, 0),
                0,
                "Trip.pdf (file attached)",
                Kind::Media,
            ),
            msg(
                (2024, 2, 6),
                (11, 0),
                1,
                "PTT-1.opus (file attached)",
                Kind::Media,
            ),
            msg(
                (2024, 3, 10),
                (12, 0),
                0,
                "IMG-1.jpg (file attached)\ncap",
                Kind::Media,
            ),
            msg(
                (2024, 3, 10),
                (12, 1),
                1,
                "VID-1.mp4 (file attached)",
                Kind::Media,
            ),
            msg(
                (2024, 3, 10),
                (12, 2),
                0,
                "STK-1.webp (file attached)",
                Kind::Media,
            ),
            msg((2024, 3, 10), (12, 3), 1, "sticker omitted", Kind::Media),
        ];
        let chat = Chat::with_media(
            "MediaChat".into(),
            Parsed {
                people: vec!["Asha".into(), "You".into()],
                messages,
                order: DateOrder::Dmy,
                order_guessed: false,
            },
            src,
        );
        let mut app = App::new(vec![chat]);

        // Open via `:media` command.
        for code in std::iter::once(KeyCode::Char(':'))
            .chain("media".chars().map(KeyCode::Char))
            .chain(std::iter::once(KeyCode::Enter))
        {
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        assert!(matches!(app.view, Some(View::Media { .. })));

        for (w, h) in [(80, 20), (160, 45)] {
            let text = buffer_text(&render(w, h, &mut app, &theme, None));
            assert!(text.contains("All 6"), "missing All 6 at {w}x{h}:\n{text}");
            assert!(text.contains("Photos 1"), "{text}");
            assert!(text.contains("Videos 1"), "{text}");
            assert!(text.contains("Stickers 2"), "{text}");
            assert!(text.contains("Voice 1"), "{text}");
            assert!(text.contains("Files 1"), "{text}");
            assert!(text.contains("Mar 2024"), "{text}");
        }

        // `t` cycles filter to Photos.
        app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        assert!(matches!(
            app.view,
            Some(View::Media {
                filter: MediaFilter::Photos,
                ..
            })
        ));
        // Cycle back to All, jump month with PgDn to Feb 2024, then `g` to exact message.
        for _ in 0..5 {
            app.key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        }
        app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
        assert!(app.view.is_none());
        assert_eq!(app.date, d(2024, 2, 6));
    }

    #[test]
    fn overlay_hides_chat_images_and_keeps_bars() {
        let theme = Theme::fallback();
        let src = media::MediaSource::zip_index_from_entries(
            std::path::PathBuf::from("/tmp/does-not-exist-overlay.zip"),
            vec![media::ZipEntryMeta {
                entry_name: "IMG-1.png".into(),
                index: 0,
                size: 100,
                stored: true,
            }],
        );
        let messages = vec![msg(
            (2024, 3, 10),
            (12, 0),
            0,
            "IMG-1.png (file attached)\nhello caption",
            Kind::Media,
        )];
        let chat = Chat::with_media(
            "ImgChat".into(),
            Parsed {
                people: vec!["Asha".into()],
                messages,
                order: DateOrder::Dmy,
                order_guessed: false,
            },
            src,
        );
        let mut app = App::new(vec![chat]);
        app.images_enabled = true;
        let mut engine =
            MediaEngine::with_picker(Some(ratatui_image::picker::Picker::halfblocks()));

        // Insert a cached halfblock image for message 0 so it would draw if uncovered.
        let img = image::DynamicImage::new_rgba8(40, 40);
        let proto = ratatui_image::sliced::SlicedProtocol::new_with_resize(
            &ratatui_image::picker::Picker::halfblocks(),
            img,
            ratatui::layout::Size::new(10, 5),
            ratatui_image::Resize::Fit(None),
        )
        .unwrap();
        let key = CacheKey {
            chat: 0,
            msg_index: 0,
            max_w: 40,
            max_h: 12,
            fullscreen: false,
        };
        engine.insert_cached_for_test(
            key,
            CachedImage::Sliced {
                proto,
                size: ratatui::layout::Size::new(10, 5),
                nat_w: 40,
                nat_h: 40,
            },
            1024,
        );

        // Render with dropdown covering top-left of message area at 80x20.
        app.focus = Column::Chats;
        let backend = TestBackend::new(80, 20);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| draw_with_media(f, &mut app, &theme, None, Some(&mut engine)))
            .unwrap();
        let text = buffer_text(terminal.backend().buffer());
        assert!(text.contains("chats"));
        // Halfblocks draw "▀"/"▄"; none should bleed inside the dropdown box (x=2..32).
        let buf = terminal.backend().buffer();
        for y in 4..10u16 {
            for x in 3..31u16 {
                let sym = buf[(x, y)].symbol();
                assert!(
                    sym != "▀" && sym != "▄",
                    "image bled under dropdown at ({x},{y}): {sym:?}"
                );
            }
        }
    }

    #[test]
    fn side_media_preview_shows_on_wide_window_and_yields_to_command_panel() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let theme = Theme::fallback();
        let src = media::MediaSource::zip_index_from_entries(
            std::path::PathBuf::from("/tmp/does-not-exist-a3.zip"),
            vec![media::ZipEntryMeta {
                entry_name: "IMG-1.jpg".into(),
                index: 0,
                size: 4096,
                stored: true,
            }],
        );
        let messages = vec![msg(
            (2024, 3, 10),
            (21, 5),
            0,
            "IMG-1.jpg (file attached)\nthe view from the top",
            Kind::Media,
        )];
        let chat = Chat::with_media(
            "Asha".into(),
            Parsed {
                people: vec!["Asha".into()],
                messages,
                order: DateOrder::Dmy,
                order_guessed: false,
            },
            src,
        );
        let mut app = App::new(vec![chat]);
        app.images_enabled = true;
        let mut engine =
            MediaEngine::with_picker(Some(ratatui_image::picker::Picker::halfblocks()));
        let backend = TestBackend::new(160, 45);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| draw_with_media(f, &mut app, &theme, None, Some(&mut engine)))
            .unwrap();
        let text = buffer_text(terminal.backend().buffer());
        // Chat stays compact text-only with marker, side panel shows Preview.
        assert!(text.contains("▣ Photo, the view from the top"), "{text}");
        assert!(text.contains("Preview"), "{text}");
        assert!(text.contains("follows the message"), "{text}");
        assert!(
            text.contains("▗█████▌") && text.contains("ASHA ARCHIVE"),
            "{text}"
        );
        assert!(text.contains(" READ "), "{text}");

        // Opening command panel replaces A3 preview cleanly.
        app.key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE));
        terminal
            .draw(|f| draw_with_media(f, &mut app, &theme, None, Some(&mut engine)))
            .unwrap();
        let cmd_text = buffer_text(terminal.backend().buffer());
        assert!(cmd_text.contains(" CMD "), "{cmd_text}");
        assert!(!cmd_text.contains("follows the message"), "{cmd_text}");

        // Text-only / omitted-media chat hides the side preview box completely.
        let mut plain_app = sample_app();
        plain_app.images_enabled = true;
        terminal
            .draw(|f| draw_with_media(f, &mut plain_app, &theme, None, Some(&mut engine)))
            .unwrap();
        let plain_text = buffer_text(terminal.backend().buffer());
        assert!(!plain_text.contains("no photo on screen"), "{plain_text}");
        assert!(!plain_text.contains("follows the message"), "{plain_text}");
        assert!(!plain_text.contains("Preview"), "{plain_text}");
    }
}
