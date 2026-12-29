//! The friendship as a shop receipt, on screen or as plain text.

use chrono::Datelike;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthStr;

use crate::fun::{self, PHRASES};
use crate::model::Chat;
use crate::stats::{Totals, short_number};
use crate::theme::Theme;
use crate::ui::{fill_bg, truncate_ellipsis};
use crate::views::{ease, put};

/// Printed width, and the paper around it.
const TEXT_W: usize = 40;
const PAPER_W: u16 = TEXT_W as u16 + 6;
/// How long printing takes, in seconds.
const PRINTING: f32 = 1.3;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Print {
    Blank,
    Cut,
    Title(String),
    Small(String),
    Item(String, String),
    Total(String, String),
}

/// The longest stretch of whole days without a message.
fn silence(chat: &Chat, year: Option<i32>) -> i64 {
    let days = chat.day_counts().map(|(day, _)| day);
    let days: Vec<_> = days
        .filter(|d| year.is_none_or(|y| d.year() == y))
        .collect();
    let gaps = days.windows(2).map(|w| (w[1] - w[0]).num_days() - 1);
    gaps.max().unwrap_or(0)
}

fn slip(chat: &Chat, year: Option<i32>) -> Vec<Print> {
    use Print::{Blank, Cut, Item, Small, Title, Total};

    let stats = chat.stats();
    let nothing = Totals::default();
    let t = match year {
        Some(year) => stats.years.get(&year).unwrap_or(&nothing),
        None => &stats.all,
    };
    let names = match &chat.people[..] {
        [a, b] => format!("{a} & {b}"),
        _ => chat.name.clone(),
    };
    let first = chat.messages().first().map(|m| m.at.format("%-d %b %Y"));
    let open = match (year, first) {
        (Some(year), _) => format!("everything from {year}"),
        (None, Some(first)) => format!("open since {first}"),
        (None, None) => "not open yet".into(),
    };
    let mut out = vec![
        Title("F R I E N D S H I P   S T O R E".into()),
        Small(truncate_ellipsis(&names, TEXT_W)),
        Small(open),
        Cut,
    ];

    let mut item = |n: usize, what: &str, price: &str| {
        if n > 0 {
            let plural = if n == 1 { "" } else { "s" };
            let what = what.replace("(s)", plural);
            let line = format!("{:<6}{what}", short_number(n));
            out.push(Item(line, price.into()));
        }
    };
    item(t.messages, "message(s)", "delivered");
    item(t.chars, "letter(s)", "typed by hand");
    item(t.laughs, "laugh(s)", "on the house");
    item(t.funny, "funny moment(s)", "priceless");
    if let Some(&(word, n)) = fun::ranked(&t.slang).first() {
        item(n, &format!("\"{word}\""), "not for kids");
    }
    for (phrase, n) in PHRASES.iter().zip(t.phrases) {
        item(n, &format!("\"{}\"", phrase.name), phrase.price);
    }
    item(t.night(), "after midnight", "night rate");
    if let Some(sitting) = t.sitting {
        item(1, &format!("chat of {}", sitting.length()), "1 charger");
    }
    if let Some(days) = t.streak.map(|s| s.days()).filter(|&days| days > 1) {
        item(days as usize, "days in a row", "loyalty card");
    }
    item(
        silence(chat, year) as usize,
        "day(s) of silence",
        "refunded",
    );

    let friends = match t.people.len() {
        0..=2 => "1 friendship".into(),
        n => format!("{n} friends"),
    };
    out.extend([
        Cut,
        Total("SUBTOTAL".into(), friends),
        Item("Emotional damage".into(), "included".into()),
        Blank,
        Total("TOTAL".into(), "STILL GOING".into()),
        Blank,
        Title(barcode(t)),
        Title(barcode(t)),
        Small(format!("{:013}", t.messages * 1_000 + t.laughs % 1_000)),
        Blank,
        Title("NO RETURNS. NO EXCHANGES.".into()),
        Small("thank you, come online again".into()),
    ]);
    out
}

/// Stripes that depend on the numbers, so every receipt has its own.
fn barcode(t: &Totals) -> String {
    let mut bits = t.messages.wrapping_mul(0x9E37_79B1) ^ t.chars.wrapping_mul(0x85EB_CA6B);
    let stripe = |_| {
        bits = bits.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ["█", "▌", "▐", "│", "▌", " "][(bits >> 16) % 6]
    };
    (0..32).map(stripe).collect()
}

