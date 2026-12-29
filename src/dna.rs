//! The chat as a double helix: one strand for each person, one rung for each week.

use chrono::{Datelike, NaiveDate, TimeDelta};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use unicode_width::UnicodeWidthStr;

use crate::model::Chat;
use crate::stats::short_number;
use crate::theme::blend;
use crate::ui::{month_short, person_color, truncate_ellipsis};
use crate::views::{Scene, center, put};

/// Cells between two rungs.
const STEP: i32 = 3;
/// How far the strands turn with every cell, and with every second.
const TWIST: f32 = 0.17;
const SPIN: f32 = 0.8;

fn monday(date: NaiveDate) -> NaiveDate {
    let back = i64::from(date.weekday().num_days_from_monday());
    date.checked_sub_signed(TimeDelta::days(back))
        .unwrap_or(date)
}

/// Which week of the chat `date` falls in, counting from its first message.
pub(crate) fn week_at(chat: &Chat, date: NaiveDate) -> usize {
    let first = chat.messages().first().map_or(date, |m| m.at.date());
    let weeks = (monday(date) - monday(first)).num_days() / 7;
    usize::try_from(weeks).unwrap_or(0)
}

pub(crate) fn last_week(chat: &Chat) -> usize {
    let last = chat.messages().last();
    last.map_or(0, |m| week_at(chat, m.at.date()))
}

fn days_of(chat: &Chat, week: usize) -> impl Iterator<Item = NaiveDate> + use<> {
    let first = chat.messages().first().map(|m| monday(m.at.date()));
    let start = first.and_then(|d| d.checked_add_signed(TimeDelta::weeks(week as i64)));
    start.into_iter().flat_map(|d| d.iter_days().take(7))
}

/// The first day of a week that has messages.
pub(crate) fn first_day(chat: &Chat, week: usize) -> Option<NaiveDate> {
    days_of(chat, week).find(|&day| !chat.day(day).is_empty())
}

fn counts(chat: &Chat, week: usize, sides: [u16; 2]) -> [usize; 2] {
    let mut out = [0, 0];
    for day in days_of(chat, week) {
        for msg in chat.day(day) {
            for (n, side) in out.iter_mut().zip(sides) {
                *n += usize::from(msg.who == side);
            }
        }
    }
    out
}

pub(crate) fn draw(buf: &mut Buffer, rect: Rect, week: usize, sides: [u16; 2], scene: &Scene) {
    let &Scene {
        chat, age, theme, ..
    } = scene;
    let muted = Style::default().fg(theme.muted);
    let bold = Style::default().fg(theme.ink).add_modifier(Modifier::BOLD);
    let colors = sides.map(|who| person_color(theme, who));
    let names = sides.map(|who| {
        let name = chat.people.get(usize::from(who));
        truncate_ellipsis(name.map_or("?", String::as_str), 24)
    });

    // Names above, the chosen week in two lines below.
    let left = format!("● {}", names[0]);
    put(buf, rect.x, rect.y, &left, Style::default().fg(colors[0]));
    let right = format!("{} ◆", names[1]);
    let x = rect.right() - right.width() as u16;
    put(buf, x, rect.y, &right, Style::default().fg(colors[1]));

    let room = rect.height - 5;
    let reach = f32::from((room - 1).min(18)) / 2.0;
    let mid = f32::from(rect.y + 1) + f32::from(room) / 2.0;
    let center_x = i32::from(rect.x + rect.width / 2);
    let last = last_week(chat) as i32;
    let week_of = |x: u16| {
        let along = week as i32 * STEP + i32::from(x) - center_x;
        (along.div_euclid(STEP), along.rem_euclid(STEP) == 0, along)
    };
    let shown: Vec<_> = (rect.left()..rect.right())
        .filter_map(|x| {
            let (w, rung, along) = week_of(x);
            let inside = (0..=last).contains(&w) && (w < last || rung);
            let count = || counts(chat, w as usize, sides);
            inside.then(|| (x, along, w as usize == week, rung.then(count)))
        })
        .collect();
    let totals = shown.iter().filter_map(|s| s.3.map(|[a, b]| a + b));
    let loudest = totals.max().unwrap_or(1).max(1);

    for (x, along, chosen, rung) in shown {
        let angle = along as f32 * TWIST + age * SPIN;
        let at = |side: f32| (mid + side * reach * angle.sin()).round() as u16;
        let ends = [at(1.0), at(-1.0)];
        if let Some([a, b]) = rung.filter(|[a, b]| a + b > 0) {
            // Each half is as long as that person's share, and brighter in loud weeks.
            let share = a as f32 / (a + b) as f32;
            let loud = ((a + b) as f32 / loudest as f32).sqrt();
            let (top, bottom) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
            let length = f32::from(bottom - top);
            for y in top + 1..bottom {
                let from_left_strand = f32::from(y.abs_diff(ends[0]));
                let side = usize::from(from_left_strand > length * share);
                let symbol = if chosen { "┃" } else { ["│", "┊"][side] };
                let color = if chosen {
                    colors[side]
                } else {
                    blend(theme.line, colors[side], loud * 0.8)
                };
                put(buf, x, y, symbol, Style::default().fg(color));
            }
        }
        // The strand at the back is drawn first, small and dim.
        let front = usize::from(angle.cos() < 0.0);
        for side in [1 - front, front] {
            let (symbol, color) = if side == front {
                (["●", "◆"][side], colors[side])
            } else {
                ("·", blend(colors[side], theme.line, 0.4))
            };
            put(buf, x, ends[side], symbol, Style::default().fg(color));
        }
    }

    let y = rect.bottom() - 3;
    put(buf, center_x as u16, y, "▲", bold);
    let mut days = days_of(chat, week);
    if let (Some(first), Some(last)) = (days.next(), days.last()) {
        let when = format!(
            "{} {} to {} {} {}",
            first.day(),
            month_short(first.month()),
            last.day(),
            month_short(last.month()),
            last.year()
        );
        center(buf, rect, y + 1, &when, bold);
    }
    let [a, b] = counts(chat, week, sides);
    let text = if a + b == 0 {
        "nobody wrote".into()
    } else {
        let [a, b] = [a, b].map(short_number);
        format!("{} {a}   {} {b}", names[0], names[1])
    };
    center(buf, rect, y + 2, &text, muted);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn weeks_run_from_monday_and_split_by_person() {
        // 3 January 2024 is a Wednesday.
        let text = "\
03/01/2024, 09:00 - A: one\n\
07/01/2024, 09:00 - B: two\n\
08/01/2024, 09:00 - B: three\n\
25/01/2024, 09:00 - A: four\n";
        let chat = Chat::new("x".into(), parse(text, None).unwrap());
        let d = |day| NaiveDate::from_ymd_opt(2024, 1, day).unwrap();
        assert_eq!(
            [d(3), d(7), d(8), d(25)].map(|d| week_at(&chat, d)),
            [0, 0, 1, 3]
        );
        assert_eq!(last_week(&chat), 3);
        assert_eq!(counts(&chat, 0, [0, 1]), [1, 1]);
        assert_eq!(counts(&chat, 1, [0, 1]), [0, 1]);
        assert_eq!(first_day(&chat, 1), Some(d(8)));
        assert_eq!(first_day(&chat, 2), None);
        assert_eq!(week_at(&chat, d(1)), 0);
    }
}
