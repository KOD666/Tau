//! The pet that lives beside the messages and reacts to what is being read.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::fun::{self, Slang};
use crate::model::Chat;
use crate::parse::Kind;
use crate::theme::Theme;
use crate::ui::render_line;

/// Room the pet takes, with its words beside it.
pub(crate) const W: u16 = 26;
pub(crate) const H: u16 = 4;
/// How long it keeps moving after something changes, in seconds.
pub(crate) const LIVELY: f32 = 3.0;

/// Messages before and after the one being read that it notices.
const NEAR: usize = 4;
const SILENT_DAYS: i64 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mood {
    Reading,
    /// This many laughing emojis are close by.
    Laughing(usize),
    /// The message has slang in it.
    Shocked,
    /// It is past midnight in the chat.
    Sleepy,
    /// Nobody wrote for this many days.
    Ghost(i64),
}

/// What it makes of the message at `index`.
pub(crate) fn mood(chat: &Chat, index: usize) -> Mood {
    use chrono::Timelike;

    let messages = chat.messages();
    let Some(msg) = messages.get(index) else {
        return Mood::Reading;
    };
    let near = index.saturating_sub(NEAR)..(index + NEAR + 1).min(messages.len());
    let silence = messages[near.clone()]
        .windows(2)
        .map(|pair| (pair[1].at.date() - pair[0].at.date()).num_days())
        .max();
    if let Some(days) = silence.filter(|&days| days >= SILENT_DAYS) {
        return Mood::Ghost(days);
    }
    let moments = &chat.stats().moments;
    let from = moments.partition_point(|m| m.start < near.start);
    let laughs = moments[from..].iter().take_while(|m| m.start < near.end);
    if let Some(laughs) = laughs.map(|m| m.laughs).max() {
        return Mood::Laughing(laughs);
    }
    let mut slang = Slang::default();
    if msg.kind == Kind::Text {
        fun::count_slang(&msg.text, &mut slang);
    }
    if slang.iter().any(|&n| n > 0) {
        Mood::Shocked
    } else if msg.at.hour() < 5 {
        Mood::Sleepy
    } else {
        Mood::Reading
    }
}

const NAMES: [&str; 12] = [
    "Moti", "Chiku", "Laddu", "Golu", "Pintu", "Bholu", "Jalebi", "Momo", "Gullu", "Tuffy",
    "Barfi", "Chotu",
];

/// `X` is the body, `o` is dark, `r` the open mouth.
const EARS: [&str; 4] = ["..X....X..", ".XX....XX.", "....XX....", "X........X"];
const FEET: [&str; 2] = [".XX....XX.", "..XX..XX.."];

/// The same chat always gets the same pet.
fn seed(chat: &Chat) -> usize {
    let hash = chat.name.bytes().fold(0xcbf2_9ce4u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    (hash >> 8) as usize
}

pub(crate) fn name(chat: &Chat) -> &'static str {
    NAMES[seed(chat) % NAMES.len()]
}

/// Up to five hearts, more in the years with more laughs per message.
fn hearts(chat: &Chat, year: i32) -> usize {
    let years = &chat.stats().years;
    let rate = |t: &crate::stats::Totals| t.laughs as f32 / t.messages.max(1) as f32;
    let best = years.values().map(rate).fold(0.0, f32::max);
    if best == 0.0 {
        return 3;
    }
    1 + (years.get(&year).map_or(0.0, rate) / best * 4.0).round() as usize
}

fn sprite(mood: Mood, seed: usize, age: f32, beat: u32) -> Vec<&'static str> {
    let step = if age < LIVELY { (age * 7.0) as u32 } else { 0 };
    let face = match mood {
        Mood::Reading if beat % 6 == 5 => ["XXXXXXXXXX", "XXoXXXXoXX", "XXXXooXXXX"],
        Mood::Reading => ["XXoXXXXoXX", "XXoXXXXoXX", "XXXXooXXXX"],
        Mood::Laughing(_) => ["XoXoXXoXoX", "oXoXXoXoXo", "XXrrrrrrXX"],
        Mood::Shocked => ["XooXXXXooX", "XooXXXXooX", "XXXXrrXXXX"],
        Mood::Sleepy => ["XXXXXXXXXX", "XoooXXoooX", "XXXXXXXXXX"],
        Mood::Ghost(_) => ["XXooXXooXX", "XXooXXooXX", "XXXXXXXXXX"],
    };
    let mut rows = vec![EARS[seed / 16 % EARS.len()], ".XXXXXXXX.", "XXXXXXXXXX"];
    rows.extend(face);
    rows.push("XXXXXXXXXX");
    let (feet, down) = match mood {
        Mood::Ghost(_) => ("X.XX.XX.XX", beat / 2 % 2 == 1),
        Mood::Laughing(_) => (FEET[0], step % 2 == 1),
        _ => (FEET[step as usize / 2 % 2], false),
    };
    rows.push(feet);
    if down {
        // One pixel lower, with the feet tucked in.
        rows.pop();
        rows.insert(0, "..........");
    }
    rows
}