fn spread(left: &str, right: &str) -> String {
    let left = truncate_ellipsis(left, TEXT_W - right.width() - 1);
    let gap = TEXT_W - left.width() - right.width();
    format!("{left}{}{right}", " ".repeat(gap))
}

fn centered(text: &str) -> String {
    let pad = TEXT_W.saturating_sub(text.width()) / 2;
    format!("{}{text}", " ".repeat(pad))
}

impl Print {
    fn text(&self) -> String {
        match self {
            Print::Blank => String::new(),
            Print::Cut => "- ".repeat(TEXT_W / 2),
            Print::Title(text) | Print::Small(text) => centered(text),
            Print::Item(left, right) | Print::Total(left, right) => spread(left, right),
        }
    }
}

/// The receipt as printed by `--receipt`.
pub fn text(chat: &Chat) -> String {
    let lines = slip(chat, None);
    let lines = lines.iter().map(|line| {
        let line: String = line.text().chars().filter(|c| !c.is_control()).collect();
        format!("{}\n", line.trim_end())
    });
    lines.collect()
}

/// Draws the slip sliding out from below. `top` is the first line shown when it is taller
/// than the window, and is kept in range.
pub(crate) fn draw(
    buf: &mut Buffer,
    rect: Rect,
    chat: &Chat,
    year: Option<i32>,
    top: &mut usize,
    age: f32,
    theme: &Theme,
) {
    let lines = slip(chat, year);
    // Torn edges above and below.
    let height = lines.len() + 2;
    let visible = height.min(rect.height.into());
    *top = (*top).min(height - visible);
    let hidden = (visible as f32 * (1.0 - ease(age / PRINTING))) as u16;
    let x = rect.x + rect.width.saturating_sub(PAPER_W) / 2;
    let y = rect.y + (rect.height - visible as u16) / 2 + hidden;

    // Paper is paper in every theme, but it needs exact colors.
    let exact = matches!(theme.accent, Color::Rgb(..));
    let (paper, ink, faint) = if exact {
        let rgb = Color::Rgb;
        (rgb(233, 228, 214), rgb(29, 27, 23), rgb(104, 99, 87))
    } else {
        (Color::White, Color::Black, Color::DarkGray)
    };
    let edge = Style::default().fg(paper);
    for (i, y) in (*top..height).zip(y..rect.bottom()) {
        if i == 0 || i == height - 1 {
            let tooth = if i == 0 { " ▄" } else { " ▀" };
            put(buf, x, y, &tooth.repeat(usize::from(PAPER_W) / 2), edge);
            continue;
        }
        fill_bg(buf, Rect::new(x, y, PAPER_W, 1), paper);
        let line = &lines[i - 1];
        let style = match line {
            Print::Total(..) | Print::Title(_) => {
                Style::default().fg(ink).add_modifier(Modifier::BOLD)
            }
            Print::Small(_) | Print::Cut => Style::default().fg(faint),
            _ => Style::default().fg(ink),
        };
        put(buf, x + 3, y, &line.text(), style.bg(paper));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn lists_what_happened_and_leaves_out_what_did_not() {
        let text = "\
01/01/2024, 09:00 - Asha: 5 min\n\
01/01/2024, 09:40 - Me: ok sorry\n\
09/01/2024, 09:00 - Asha: good night 😂😂\n\
01/02/2025, 09:00 - Me: bc\n";
        let chat = Chat::new("Asha".into(), parse(text, None).unwrap());
        let all = super::text(&chat);
        for want in [
            "Asha & Me",
            "open since 1 Jan 2024",
            "4     messages",
            "1     \"5 min\"",
            "1     \"sorry\"",
            "1     \"bc\"",
            "388   days of silence",
            "1 friendship",
        ] {
            assert!(all.contains(want), "missing {want}:\n{all}");
        }
        assert!(!all.contains("after midnight") && !all.contains("in a row"));
        assert!(all.lines().all(|l| l.width() <= TEXT_W), "{all}");
        let year: String = slip(&chat, Some(2024)).iter().map(Print::text).collect();
        assert!(year.contains("everything from 2024") && year.contains("7     days of silence"));
        assert!(!year.contains("\"bc\""));
    }

    #[test]
    fn an_empty_chat_and_long_names_still_print() {
        let long = format!("01/01/2024, 09:00 - {}: hi\n", "नाम".repeat(40));
        let chat = Chat::new("x".repeat(200), parse(&long, None).unwrap());
        assert!(super::text(&chat).lines().all(|l| l.width() <= TEXT_W));
        assert!(!slip(&chat, Some(1999)).is_empty());
    }
}