/// Draws rows of pixels, two to a cell. Pixels without a color stay see-through.
fn draw_pixels(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    rows: &[&str],
    color: impl Fn(char) -> Option<Color>,
) {
    for (row, pair) in rows.chunks(2).enumerate() {
        let below = pair.get(1).copied().unwrap_or("");
        let mut below = below.chars().map(&color);
        for (col, top) in pair[0].chars().map(&color).enumerate() {
            let at = (x + col as u16, y + row as u16);
            let Some(cell) = buf.cell_mut(at) else {
                continue;
            };
            match (top, below.next().flatten()) {
                (None, None) => {}
                (Some(a), None) => _ = cell.set_symbol("▀").set_fg(a),
                (None, Some(b)) => _ = cell.set_symbol("▄").set_fg(b),
                (Some(a), Some(b)) if a == b => _ = cell.set_symbol("█").set_fg(a),
                (Some(a), Some(b)) => _ = cell.set_symbol("▀").set_fg(a).set_bg(b),
            }
        }
    }
}

pub(crate) struct Pet<'a> {
    pub chat: &'a Chat,
    pub year: i32,
    pub mood: Mood,
    pub words: Option<[String; 2]>,
    /// Seconds since the mood changed.
    pub age: f32,
    /// Goes up every second.
    pub beat: u32,
}

impl Pet<'_> {
    pub fn draw(&self, buf: &mut Buffer, rect: Rect, theme: &Theme) {
        let seed = seed(self.chat);
        let body = match self.mood {
            Mood::Ghost(_) => theme.muted,
            _ => theme.people[seed % theme.people.len()],
        };
        let rows = sprite(self.mood, seed, self.age, self.beat);
        draw_pixels(buf, rect.x, rect.y, &rows, |pixel| match pixel {
            'X' => Some(body),
            'o' => Some(theme.on_accent),
            'r' => Some(theme.heat),
            _ => None,
        });

        let words = match &self.words {
            Some(words) => words.clone(),
            None => match self.mood {
                Mood::Reading => ["reading".into(), "along".into()],
                Mood::Laughing(n) if n >= 7 => ["lost it,".into(), format!("{n} laughs")],
                Mood::Laughing(n) => ["giggling,".into(), format!("{n} laughs")],
                Mood::Shocked => ["oh my,".into(), "language!".into()],
                Mood::Sleepy => ["zzz... why".into(), "are you up".into()],
                Mood::Ghost(days) => ["ghosted for".into(), format!("{days} days")],
            },
        };
        let muted = Style::default().fg(theme.muted);
        let ink = Style::default().fg(theme.ink).add_modifier(Modifier::BOLD);
        let hearts = hearts(self.chat, self.year);
        let lines = [
            Line::from(Span::styled(name(self.chat), ink)),
            Line::from(Span::styled(words[0].as_str(), muted)),
            Line::from(Span::styled(words[1].as_str(), muted)),
            Line::from(vec![
                Span::styled("♥ ".repeat(hearts), Style::default().fg(theme.heat)),
                Span::styled("♡ ".repeat(5 - hearts), Style::default().fg(theme.line)),
            ]),
        ];
        for (i, line) in lines.into_iter().enumerate() {
            let row = Rect::new(rect.x + 13, rect.y + i as u16, rect.width - 13, 1);
            render_line(buf, row, line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn reacts_to_what_is_near() {
        let mut text = String::from("01/01/2024, 02:00 - A: still up\n");
        for minute in 0..9 {
            text += &format!("02/01/2024, 12:0{minute} - B: plain\n");
        }
        text += "02/01/2024, 13:00 - A: arre bc\n";
        for minute in 0..9 {
            text += &format!("02/01/2024, 14:0{minute} - B: plain\n");
        }
        text += "02/01/2024, 15:00 - A: 😂😂😂😂😂😂😂😂\n";
        for minute in 0..9 {
            text += &format!("02/01/2024, 16:0{minute} - B: plain\n");
        }
        text += "11/01/2024, 12:00 - A: sorry\n";
        let chat = Chat::new("x".into(), parse(&text, None).unwrap());
        assert_eq!(mood(&chat, 0), Mood::Sleepy);
        assert_eq!(mood(&chat, 5), Mood::Reading);
        assert_eq!(mood(&chat, 10), Mood::Shocked);
        assert_eq!(mood(&chat, 18), Mood::Laughing(8));
        assert_eq!(mood(&chat, 30), Mood::Ghost(9));
        assert_eq!(mood(&chat, 999), Mood::Reading);
        assert_eq!(hearts(&chat, 2024), 5);
    }

    #[test]
    fn every_sprite_is_ten_by_eight() {
        let moods = [
            Mood::Reading,
            Mood::Laughing(9),
            Mood::Shocked,
            Mood::Sleepy,
            Mood::Ghost(4),
        ];
        for (i, mood) in moods.into_iter().enumerate() {
            for beat in 0..8 {
                let rows = sprite(mood, i * 16, beat as f32 * 0.3, beat);
                assert_eq!(rows.len(), usize::from(H) * 2);
                assert!(rows.iter().all(|r| r.len() == 10));
            }
        }
    }
}
